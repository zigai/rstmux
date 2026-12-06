//! Keyboard keys, input options, terminal capture, and copy-mode actions.

use crate::buffers::valid_buffer_name;
use crate::command::Command;
use crate::error::{Error, Result};
use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

/// Represents a keyboard key or key combination in tmux syntax.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(Cow<'static, str>);

impl Key {
    /// Return / Enter key.
    pub const ENTER: Self = Self(Cow::Borrowed("Enter"));
    /// Control-C interrupt signal key.
    pub const CTRL_C: Self = Self(Cow::Borrowed("C-c"));
    /// Escape key.
    pub const ESCAPE: Self = Self(Cow::Borrowed("Escape"));
    /// Tab key.
    pub const TAB: Self = Self(Cow::Borrowed("Tab"));
    /// Backspace key.
    pub const BACKSPACE: Self = Self(Cow::Borrowed("BSpace"));
    /// Up arrow key.
    pub const UP: Self = Self(Cow::Borrowed("Up"));
    /// Down arrow key.
    pub const DOWN: Self = Self(Cow::Borrowed("Down"));
    /// Left arrow key.
    pub const LEFT: Self = Self(Cow::Borrowed("Left"));
    /// Right arrow key.
    pub const RIGHT: Self = Self(Cow::Borrowed("Right"));
    /// Spacebar key.
    pub const SPACE: Self = Self(Cow::Borrowed("Space"));

    /// Creates a new key with the given name string.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the name is not a valid tmux key.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let s = name.into();
        return Self::try_from(s);
    }

    /// Creates a new key referencing a static string slice without allocation.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the name is not a valid tmux key.
    pub fn from_static(name: &'static str) -> Result<Self> {
        return Self::try_from(Cow::Borrowed(name));
    }

    /// Checks whether this key string represents a syntactically valid tmux key name.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let mut s = self.as_str();
        if s.is_empty() || s.contains('\0') {
            return false;
        }

        if s.eq_ignore_ascii_case("Any") || s.eq_ignore_ascii_case("None") {
            return true;
        }

        s = trim_modifiers(s);
        if s.is_empty() {
            return false;
        }

        let mut chars = s.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return !c.is_ascii_control();
        }

        return is_named_key(s) || is_function_key(s) || is_user_key(s) || is_mouse_key(s);
    }

    /// Returns the raw key name slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        return self.0.as_ref();
    }
}

impl AsRef<str> for Key {
    fn as_ref(&self) -> &str {
        return self.as_str();
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return f.write_str(self.as_str());
    }
}

impl FromStr for Key {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        return Self::try_from(s);
    }
}

impl TryFrom<&str> for Key {
    type Error = Error;

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        let key = Self(Cow::Owned(s.to_string()));
        if key.is_valid() {
            return Ok(key);
        }
        return Err(Error::InvalidArgument(format!("invalid key name: {s:?}")));
    }
}

impl TryFrom<String> for Key {
    type Error = Error;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        let key = Self(Cow::Owned(s));
        if key.is_valid() {
            return Ok(key);
        }
        let name = key.as_str();
        return Err(Error::InvalidArgument(format!(
            "invalid key name: {name:?}"
        )));
    }
}

impl TryFrom<Cow<'static, str>> for Key {
    type Error = Error;

    fn try_from(s: Cow<'static, str>) -> Result<Self, Self::Error> {
        let key = Self(s);
        if key.is_valid() {
            return Ok(key);
        }
        let name = key.as_str();
        return Err(Error::InvalidArgument(format!(
            "invalid key name: {name:?}"
        )));
    }
}

fn trim_modifiers(mut s: &str) -> &str {
    loop {
        if let [b'C' | b'c' | b'M' | b'm' | b'S' | b's', b'-', ..] = s.as_bytes()
            && let Some(rest) = s.get(2..)
        {
            s = rest;
        } else if let Some(rest) = s.strip_prefix('^')
            && !rest.is_empty()
        {
            s = rest;
        } else {
            return s;
        }
    }
}

fn is_named_key(s: &str) -> bool {
    return matches!(
        s.to_ascii_lowercase().as_str(),
        "enter"
            | "escape"
            | "tab"
            | "btab"
            | "bspace"
            | "space"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "ppage"
            | "npage"
            | "pgup"
            | "pgdn"
            | "insert"
            | "ic"
            | "delete"
            | "dc"
            | "kpenter"
            | "kp*"
            | "kp+"
            | "kp-"
            | "kp/"
            | "kp."
            | "kp0"
            | "kp1"
            | "kp2"
            | "kp3"
            | "kp4"
            | "kp5"
            | "kp6"
            | "kp7"
            | "kp8"
            | "kp9"
    );
}

