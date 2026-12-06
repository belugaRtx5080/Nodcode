// Rope-backed text engine for NodCode.
//
// `RopeBuffer` wraps a `ropey::Rope` B-tree. Edits and line slicing are
// O(log N) instead of O(N), so documents with 100 000+ lines can be typed into
// at the 280 Hz frame budget. Undo and redo are stored as compact edit
// snapshots (replaced byte range plus the removed and inserted text), which
// keeps history a few bytes per keystroke instead of a full document copy.
use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use ropey::Rope;

/// Maximum number of retained undo steps.
pub const HISTORY_LIMIT: usize = 256;

/// Streaming capacity used when a large file is loaded from disk.
const READ_CHUNK: usize = 64 * 1_024;

/// One reversible edit kept in the undo/redo history.
#[derive(Clone, Debug)]
struct EditSnapshot {
    /// Byte offset where the edit started.
    start: usize,
    /// Text replaced by the edit.
    removed: String,
    /// Text written by the edit.
    inserted: String,
}

impl EditSnapshot {
    /// Byte offset just past the inserted text.
    fn end(&self) -> usize {
        self.start + self.inserted.len()
    }
}

/// A rope-backed editable text buffer with undo/redo history.
#[derive(Clone, Debug)]
pub struct RopeBuffer {
    rope: Rope,
    undo: Vec<EditSnapshot>,
    redo: Vec<EditSnapshot>,
    limit: usize,
}

impl Default for RopeBuffer {
    fn default() -> Self {
        Self {
            rope: Rope::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            limit: HISTORY_LIMIT,
        }
    }
}

