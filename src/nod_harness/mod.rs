#![allow(dead_code)]

// NodHarness: local model harness for NodCode.
//
// Step 1 provides the complete non-UI scaffold: GGUF metadata, background
// backend discovery, the persistent usage dataset, Plan/Build/Goal modes, the
// file tool engine, the chat surface and the NodCode-style stats panel.
//
// Step 2 adds the presentation layer: an authentic llama.cpp web-chat replica
// in a docked right panel. NodBar owns the top-center capsule chat surface, so
// the transcript, the active goal and the editor attachment stay available
// without a separate floating mini-window.
#[allow(dead_code)]
pub mod backend_discovery;
#[allow(dead_code)]
pub mod chat_ui;
#[allow(dead_code)]
pub mod completion;
#[allow(dead_code)]
pub mod gguf_meta;
#[allow(dead_code)]
pub mod harness_db;
#[allow(dead_code)]
pub mod markdown;
#[allow(dead_code)]
pub mod modes;
#[allow(dead_code)]
pub mod stats_usage;
#[allow(dead_code)]
pub mod tool_engine;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Instant;

use egui::Id;

use crate::modules::animations::Transition;
use crate::modules::code_editor::CodeEditor;
use crate::modules::fmt_num::fmt_num;

use backend_discovery::{Discovery, ModelConfig};
use chat_ui::HarnessAction;
use gguf_meta::GgufFile;
use harness_db::{
    now_seconds, today, ChatMessage, ChatSession, ChatTurn, HarnessDb, HarnessUsage, ToolTrace,
    NEW_CHAT_TITLE,
};
use modes::{InputAction, Mode, ModeEngine};
use stats_usage::StatsView;
use tool_engine::FileBackup;
/// Sidebar width of the full NodHarness workspace view.
pub const SIDEBAR_WIDTH: f32 = 240.0;

/// Header tab of the harness surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HarnessTab {
    Chat,
    Stats,
    Models,
}

impl HarnessTab {
    /// Every tab in switcher order. `Chat` is always the default.
    pub const ALL: [HarnessTab; 3] = [HarnessTab::Chat, HarnessTab::Stats, HarnessTab::Models];

    /// Text drawn inside the segmented switcher.
    pub fn label(self) -> &'static str {
        match self {
            HarnessTab::Chat => "Chat",
            HarnessTab::Stats => "Stats",
            HarnessTab::Models => "Models",
        }
    }

    /// Position used by the sliding indicator animation.
    pub fn index(self) -> usize {
        match self {
            HarnessTab::Chat => 0,
            HarnessTab::Stats => 1,
            HarnessTab::Models => 2,
        }
    }
}

/// Author of one feed entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedRole {
    User,
    Assistant,
    System,
}

impl FeedRole {
    pub fn label(self) -> &'static str {
        match self {
            FeedRole::User => "You",
            FeedRole::Assistant => "Assistant",
            FeedRole::System => "System",
        }
    }
}

/// Collapsible reasoning block attached to one assistant message.
#[derive(Clone, Debug)]
pub struct ThinkBlock {
    pub text: String,
    pub tokens: u64,
    started: Option<Instant>,
    elapsed: f32,
}

impl ThinkBlock {
    /// Starts a live reasoning block with an estimated token count.
    pub fn new(text: impl Into<String>, tokens: u64) -> Self {
        Self {
            text: text.into(),
            tokens,
            started: Some(Instant::now()),
            elapsed: 0.0,
        }
    }

    /// Freezes the live timer, used once the model finishes reasoning.
    pub fn complete(&mut self) {
        if let Some(started) = self.started.take() {
            self.elapsed = started.elapsed().as_secs_f32();
        }
    }

    /// Elapsed seconds, live while the block is still thinking.
    pub fn seconds(&self) -> f32 {
        match self.started {
            Some(started) => started.elapsed().as_secs_f32(),
            None => self.elapsed,
        }
    }

    /// Restores a finished reasoning block from persisted history.
    pub fn stored(text: impl Into<String>, tokens: u64, seconds: f32) -> Self {
        Self {
            text: text.into(),
            tokens,
            started: None,
            elapsed: seconds.max(0.0),
        }
    }

    /// True while the reasoning stream is still open.
    pub fn live(&self) -> bool {
        self.started.is_some()
    }
}

/// One rendered feed entry. Mirrors `ChatMessage` and adds reasoning and tools.
#[derive(Clone, Debug)]
pub struct FeedItem {
    pub role: FeedRole,
    pub text: String,
    pub think: Option<ThinkBlock>,
    pub tools: Vec<ToolTrace>,
    /// True on the assistant turn that introduced the active `/goal` pipeline.
    pub is_goal: bool,
    /// Model badge shown above an assistant turn.
    pub model: String,
    /// Visible output tokens of the turn.
    pub output_tokens: u64,
    /// Decoding speed of the turn.
    pub tokens_per_second: f64,
}

