use crate::error::{Error, Result};
use std::fmt;
use std::str::FromStr;

fn is_valid_id(s: &str, prefix: char) -> bool {
    let Some(rest) = s.strip_prefix(prefix) else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    // No leading zeroes unless the ID is exactly "0" after the prefix
    if rest.len() > 1 && rest.starts_with('0') {
        return false;
    }
    return rest.chars().all(|c| return c.is_ascii_digit()) && rest.parse::<u32>().is_ok();
}

fn is_valid_client_name(s: &str) -> bool {
    return !s.is_empty() && !s.contains(['\0', '\r', '\n']);
}

macro_rules! impl_id_type {
    (
        $(#[$meta:meta])*
        $name:ident, $validator:expr, $err_desc:literal
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Validates and constructs an instance.
            ///
            /// # Errors
            ///
            /// Returns [`Error::InvalidArgument`] for an invalid identifier. Numeric IDs require
            /// their type prefix and a decimal value that fits in `u32`; client names cannot be
            /// empty or contain NUL, CR, or LF.
            pub fn new(id: impl Into<String>) -> Result<Self> {
                let s = id.into();
                if Self::is_valid(&s) {
                    return Ok(Self(s));
                }
                return Err(Error::InvalidArgument(format!(
                    concat!("invalid ", $err_desc, ": {:?}"),
                    s
                )));
            }

            /// Checks if a string represents a syntactically valid identifier.
            #[must_use]
            pub fn is_valid(s: &str) -> bool {
                return ($validator)(s);
            }

            /// Returns the raw ID string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                return &self.0;
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                return self.as_str();
            }
        }

        impl FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self> {
                return Self::new(s);
            }
        }

        impl TryFrom<String> for $name {
            type Error = Error;
            fn try_from(s: String) -> Result<Self> {
                return Self::new(s);
            }
        }

        impl TryFrom<&str> for $name {
            type Error = Error;
            fn try_from(s: &str) -> Result<Self> {
                return Self::new(s);
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                return write!(f, "{}", self.0);
            }
        }
    };
}

impl_id_type!(
    /// A canonical tmux session identifier prefixed with `$` (e.g. `"$0"`).
    SessionId,
    |s| return is_valid_id(s, '$'),
    "session ID"
);

impl_id_type!(
    /// A canonical tmux window identifier prefixed with `@` (e.g. `"@0"`).
    WindowId,
    |s| return is_valid_id(s, '@'),
    "window ID"
);

impl_id_type!(
    /// A canonical tmux pane identifier prefixed with `%` (e.g. `"%0"`).
    PaneId,
    |s| return is_valid_id(s, '%'),
    "pane ID"
);

impl_id_type!(
    /// Identifies an attached client terminal (e.g. `"/dev/pts/1"`).
    ClientName,
    is_valid_client_name,
    "client name"
);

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
