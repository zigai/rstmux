//! Window pane layout geometries and relative resizing directions.

use crate::error::{Error, Result};
use crate::wire::valid_string;
use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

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
pub struct Layout(Cow<'static, str>);

impl Default for Layout {
    fn default() -> Self {
        return Self::TILED.clone();
    }
}

impl Layout {
    /// Panes arranged in equal-width vertical columns side by side.
    pub const EVEN_HORIZONTAL: Self = Self(Cow::Borrowed("even-horizontal"));
    /// Panes arranged in equal-height horizontal rows stacked on top of each other.
    pub const EVEN_VERTICAL: Self = Self(Cow::Borrowed("even-vertical"));
    /// Large primary pane on top with remaining panes tiled below.
    pub const MAIN_HORIZONTAL: Self = Self(Cow::Borrowed("main-horizontal"));
    /// Large primary pane on the left with remaining panes tiled on the right.
    pub const MAIN_VERTICAL: Self = Self(Cow::Borrowed("main-vertical"));
    /// Panes arranged evenly in a 2D rectangular grid.
    pub const TILED: Self = Self(Cow::Borrowed("tiled"));

    /// Creates a new [`Layout`] description.
    pub fn new(layout: impl Into<String>) -> Result<Self> {
        let s = layout.into();
        return Self::try_from(s);
    }

    /// Creates a new layout referencing a static string slice without allocation.
    pub fn from_static(layout: &'static str) -> Result<Self> {
        return Self::try_from(Cow::Borrowed(layout));
    }

    /// Returns the raw layout string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return self.0.as_ref();
    }
}

impl AsRef<str> for Layout {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return f.write_str(self.as_str());
    }
}

impl FromStr for Layout {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        return Self::try_from(s);
    }
}

impl TryFrom<&str> for Layout {
    type Error = Error;

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        if !valid_string(s) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid layout string".to_string()));
        }
        return Ok(Self(Cow::Owned(s.to_string())));
    }
}

impl TryFrom<String> for Layout {
    type Error = Error;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        if !valid_string(&s) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid layout string".to_string()));
        }
        return Ok(Self(Cow::Owned(s)));
    }
}

impl TryFrom<Cow<'static, str>> for Layout {
    type Error = Error;

    fn try_from(s: Cow<'static, str>) -> Result<Self, Self::Error> {
        if !valid_string(s.as_ref()) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid layout string".to_string()));
        }
        return Ok(Self(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout_constants_and_default() {
        assert_eq!(Layout::default(), Layout::TILED);
        assert_eq!(Layout::TILED.as_str(), "tiled");
        assert_eq!(Layout::EVEN_HORIZONTAL.as_str(), "even-horizontal");
        assert_eq!(Layout::EVEN_VERTICAL.as_str(), "even-vertical");
        assert_eq!(Layout::MAIN_HORIZONTAL.as_str(), "main-horizontal");
        assert_eq!(Layout::MAIN_VERTICAL.as_str(), "main-vertical");

        let constants = [
            Layout::EVEN_HORIZONTAL,
            Layout::EVEN_VERTICAL,
            Layout::MAIN_HORIZONTAL,
            Layout::MAIN_VERTICAL,
            Layout::TILED,
        ];

        for i in 0..constants.len() {
            assert_eq!(constants[i].as_ref(), constants[i].as_str());
            assert_eq!(format!("{}", constants[i]), constants[i].as_str());
            for j in (i + 1)..constants.len() {
                assert_ne!(constants[i], constants[j]);
            }
        }
    }

    #[test]
    fn test_layout_traits() {
        let parsed: Layout = "tiled".parse().unwrap();
        assert_eq!(parsed, Layout::TILED);

        let from_str = Layout::try_from("even-horizontal").unwrap();
        assert_eq!(from_str, Layout::EVEN_HORIZONTAL);

        let from_string = Layout::try_from("even-vertical".to_string()).unwrap();
        assert_eq!(from_string, Layout::EVEN_VERTICAL);

        let from_cow = Layout::try_from(Cow::Borrowed("main-horizontal")).unwrap();
        assert_eq!(from_cow, Layout::MAIN_HORIZONTAL);

        let new_layout = Layout::new("main-vertical").unwrap();
        assert_eq!(new_layout, Layout::MAIN_VERTICAL);

        let static_layout = Layout::from_static("tiled").unwrap();
        assert_eq!(static_layout, Layout::TILED);
    }

    #[test]
    fn test_invalid_layout() {
        assert!(Layout::new("").is_err());
        assert!(Layout::new("bad\0layout").is_err());
        assert!("".parse::<Layout>().is_err());
        assert!(Layout::try_from("").is_err());
        assert!(Layout::try_from("".to_string()).is_err());
    }
}
