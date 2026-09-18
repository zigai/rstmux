//! Window pane layout geometries and relative resizing directions.

use std::fmt;
use std::ops::Deref;

use crate::error::{Error, Result};
use crate::wire::valid_string;

/// Direction for relative pane resizing (`resize-pane -U/-D/-L/-R`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeDirection {
    /// Increases or decreases pane height upwards (`-U` flag).
    Up,
    /// Increases or decreases pane height downwards (`-D` flag).
    Down,
    /// Increases or decreases pane width to the left (`-L` flag).
    Left,
    /// Increases or decreases pane width to the right (`-R` flag).
    Right,
}

impl ResizeDirection {
    /// Returns the tmux flag argument representing this direction.
    #[must_use]
    pub const fn flag(self) -> &'static str {
        match self {
            Self::Up => return "-U",
            Self::Down => return "-D",
            Self::Left => return "-L",
            Self::Right => return "-R",
        }
    }
}

/// Options for swapping panes via [`crate::handles::Pane::swap_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SwapPaneOptions {
    /// Swaps with the previous pane (`-U` flag).
    pub up: bool,
    /// Swaps with the next pane (`-D` flag).
    pub down: bool,
}

/// Represents a named or serialized tmux window pane layout geometry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Layout(String);

impl Default for Layout {
    fn default() -> Self {
        return Self(Self::TILED.to_string());
    }
}

impl Layout {
    /// Panes arranged in equal-width vertical columns side by side.
    pub const EVEN_HORIZONTAL: &'static str = "even-horizontal";
    /// Panes arranged in equal-height horizontal rows stacked on top of each other.
    pub const EVEN_VERTICAL: &'static str = "even-vertical";
    /// Large primary pane on top with remaining panes tiled below.
    pub const MAIN_HORIZONTAL: &'static str = "main-horizontal";
    /// Large primary pane on the left with remaining panes tiled on the right.
    pub const MAIN_VERTICAL: &'static str = "main-vertical";
    /// Panes arranged evenly in a 2D rectangular grid.
    pub const TILED: &'static str = "tiled";

    /// Creates a new [`Layout`] description.
    pub fn new(layout: impl Into<String>) -> Result<Self> {
        let s = layout.into();
        if !valid_string(&s) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid layout string".to_string()));
        }
        return Ok(Self(s));
    }

    /// Returns the raw layout string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return &self.0;
    }
}

impl Deref for Layout {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return &self.0;
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}
