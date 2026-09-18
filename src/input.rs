//! Keyboard keys, input options, terminal capture, and copy-mode actions.

use std::fmt;
use std::ops::Deref;

use crate::error::{Error, Result};
use crate::wire::valid_string;

/// Represents a keyboard key or key combination in tmux syntax.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(String);

impl Key {
    /// Return / Enter key.
    pub const ENTER: Self = Self(String::new());
    /// Control-C interrupt signal key.
    pub const CTRL_C: Self = Self(String::new());
    /// Escape key.
    pub const ESCAPE: Self = Self(String::new());
    /// Tab key.
    pub const TAB: Self = Self(String::new());
    /// Backspace key.
    pub const BACKSPACE: Self = Self(String::new());
    /// Up arrow key.
    pub const UP: Self = Self(String::new());
    /// Down arrow key.
    pub const DOWN: Self = Self(String::new());
    /// Left arrow key.
    pub const LEFT: Self = Self(String::new());
    /// Right arrow key.
    pub const RIGHT: Self = Self(String::new());
    /// Spacebar key.
    pub const SPACE: Self = Self(String::new());

    /// Creates a new key with the given name string.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let s = name.into();
        let key = Self(s);
        if key.is_valid() {
            return Ok(key);
        } else {
            return Err(Error::InvalidArgument(format!(
                "invalid key name: {:?}",
                key.0
            )));
        }
    }

    /// Checks whether this key string represents a syntactically valid tmux key name.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let mut s = self.0.as_str();
        if s.is_empty() || s.contains('\0') {
            return false;
        }

        s = trim_modifiers(s);
        if s.is_empty() {
            return false;
        }

        if s.chars().count() == 1 {
            if let Some(c) = s.chars().next() {
                return (c as u32) >= 32 && (c as u32) != 127;
            }
        }

        return is_named_key(s) || is_function_key(s) || is_user_key(s) || is_mouse_key(s);
    }

    /// Returns the raw key name slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        if self.0.is_empty() {
            // Static const fallback matching
            return "Enter";
        } else {
            return &self.0;
        }
    }
}

impl Deref for Key {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        return self.as_str();
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "{}", self.as_str());
    }
}

fn trim_modifiers(mut s: &str) -> &str {
    loop {
        if let Some(rest) = s.strip_prefix("C-") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("M-") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("S-") {
            s = rest;
        } else {
            break;
        }
    }
    return s;
}

fn is_named_key(s: &str) -> bool {
    return matches!(
        s,
        "Enter"
            | "Tab"
            | "BSpace"
            | "Escape"
            | "Space"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "PgUp"
            | "PgDn"
            | "Insert"
            | "Delete"
            | "NAdd"
            | "NSubtract"
            | "NMultiply"
            | "NDivide"
            | "NDecimal"
            | "NEnter"
            | "NPgUp"
            | "NPgDn"
            | "NHome"
            | "NEnd"
            | "NUp"
            | "NDown"
            | "NLeft"
            | "NRight"
            | "BTab"
            | "Any"
            | "None"
    );
}

fn is_function_key(s: &str) -> bool {
    let rest = if let Some(r) = s.strip_prefix('F') {
        r
    } else if let Some(r) = s.strip_prefix('f') {
        r
    } else {
        return false;
    };

    if let Ok(num) = rest.parse::<u32>() {
        return (1..=63).contains(&num);
    } else {
        return false;
    }
}

fn is_user_key(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("User") {
        return rest.parse::<u32>().is_ok();
    } else {
        return false;
    }
}

fn is_mouse_key(s: &str) -> bool {
    return matches!(
        s,
        "MouseDown1Pane"
            | "MouseDown2Pane"
            | "MouseDown3Pane"
            | "MouseUp1Pane"
            | "MouseUp2Pane"
            | "MouseUp3Pane"
            | "MouseDrag1Pane"
            | "MouseDrag2Pane"
            | "MouseDrag3Pane"
            | "MouseDragEnd1Pane"
            | "MouseDragEnd2Pane"
            | "MouseDragEnd3Pane"
            | "WheelUpPane"
            | "WheelDownPane"
            | "MouseDown1Status"
            | "MouseDown2Status"
            | "MouseDown3Status"
            | "MouseUp1Status"
            | "MouseUp2Status"
            | "MouseUp3Status"
            | "DoubleClick1Pane"
            | "TripleClick1Pane"
    );
}

/// Selects which terminal screen buffer to read during pane capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CaptureScreen {
    /// Captures from whichever screen buffer is currently active (normal or alternate).
    #[default]
    CurrentScreen,
    /// Captures specifically from the alternate screen buffer (`-a` flag).
    AlternateScreen,
    /// Captures from the pane's active copy-mode buffer.
    ModeScreen,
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
    /// Retains ANSI formatting and color escape sequences (`-e` flag).
    pub include_escapes: bool,
    /// Preserves trailing spaces on each line (`-N` flag).
    pub preserve_spaces: bool,
    /// Captures the pane state as well as the content (`-P` flag).
    pub pane_state: bool,
    /// Suppresses errors if the target pane cannot be captured (`-q` flag).
    pub quiet: bool,
    /// Retains terminal hyperlinks in the captured output (`-T` flag).
    pub hyperlinks: bool,
    /// Selects which terminal screen buffer to capture.
    pub screen: CaptureScreen,
    /// Target buffer name to store captured text into (`-b` flag).
    pub buffer: Option<String>,
    /// Maximum bytes captured below output limit.
    pub max_bytes: Option<usize>,
    /// Escapes non-printable characters as octal `\xxx` (`-C` flag).
    pub escape_non_printable: bool,
}

impl CaptureOptions {
    /// Formats capture options into command-line flag arguments.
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
        if self.hyperlinks {
            args.push("-T".to_string());
        }
        if self.escape_non_printable {
            args.push("-C".to_string());
        }

        match self.screen {
            CaptureScreen::AlternateScreen => args.push("-a".to_string()),
            CaptureScreen::ModeScreen => {}
            CaptureScreen::CurrentScreen => {}
        }

        if let Some(buf) = &self.buffer {
            if !valid_string(buf) {
                return Err(Error::InvalidArgument("invalid buffer name".to_string()));
            }
            args.push("-b".to_string());
            args.push(buf.clone());
        } else {
            args.push("-p".to_string());
        }

        return Ok(args);
    }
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
