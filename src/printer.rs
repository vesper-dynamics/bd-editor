//! Bounded, nonblocking messages from background work. Producers have no
//! terminal handle. Only the host can render a message above a live draft.
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const CAPACITY: usize = 32;

/// Cloneable, nonblocking sender for producers without terminal access.
#[derive(Clone)]
pub struct ExternalPrinter(SyncSender<String>);

/// Reason an entire message was rejected without waiting.
#[derive(Debug, PartialEq, Eq)]
pub enum PrintError {
    /// The message exceeds 4,096 UTF-8 bytes.
    TooLong,
    /// All 32 queue slots are occupied.
    Full,
    /// The rendering endpoint has been dropped.
    Closed,
}

impl ExternalPrinter {
    /// Queue one untrusted message. Hosts must sanitize it before rendering.
    pub fn print(&self, text: &str) -> Result<(), PrintError> {
        use std::sync::mpsc::TrySendError;
        if text.len() > 4096 {
            return Err(PrintError::TooLong);
        }
        self.0.try_send(text.into()).map_err(|e| match e {
            TrySendError::Full(_) => PrintError::Full,
            TrySendError::Disconnected(_) => PrintError::Closed,
        })
    }
}

/// Keep this end with the renderer. At most one queueful is drained per
/// frame, so a busy producer cannot starve typing or flood the scrollback.
pub struct Messages {
    printer: ExternalPrinter,
    receiver: Receiver<String>,
}

impl Default for Messages {
    fn default() -> Self {
        let (send, receiver) = sync_channel(CAPACITY);
        Self {
            printer: ExternalPrinter(send),
            receiver,
        }
    }
}

impl Messages {
    /// Share a sender while retaining the sole receiver.
    pub fn printer(&self) -> ExternalPrinter {
        self.printer.clone()
    }

    /// Take at most one queue capacity of available messages without blocking.
    pub fn drain(&self) -> impl Iterator<Item = String> + '_ {
        self.receiver.try_iter().take(CAPACITY)
    }
}

#[test]
fn producers_never_wait_on_a_slow_or_missing_host() {
    let messages = Messages::default();
    let output = messages.printer();
    let sender = output.clone();
    std::thread::spawn(move || {
        for _ in 0..CAPACITY {
            sender.print("ready").unwrap();
        }
        assert_eq!(sender.print("busy"), Err(PrintError::Full));
    })
    .join()
    .unwrap();
    assert_eq!(messages.drain().count(), CAPACITY);
    assert_eq!(output.print(&"x".repeat(4097)), Err(PrintError::TooLong));
    drop(messages);
    assert_eq!(output.print("gone"), Err(PrintError::Closed));
}
