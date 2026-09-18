//! Canonical tmux identifier types (`SessionID`, `WindowID`, `PaneID`, `ClientName`).

use std::fmt;
use std::ops::Deref;

use crate::error::{Error, Result};

fn is_valid_id(s: &str, prefix: char) -> bool {
    if s.len() < 2 {
        return false;
    }

    let mut chars = s.chars();
    if chars.next() != Some(prefix) {
        return false;
    }

    let Some(rest) = s.get(1..) else {
        return false;
    };

    // No leading zeroes unless the ID is exactly "0" after the prefix
    if rest.len() > 1 && rest.starts_with('0') {
        return false;
    }

    return rest.chars().all(|c| return c.is_ascii_digit()) && rest.parse::<u32>().is_ok();
}

/// A canonical tmux session identifier prefixed with `$` (e.g. `"$0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionID(String);

impl SessionID {
    /// Validates and constructs a [`SessionID`].
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let s = id.into();
        if is_valid_id(&s, '$') {
            return Ok(Self(s));
        } else {
            return Err(Error::InvalidArgument(format!("invalid session ID: {s:?}")));
        }
    }

    /// Checks if a string represents a syntactically valid session ID.
    #[must_use]
    pub fn is_valid(s: &str) -> bool {
        return is_valid_id(s, '$');
    }

    /// Returns the raw ID string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return &self.0;
    }
}

impl Deref for SessionID {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return &self.0;
    }
}

impl fmt::Display for SessionID {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

/// A canonical tmux window identifier prefixed with `@` (e.g. `"@0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowID(String);

impl WindowID {
    /// Validates and constructs a [`WindowID`].
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let s = id.into();
        if is_valid_id(&s, '@') {
            return Ok(Self(s));
        } else {
            return Err(Error::InvalidArgument(format!("invalid window ID: {s:?}")));
        }
    }

    /// Checks if a string represents a syntactically valid window ID.
    #[must_use]
    pub fn is_valid(s: &str) -> bool {
        return is_valid_id(s, '@');
    }

    /// Returns the raw ID string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return &self.0;
    }
}

impl Deref for WindowID {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return &self.0;
    }
}

impl fmt::Display for WindowID {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

/// A canonical tmux pane identifier prefixed with `%` (e.g. `"%0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneID(String);

impl PaneID {
    /// Validates and constructs a [`PaneID`].
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let s = id.into();
        if is_valid_id(&s, '%') {
            return Ok(Self(s));
        } else {
            return Err(Error::InvalidArgument(format!("invalid pane ID: {s:?}")));
        }
    }

    /// Checks if a string represents a syntactically valid pane ID.
    #[must_use]
    pub fn is_valid(s: &str) -> bool {
        return is_valid_id(s, '%');
    }

    /// Returns the raw ID string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return &self.0;
    }
}

impl Deref for PaneID {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return &self.0;
    }
}

impl fmt::Display for PaneID {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

/// Identifies an attached client terminal (e.g. `"/dev/pts/1"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientName(String);

impl ClientName {
    /// Validates and constructs a [`ClientName`].
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let s = name.into();
        if Self::is_valid(&s) {
            return Ok(Self(s));
        } else {
            return Err(Error::InvalidArgument(format!(
                "invalid client name: {s:?}"
            )));
        }
    }

    /// Checks if a string represents a syntactically valid client terminal name.
    #[must_use]
    pub fn is_valid(s: &str) -> bool {
        return !s.is_empty() && !s.contains(['\0', '\r', '\n']);
    }

    /// Returns the raw client name string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return &self.0;
    }
}

impl Deref for ClientName {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return &self.0;
    }
}

impl fmt::Display for ClientName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_ids() {
        assert!(SessionID::is_valid("$0"));
        assert!(SessionID::is_valid("$42"));
        assert!(!SessionID::is_valid("$01"));
        assert!(!SessionID::is_valid("$"));
        assert!(!SessionID::is_valid("0"));

        assert!(WindowID::is_valid("@0"));
        assert!(WindowID::is_valid("@12"));
        assert!(!WindowID::is_valid("@02"));

        assert!(PaneID::is_valid("%0"));
        assert!(PaneID::is_valid("%99"));
        assert!(!PaneID::is_valid("%099"));

        assert!(ClientName::is_valid("/dev/pts/1"));
        assert!(!ClientName::is_valid(""));
        assert!(!ClientName::is_valid("bad\0name"));
        assert!(!ClientName::is_valid("bad\nname"));
    }
}