impl RopeBuffer {
    /// Builds a buffer from an initial text slice.
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            ..Self::default()
        }
    }

    /// Streams a file into a rope without buffering the whole document first.
    ///
    /// Typical project files are valid UTF-8 and stream through a
    /// `BufReader`. Non-UTF-8 files fall back to a lossy read so the editor
    /// still opens them instead of failing.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|err| format!("Could not read file: {err}"))?;
        match Rope::from_reader(BufReader::with_capacity(READ_CHUNK, file)) {
            Ok(rope) => Ok(Self {
                rope,
                ..Self::default()
            }),
            Err(_) => {
                let bytes = std::fs::read(path)
                    .map_err(|err| format!("Could not read file: {err}"))?;
                Ok(Self::new(&String::from_utf8_lossy(&bytes)))
            }
        }
    }

    /// Number of bytes in the buffer.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of lines, matching `str::split('\n').count()` semantics.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Number of characters in the buffer.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Maps a 1-based line and a 1-based character column to a byte offset.
    pub fn line_col_to_byte(&self, line: usize, column: usize) -> usize {
        let last = self.line_count().saturating_sub(1);
        let line = line.saturating_sub(1).min(last);
        let start = self.rope.line_to_byte(line);
        let chars = self.rope.line(line).len_chars();
        let column = column.saturating_sub(1).min(chars);
        self.rope.char_to_byte(self.rope.byte_to_char(start) + column)
    }

    /// Fast line slicing: returns one line without its terminator.
    pub fn line_text(&self, line: usize) -> Option<String> {
        if line >= self.line_count() {
            return None;
        }
        let mut text = self.rope.line(line).to_string();
        if text.ends_with('\n') {
            text.pop();
            if text.ends_with('\r') {
                text.pop();
            }
        }
        Some(text)
    }

    /// Maps a byte offset to a 1-based line and a 1-based character column.
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let byte = self.snap_byte(byte);
        let line = self.rope.byte_to_line(byte);
        let start = self.rope.line_to_byte(line);
        let column = self.rope.byte_slice(start..byte).chars().count();
        (line + 1, column + 1)
    }

    /// Maps a character index to a byte offset.
    pub fn char_to_byte(&self, chars: usize) -> usize {
        self.rope.char_to_byte(chars.min(self.len_chars()))
    }

    /// Maps a byte offset to a character index.
    pub fn byte_to_char(&self, byte: usize) -> usize {
        self.rope.byte_to_char(self.snap_byte(byte))
    }

    /// Inserts text at a byte offset, recording one undo step.
    pub fn insert(&mut self, byte: usize, text: &str) -> bool {
        let byte = self.snap_byte(byte);
        self.replace(byte, byte, text)
    }

    /// Removes a byte range, recording one undo step.
    pub fn remove(&mut self, start: usize, end: usize) -> bool {
        let start = self.snap_byte(start);
        let end = self.snap_byte(end.max(start));
        self.replace(start, end, "")
    }

    /// Replaces a byte range, recording one undo step.
    pub fn replace(&mut self, start: usize, end: usize, text: &str) -> bool {
        let start = self.snap_byte(start);
        let end = self.snap_byte(end.max(start));
        if start == end && text.is_empty() {
            return false;
        }
        let removed = self.rope.byte_slice(start..end).to_string();
        if removed == text {
            return false;
        }
        self.push_snapshot(EditSnapshot {
            start,
            removed,
            inserted: text.to_owned(),
        });
        self.redo.clear();
        self.write(start, end, text);
        true
    }

    /// Reconciles the rope with an externally edited string.
    ///
    /// Only the changed span is touched: the common prefix and suffix are
    /// compared against the rope chunks, so a keystroke costs O(changed bytes)
    /// plus O(log N) for the splice, never a full document rebuild.
    pub fn sync_from_str(&mut self, text: &str) -> bool {
        let old_len = self.rope.len_bytes();
        let prefix = self.common_prefix(text);
        let max_suffix = old_len.min(text.len()).saturating_sub(prefix);
        let mut suffix = self.common_suffix(text, prefix, max_suffix);
        while suffix > 0 && !text.is_char_boundary(text.len() - suffix) {
            suffix -= 1;
        }

        let mut start = prefix;
        while start > 0 && !text.is_char_boundary(start) {
            start -= 1;
        }
        let taken = text.len() - suffix;
        if taken < start {
            return false;
        }
        let end = old_len.saturating_sub(suffix).max(start);
        let replaced = text[start..taken].to_owned();
        if start == end && replaced.is_empty() {
            return false;
        }
        if replaced.is_empty() {
            self.remove(start, end)
        } else {
            self.replace(start, end, &replaced)
        }
    }

    /// True when an undo step is available.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// True when a redo step is available.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Reverts the last edit and returns the byte offset where it happened.
    pub fn undo(&mut self) -> Option<usize> {
        let edit = self.undo.pop()?;
        let start = self.snap_byte(edit.start);
        let end = self.snap_byte(edit.end());
        self.write(start, end, &edit.removed);
        let cursor = edit.start;
        self.redo.push(edit);
        Some(cursor)
    }

    /// Reapplies the last undone edit and returns its byte offset.
    pub fn redo(&mut self) -> Option<usize> {
        let edit = self.redo.pop()?;
        let start = self.snap_byte(edit.start);
        let end = self.snap_byte(start + edit.removed.len());
        self.write(start, end, &edit.inserted);
        let cursor = edit.start;
        self.undo.push(edit);
        Some(cursor)
    }

    fn push_snapshot(&mut self, edit: EditSnapshot) {
        if self.undo.len() >= self.limit.max(1) {
            self.undo.remove(0);
        }
        self.undo.push(edit);
    }

    /// Applies bytes to the rope without touching the history.
    fn write(&mut self, start: usize, end: usize, text: &str) {
        if end > start {
            self.rope.remove(start..end);
        }
        if !text.is_empty() {
            self.rope.insert(start, text);
        }
    }

    /// Clamps a byte offset to a valid character boundary.
    fn snap_byte(&self, byte: usize) -> usize {
        let max = self.rope.len_bytes();
        let mut byte = byte.min(max);
        while byte > 0 && self.rope.try_byte_to_char(byte).is_err() {
            byte -= 1;
        }
        byte
    }

    /// Length of the common byte prefix between the rope and `text`.
    fn common_prefix(&self, text: &str) -> usize {
        let bytes = text.as_bytes();
        let mut position = 0;
        for chunk in self.rope.chunks() {
            let chunk = chunk.as_bytes();
            let window = chunk.len().min(bytes.len().saturating_sub(position));
            let mut index = 0;
            while index < window && chunk[index] == bytes[position + index] {
                index += 1;
            }
            position += index;
            if index < chunk.len() || position >= bytes.len() {
                break;
            }
        }
        position
    }

    /// Length of the common byte suffix after `prefix`.
    fn common_suffix(&self, text: &str, prefix: usize, max: usize) -> usize {
        if max == 0 {
            return 0;
        }
        let bytes = text.as_bytes();
        let (tail, _, _, _) = self.rope.chunks_at_byte(prefix);
        let chunks: Vec<&str> = tail.collect();
        let mut suffix = 0;
        'chunks: for chunk in chunks.iter().rev() {
            let chunk = chunk.as_bytes();
            let mut index = chunk.len();
            while index > 0 {
                if suffix >= max || chunk[index - 1] != bytes[text.len() - 1 - suffix] {
                    break 'chunks;
                }
                index -= 1;
                suffix += 1;
            }
        }
        suffix
    }
}

impl fmt::Display for RopeBuffer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.rope.chunks() {
            formatter.write_str(chunk)?;
        }
        Ok(())
    }
}