fn is_function_key(s: &str) -> bool {
    let Some(rest) = s.strip_prefix(['F', 'f']) else {
        return false;
    };
    return rest
        .parse::<u32>()
        .is_ok_and(|num| return (1..=12).contains(&num) && rest == num.to_string());
}

fn is_user_key(s: &str) -> bool {
    return s
        .strip_prefix("User")
        .and_then(|rest| return rest.parse::<u32>().ok())
        .is_some_and(|num| return num <= 1000);
}

const MOUSE_EVENTS: [&str; 3] = ["MouseMove", "WheelDown", "WheelUp"];

const MOUSE_BUTTON_EVENTS: [&str; 7] = [
    "MouseDragEnd",
    "MouseDrag",
    "MouseDown",
    "MouseUp",
    "SecondClick",
    "DoubleClick",
    "TripleClick",
];

const MOUSE_BUTTONS: [&str; 9] = ["1", "2", "3", "6", "7", "8", "9", "10", "11"];

const MOUSE_LOCATIONS: [&str; 10] = [
    "pane",
    "border",
    "status",
    "statusleft",
    "statusright",
    "statusdefault",
    "scrollbarslider",
    "scrollbarup",
    "scrollbardown",
    "empty",
];

fn strip_prefix_ignore_case<'text>(s: &'text str, prefix: &str) -> Option<&'text str> {
    let head = s.get(..prefix.len())?;

    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    return s.get(prefix.len()..);
}

fn mouse_location(s: &str) -> Option<&str> {
    for event in MOUSE_EVENTS {
        if let Some(rest) = strip_prefix_ignore_case(s, event) {
            return Some(rest);
        }
    }

    for event in MOUSE_BUTTON_EVENTS {
        let Some(after_event) = strip_prefix_ignore_case(s, event) else {
            continue;
        };
        for button in MOUSE_BUTTONS {
            if let Some(rest) = after_event.strip_prefix(button)
                && !rest.starts_with(|c: char| return c.is_ascii_digit())
            {
                return Some(rest);
            }
        }
    }
    return None;
}

fn is_mouse_key(s: &str) -> bool {
    let Some(location) = mouse_location(s) else {
        return false;
    };
    if MOUSE_LOCATIONS
        .iter()
        .any(|name| return location.eq_ignore_ascii_case(name))
    {
        return true;
    }
    return strip_prefix_ignore_case(location, "Control")
        .is_some_and(|rest| return matches!(rest.as_bytes(), [digit] if digit.is_ascii_digit()));
}

/// Selects which terminal screen buffer to read during pane capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CaptureScreen {
    /// Captures from whichever screen buffer is currently active (normal or alternate).
    #[default]
    CurrentScreen,
    /// Captures specifically from the alternate screen buffer (`-a` flag).
    AlternateScreen,
    /// Captures from the pane's active mode screen, such as copy mode (`-M` flag).
    ModeScreen,
}

/// Terminal capture and its pane title observed in one tmux command list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureResult {
    /// Raw terminal output.
    pub output: Vec<u8>,
    /// Pane title at capture time.
    pub title: String,
}

/// Options for capturing terminal output and scrollback history via [`crate::handles::Pane::capture`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux boolean CLI flags"
)]
pub struct CaptureOptions {
    /// Starting line offset (negative values index into history).
    pub start: Option<i32>,
    /// Ending line offset.
    pub end: Option<i32>,
    /// Captures the pane's entire scrollback history (`-S -`).
    pub entire_history: bool,
    /// Captures to the end of the scrollback buffer (`-E -`).
    pub scrollback_end: bool,
    /// Joins lines that were soft-wrapped by terminal dimensions (`-J` flag).
    pub join_wrapped: bool,
    /// Retains escape sequences for text attributes, colors, and OSC 8 hyperlinks (`-e` flag).
    pub include_escapes: bool,
    /// Preserves trailing spaces on each line (`-N` flag).
    pub preserve_spaces: bool,
    /// Captures the pane state as well as the content (`-P` flag).
    pub pane_state: bool,
    /// Suppresses errors if the target pane cannot be captured (`-q` flag).
    pub quiet: bool,
    /// Omits trailing cells without characters (`-T` flag).
    pub trim_empty_cells: bool,
    /// Selects which terminal screen buffer to capture.
    pub screen: CaptureScreen,
    /// Captures only when the alternate screen is active (`-F` flag).
    pub alternate_screen_only: bool,
    /// Skips title collection in multi-pane capture; single-pane title capture ignores this.
    pub omit_title: bool,
    /// Target buffer name to store captured text into (`-b` flag).
    pub buffer: Option<String>,
    /// Fails if captured output exceeds this many bytes, retaining partial output in the error.
    ///
    /// `None` uses [`crate::Limits::output_bytes`]; zero explicitly allows no bytes.
    /// Must not exceed the configured output limit.
    pub max_bytes: Option<usize>,
    /// Escapes non-printable characters as octal `\xxx` (`-C` flag).
    pub escape_non_printable: bool,
}

