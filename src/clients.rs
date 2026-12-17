//! Menus, popup dialogs, command prompts, and client terminal controls.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::command::{Command, CommandArg, RunOptions};
use crate::config::StartPolicy;
use crate::control::PaneOutputSetting;
use crate::create::{Program, Size, build_program_args};
use crate::error::{Error, Result};
use crate::input::Key;
use crate::server::Server;
use crate::wire::{literal_format, literal_format_os, literal_time_format, valid_string};

/// Status flag assigned to an attached client terminal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientFlag(pub String);

impl ClientFlag {
    /// Read-only client terminal (`read-only`).
    pub const READ_ONLY: &'static str = "read-only";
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
                if !valid_string(name) {
                    return Err(Error::InvalidArgument(
                        "menu entry name contains NUL".to_string(),
                    ));
                }
                args.push(literal_format(name));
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
    /// Selected menu item style specification (`-H` flag).
    pub selected_style: Option<String>,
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
#[derive(Debug, Clone, Default)]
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
    /// Native client flag updates (`-f`).
    pub flags: Vec<String>,
    /// Pane output policy updates (`-A`).
    pub pane_actions: Vec<PaneOutputSetting>,
}

/// Options for displaying a status message on a client via `display-message`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageOptions {
    /// Display duration (`-d` flag), rounded up to whole milliseconds when non-zero.
    pub duration: Option<Duration>,
}

/// Options for displaying pane numbers via `display-panes`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisplayPanesOptions {
    /// Display duration in milliseconds (`-d` flag).
    pub duration_ms: Option<usize>,
    /// Ignore key presses during display (`-N` flag).
    pub ignore_keys: bool,
    /// Command template executed with selected pane ID.
    pub template: Option<String>,
}

fn push_text_option(args: &mut Vec<String>, flag: &str, value: Option<&String>) -> Result<()> {
    if let Some(value) = value {
        if !valid_string(value) {
            return Err(Error::InvalidArgument(format!("{flag} value contains NUL")));
        }
        args.push(flag.to_string());
        args.push(value.clone());
    }
    return Ok(());
}

/// Builds `display-menu` flags and items after the caller's target flag.
pub(crate) fn menu_args(menu: &Menu, opts: &MenuOptions) -> Result<Vec<String>> {
    if !valid_string(&menu.title) {
        return Err(Error::InvalidArgument(
            "menu title contains NUL".to_string(),
        ));
    }
    let mut args = vec!["-T".to_string(), literal_format(&menu.title)];
    if opts.mouse {
        args.push("-M".to_string());
    }
    if opts.require_click {
        args.push("-O".to_string());
    }
    push_text_option(&mut args, "-x", opts.x.as_ref())?;
    push_text_option(&mut args, "-y", opts.y.as_ref())?;
    push_text_option(&mut args, "-s", opts.style.as_ref())?;
    push_text_option(&mut args, "-S", opts.border_style.as_ref())?;
    push_text_option(&mut args, "-H", opts.selected_style.as_ref())?;
    push_text_option(&mut args, "-b", opts.border_lines.as_ref())?;

    for item in &menu.items {
        item.append_args(&mut args)?;
    }
    return Ok(args);
}

/// Builds `display-popup` flags and program after the caller's target flag.
///
/// The start directory uses `-d`; `-c` names the target client for this command.
pub(crate) fn popup_args(opts: &PopupOptions) -> Result<Vec<CommandArg>> {
    let mut args = Vec::new();

    if opts.no_border {
        args.push("-B".to_string());
    }
    if opts.close_current {
        args.push("-C".to_string());
    }
    if opts.close_on_exit_always {
        args.push("-EE".to_string());
    } else if opts.close_on_exit {
        args.push("-E".to_string());
    }
    if opts.any_key {
        args.push("-k".to_string());
    }
    if opts.reset {
        args.push("-N".to_string());
    }
    push_text_option(&mut args, "-w", opts.width.as_ref())?;
    push_text_option(&mut args, "-h", opts.height.as_ref())?;
    push_text_option(&mut args, "-x", opts.x.as_ref())?;
    push_text_option(&mut args, "-y", opts.y.as_ref())?;
    push_text_option(&mut args, "-s", opts.style.as_ref())?;
    push_text_option(&mut args, "-S", opts.border_style.as_ref())?;
    push_text_option(&mut args, "-b", opts.border_lines.as_ref())?;

    if let Some(title) = &opts.title {
        if !valid_string(title) {
            return Err(Error::InvalidArgument(
                "popup title contains NUL".to_string(),
            ));
        }
        args.push("-T".to_string());
        args.push(literal_format(title));
    }
    let mut args: Vec<CommandArg> = args.into_iter().map(CommandArg::Text).collect();

    if let Some(dir) = &opts.dir {
        args.push(CommandArg::Text("-d".to_string()));
        args.push(CommandArg::Os(literal_format_os(dir.as_os_str())?));
    }
    args.extend(build_program_args(
        None,
        opts.env.as_ref(),
        None,
        opts.program.as_ref(),
    )?);
    return Ok(args);
}

/// Builds `command-prompt` flags after the caller's client flag.
pub(crate) fn prompt_args(prompt_text: &str, opts: &PromptOptions) -> Result<Vec<String>> {
    if !valid_string(prompt_text) {
        return Err(Error::InvalidArgument("prompt contains NUL".to_string()));
    }
    if opts.single_char && opts.numeric {
        return Err(Error::InvalidArgument(
            "prompt cannot be both single-character and numeric".to_string(),
        ));
    }
    // Without -b the prompt blocks the invoking client until a user answers it.
    let mut args = vec![
        "-b".to_string(),
        "-l".to_string(),
        "-p".to_string(),
        literal_time_format(prompt_text),
    ];
    if opts.single_char {
        args.push("-1".to_string());
    }
    if opts.numeric {
        args.push("-N".to_string());
    }
    if let Some(default_text) = &opts.default_text {
        if !valid_string(default_text) {
            return Err(Error::InvalidArgument(
                "prompt default text contains NUL".to_string(),
            ));
        }
        args.push("-I".to_string());
        args.push(literal_format(default_text));
    }
    if let Some(template) = &opts.template {
        if !valid_string(template) {
            return Err(Error::InvalidArgument(
                "prompt template contains NUL".to_string(),
            ));
        }
        args.push("--".to_string());
        args.push(template.clone());
    }
    return Ok(args);
}

impl Server {
    /// Displays a status message on the active client attached to this server via `display-message`.
    ///
    /// # Errors
    ///
    /// Fails if the message contains NUL or tmux rejects `display-message`.
    pub fn message(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("message contains NUL".to_string()));
        }
        let cmd = Command::with_args("display-message", &["--", &literal_time_format(text)])?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_label_escapes_strftime_and_format_syntax() {
        let args =
            prompt_args("Progress: %d%% #{session_name}", &PromptOptions::default()).unwrap();
        let index = args.iter().position(|arg| return arg == "-p").unwrap();
        assert_eq!(
            args.get(index + 1).map(String::as_str),
            Some("Progress: %%d%%%% #{a:35}{session_name}")
        );
    }
}
