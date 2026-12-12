//! Parsing and numeric comparison of tmux release and development versions.

use std::fmt;

/// The exact reported version together with its parsed tmux components.
///
/// Vendor builds retain their numeric components but are not recognized stable
/// releases. `master` and `next` are recognized development versions, represented
/// as 3.9 to match tmux's development release convention. OpenBSD base versions
/// retain zero numeric components because their numbers identify the OS release.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Version {
    /// Original text, including any `tmux ` prefix and surrounding whitespace.
    pub raw: String,
    /// Numeric tmux major version, or zero when unavailable.
    pub major: u32,
    /// Numeric tmux minor version, or zero when unavailable.
    pub minor: u32,
    /// Single lowercase release letter, such as `c` in `3.7c`.
    pub patch: String,
    /// Remaining vendor/development suffix, or the whole OpenBSD release string.
    pub suffix: String,
    /// Whether this is a stable release or a recognized `master`/`next` build.
    pub recognized: bool,
}

impl Version {
    /// Compares only the numeric major and minor components.
    ///
    /// Patch letters, vendor suffixes, and recognition status do not affect the
    /// comparison. OpenBSD OS release numbers are never used as tmux versions.
    #[must_use]
    pub const fn at_least(&self, major: u32, minor: u32) -> bool {
        return self.major > major || (self.major == major && self.minor >= minor);
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return f.write_str(&self.raw);
    }
}

/// Parses reported text such as `tmux 3.7c`, `3.7c-vendor`, or `next-3.8`.
///
/// Surrounding whitespace and a leading `tmux ` prefix are stripped, while
/// [`Version::raw`] always preserves the input. Unrecognized or overflowing
/// numeric components do not panic and leave [`Version::recognized`] false.
/// OpenBSD base builds retain their release string as the suffix, with no
/// numeric tmux version; their support requires separate capability evidence.
#[must_use]
pub fn parse_version(raw: &str) -> Version {
    let mut version = Version {
        raw: raw.to_owned(),
        major: 0,
        minor: 0,
        patch: String::new(),
        suffix: String::new(),
        recognized: false,
    };
    let trimmed = raw.trim();
    let text = trimmed.strip_prefix("tmux ").unwrap_or(trimmed).trim();

    if text.eq_ignore_ascii_case("master") || text.eq_ignore_ascii_case("next") {
        version.major = 3;
        version.minor = 9;
        text.clone_into(&mut version.suffix);
        version.recognized = true;
        return version;
    }

    if text.starts_with("openbsd-") {
        text.clone_into(&mut version.suffix);
        return version;
    }

    // Match the pinned Go grammar without a regex dependency:
    // ^(?:([a-zA-Z_-]+)-)?([0-9]+)\.([0-9]+)([a-z]?)(.*)$
    // In particular, '.' in the trailing Go regexp cannot consume a newline.
    if text.contains('\n') {
        return version;
    }
    let prefix_end = text
        .bytes()
        .take_while(|byte| return byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'-'))
        .count();
    let (prefix_text, numeric) = text.split_at(prefix_end);
    let prefix = if prefix_text.is_empty() {
        ""
    } else {
        let Some(prefix) = prefix_text
            .strip_suffix('-')
            .filter(|value| return !value.is_empty())
        else {
            return version;
        };
        prefix
    };
    let Some((major, rest)) = numeric.split_once('.') else {
        return version;
    };
    let minor_end = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (minor, tail) = rest.split_at(minor_end);
    if major.is_empty()
        || !major.bytes().all(|byte| return byte.is_ascii_digit())
        || minor.is_empty()
    {
        return version;
    }
    let Ok(major) = major.parse::<u32>() else {
        return version;
    };
    version.major = major;
    let Ok(minor) = minor.parse::<u32>() else {
        return version;
    };
    version.minor = minor;
    let patch_end = usize::from(tail.as_bytes().first().is_some_and(u8::is_ascii_lowercase));
    let (patch, suffix) = tail.split_at(patch_end);
    patch.clone_into(&mut version.patch);
    version.suffix = match (prefix.is_empty(), suffix.is_empty()) {
        (true, _) => suffix.to_owned(),
        (false, true) => prefix.to_owned(),
        (false, false) => {
            let suffix = suffix.strip_prefix('-').unwrap_or(suffix);
            let mut combined = String::with_capacity(prefix.len() + 1 + suffix.len());
            combined.push_str(prefix);
            combined.push('-');
            combined.push_str(suffix);
            combined
        }
    };
    version.recognized = prefix.is_empty() && suffix.is_empty();
    return version;
}

#[cfg(test)]
mod tests {
    use super::{Version, parse_version};