impl CaptureOptions {
    /// Formats capture options into command-line flag arguments.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for conflicting history bounds or an invalid buffer name.
    pub fn to_args(&self) -> Result<Vec<String>> {
        let mut args = Vec::new();

        if self.entire_history && self.start.is_some() {
            return Err(Error::InvalidArgument(
                "cannot specify both entire_history and start".to_string(),
            ));
        }
        if self.scrollback_end && self.end.is_some() {
            return Err(Error::InvalidArgument(
                "cannot specify both scrollback_end and end".to_string(),
            ));
        }

        if self.entire_history {
            args.push("-S".to_string());
            args.push("-".to_string());
        } else if let Some(s) = self.start {
            args.push("-S".to_string());
            args.push(s.to_string());
        }

        if self.scrollback_end {
            args.push("-E".to_string());
            args.push("-".to_string());
        } else if let Some(e) = self.end {
            args.push("-E".to_string());
            args.push(e.to_string());
        }

        if self.join_wrapped {
            args.push("-J".to_string());
        }
        if self.include_escapes {
            args.push("-e".to_string());
        }
        if self.preserve_spaces {
            args.push("-N".to_string());
        }
        if self.pane_state {
            args.push("-P".to_string());
        }
        if self.quiet {
            args.push("-q".to_string());
        }
        if self.trim_empty_cells {
            args.push("-T".to_string());
        }
        if self.escape_non_printable {
            args.push("-C".to_string());
        }
        if self.alternate_screen_only {
            args.push("-F".to_string());
        }

        match self.screen {
            CaptureScreen::AlternateScreen => args.push("-a".to_string()),
            CaptureScreen::ModeScreen => args.push("-M".to_string()),
            CaptureScreen::CurrentScreen => {}
        }

        if let Some(buf) = &self.buffer {
            if !valid_buffer_name(buf) {
                return Err(Error::InvalidName {
                    kind: "buffer",
                    value: buf.clone(),
                });
            }
            args.push("-b".to_string());
            args.push(buf.clone());
        } else {
            args.push("-p".to_string());
        }

        return Ok(args);
    }
}

/// Validates byte-returning capture without performing any I/O.
pub(crate) fn validate_byte_capture(opts: &CaptureOptions, output_limit: usize) -> Result<usize> {
    if opts.buffer.is_some() {
        return Err(Error::InvalidArgument(
            "byte capture cannot target a buffer; use capture_to_buffer".to_string(),
        ));
    }
    let max = opts.max_bytes.unwrap_or(output_limit);

    if max > output_limit {
        return Err(Error::InvalidArgument(
            "max_bytes may only tighten the configured output limit".to_string(),
        ));
    }
    return Ok(max);
}

/// Builds the same native capture command for single and multi-pane capture.
pub(crate) fn capture_command(target: &str, opts: &CaptureOptions) -> Result<Command> {
    let mut args = vec!["-t".to_string(), target.to_string()];
    args.extend(opts.to_args()?);
    return Command::with_args("capture-pane", &args);
}

/// Options for sending keys via [`crate::handles::Pane::send_keys`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux boolean CLI flags"
)]
pub struct SendKeysOptions {
    /// Transmit literal text without key-name translation (`-l` flag).
    pub literal: bool,
    /// Send keys as hex codes (`-H` flag).
    pub hex: bool,
    /// Expand format sequences in keys/text (`-F` flag).
    pub expand_format: bool,
    /// Repeat count (`-N` flag).
    pub repeat: Option<usize>,
    /// Reset terminal state in pane before sending keys (`-R` flag).
    pub reset: bool,
}