impl FeedItem {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: FeedRole::User,
            text: text.into(),
            think: None,
            tools: Vec::new(),
            is_goal: false,
            model: String::new(),
            output_tokens: 0,
            tokens_per_second: 0.0,
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: FeedRole::Assistant,
            text: text.into(),
            think: None,
            tools: Vec::new(),
            is_goal: false,
            model: String::new(),
            output_tokens: 0,
            tokens_per_second: 0.0,
        }
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: FeedRole::System,
            text: text.into(),
            think: None,
            tools: Vec::new(),
            is_goal: false,
            model: String::new(),
            output_tokens: 0,
            tokens_per_second: 0.0,
        }
    }

    /// Serializes the entry for the persistent conversation store.
    pub fn to_turn(&self) -> ChatTurn {
        let (think, think_tokens, think_seconds) = match self.think.as_ref() {
            Some(block) => (Some(block.text.clone()), block.tokens, block.seconds()),
            None => (None, 0, 0.0),
        };
        ChatTurn {
            role: match self.role {
                FeedRole::User => "user",
                FeedRole::Assistant => "assistant",
                FeedRole::System => "system",
            }
            .to_owned(),
            text: self.text.clone(),
            think,
            think_tokens,
            think_seconds,
            model: self.model.clone(),
            output_tokens: self.output_tokens,
            tokens_per_second: self.tokens_per_second,
        }
    }

    /// Rebuilds a feed entry from a persisted turn.
    pub fn from_turn(turn: &ChatTurn) -> Self {
        let role = match turn.role.as_str() {
            "user" => FeedRole::User,
            "assistant" => FeedRole::Assistant,
            _ => FeedRole::System,
        };
        let mut item = match role {
            FeedRole::User => FeedItem::user(turn.text.clone()),
            FeedRole::Assistant => FeedItem::assistant(turn.text.clone()),
            FeedRole::System => FeedItem::system(turn.text.clone()),
        };
        item.think = turn
            .think
            .as_ref()
            .filter(|text| !text.trim().is_empty())
            .map(|text| ThinkBlock::stored(text.clone(), turn.think_tokens, turn.think_seconds));
        item.model = turn.model.clone();
        item.output_tokens = turn.output_tokens;
        item.tokens_per_second = turn.tokens_per_second;
        item
    }
}

/// Persistent presentation state for the harness surface.
pub struct HarnessUi {
    pub tab: HarnessTab,
    /// 0..1 context-window fill for the telemetry pill.
    pub context_fill: Transition,
    /// 0..1 goal checklist fill.
    pub goal_fill: Transition,
    /// Animated position of the segmented tab indicator.
    pub tab_slide: Transition,
    /// 0..1 prompt composer focus glow.
    pub composer_focus: Transition,
    /// Height and progress of every animated accordion in the feed.
    pub accordions: HashMap<Id, Accordion>,
    /// Animated vertical scroll offset of the chat feed.
    pub feed_scroll: f32,
    /// True while the chat feed follows the newest streamed message.
    pub feed_follow: bool,
}

impl Default for HarnessUi {
    fn default() -> Self {
        Self {
            tab: HarnessTab::Chat,
            context_fill: Transition::new(0.0, 18.0),
            goal_fill: Transition::new(0.0, 18.0),
            tab_slide: Transition::new(0.0, 22.0),
            composer_focus: Transition::new(0.0, 16.0),
            accordions: HashMap::new(),
            feed_scroll: 0.0,
            feed_follow: true,
        }
    }
}

/// One animated collapsible section in the chat feed.
pub struct Accordion {
    /// User-controlled open state.
    pub open: bool,
    /// 0..1 reveal progress driven by `animations::Transition`.
    pub progress: Transition,
    /// Last measured body height, used for the height reveal.
    pub height: f32,
}

impl Accordion {
    /// Creates an accordion that is either open or closed.
    pub fn new(open: bool) -> Self {
        Self {
            open,
            progress: Transition::new(if open { 1.0 } else { 0.0 }, 20.0),
            height: 48.0,
        }
    }
}

/// One event streamed from a worker completion.
enum CompletionEvent {
    Chunk(completion::StreamChunk),
    Done(completion::Completion),
    Failed(String),
}

/// One in-flight local completion request.
struct CompletionJob {
    receiver: Receiver<CompletionEvent>,
    model: ModelConfig,
    messages: Vec<ChatMessage>,
    mode: String,
    /// Feed index of the assistant message that receives streamed deltas.
    feed_index: usize,
    /// Separates inline `<think>` blocks from visible text.
    parser: tool_engine::StreamParser,
}

/// Root harness state shared by the app shell.
pub struct NodHarness {
    pub root: PathBuf,
    pub db: HarnessDb,
    pub discovery: Discovery,
    pub models: Vec<ModelConfig>,
    pub selected_model: Option<usize>,
    pub gguf: Option<GgufFile>,
    pub mode: ModeEngine,
    pub messages: Vec<ChatMessage>,
    pub traces: Vec<ToolTrace>,
    pub feed: Vec<FeedItem>,
    pub stats: StatsView,
    pub last_error: Option<String>,
    pub input: String,
    /// File pinned to the composer through the "Attach Active File" chip.
    pub attachment: Option<PathBuf>,
    /// Last completion prompt size, shown in the context pill.
    pub live_context: u64,
    /// Last measured decoding speed.
    pub live_tokens_per_second: f64,
    /// Cumulative virtual cost of this session.
    pub session_cost: f64,
    /// Cumulative prompt plus output tokens of this session.
    pub session_tokens: u64,
    /// Assistant output containing file tool calls that the app shell must run
    /// against the live editor buffer.
    tool_payload: Option<String>,
    /// File snapshots requested for disk rollback, drained by the app shell.
    pending_reverts: Vec<FileBackup>,
    /// In-flight local completion request polled once per frame.
    completion_job: Option<CompletionJob>,
    /// Presentation state for the full-workspace chat surface.
    pub ui: HarnessUi,
    /// Persisted conversations shown in the NodHarness sidebar.
    pub chats: Vec<ChatSession>,
    /// Identity of the conversation currently loaded in the feed.
    pub active_chat: Option<String>,
    /// Search filter of the conversation list.
    pub chat_search: String,
}

