use crate::error::{Error, Result};
use std::fmt;
use std::str::FromStr;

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
pub struct SessionId(String);

impl SessionId {
    /// Validates and constructs a [`SessionId`].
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

impl AsRef<str> for SessionId {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl FromStr for SessionId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<String> for SessionId {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<&str> for SessionId {
    type Error = Error;
    fn try_from(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

/// A canonical tmux window identifier prefixed with `@` (e.g. `"@0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(String);

impl WindowId {
    /// Validates and constructs a [`WindowId`].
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

impl AsRef<str> for WindowId {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl FromStr for WindowId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<String> for WindowId {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<&str> for WindowId {
    type Error = Error;
    fn try_from(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.0);
    }
}

/// A canonical tmux pane identifier prefixed with `%` (e.g. `"%0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(String);

impl PaneId {
    /// Validates and constructs a [`PaneId`].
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

impl AsRef<str> for PaneId {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl FromStr for PaneId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<String> for PaneId {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<&str> for PaneId {
    type Error = Error;
    fn try_from(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl fmt::Display for PaneId {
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

impl AsRef<str> for ClientName {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl FromStr for ClientName {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<String> for ClientName {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        return Self::new(s);
    }
}

impl TryFrom<&str> for ClientName {
    type Error = Error;
    fn try_from(s: &str) -> Result<Self> {
        return Self::new(s);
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
        assert!(SessionId::is_valid("$0"));
        assert!(SessionId::is_valid("$42"));
        assert!(!SessionId::is_valid("$01"));
        assert!(!SessionId::is_valid("$"));
        assert!(!SessionId::is_valid("0"));

        assert!(WindowId::is_valid("@0"));
        assert!(WindowId::is_valid("@12"));
        assert!(!WindowId::is_valid("@02"));

        assert!(PaneId::is_valid("%0"));
        assert!(PaneId::is_valid("%99"));
        assert!(!PaneId::is_valid("%099"));

        assert!(ClientName::is_valid("/dev/pts/1"));
        assert!(!ClientName::is_valid(""));
        assert!(!ClientName::is_valid("bad\0name"));
        assert!(!ClientName::is_valid("bad\nname"));
    }

    #[test]
    fn test_parse_and_traits() {
        let pane_id: PaneId = "%42".parse().unwrap();
        assert_eq!(pane_id.as_str(), "%42");
        assert_eq!(pane_id.as_ref(), "%42");

        let sess_id: SessionId = "$1".parse().unwrap();
        assert_eq!(sess_id.as_str(), "$1");

        let win_id: WindowId = "@5".parse().unwrap();
        assert_eq!(win_id.as_str(), "@5");

        let client: ClientName = "/dev/pts/0".parse().unwrap();
        assert_eq!(client.as_str(), "/dev/pts/0");
    }
}
