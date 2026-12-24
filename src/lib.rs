//! Host-driven line editing and shared [document] snapshots. The host supplies terminal input, completion
//! candidates, parsing and rendering. This crate never executes a program.
//!
//! Use one [Editor] per session, a [Line] per prompt and a separate parked
//! line for an assistant instruction. Only [Intent::Submit] passes a human
//! Enter back to the host. A host may still need to collect more input.
//!
//! ```
//! use bd_editor::{Editor, Intent, Key, Line};
//!
//! let mut editor = Editor::default();
//! let mut line = Line::default();
//! let paste = Key::Paste("echo one\necho two".into());
//! assert_eq!(editor.handle(&mut line, paste, "/", false), Intent::Redraw);
//! assert_eq!(line.draft.text(), "echo one\necho two");
//! let enter = Key::Control(13);
//! assert_eq!(editor.handle(&mut line, enter, "/", false), Intent::Submit);
//! ```
//!
//! [Proposal] binds an immutable replacement to a draft identity and revision.
//! [History] holds a bounded snapshot supplied by the host. [Messages] lets
//! the renderer drain background output without giving another thread the TTY.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod buffer;
pub mod document;
pub mod layout;
pub mod matching;

mod draft;
mod engine;
mod history;
mod keymap;
mod keys;
mod line;
mod peer;
pub use peer::Peer;
mod menu;
mod modal;
mod motion;
mod printer;
mod review;
mod search;

pub use buffer::{
    Anchor, AnchorRange, AnchoredHunk, AnchoredProposal, Attribution, Bias, Change, ProposalError,
    RebaseOutcome, Snapshot, UndoImpact,
};
pub use draft::Draft;
pub use engine::{Editor, Intent};
pub use history::{DirectoryHit, Entry, History};
pub use keymap::action as key_action;
pub use keys::{Action, Key, MenuStyle, Mode, Preferences};
pub use line::Line;
pub use menu::{Candidate, Menu};
pub use modal::CursorShape;
pub use printer::{ExternalPrinter, Messages, PrintError};
pub use review::Proposal;
pub use search::{SearchHit, SearchView};
