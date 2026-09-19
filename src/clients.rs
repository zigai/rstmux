//! Menus, popup dialogs, command prompts, and client terminal controls.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::create::{Program, Size};
use crate::error::{Error, Result};
use crate::input::Key;

/// Status flag assigned to an attached client terminal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientFlag(pub String);

impl ClientFlag {
    /// Read-only client terminal (`readonly`).
    pub const READ_ONLY: &'static str = "readonly";
    /// Suspended client terminal (`suspended`).
    pub const SUSPENDED: &'static str = "suspended";
    /// Wait for exit client (`waitexit`).
    pub const WAIT_EXIT: &'static str = "waitexit";
}

/// An entry or separator in a tmux interactive menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    /// A visual separator dividing sections of a menu.
    Separator,
    /// A labeled menu entry.
    Entry {
        /// Nonempty label text displayed for this entry.
        name: String,
        /// Optional shortcut key.
        key: Option<Key>,
        /// Command dispatched when this item is selected.
        command: Option<String>,
    },
}

impl MenuItem {
    /// Creates a menu item with label, optional shortcut key, and command.
    #[must_use]
    pub fn entry(name: impl Into<String>, key: Option<Key>, command: Option<String>) -> Self {
        return Self::Entry {
            name: name.into(),
            key,
            command,
        };
    }

    /// Creates a visual separator dividing sections of a menu.
    #[must_use]
    pub const fn separator() -> Self {
        return Self::Separator;
    }

    /// Returns true if this item is a visual separator.
    #[must_use]
    pub const fn is_separator(&self) -> bool {
        return matches!(self, Self::Separator);
    }

    pub(crate) fn append_args(&self, args: &mut Vec<String>) -> Result<()> {
        match self {
            Self::Separator => args.push(String::new()),
            Self::Entry { name, key, command } => {
                if name.is_empty() {
                    return Err(Error::InvalidArgument(
                        "menu entry name must not be empty".to_string(),
                    ));
                }
                args.push(name.clone());
                args.push(key.as_ref().map(ToString::to_string).unwrap_or_default());
                args.push(command.clone().unwrap_or_default());
            }
        }
        return Ok(());
    }
}

/// An interactive menu definition for [`crate::handles::Client::menu`] or [`crate::handles::Pane::menu`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    /// Title displayed at the top of the menu.
    pub title: String,
    /// Ordered list of items and separators.
    pub items: Vec<MenuItem>,
}

impl Menu {
    /// Creates a new menu with the given title and items.
    #[must_use]
    pub fn new(title: impl Into<String>, items: Vec<MenuItem>) -> Self {
        return Self {
            title: title.into(),
            items,
        };
    }
}

/// Options for displaying an interactive menu via `display-menu`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuOptions {
    /// Place menu at mouse position (`-M` flag).
    pub mouse: bool,
    /// Keep menu open until mouse button is released (`-O` flag).
    pub require_click: bool,
    /// X coordinate or alignment token (`-x` flag).
    pub x: Option<String>,
    /// Y coordinate or alignment token (`-y` flag).
    pub y: Option<String>,
    /// Menu style specification (`-s` flag).
    pub style: Option<String>,
    /// Border style specification (`-S` flag).
    pub border_style: Option<String>,
    /// Border line style (`-b` flag, e.g. "single", "double", "heavy", "simple", "rounded").
    pub border_lines: Option<String>,
}

/// Options for displaying a popup terminal window via `display-popup`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux boolean CLI flags"
)]
pub struct PopupOptions {
    /// Working directory for the popup process (`-d` flag).
    pub dir: Option<PathBuf>,
    /// Environment variables for the popup process (`-e` flag).
    pub env: Option<HashMap<String, String>>,
    /// Width in cells or percentage (e.g. "80" or "80%").
    pub width: Option<String>,
    /// Height in cells or percentage (e.g. "24" or "80%").
    pub height: Option<String>,
    /// X coordinate or alignment token (`-x` flag).
    pub x: Option<String>,
    /// Y coordinate or alignment token (`-y` flag).
    pub y: Option<String>,
    /// Style specification (`-s` flag).
    pub style: Option<String>,
    /// Border style specification (`-S` flag).
    pub border_style: Option<String>,
    /// Border line style (`-b` flag).
    pub border_lines: Option<String>,
    /// Title string (`-T` flag).
    pub title: Option<String>,
    /// Close popup when process exits (`-E` flag).
    pub close_on_exit: bool,
    /// Close popup on exit even if process returned error (`-EE` flag).
    pub close_on_exit_always: bool,
    /// Do not draw borders (`-B` flag).
    pub no_border: bool,
    /// Close the current popup if open (`-C` flag).
    pub close_current: bool,
    /// Close popup on any key press (`-k` flag).
    pub any_key: bool,
    /// Reset popup options to default (`-N` flag).
    pub reset: bool,
    /// Command or program to run inside the popup.
    pub program: Option<Program>,
}

/// Options for prompting the user via `command-prompt`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptOptions {
    /// Initial text in the prompt input field (`-I` flag).
    pub default_text: Option<String>,
    /// Accept only a single character without pressing Enter (`-1` flag).
    pub single_char: bool,
    /// Accept only numeric input (`-N` flag).
    pub numeric: bool,
    /// Command template executed with the entered text.
    pub template: Option<String>,
}

/// Options for refreshing a client terminal via `refresh-client`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefreshOptions {
    /// Refresh status line (`-S` flag).
    pub status: bool,
    /// Reset cursor position (`-c` flag).
    pub cursor: bool,
    /// Scroll visible window down (`-D` flag).
    pub scroll_down: Option<usize>,
    /// Scroll visible window up (`-U` flag).
    pub scroll_up: Option<usize>,
    /// Scroll visible window left (`-L` flag).
    pub scroll_left: Option<usize>,
    /// Scroll visible window right (`-R` flag).
    pub scroll_right: Option<usize>,
    /// Set visible window size (`-C XxY` flag).
    pub size: Option<Size>,
    /// Request clipboard update from terminal (`-l` flag).
    pub clipboard: bool,
}

/// Options for displaying pane numbers via `display-panes`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisplayPanesOptions {
    /// Display duration in milliseconds (`-d` flag).
    pub duration_ms: Option<usize>,
    /// Do not block input during display (`-b` flag).
    pub background: bool,
    /// Ignore key presses during display (`-N` flag).
    pub ignore_keys: bool,
    /// Command template executed with selected pane ID.
    pub template: Option<String>,
}
