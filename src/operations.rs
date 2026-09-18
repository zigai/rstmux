//! Options for window and pane lifecycle and manipulation operations.

use crate::create::{Direction, SplitSize};

/// Options for breaking a pane out into a new window ([`crate::handles::Pane::break_out`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux boolean CLI flags"
)]
pub struct BreakPaneOptions {
    /// Destination window slot or session target.
    pub dst_window: Option<String>,
    /// Name for the newly created window (`-n` flag).
    pub name: Option<String>,
    /// Select the new window after creation.
    pub select: bool,
    /// Insert new window before destination slot (`-b` flag).
    pub before: bool,
    /// Insert new window after destination slot (`-a` flag).
    pub after: bool,
    /// Do not make the new window the active window (`-d` flag).
    pub detached: bool,
}

/// Options for joining or moving a pane into another window or pane slot ([`crate::handles::Pane::join`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JoinOptions {
    /// Split direction: Horizontal or Vertical.
    pub direction: Direction,
    /// Size of the resulting joined pane.
    pub size: Option<SplitSize>,
    /// Place pane before target pane (`-b` flag).
    pub before: bool,
    /// Select the pane after joining.
    pub select: bool,
    /// Full-window span join (`-f` flag).
    pub full_span: bool,
}

/// Options for piping pane input/output to or from a shell command ([`crate::handles::Pane::pipe`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PipeOptions {
    /// Feeds command stdout into the pane (`-I` flag).
    pub input: bool,
    /// Feeds pane output into command stdin (`-O` flag).
    pub output: bool,
    /// Only open pipe if not already open (`-o` flag).
    pub only_if_closed: bool,
}

/// Options for selecting a window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectWindowOptions {
    /// Preserves the window zoom state (`-Z` flag).
    pub preserve_zoom: bool,
    /// Selects the previously active window (`-l` flag).
    pub last: bool,
}

/// Options for selecting a pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectPaneOptions {
    /// Preserves the pane zoom state (`-Z` flag).
    pub preserve_zoom: bool,
    /// Selects the previously active pane (`-l` flag).
    pub last: bool,
}