/// Options for controlling pane copy mode via [`crate::handles::Pane::copy_mode`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyModeOptions {
    /// Enter copy mode and scroll one page up (`-u` flag).
    pub page_up: bool,
    /// Enter copy mode using mouse position (`-M` flag).
    pub mouse: bool,
    /// Exit copy mode (`-q` flag).
    pub exit: bool,
}

/// The complete set of 88 native tmux copy-mode actions expressible via `send-keys -X`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CopyAction {
    /// `append-selection`
    AppendSelection,
    /// `append-selection-and-cancel`
    AppendSelectionAndCancel,
    /// `back-to-indentation`
    BackToIndentation,
    /// `begin-selection`
    BeginSelection,
    /// `bottom-line`
    BottomLine,
    /// `cancel`
    Cancel,
    /// `clear-selection`
    ClearSelection,
    /// `copy-end-of-line`
    CopyEndOfLine,
    /// `copy-end-of-line-and-cancel`
    CopyEndOfLineAndCancel,
    /// `copy-pipe-end-of-line`
    CopyPipeEndOfLine,
    /// `copy-pipe-end-of-line-and-cancel`
    CopyPipeEndOfLineAndCancel,
    /// `copy-line`
    CopyLine,
    /// `copy-line-and-cancel`
    CopyLineAndCancel,
    /// `copy-pipe-line`
    CopyPipeLine,
    /// `copy-pipe-line-and-cancel`
    CopyPipeLineAndCancel,
    /// `copy-pipe`
    CopyPipe,
    /// `copy-pipe-no-clear`
    CopyPipeNoClear,
    /// `copy-pipe-and-cancel`
    CopyPipeAndCancel,
    /// `copy-selection`
    CopySelection,
    /// `copy-selection-no-clear`
    CopySelectionNoClear,
    /// `copy-selection-and-cancel`
    CopySelectionAndCancel,
    /// `cursor-down`
    CursorDown,
    /// `cursor-down-and-cancel`
    CursorDownAndCancel,
    /// `cursor-left`
    CursorLeft,
    /// `cursor-right`
    CursorRight,
    /// `cursor-up`
    CursorUp,
    /// `cursor-centre-vertical`
    CursorCentreVertical,
    /// `cursor-centre-horizontal`
    CursorCentreHorizontal,
    /// `end-of-line`
    EndOfLine,
    /// `goto-line`
    GotoLine,
    /// `halfpage-down`
    HalfpageDown,
    /// `halfpage-down-and-cancel`
    HalfpageDownAndCancel,
    /// `halfpage-up`
    HalfpageUp,
    /// `history-bottom`
    HistoryBottom,
    /// `history-top`
    HistoryTop,
    /// `jump-again`
    JumpAgain,
    /// `jump-backward`
    JumpBackward,
    /// `jump-forward`
    JumpForward,
    /// `jump-reverse`
    JumpReverse,
    /// `jump-to-backward`
    JumpToBackward,
    /// `jump-to-forward`
    JumpToForward,
    /// `jump-to-mark`
    JumpToMark,
    /// `middle-line`
    MiddleLine,
    /// `next-matching-bracket`
    NextMatchingBracket,
    /// `next-paragraph`
    NextParagraph,
    /// `next-prompt`
    NextPrompt,
    /// `next-word`
    NextWord,
    /// `next-word-end`
    NextWordEnd,
    /// `next-space`
    NextSpace,
    /// `next-space-end`
    NextSpaceEnd,
    /// `other-end`
    OtherEnd,
    /// `page-down`
    PageDown,
    /// `page-down-and-cancel`
    PageDownAndCancel,
    /// `page-up`
    PageUp,
    /// `pipe`
    Pipe,
    /// `pipe-no-clear`
    PipeNoClear,
    /// `pipe-and-cancel`
    PipeAndCancel,
    /// `previous-matching-bracket`
    PreviousMatchingBracket,
    /// `previous-paragraph`
    PreviousParagraph,
    /// `previous-prompt`
    PreviousPrompt,
    /// `previous-word`
    PreviousWord,
    /// `previous-space`
    PreviousSpace,
    /// `rectangle-on`
    RectangleOn,
    /// `rectangle-off`
    RectangleOff,
    /// `rectangle-toggle`
    RectangleToggle,
    /// `refresh-from-pane`
    RefreshFromPane,
    /// `scroll-bottom`
    ScrollBottom,
    /// `scroll-down`
    ScrollDown,
    /// `scroll-down-and-cancel`
    ScrollDownAndCancel,
    /// `scroll-middle`
    ScrollMiddle,
    /// `scroll-top`
    ScrollTop,
    /// `scroll-up`
    ScrollUp,
    /// `search-again`
    SearchAgain,
    /// `search-backward`
    SearchBackward,
    /// `search-backward-incremental`
    SearchBackwardIncremental,
    /// `search-backward-text`
    SearchBackwardText,
    /// `search-forward`
    SearchForward,
    /// `search-forward-incremental`
    SearchForwardIncremental,
    /// `search-forward-text`
    SearchForwardText,
    /// `search-reverse`
    SearchReverse,
    /// `select-line`
    SelectLine,
    /// `select-word`
    SelectWord,
    /// `selection-mode`
    SelectionMode,
    /// `set-mark`
    SetMark,
    /// `start-of-line`
    StartOfLine,
    /// `stop-selection`
    StopSelection,
    /// `toggle-position`
    TogglePosition,
    /// `top-line`
    TopLine,
}

