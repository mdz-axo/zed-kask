//! Murmur: explicit, provenance-carrying web shares into the Curator thread.
//!
//! The GPUI surface is a status-bar button in Slice 1; the future web panel
//! hosts the same action in its toolbar. The agent never reads the page
//! directly: a user gesture creates the share.

mod button;
pub mod capture;
mod insert;
mod preview;

pub use button::MurmurButton;
pub use capture::{CaptureInput, classify_clipboard_text};
pub use insert::insert_envelope;
pub use preview::MurmurPreviewModal;
