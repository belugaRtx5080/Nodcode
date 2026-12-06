// Non-blocking JSON-RPC stdio transport for a single language server.
//
// `stdin` writes and `stdout` reads run on dedicated threads and communicate
// through channels, so the editor frame never blocks on a pipe. A failed
// spawn is reported as `"not installed"` so the UI can degrade gracefully.
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

use serde_json::Value;

use super::protocol;

/// A spawned language server with background reader and writer threads.
pub struct ServerProcess {
    child: Child,
    outbox: Sender<Vec<u8>>,
    incoming: Receiver<Value>,
    closed: Arc<AtomicBool>,
}

impl ServerProcess {
    /// Spawns `program` in `root` and starts the framing threads.
    pub fn spawn(program: &str, args: &[&str], root: &Path) -> Result<Self, String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => "not installed".to_owned(),
            _ => error.to_string(),
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "language server has no stdin".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "language server has no stdout".to_owned())?;

        let closed = Arc::new(AtomicBool::new(false));

        let (outbox, outgoing) = mpsc::channel::<Vec<u8>>();
        let writer_closed = Arc::clone(&closed);
        thread::Builder::new()
            .name("nodcode-lsp-writer".to_owned())
            .spawn(move || writer_loop(stdin, outgoing, writer_closed))
            .map_err(|error| error.to_string())?;

        let (sender, incoming) = mpsc::channel::<Value>();
        let reader_closed = Arc::clone(&closed);
        thread::Builder::new()
            .name("nodcode-lsp-reader".to_owned())
            .spawn(move || reader_loop(stdout, sender, reader_closed))
            .map_err(|error| error.to_string())?;

        Ok(Self {
            child,
            outbox,
            incoming,
            closed,
        })
    }

    /// Queues one framed JSON-RPC body without blocking the caller.
    pub fn send(&self, body: String) {
        let _ = self.outbox.send(protocol::frame(&body));
    }

    /// Drains every message the reader thread has produced so far.
    pub fn drain(&self) -> Vec<Value> {
        self.incoming.try_iter().collect()
    }

    /// True once either pipe has shut down.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn writer_loop(mut stdin: ChildStdin, outbox: Receiver<Vec<u8>>, closed: Arc<AtomicBool>) {
    for bytes in outbox {
        if stdin
            .write_all(&bytes)
            .and_then(|_| stdin.flush())
            .is_err()
        {
            closed.store(true, Ordering::Relaxed);
            return;
        }
    }
    closed.store(true, Ordering::Relaxed);
}

fn reader_loop(stdout: ChildStdout, sender: Sender<Value>, closed: Arc<AtomicBool>) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(body)) = protocol::read_message(&mut reader) {
        let Ok(value) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        if sender.send(value).is_err() {
            break;
        }
    }
    closed.store(true, Ordering::Relaxed);
}
