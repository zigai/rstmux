//! Verified handles for sessions, windows, window links, panes, and clients.

pub mod client;
pub mod id;
pub(crate) mod inner;
pub mod pane;
pub mod session;
pub mod window;
pub mod window_link;

pub use client::Client;
pub use id::{ClientName, PaneID, SessionID, WindowID};
pub use pane::Pane;
pub use session::Session;
pub use window::Window;
pub use window_link::WindowLink;