impl NodHarness {
    pub fn new(root: &Path) -> Self {
        let db = HarnessDb::new(root);
        let stats = StatsView::build(&db.records());
        let mut harness = Self {
            root: root.to_path_buf(),
            chats: db.chats(),
            db,
            discovery: Discovery::start(),
            models: Vec::new(),
            selected_model: None,
            gguf: None,
            mode: ModeEngine::new(),
            messages: Vec::new(),
            traces: Vec::new(),
            feed: Vec::new(),
            stats,
            last_error: None,
            input: String::new(),
            attachment: None,
            live_context: 0,
            live_tokens_per_second: 0.0,
            session_cost: 0.0,
            session_tokens: 0,
            tool_payload: None,
            pending_reverts: Vec::new(),
            completion_job: None,
            ui: HarnessUi::default(),
            active_chat: None,
            chat_search: String::new(),
        };
        if let Some(id) = harness.chats.first().map(|chat| chat.id.clone()) {
            harness.load_chat(&id);
        }
        harness
    }

    /// Loads one persisted conversation into the live feed and transcript.
    pub fn load_chat(&mut self, id: &str) {
        let Some(chat) = self.chats.iter().find(|chat| chat.id == id).cloned() else {
            return;
        };
        self.active_chat = Some(chat.id.clone());
        self.completion_job = None;
        self.tool_payload = None;
        self.pending_reverts.clear();
        self.feed = chat
            .turns
            .iter()
            .map(FeedItem::from_turn)
            .filter(|item| !(item.text.trim().is_empty() && item.think.is_none()))
            .collect();
        self.messages = chat
            .turns
            .iter()
            .filter(|turn| turn.role == "user" || turn.role == "assistant")
            .map(|turn| ChatMessage {
                role: turn.role.clone(),
                content: turn.text.clone(),
            })
            .collect();
        self.traces.clear();
        self.last_error = None;
        self.input.clear();
        self.attachment = None;
        self.ui.tab = HarnessTab::Chat;
        self.ui.feed_follow = true;
        self.ui.feed_scroll = 0.0;
        self.ui.accordions.clear();
    }

    /// Creates a fresh conversation and focuses it in the sidebar.
    pub fn new_chat(&mut self) {
        self.save_active_chat();
        let now = now_seconds();
        let id = self.fresh_chat_id();
        self.chats.push(ChatSession::new(id.clone(), NEW_CHAT_TITLE, now));
        self.chats.sort_by(|a, b| b.updated.cmp(&a.updated));
        self.active_chat = Some(id);
        self.completion_job = None;
        self.feed.clear();
        self.messages.clear();
        self.traces.clear();
        self.last_error = None;
        self.input.clear();
        self.attachment = None;
        self.tool_payload = None;
        self.pending_reverts.clear();
        self.mode.set_mode(Mode::Chat);
        self.ui.tab = HarnessTab::Chat;
        self.ui.feed_follow = true;
        self.ui.feed_scroll = 0.0;
        self.ui.accordions.clear();
        self.db.save_chats(&self.chats);
    }

    /// Switches the sidebar to another conversation.
    pub fn select_chat(&mut self, id: &str) {
        if self.active_chat.as_deref() == Some(id) {
            return;
        }
        self.save_active_chat();
        self.load_chat(id);
    }

    /// Deletes a conversation and keeps the sidebar coherent.
    pub fn delete_chat(&mut self, id: &str) {
        let was_active = self.active_chat.as_deref() == Some(id);
        self.chats.retain(|chat| chat.id != id);
        if was_active {
            self.active_chat = None;
            self.completion_job = None;
            self.feed.clear();
            self.messages.clear();
            self.traces.clear();
            self.input.clear();
            self.attachment = None;
            self.tool_payload = None;
            self.pending_reverts.clear();
            self.last_error = None;
            self.ui.feed_follow = true;
            self.ui.accordions.clear();
        }
        self.chats.sort_by(|a, b| b.updated.cmp(&a.updated));
        self.db.save_chats(&self.chats);
    }

    /// Unique identity for a new conversation inside this project.
    fn fresh_chat_id(&self) -> String {
        let base = now_seconds();
        let mut candidate = format!("chat-{base}");
        let mut counter = 1;
        while self.chats.iter().any(|chat| chat.id == candidate) {
            candidate = format!("chat-{base}-{counter}");
            counter += 1;
        }
        candidate
    }

    /// Guarantees an active conversation and names it from the first prompt.
    fn ensure_active_chat(&mut self, source: &str) {
        if self.active_chat.is_none() {
            let now = now_seconds();
            let id = self.fresh_chat_id();
            self.chats
                .push(ChatSession::new(id.clone(), chat_title(source), now));
            self.active_chat = Some(id);
        }
        if let Some(id) = self.active_chat.as_ref() {
            if let Some(chat) = self.chats.iter_mut().find(|chat| &chat.id == id) {
                if chat.title == NEW_CHAT_TITLE && !source.trim().is_empty() {
                    chat.title = chat_title(source);
                }
            }
        }
    }

