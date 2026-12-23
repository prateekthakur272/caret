//! GPUI views and custom GPU renderer for Caret.

pub mod element;
pub mod popover;
pub mod session;
pub mod settings;
pub mod theme;
pub mod workspace;

#[allow(unused_imports)]
pub use session::TerminalSession;
pub use workspace::CaretWorkspace;