    #[test]
    fn parses_stable_vendor_and_development_forms() {
        for (raw, major, minor, patch, suffix, recognized) in [
            ("tmux 3.6a", 3, 6, "a", "", true),
            ("3.6", 3, 6, "", "", true),
            ("3.6b", 3, 6, "b", "", true),
            ("3.7c", 3, 7, "c", "", true),
            ("4.0", 4, 0, "", "", true),
            ("\u{2003}3.8\u{a0}", 3, 8, "", "", true),
            ("tmux \t3.7c\n", 3, 7, "c", "", true),
            ("  tmux 3.7  ", 3, 7, "", "", true),
            (" tmux 3.6", 3, 6, "", "", true),
            ("03.006a", 3, 6, "a", "", true),
            ("3.6-rc1", 3, 6, "", "-rc1", false),
            ("tmux 3.7c-vendor", 3, 7, "c", "-vendor", false),
            ("3.6-next", 3, 6, "", "-next", false),
            ("next-3.8", 3, 8, "", "next", false),
            ("3.7vendor", 3, 7, "v", "endor", false),
            ("vendor-3.8a-rc1", 3, 8, "a", "vendor-rc1", false),
            ("vendor-3.8a--rc1", 3, 8, "a", "vendor--rc1", false),
            ("Vendor_Name-3.8A", 3, 8, "", "Vendor_Name-A", false),
            ("3.8.1", 3, 8, "", ".1", false),
            ("3.8-開発", 3, 8, "", "-開発", false),
            ("master", 3, 9, "", "master", true),
            ("tmux NEXT", 3, 9, "", "NEXT", true),
            ("Master", 3, 9, "", "Master", true),
        ] {
            let actual = parse_version(raw);
            assert_eq!(
                actual,
                Version {
                    raw: raw.to_owned(),
                    major,
                    minor,
                    patch: patch.to_owned(),
                    suffix: suffix.to_owned(),
                    recognized,
                },
                "input: {raw:?}"
            );
            assert_eq!(actual.to_string(), raw);
        }
    }

    #[test]
    fn openbsd_release_numbers_are_not_tmux_versions() {
        for (raw, suffix) in [
            ("tmux openbsd-6.9", "openbsd-6.9"),
            ("openbsd-7.8", "openbsd-7.8"),
            ("tmux openbsd-7.8-current\n", "openbsd-7.8-current"),
        ] {
            let actual = parse_version(raw);
            assert_eq!(
                actual,
                Version {
                    raw: raw.to_owned(),
                    major: 0,
                    minor: 0,
                    patch: String::new(),
                    suffix: suffix.to_owned(),
                    recognized: false,
                }
            );
            assert!(!actual.at_least(3, 6));
        }
    }

    #[test]
    fn malformed_versions_remain_unrecognized() {
        for raw in [
            "",
            "unknown",
            "3",
            "3.",
            ".6",
            "-3.6",
            "3.a",
            "３.６",
            "3.+6",
            "3.6\nextra",
            "vendor3.6",
            "vendor.3.6",
            "vendor1-3.6",
            "TMUX 3.6",
        ] {
            assert_eq!(
                parse_version(raw),
                Version {
                    raw: raw.to_owned(),
                    major: 0,
                    minor: 0,
                    patch: String::new(),
                    suffix: String::new(),
                    recognized: false,
                },
                "input: {raw:?}"
            );
        }
    }

    #[test]
    fn numeric_components_are_bounded_by_u32() {
        let maximum = parse_version("4294967295.4294967295z");
        assert_eq!(maximum.major, u32::MAX);
        assert_eq!(maximum.minor, u32::MAX);
        assert_eq!(maximum.patch, "z");
        assert!(maximum.recognized);

        for (raw, major) in [
            ("4294967296.6", 0),
            ("999999999999999999999999999.6", 0),
            ("3.4294967296", 3),
            ("3.999999999999999999999999999", 3),
        ] {
            let actual = parse_version(raw);
            assert_eq!(actual.raw, raw);
            assert_eq!((actual.major, actual.minor), (major, 0));
            assert_eq!(actual.patch, "");
            assert_eq!(actual.suffix, "");
            assert!(!actual.recognized);
        }
    }

    #[test]
    fn at_least_compares_major_then_minor_without_requiring_recognition() {
        for (raw, major, minor, expected) in [
            ("3.5a", 3, 6, false),
            ("3.6a", 3, 6, true),
            ("3.6a", 3, 7, false),
            ("3.7c-vendor", 3, 6, true),
            ("3.7c-vendor", 3, 7, true),
            ("3.7c-vendor", 3, 8, false),
            ("4.0", 3, 99, true),
            ("2.99", 3, 0, false),
            ("master", 3, 9, true),
            ("next", 3, 10, false),
            ("unknown", 3, 6, false),
            ("openbsd-7.8", 3, 6, false),
        ] {
            assert_eq!(
                parse_version(raw).at_least(major, minor),
                expected,
                "input: {raw:?}, threshold: {major}.{minor}"
            );
        }
    }
}