    /// Persists the live feed into the active conversation on disk.
    pub fn save_active_chat(&mut self) {
        let Some(id) = self.active_chat.clone() else {
            return;
        };
        let turns: Vec<ChatTurn> = self
            .feed
            .iter()
            .map(FeedItem::to_turn)
            .filter(|turn| !turn.is_empty())
            .collect();
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == id) {
            if chat.turns == turns && !turns.is_empty() {
                return;
            }
            chat.turns = turns;
            chat.updated = now_seconds();
        }
        self.chats.sort_by(|a, b| b.updated.cmp(&a.updated));
        self.db.save_chats(&self.chats);
    }

    /// Re-runs the newest user prompt after dropping the previous answer.
    pub fn regenerate(&mut self) {
        if self.completion_job.is_some() {
            return;
        }
        let Some(user_index) = self.feed.iter().rposition(|item| item.role == FeedRole::User) else {
            return;
        };
        self.feed.truncate(user_index + 1);
        if let Some(position) = self
            .messages
            .iter()
            .rposition(|message| message.role == "user")
        {
            self.messages.truncate(position + 1);
        }
        if self.selected_model().is_none() {
            self.last_error =
                Some("No local model is available to regenerate the answer.".to_owned());
            return;
        }
        let model = self.selected_model().cloned();
        if let Some(model) = model {
            self.start_completion(model);
        }
        self.save_active_chat();
    }

    /// Queues an assistant response that contains file tool calls.
    ///
    /// The app shell drains the queue and executes the calls against the live
    /// `CodeEditor`, which keeps `tool_engine` free of app-level state.
    pub fn queue_tool_payload(&mut self, text: &str) {
        if text.trim().is_empty() || tool_engine::extract_tool_calls(text).is_empty() {
            return;
        }
        match self.tool_payload.as_mut() {
            Some(existing) => {
                if !existing.ends_with('\n') {
                    existing.push('\n');
                }
                existing.push_str(text);
            }
            None => self.tool_payload = Some(text.to_owned()),
        }
    }

    /// Takes the queued assistant tool payload, if any.
    pub fn take_tool_payload(&mut self) -> Option<String> {
        self.tool_payload.take()
    }

    /// Records one executed tool trace in the transcript and the feed.
    pub fn note_tool_trace(&mut self, trace: ToolTrace) {
        if trace.ok && self.mode.mode == Mode::Goal {
            if let Some(backup) = trace.backup.as_ref() {
                let after = std::fs::read_to_string(&backup.path).unwrap_or_default();
                let (added, removed) =
                    tool_engine::line_delta(backup.previous_content.as_deref(), &after);
                let target = backup
                    .path
                    .strip_prefix(&self.root)
                    .unwrap_or(&backup.path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if let Some(plan) = self.mode.plan.as_mut() {
                    plan.record_edit(backup.clone(), target, added, removed);
                }
            }
        }
        self.traces.push(trace.clone());
        if let Some(last) = self
            .feed
            .iter_mut()
            .rev()
            .find(|item| item.role == FeedRole::Assistant)
        {
            last.tools.push(trace);
        } else {
            let mut item = FeedItem::assistant(String::new());
            item.tools.push(trace);
            self.feed.push(item);
        }
        self.save_active_chat();
    }

    /// Takes the file snapshots that must be restored on disk by the app shell.
    pub fn take_pending_reverts(&mut self) -> Vec<FileBackup> {
        std::mem::take(&mut self.pending_reverts)
    }

    /// Rolls one file-modifying tool call back to its captured snapshot.
    fn undo_tool_edit(&mut self, feed_index: usize, tool_index: usize) {
        let backup = {
            let Some(item) = self.feed.get_mut(feed_index) else {
                return;
            };
            let Some(trace) = item.tools.get_mut(tool_index) else {
                return;
            };
            if trace.reverted {
                return;
            }
            let Some(backup) = trace.backup.clone() else {
                return;
            };
            trace.reverted = true;
            backup
        };
        let label = backup
            .path
            .strip_prefix(&self.root)
            .unwrap_or(&backup.path)
            .to_string_lossy()
            .replace('\\', "/");
        self.pending_reverts.push(backup);
        self.feed.push(FeedItem::system(format!(
            "Undo AI Edit restored {label}."
        )));
        self.save_active_chat();
    }

    /// Rolls every file modification of one assistant turn back in reverse order.
    fn revert_turn_edits(&mut self, feed_index: usize) {
        let mut backups = Vec::new();
        if let Some(item) = self.feed.get_mut(feed_index) {
            for trace in item.tools.iter_mut().rev() {
                if trace.reverted {
                    continue;
                }
                if let Some(backup) = trace.backup.clone() {
                    trace.reverted = true;
                    backups.push(backup);
                }
            }
        }
        if backups.is_empty() {
            return;
        }
        let count = backups.len() as u64;
        self.pending_reverts.extend(backups);
        self.feed.push(FeedItem::system(format!(
            "Reverted {} AI file edit(s) from this turn.",
            fmt_num(count)
        )));
        self.save_active_chat();
    }

    /// Rolls the whole goal back: every captured edit and every pipeline node.
    fn revert_goal_edits(&mut self) {
        let mut backups = match self.mode.plan.as_mut() {
            Some(plan) => plan.revert_goal(),
            None => return,
        };
        if backups.is_empty() {
            self.feed
                .push(FeedItem::system("Goal has no AI edits to revert.".to_owned()));
            return;
        }
        for item in self.feed.iter_mut() {
            for trace in item.tools.iter_mut() {
                let Some(backup) = trace.backup.as_ref() else {
                    continue;
                };
                if backups
                    .iter()
                    .any(|edit| edit.path == backup.path && edit.timestamp == backup.timestamp)
                {
                    trace.reverted = true;
                }
            }
        }
        let count = backups.len() as u64;
        self.pending_reverts.append(&mut backups);
        self.feed.push(FeedItem::system(format!(
            "Goal reverted: {} AI file edit(s) restored.",
            fmt_num(count)
        )));
        self.save_active_chat();
    }

    /// Starts a streaming local completion on a worker thread.
    fn start_completion(&mut self, model: ModelConfig) {
        let messages = self.messages.clone();
        let system = self.mode.system_prompt();
        let mode = self.mode.mode.label().to_owned();
        let max_tokens = model.settings.max_tokens.max(16);
        let worker_model = model.clone();
        let worker_messages = messages.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let stream_sender = sender.clone();
            let result = completion::stream_chat(
                &worker_model,
                &worker_messages,
                &system,
                max_tokens,
                move |chunk| {
                    let _ = stream_sender.send(CompletionEvent::Chunk(chunk));
                },
            );
            let event = match result {
                Ok(completion) => CompletionEvent::Done(completion),
                Err(error) => CompletionEvent::Failed(error),
            };
            let _ = sender.send(event);
        });

        // The assistant bubble exists before the first token so the feed stays
        // chronological: user message first, streamed reply directly below it.
        let mut placeholder = FeedItem::assistant(String::new());
        placeholder.model = model.name.clone();
        self.feed.push(placeholder);
        let feed_index = self.feed.len() - 1;
        self.ui.feed_follow = true;
        self.last_error = None;
        self.live_tokens_per_second = 0.0;
        self.completion_job = Some(CompletionJob {
            receiver,
            model,
            messages,
            mode,
            feed_index,
            parser: tool_engine::StreamParser::new(),
        });
    }

    /// Polls the in-flight local completion and appends streamed deltas.
    ///
    /// The assistant message is stored through `record_usage`, which queues any
    /// embedded file tool calls for the app shell to execute against the editor.
    pub fn poll_completion(&mut self) -> bool {
        let Some(mut job) = self.completion_job.take() else {
            return false;
        };
        let mut changed = false;
        let mut finished: Option<Result<completion::Completion, String>> = None;
        loop {
            match job.receiver.try_recv() {
                Ok(CompletionEvent::Chunk(chunk)) => {
                    self.apply_chunk(&mut job, chunk);
                    changed = true;
                }
                Ok(CompletionEvent::Done(completion)) => {
                    finished = Some(Ok(completion));
                    break;
                }
                Ok(CompletionEvent::Failed(error)) => {
                    finished = Some(Err(error));
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err("The completion worker disconnected.".to_owned()));
                    break;
                }
            }
        }

        match finished {
            Some(Ok(completion)) => {
                self.finish_completion(job, completion);
                changed = true;
            }
            Some(Err(error)) => {
                self.fail_completion(&job, error);
                changed = true;
            }
            None => self.completion_job = Some(job),
        }
        changed
    }

    /// Appends one streamed chunk to the live assistant bubble.
    fn apply_chunk(&mut self, job: &mut CompletionJob, chunk: completion::StreamChunk) {
        match chunk {
            completion::StreamChunk::Thinking(text) => self.append_thinking(job, &text),
            completion::StreamChunk::Text(text) => {
                let events = job.parser.push(&text);
                self.apply_parser_events(job, events);
            }
        }
    }

    /// Routes inline reasoning and visible text from the `<think>` parser.
    fn apply_parser_events(
        &mut self,
        job: &mut CompletionJob,
        events: Vec<tool_engine::StreamEvent>,
    ) {
        for event in events {
            match event {
                tool_engine::StreamEvent::Thinking(text) => self.append_thinking(job, &text),
                tool_engine::StreamEvent::Text(text) => self.append_text(job, &text),
            }
        }
    }

    /// Adds visible text to the streamed assistant message.
    fn append_text(&mut self, job: &mut CompletionJob, text: &str) {
        if text.is_empty() {
            return;
        }
        let index = job.feed_index.min(self.feed.len().saturating_sub(1));
        if let Some(item) = self.feed.get_mut(index) {
            item.text.push_str(text);
        }
    }

    /// Adds reasoning text to the streamed assistant message.
    fn append_thinking(&mut self, job: &mut CompletionJob, text: &str) {
        if text.is_empty() {
            return;
        }
        let index = job.feed_index.min(self.feed.len().saturating_sub(1));
        if let Some(item) = self.feed.get_mut(index) {
            match item.think.as_mut() {
                Some(think) => think.text.push_str(text),
                None => item.think = Some(ThinkBlock::new(text.to_owned(), 0)),
            }
        }
    }

    fn finish_completion(&mut self, mut job: CompletionJob, completion: completion::Completion) {
        let events = job.parser.finish();
        self.apply_parser_events(&mut job, events);

        let index = job.feed_index.min(self.feed.len().saturating_sub(1));
        if let Some(item) = self.feed.get_mut(index) {
            if item.text.trim().is_empty() {
                item.text = completion.text.clone();
            }
            if item.think.is_none() && !completion.thinking.trim().is_empty() {
                item.think = Some(ThinkBlock::new(completion.thinking.clone(), 0));
            }
            if let Some(think) = item.think.as_mut() {
                think.tokens = (think.text.chars().count() / 4).max(1) as u64;
                think.complete();
            }
            item.model = job.model.name.clone();
            item.output_tokens = completion.output_tokens;
            item.tokens_per_second = completion.tokens_per_second;
        }

        if self.mode.mode == Mode::Goal {
            self.mode.finish_step(true);
        }

        let assistant = ChatMessage {
            role: "assistant".to_owned(),
            content: completion.text.clone(),
        };
        self.messages.push(assistant.clone());

        let prompt_tokens = completion.prompt_tokens.max(estimate_message_tokens(&job.messages));
        let output_tokens = if completion.output_tokens > 0 {
            completion.output_tokens
        } else {
            estimate_text_tokens(&completion.text)
                .saturating_add(estimate_text_tokens(&completion.thinking))
        };
        let think_tokens = if completion.thinking.trim().is_empty() {
            estimate_think_tokens(&completion.text)
        } else {
            (completion.thinking.chars().count() / 4).max(1) as u64
        };
        let mut messages = job.messages;
        messages.push(assistant);
        let usage = HarnessUsage {
            timestamp: now_seconds(),
            date: today(),
            project: self.db.project(),
            model: job.model.name.clone(),
            mode: job.mode,
            prompt_tokens,
            think_tokens,
            output_tokens,
            cost: job
                .model
                .settings
                .estimate_cost(prompt_tokens, 0, output_tokens),
            tokens_per_second: completion.tokens_per_second,
            messages,
            tools: Vec::new(),
        };
        self.record_usage(usage);
        self.save_active_chat();
    }

    /// Freezes a failed stream and reports the backend error in the feed.
    fn fail_completion(&mut self, job: &CompletionJob, error: String) {
        let index = job.feed_index;
        if let Some(item) = self.feed.get_mut(index) {
            if let Some(think) = item.think.as_mut() {
                think.complete();
            }
        }
        if self.mode.mode == Mode::Goal {
            self.mode.finish_step(false);
        }
        let empty_placeholder = self
            .feed
            .get(index)
            .map(|item| item.text.trim().is_empty() && item.think.is_none())
            .unwrap_or(false);
        if empty_placeholder {
            self.feed.remove(index);
        }
        self.last_error = Some(error.clone());
        self.feed
            .push(FeedItem::system(format!("Completion failed: {error}")));
        self.save_active_chat();
    }

    /// Merges background discovery results. Returns true when the list changed.
    pub fn poll_discovery(&mut self) -> bool {
        if !self.discovery.poll() {
            return false;
        }
        self.models = self.discovery.models.clone();
        if self
            .selected_model
            .map(|index| index >= self.models.len())
            .unwrap_or(false)
        {
            self.selected_model = None;
        }
        if self.selected_model.is_none() && !self.models.is_empty() {
            self.selected_model = Some(0);
        }
        true
    }

    /// Restarts Ollama / llama.cpp discovery without blocking a frame.
    pub fn refresh_models(&mut self) {
        self.discovery = Discovery::start();
        self.models.clear();
        self.selected_model = None;
        self.last_error = None;
    }

    /// Copies the append-only global usage dataset beside the original file.
    pub fn export_usage(&self) -> Result<PathBuf, String> {
        let source = self.db.usage_file();
        let target = source.with_file_name("harness_usage_export.jsonl");
        std::fs::copy(&source, &target)
            .map_err(|error| format!("Could not export the usage dataset: {error}"))?;
        Ok(target)
    }

    /// Erases the global usage dataset and resets the cached aggregates.
    pub fn clear_usage(&mut self) {
        let _ = std::fs::remove_file(self.db.usage_file());
        let _ = std::fs::remove_file(
            self.root
                .join(".nodcode")
                .join(harness_db::DB_DIR)
                .join(harness_db::HARNESS_DB),
        );
        self.stats = StatsView::build(&[]);
        self.session_cost = 0.0;
        self.session_tokens = 0;
        self.live_context = 0;
        self.live_tokens_per_second = 0.0;
        self.feed
            .push(FeedItem::system("AI usage dataset cleared."));
    }

    /// Currently selected backend model.
    pub fn selected_model(&self) -> Option<&ModelConfig> {
        self.selected_model
            .and_then(|index| self.models.get(index))
    }

    /// Context window used by the telemetry footer.
    pub fn context_limit(&self) -> u64 {
        if let Some(model) = self.selected_model() {
            if model.settings.context_limit > 0 {
                return model.settings.context_limit;
            }
        }
        if let Some(file) = self.gguf.as_ref() {
            if file.meta.context_length > 0 {
                return file.meta.context_length;
            }
        }
        32_768
    }

    /// Opens a GGUF file and starts the managed llama.cpp server.
    pub fn load_gguf(&mut self, path: &Path) -> Result<(), String> {
        let file = gguf_meta::parse_file(path)?;
        if let Err(error) = gguf_meta::spawn_llama_server(path) {
            self.last_error = Some(error);
        }
        let summary = file.meta.summary();
        self.gguf = Some(file);
        self.feed.push(FeedItem::system(format!(
            "GGUF model loaded: {summary}. llama-server is starting on port {}.",
            fmt_num(gguf_meta::LLAMA_PORT as u64)
        )));
        Ok(())
    }

    /// Runs the GGUF file picker and stores the parsed model.
    pub fn pick_gguf(&mut self) {
        match gguf_meta::pick_and_load() {
            Ok(Some(file)) => {
                let summary = file.meta.summary();
                self.gguf = Some(file);
                self.last_error = None;
                self.feed.push(FeedItem::system(format!(
                    "GGUF model loaded: {summary}."
                )));
            }
            Ok(None) => {}
            Err(error) => self.last_error = Some(error),
        }
    }

    /// Handles drag-and-drop paths, loading the first `.gguf` file.
    pub fn drop_gguf(&mut self, paths: &[PathBuf]) {
        match gguf_meta::load_dropped(paths) {
            Ok(Some(file)) => {
                let summary = file.meta.summary();
                self.gguf = Some(file);
                self.last_error = None;
                self.feed.push(FeedItem::system(format!(
                    "GGUF model loaded: {summary}."
                )));
            }
            Ok(None) => {}
            Err(error) => self.last_error = Some(error),
        }
    }

    /// Appends one completion to the usage dataset and refreshes the stats panel.
    pub fn record_usage(&mut self, usage: HarnessUsage) {
        if self.mode.mode.allows_writes() {
            if let Some(message) = usage
                .messages
                .iter()
                .rev()
                .find(|message| message.role == "assistant")
            {
                self.queue_tool_payload(&message.content);
            }
        }
        self.live_context = usage.prompt_tokens;
        self.live_tokens_per_second = usage.tokens_per_second;
        self.session_cost += usage.cost;
        self.session_tokens = self
            .session_tokens
            .saturating_add(usage.prompt_tokens)
            .saturating_add(usage.output_tokens);
        self.db.append(&usage);
        self.traces.extend(usage.tools.clone());
        if !usage.tools.is_empty() {
            if let Some(last) = self
                .feed
                .iter_mut()
                .rev()
                .find(|item| item.role == FeedRole::Assistant)
            {
                last.tools.extend(usage.tools);
            } else {
                let mut item = FeedItem::assistant(String::new());
                item.tools = usage.tools;
                self.feed.push(item);
            }
        }
        if let Some(think) = self
            .feed
            .iter_mut()
            .rev()
            .find_map(|item| item.think.as_mut())
        {
            think.complete();
        }
        self.stats = StatsView::build(&self.db.records());
    }

    /// Processes chat input, including `/goal`, `/plan`, `/build` and `/stop`.
    pub fn submit(&mut self, input: &str) {
        let text = input.trim();
        if text.is_empty() {
            return;
        }
        self.ensure_active_chat(text);
        self.feed.push(FeedItem::user(text));
        self.ui.feed_follow = true;
        self.messages.push(ChatMessage {
            role: "user".to_owned(),
            content: text.to_owned(),
        });
        self.save_active_chat();
        if text.eq_ignore_ascii_case("/stop") {
            self.cancel_goal();
            return;
        }
        match self.mode.handle_input(text) {
            InputAction::Chat(_) => {
                let model = self.selected_model().cloned();
                if let Some(model) = model {
                    if self.completion_job.is_some() {
                        self.feed.push(FeedItem::system(
                            "A completion is already running. Wait for it or refresh the model.",
                        ));
                    } else {
                        self.start_completion(model);
                    }
                } else {
                    let content = "No local model is available. Start Ollama or llama-server, refresh the model list, or drop a .gguf file.";
                    self.messages.push(ChatMessage {
                        role: "assistant".to_owned(),
                        content: content.to_owned(),
                    });
                    self.feed.push(FeedItem::assistant(content));
                }
            }
            InputAction::Goal(plan) => {
                let steps = plan.steps.len() as u64;
                let content = format!(
                    "Goal plan created with {} steps. Use Run next step to execute them sequentially.",
                    fmt_num(steps)
                );
                self.messages.push(ChatMessage {
                    role: "assistant".to_owned(),
                    content: content.clone(),
                });
                let mut item = FeedItem::assistant(content);
                item.is_goal = true;
                let mut think = ThinkBlock::new(
                    format!(
                        "Parsed `/goal`. Objective: {}. Decomposed the work into {} sequential steps and prepared the checklist.",
                        plan.objective,
                        fmt_num(steps)
                    ),
                    steps.saturating_mul(12),
                );
                think.complete();
                item.think = Some(think);
                self.feed.push(item);
            }
            InputAction::ModeChanged(mode) => {
                let content = format!("Switched to {} mode.", mode.label());
                self.messages.push(ChatMessage {
                    role: "assistant".to_owned(),
                    content: content.clone(),
                });
                self.feed.push(FeedItem::assistant(content));
            }
            InputAction::Error(error) => {
                self.last_error = Some(error.clone());
                self.feed.push(FeedItem::system(error));
            }
        }
        self.save_active_chat();
    }

    /// Starts the next checklist step and places its prompt in the transcript.
    pub fn run_next_step(&mut self) {
        let Some(step) = self.mode.next_step() else {
            return;
        };
        let total = self
            .mode
            .plan
            .as_ref()
            .map(|plan| plan.steps.len())
            .unwrap_or(0) as u64;
        let content = format!(
            "Step {} of {}: {}\n{}",
            fmt_num((step.index + 1) as u64),
            fmt_num(total),
            step.title,
            step.prompt
        );
        self.messages.push(ChatMessage {
            role: "assistant".to_owned(),
            content: content.clone(),
        });
        let mut item = FeedItem::assistant(content);
        let mut think = ThinkBlock::new(
            format!(
                "Selected checklist step {} of {}. Prepared the read-only context and the exact execution instructions.",
                fmt_num((step.index + 1) as u64),
                fmt_num(total)
            ),
            (step.title.len() as u64 / 3).max(8),
        );
        think.complete();
        item.think = Some(think);
        self.feed.push(item);

        if self.completion_job.is_none() {
            if let Some(model) = self.selected_model().cloned() {
                self.messages.push(ChatMessage {
                    role: "user".to_owned(),
                    content: step.prompt,
                });
                self.start_completion(model);
            }
        }
        self.save_active_chat();
    }

    /// Cancels the running goal and returns to Chat mode.
    pub fn cancel_goal(&mut self) {
        if self.mode.plan.take().is_none() {
            return;
        }
        self.mode.set_mode(Mode::Chat);
        let content = "Goal cancelled. Switched back to Chat mode.".to_owned();
        self.messages.push(ChatMessage {
            role: "assistant".to_owned(),
            content: content.clone(),
        });
        self.feed.push(FeedItem::system(content));
        self.save_active_chat();
    }

    /// Inserts a generated code block into the open editor buffer.
    pub fn apply_code_to_editor(&mut self, code: &str, editor: &mut CodeEditor) {
        if !editor.is_open() {
            let message = "Open a file before applying generated code.";
            self.last_error = Some(message.to_owned());
            self.feed.push(FeedItem::system(message));
            return;
        }
        let mut appended = String::new();
        if !editor.text.is_empty() && !editor.text.ends_with('\n') {
            appended.push('\n');
        }
        appended.push_str(code);
        if !code.ends_with('\n') {
            appended.push('\n');
        }
        editor.append_text(&appended);
        let content = format!("Applied generated code to {}.", editor.title());
        self.feed.push(FeedItem::system(content));
    }

    /// Lands the workspace surface on the Chat tab.
    pub fn open_chat(&mut self) {
        self.ui.tab = HarnessTab::Chat;
    }

    /// Stops the in-flight local completion and freezes its reasoning timer.
    ///
    /// The partial response stays in the feed so the user keeps whatever was
    /// streamed before pressing Stop.
    pub fn stop_completion(&mut self) {
        let Some(job) = self.completion_job.take() else {
            return;
        };

        // Persist whatever the stream produced before Stop. A stopped turn is
        // still real usage and must never disappear from the analytics.
        let index = job.feed_index.min(self.feed.len().saturating_sub(1));
        let (text, thinking) = match self.feed.get(index) {
            Some(item) => (
                item.text.clone(),
                item.think
                    .as_ref()
                    .map(|block| block.text.clone())
                    .unwrap_or_default(),
            ),
            None => (String::new(), String::new()),
        };
        if let Some(item) = self.feed.get_mut(index) {
            if let Some(think) = item.think.as_mut() {
                think.complete();
            }
            item.output_tokens = estimate_text_tokens(&text).saturating_add(estimate_text_tokens(
                &thinking,
            ));
        }

        if !text.trim().is_empty() || !thinking.trim().is_empty() {
            let prompt_tokens = estimate_message_tokens(&job.messages);
            let think_tokens = if thinking.trim().is_empty() {
                0
            } else {
                estimate_text_tokens(&thinking)
            };
            let output_tokens = estimate_text_tokens(&text);
            let mut messages = job.messages.clone();
            messages.push(ChatMessage {
                role: "assistant".to_owned(),
                content: text,
            });
            let usage = HarnessUsage {
                timestamp: now_seconds(),
                date: today(),
                project: self.db.project(),
                model: job.model.name.clone(),
                mode: job.mode,
                prompt_tokens,
                think_tokens,
                output_tokens,
                cost: job
                    .model
                    .settings
                    .estimate_cost(prompt_tokens, 0, output_tokens),
                tokens_per_second: 0.0,
                messages,
                tools: Vec::new(),
            };
            self.record_usage(usage);
        }

        self.live_tokens_per_second = 0.0;
        self.feed
            .push(FeedItem::system("Generation stopped."));
        self.save_active_chat();
    }

    /// True while a local completion is in flight.
    pub fn is_busy(&self) -> bool {
        self.completion_job.is_some()
    }

    /// True while any reasoning block is still streaming.
    pub fn has_live_thinking(&self) -> bool {
        self.feed
            .iter()
            .any(|item| item.think.as_ref().map(ThinkBlock::live).unwrap_or(false))
    }

    /// Draws the full NodHarness workspace: sidebar, chat feed and composer.
    pub fn show_workspace(&mut self, ui: &mut egui::Ui, editor: &mut CodeEditor) {
        let action = chat_ui::show_workspace(ui, self, editor);
        self.apply_action(action, editor);
    }

    fn apply_action(&mut self, action: HarnessAction, editor: &mut CodeEditor) {
        if action.new_chat {
            self.new_chat();
        }
        if let Some(id) = action.select_chat {
            self.select_chat(&id);
        }
        if let Some(id) = action.delete_chat {
            self.delete_chat(&id);
        }
        if action.regenerate {
            self.regenerate();
        }
        if action.stop {
            self.stop_completion();
        }
        if action.load_gguf {
            self.pick_gguf();
        }
        if action.refresh_models {
            self.refresh_models();
        }
        if action.run_step {
            self.run_next_step();
        }
        if action.cancel_goal {
            self.cancel_goal();
        }
        if let Some((feed_index, tool_index)) = action.undo_tool {
            self.undo_tool_edit(feed_index, tool_index);
        }
        if let Some(feed_index) = action.revert_turn {
            self.revert_turn_edits(feed_index);
        }
        if action.revert_goal {
            self.revert_goal_edits();
        }
        if let Some(code) = action.apply_code {
            self.apply_code_to_editor(&code, editor);
        }
        if let Some(input) = action.send {
            self.submit(&input);
        }
    }
}