impl CopyAction {
    /// Returns the native tmux action name string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppendSelection => return "append-selection",
            Self::AppendSelectionAndCancel => return "append-selection-and-cancel",
            Self::BackToIndentation => return "back-to-indentation",
            Self::BeginSelection => return "begin-selection",
            Self::BottomLine => return "bottom-line",
            Self::Cancel => return "cancel",
            Self::ClearSelection => return "clear-selection",
            Self::CopyEndOfLine => return "copy-end-of-line",
            Self::CopyEndOfLineAndCancel => return "copy-end-of-line-and-cancel",
            Self::CopyPipeEndOfLine => return "copy-pipe-end-of-line",
            Self::CopyPipeEndOfLineAndCancel => return "copy-pipe-end-of-line-and-cancel",
            Self::CopyLine => return "copy-line",
            Self::CopyLineAndCancel => return "copy-line-and-cancel",
            Self::CopyPipeLine => return "copy-pipe-line",
            Self::CopyPipeLineAndCancel => return "copy-pipe-line-and-cancel",
            Self::CopyPipe => return "copy-pipe",
            Self::CopyPipeNoClear => return "copy-pipe-no-clear",
            Self::CopyPipeAndCancel => return "copy-pipe-and-cancel",
            Self::CopySelection => return "copy-selection",
            Self::CopySelectionNoClear => return "copy-selection-no-clear",
            Self::CopySelectionAndCancel => return "copy-selection-and-cancel",
            Self::CursorDown => return "cursor-down",
            Self::CursorDownAndCancel => return "cursor-down-and-cancel",
            Self::CursorLeft => return "cursor-left",
            Self::CursorRight => return "cursor-right",
            Self::CursorUp => return "cursor-up",
            Self::CursorCentreVertical => return "cursor-centre-vertical",
            Self::CursorCentreHorizontal => return "cursor-centre-horizontal",
            Self::EndOfLine => return "end-of-line",
            Self::GotoLine => return "goto-line",
            Self::HalfpageDown => return "halfpage-down",
            Self::HalfpageDownAndCancel => return "halfpage-down-and-cancel",
            Self::HalfpageUp => return "halfpage-up",
            Self::HistoryBottom => return "history-bottom",
            Self::HistoryTop => return "history-top",
            Self::JumpAgain => return "jump-again",
            Self::JumpBackward => return "jump-backward",
            Self::JumpForward => return "jump-forward",
            Self::JumpReverse => return "jump-reverse",
            Self::JumpToBackward => return "jump-to-backward",
            Self::JumpToForward => return "jump-to-forward",
            Self::JumpToMark => return "jump-to-mark",
            Self::MiddleLine => return "middle-line",
            Self::NextMatchingBracket => return "next-matching-bracket",
            Self::NextParagraph => return "next-paragraph",
            Self::NextPrompt => return "next-prompt",
            Self::NextWord => return "next-word",
            Self::NextWordEnd => return "next-word-end",
            Self::NextSpace => return "next-space",
            Self::NextSpaceEnd => return "next-space-end",
            Self::OtherEnd => return "other-end",
            Self::PageDown => return "page-down",
            Self::PageDownAndCancel => return "page-down-and-cancel",
            Self::PageUp => return "page-up",
            Self::Pipe => return "pipe",
            Self::PipeNoClear => return "pipe-no-clear",
            Self::PipeAndCancel => return "pipe-and-cancel",
            Self::PreviousMatchingBracket => return "previous-matching-bracket",
            Self::PreviousParagraph => return "previous-paragraph",
            Self::PreviousPrompt => return "previous-prompt",
            Self::PreviousWord => return "previous-word",
            Self::PreviousSpace => return "previous-space",
            Self::RectangleOn => return "rectangle-on",
            Self::RectangleOff => return "rectangle-off",
            Self::RectangleToggle => return "rectangle-toggle",
            Self::RefreshFromPane => return "refresh-from-pane",
            Self::ScrollBottom => return "scroll-bottom",
            Self::ScrollDown => return "scroll-down",
            Self::ScrollDownAndCancel => return "scroll-down-and-cancel",
            Self::ScrollMiddle => return "scroll-middle",
            Self::ScrollTop => return "scroll-top",
            Self::ScrollUp => return "scroll-up",
            Self::SearchAgain => return "search-again",
            Self::SearchBackward => return "search-backward",
            Self::SearchBackwardIncremental => return "search-backward-incremental",
            Self::SearchBackwardText => return "search-backward-text",
            Self::SearchForward => return "search-forward",
            Self::SearchForwardIncremental => return "search-forward-incremental",
            Self::SearchForwardText => return "search-forward-text",
            Self::SearchReverse => return "search-reverse",
            Self::SelectLine => return "select-line",
            Self::SelectWord => return "select-word",
            Self::SelectionMode => return "selection-mode",
            Self::SetMark => return "set-mark",
            Self::StartOfLine => return "start-of-line",
            Self::StopSelection => return "stop-selection",
            Self::TogglePosition => return "toggle-position",
            Self::TopLine => return "top-line",
        }
    }
}