/// Short, single-line conversation title derived from the first prompt.
fn chat_title(source: &str) -> String {
    let line = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut title: String = line.chars().take(42).collect();
    if line.chars().count() > 42 {
        title.push_str("...");
    }
    if title.is_empty() {
        NEW_CHAT_TITLE.to_owned()
    } else {
        title
    }
}

/// Rough `chars / 4` token estimate with a one-token floor.
fn estimate_text_tokens(text: &str) -> u64 {
    if text.trim().is_empty() {
        0
    } else {
        (text.chars().count() / 4).max(1) as u64
    }
}

/// Estimates the prompt tokens of a request when the backend reports nothing.
fn estimate_message_tokens(messages: &[ChatMessage]) -> u64 {
    let total: u64 = messages
        .iter()
        .map(|message| estimate_text_tokens(&message.content))
        .sum();
    total.max(1)
}

/// Estimates the reasoning tokens carried inside `<think>` blocks.
fn estimate_think_tokens(text: &str) -> u64 {
    let mut total = 0u64;
    let mut rest = text;
    while let Some(start) = rest.find("<think") {
        let Some(open) = rest[start..].find('>') else {
            break;
        };
        let body = &rest[start + open + 1..];
        let end = body.find("</think").unwrap_or(body.len());
        total = total.saturating_add((body[..end].chars().count() / 4).max(1) as u64);
        if end >= body.len() {
            break;
        }
        rest = &body[end + "</think".len()..];
    }
    total
}