impl fmt::Display for CopyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_constants_valid_and_distinct() {
        let constants = [
            (Key::ENTER, "Enter"),
            (Key::CTRL_C, "C-c"),
            (Key::ESCAPE, "Escape"),
            (Key::TAB, "Tab"),
            (Key::BACKSPACE, "BSpace"),
            (Key::UP, "Up"),
            (Key::DOWN, "Down"),
            (Key::LEFT, "Left"),
            (Key::RIGHT, "Right"),
            (Key::SPACE, "Space"),
        ];

        for (key, expected_name) in &constants {
            assert!(key.is_valid(), "key {expected_name} must be valid");
            assert_eq!(key.as_str(), *expected_name);
            assert_eq!(key.as_ref(), *expected_name);
            assert_eq!(format!("{key}"), *expected_name);
            assert!(!key.as_str().is_empty());
        }

        // Verify all constants are pairwise distinct
        for i in 0..constants.len() {
            for j in (i + 1)..constants.len() {
                assert_ne!(
                    constants[i].0, constants[j].0,
                    "{} and {} must not be equal",
                    constants[i].1, constants[j].1
                );
            }
        }
    }

    #[test]
    fn test_key_traits() {
        let key_str: Key = "Enter".parse().unwrap();
        assert_eq!(key_str, Key::ENTER);

        let key_from_str = Key::try_from("Escape").unwrap();
        assert_eq!(key_from_str, Key::ESCAPE);

        let key_from_string = Key::try_from("Tab".to_string()).unwrap();
        assert_eq!(key_from_string, Key::TAB);

        let key_from_cow = Key::try_from(Cow::Borrowed("BSpace")).unwrap();
        assert_eq!(key_from_cow, Key::BACKSPACE);

        let key_new = Key::new("Space").unwrap();
        assert_eq!(key_new, Key::SPACE);

        let key_static = Key::from_static("Up").unwrap();
        assert_eq!(key_static, Key::UP);

        assert_eq!(key_static.as_ref(), "Up");
        assert_eq!(key_static.as_str(), "Up");
    }

    #[test]
    fn test_invalid_keys() {
        assert!(Key::new("").is_err());
        assert!(Key::new("invalid\0key").is_err());
        assert!(Key::new("NonExistentKeyName").is_err());
        assert!("".parse::<Key>().is_err());
        assert!(Key::try_from("").is_err());
        assert!(Key::try_from("".to_string()).is_err());
    }
}
