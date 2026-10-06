//! Strongly-typed option accessors across server, session, window, and pane scopes.

use super::{PaneOptions, ServerOptions, SessionOptions, SetOptionOptions, WindowOptions};
use crate::error::{Error, Result};

fn parse_bool(val: Option<String>) -> Result<Option<bool>> {
    match val.as_deref() {
        None | Some("") => return Ok(None),
        Some("on" | "yes" | "1") => return Ok(Some(true)),
        Some("off" | "no" | "0") => return Ok(Some(false)),
        Some(s) => {
            return Err(Error::Protocol(format!(
                "invalid boolean option value: {s:?}"
            )));
        }
    }
}

fn bool_str(val: bool) -> &'static str {
    if val {
        return "on";
    }
    return "off";
}

fn parse_usize(val: Option<String>) -> Result<Option<usize>> {
    match val.as_deref() {
        None | Some("") => return Ok(None),
        Some(s) => {
            return s.parse::<usize>().map(Some).map_err(|source| {
                return Error::protocol_source(
                    format!("invalid integer option value: {s:?}"),
                    source,
                );
            });
        }
    }
}

impl ServerOptions {
    /// Gets the `escape-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `escape-time` is not a decimal integer.
    pub fn escape_time(&self) -> Result<Option<usize>> {
        return self.get("escape-time").and_then(parse_usize);
    }

    /// Sets the `escape-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `escape-time` or the daemon cannot be reached.
    pub fn set_escape_time(&self, millis: usize) -> Result<()> {
        return self.set(
            "escape-time",
            SetOptionOptions {
                value: Some(millis.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `buffer-limit` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `buffer-limit` is not a decimal integer.
    pub fn buffer_limit(&self) -> Result<Option<usize>> {
        return self.get("buffer-limit").and_then(parse_usize);
    }

    /// Sets the `buffer-limit` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `buffer-limit` or the daemon cannot be reached.
    pub fn set_buffer_limit(&self, limit: usize) -> Result<()> {
        return self.set(
            "buffer-limit",
            SetOptionOptions {
                value: Some(limit.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `exit-empty` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `exit-empty` is not a recognized boolean.
    pub fn exit_empty(&self) -> Result<Option<bool>> {
        return self.get("exit-empty").and_then(parse_bool);
    }

    /// Sets the `exit-empty` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `exit-empty` or the daemon cannot be reached.
    pub fn set_exit_empty(&self, enabled: bool) -> Result<()> {
        return self.set(
            "exit-empty",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `exit-unattached` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `exit-unattached` is not a recognized boolean.
    pub fn exit_unattached(&self) -> Result<Option<bool>> {
        return self.get("exit-unattached").and_then(parse_bool);
    }

    /// Sets the `exit-unattached` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `exit-unattached` or the daemon cannot be reached.
    pub fn set_exit_unattached(&self, enabled: bool) -> Result<()> {
        return self.set(
            "exit-unattached",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `default-terminal` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `default-terminal` is not valid UTF-8.
    pub fn default_terminal(&self) -> Result<Option<String>> {
        return self.get("default-terminal");
    }

    /// Sets the `default-terminal` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `default-terminal`.
    pub fn set_default_terminal(&self, terminal: &str) -> Result<()> {
        return self.set(
            "default-terminal",
            SetOptionOptions {
                value: Some(terminal.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `history-file` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `history-file` is not valid UTF-8.
    pub fn history_file(&self) -> Result<Option<String>> {
        return self.get("history-file");
    }

    /// Sets the `history-file` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `history-file`.
    pub fn set_history_file(&self, file: &str) -> Result<()> {
        return self.set(
            "history-file",
            SetOptionOptions {
                value: Some(file.to_string()),
                ..Default::default()
            },
        );
    }
}

impl SessionOptions {
    /// Gets the `history-limit` option in lines.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `history-limit` is not a decimal integer.
    pub fn history_limit(&self) -> Result<Option<usize>> {
        return self.get("history-limit").and_then(parse_usize);
    }

    /// Sets the `history-limit` option in lines.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `history-limit` or the daemon cannot be reached.
    pub fn set_history_limit(&self, limit: usize) -> Result<()> {
        return self.set(
            "history-limit",
            SetOptionOptions {
                value: Some(limit.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `base-index` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `base-index` is not a decimal integer.
    pub fn base_index(&self) -> Result<Option<usize>> {
        return self.get("base-index").and_then(parse_usize);
    }

    /// Sets the `base-index` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `base-index` or the daemon cannot be reached.
    pub fn set_base_index(&self, index: usize) -> Result<()> {
        return self.set(
            "base-index",
            SetOptionOptions {
                value: Some(index.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `display-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `display-time` is not a decimal integer.
    pub fn display_time(&self) -> Result<Option<usize>> {
        return self.get("display-time").and_then(parse_usize);
    }

    /// Sets the `display-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `display-time` or the daemon cannot be reached.
    pub fn set_display_time(&self, millis: usize) -> Result<()> {
        return self.set(
            "display-time",
            SetOptionOptions {
                value: Some(millis.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `repeat-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `repeat-time` is not a decimal integer.
    pub fn repeat_time(&self) -> Result<Option<usize>> {
        return self.get("repeat-time").and_then(parse_usize);
    }

    /// Sets the `repeat-time` option in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `repeat-time` or the daemon cannot be reached.
    pub fn set_repeat_time(&self, millis: usize) -> Result<()> {
        return self.set(
            "repeat-time",
            SetOptionOptions {
                value: Some(millis.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `status` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `status` is not valid UTF-8.
    pub fn status(&self) -> Result<Option<String>> {
        return self.get("status");
    }

    /// Sets the `status` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `status`.
    pub fn set_status(&self, status: &str) -> Result<()> {
        return self.set(
            "status",
            SetOptionOptions {
                value: Some(status.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `status-interval` option in seconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `status-interval` is not a decimal integer.
    pub fn status_interval(&self) -> Result<Option<usize>> {
        return self.get("status-interval").and_then(parse_usize);
    }

    /// Sets the `status-interval` option in seconds.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `status-interval` or the daemon cannot be reached.
    pub fn set_status_interval(&self, seconds: usize) -> Result<()> {
        return self.set(
            "status-interval",
            SetOptionOptions {
                value: Some(seconds.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `status-left` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `status-left` is not valid UTF-8.
    pub fn status_left(&self) -> Result<Option<String>> {
        return self.get("status-left");
    }

    /// Sets the `status-left` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `status-left`.
    pub fn set_status_left(&self, left: &str) -> Result<()> {
        return self.set(
            "status-left",
            SetOptionOptions {
                value: Some(left.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `status-right` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `status-right` is not valid UTF-8.
    pub fn status_right(&self) -> Result<Option<String>> {
        return self.get("status-right");
    }

    /// Sets the `status-right` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `status-right`.
    pub fn set_status_right(&self, right: &str) -> Result<()> {
        return self.set(
            "status-right",
            SetOptionOptions {
                value: Some(right.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `mouse` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `mouse` is not a recognized boolean.
    pub fn mouse(&self) -> Result<Option<bool>> {
        return self.get("mouse").and_then(parse_bool);
    }

    /// Sets the `mouse` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `mouse` or the daemon cannot be reached.
    pub fn set_mouse(&self, enabled: bool) -> Result<()> {
        return self.set(
            "mouse",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `prefix` key string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `prefix` is not valid UTF-8.
    pub fn prefix(&self) -> Result<Option<String>> {
        return self.get("prefix");
    }

    /// Sets the `prefix` key string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `prefix`.
    pub fn set_prefix(&self, prefix: &str) -> Result<()> {
        return self.set(
            "prefix",
            SetOptionOptions {
                value: Some(prefix.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `set-titles` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `set-titles` is not a recognized boolean.
    pub fn titles(&self) -> Result<Option<bool>> {
        return self.get("set-titles").and_then(parse_bool);
    }

    /// Sets the `set-titles` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `set-titles` or the daemon cannot be reached.
    pub fn set_titles(&self, enabled: bool) -> Result<()> {
        return self.set(
            "set-titles",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `default-command` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `default-command` is not valid UTF-8.
    pub fn default_command(&self) -> Result<Option<String>> {
        return self.get("default-command");
    }

    /// Sets the `default-command` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `default-command`.
    pub fn set_default_command(&self, cmd: &str) -> Result<()> {
        return self.set(
            "default-command",
            SetOptionOptions {
                value: Some(cmd.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `default-shell` path string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `default-shell` is not valid UTF-8.
    pub fn default_shell(&self) -> Result<Option<String>> {
        return self.get("default-shell");
    }

    /// Sets the `default-shell` path string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `default-shell`.
    pub fn set_default_shell(&self, shell: &str) -> Result<()> {
        return self.set(
            "default-shell",
            SetOptionOptions {
                value: Some(shell.to_string()),
                ..Default::default()
            },
        );
    }
}

impl WindowOptions {
    /// Gets the `aggressive-resize` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `aggressive-resize` is not a recognized boolean.
    pub fn aggressive_resize(&self) -> Result<Option<bool>> {
        return self.get("aggressive-resize").and_then(parse_bool);
    }

    /// Sets the `aggressive-resize` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `aggressive-resize` or the daemon cannot be reached.
    pub fn set_aggressive_resize(&self, enabled: bool) -> Result<()> {
        return self.set(
            "aggressive-resize",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `automatic-rename` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `automatic-rename` is not a recognized boolean.
    pub fn automatic_rename(&self) -> Result<Option<bool>> {
        return self.get("automatic-rename").and_then(parse_bool);
    }

    /// Sets the `automatic-rename` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `automatic-rename` or the daemon cannot be reached.
    pub fn set_automatic_rename(&self, enabled: bool) -> Result<()> {
        return self.set(
            "automatic-rename",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `main-pane-width` option in cells.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `main-pane-width` is not a decimal integer.
    pub fn main_pane_width(&self) -> Result<Option<usize>> {
        return self.get("main-pane-width").and_then(parse_usize);
    }

    /// Sets the `main-pane-width` option in cells.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `main-pane-width` or the daemon cannot be reached.
    pub fn set_main_pane_width(&self, width: usize) -> Result<()> {
        return self.set(
            "main-pane-width",
            SetOptionOptions {
                value: Some(width.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `main-pane-height` option in cells.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `main-pane-height` is not a decimal integer.
    pub fn main_pane_height(&self) -> Result<Option<usize>> {
        return self.get("main-pane-height").and_then(parse_usize);
    }

    /// Sets the `main-pane-height` option in cells.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `main-pane-height` or the daemon cannot be reached.
    pub fn set_main_pane_height(&self, height: usize) -> Result<()> {
        return self.set(
            "main-pane-height",
            SetOptionOptions {
                value: Some(height.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `mode-keys` option ("vi" or "emacs").
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `mode-keys` is not valid UTF-8.
    pub fn mode_keys(&self) -> Result<Option<String>> {
        return self.get("mode-keys");
    }

    /// Sets the `mode-keys` option ("vi" or "emacs").
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `mode-keys`.
    pub fn set_mode_keys(&self, keys: &str) -> Result<()> {
        return self.set(
            "mode-keys",
            SetOptionOptions {
                value: Some(keys.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `monitor-activity` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `monitor-activity` is not a recognized boolean.
    pub fn monitor_activity(&self) -> Result<Option<bool>> {
        return self.get("monitor-activity").and_then(parse_bool);
    }

    /// Sets the `monitor-activity` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `monitor-activity` or the daemon cannot be reached.
    pub fn set_monitor_activity(&self, enabled: bool) -> Result<()> {
        return self.set(
            "monitor-activity",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `monitor-bell` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `monitor-bell` is not a recognized boolean.
    pub fn monitor_bell(&self) -> Result<Option<bool>> {
        return self.get("monitor-bell").and_then(parse_bool);
    }

    /// Sets the `monitor-bell` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `monitor-bell` or the daemon cannot be reached.
    pub fn set_monitor_bell(&self, enabled: bool) -> Result<()> {
        return self.set(
            "monitor-bell",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `pane-base-index` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `pane-base-index` is not a decimal integer.
    pub fn pane_base_index(&self) -> Result<Option<usize>> {
        return self.get("pane-base-index").and_then(parse_usize);
    }

    /// Sets the `pane-base-index` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `pane-base-index` or the daemon cannot be reached.
    pub fn set_pane_base_index(&self, index: usize) -> Result<()> {
        return self.set(
            "pane-base-index",
            SetOptionOptions {
                value: Some(index.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `synchronize-panes` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `synchronize-panes` is not a recognized boolean.
    pub fn synchronize_panes(&self) -> Result<Option<bool>> {
        return self.get("synchronize-panes").and_then(parse_bool);
    }

    /// Sets the `synchronize-panes` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `synchronize-panes` or the daemon cannot be reached.
    pub fn set_synchronize_panes(&self, enabled: bool) -> Result<()> {
        return self.set(
            "synchronize-panes",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }
}

impl PaneOptions {
    /// Gets the `allow-rename` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `allow-rename` is not a recognized boolean.
    pub fn allow_rename(&self) -> Result<Option<bool>> {
        return self.get("allow-rename").and_then(parse_bool);
    }

    /// Sets the `allow-rename` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `allow-rename` or the daemon cannot be reached.
    pub fn set_allow_rename(&self, enabled: bool) -> Result<()> {
        return self.set(
            "allow-rename",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `alternate-screen` option.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `alternate-screen` is not a recognized boolean.
    pub fn alternate_screen(&self) -> Result<Option<bool>> {
        return self.get("alternate-screen").and_then(parse_bool);
    }

    /// Sets the `alternate-screen` option.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `alternate-screen` or the daemon cannot be reached.
    pub fn set_alternate_screen(&self, enabled: bool) -> Result<()> {
        return self.set(
            "alternate-screen",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `pane-border-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `pane-border-style` is not valid UTF-8.
    pub fn pane_border_style(&self) -> Result<Option<String>> {
        return self.get("pane-border-style");
    }

    /// Sets the `pane-border-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `pane-border-style`.
    pub fn set_pane_border_style(&self, style: &str) -> Result<()> {
        return self.set(
            "pane-border-style",
            SetOptionOptions {
                value: Some(style.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `pane-active-border-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `pane-active-border-style` is not valid UTF-8.
    pub fn pane_active_border_style(&self) -> Result<Option<String>> {
        return self.get("pane-active-border-style");
    }

    /// Sets the `pane-active-border-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `pane-active-border-style`.
    pub fn set_pane_active_border_style(&self, style: &str) -> Result<()> {
        return self.set(
            "pane-active-border-style",
            SetOptionOptions {
                value: Some(style.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `window-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `window-style` is not valid UTF-8.
    pub fn window_style(&self) -> Result<Option<String>> {
        return self.get("window-style");
    }

    /// Sets the `window-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `window-style`.
    pub fn set_window_style(&self, style: &str) -> Result<()> {
        return self.set(
            "window-style",
            SetOptionOptions {
                value: Some(style.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `window-active-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `window-active-style` is not valid UTF-8.
    pub fn window_active_style(&self) -> Result<Option<String>> {
        return self.get("window-active-style");
    }

    /// Sets the `window-active-style` string.
    ///
    /// # Errors
    ///
    /// Returns an error if the value contains NUL or tmux rejects `window-active-style`.
    pub fn set_window_active_style(&self, style: &str) -> Result<()> {
        return self.set(
            "window-active-style",
            SetOptionOptions {
                value: Some(style.to_string()),
                ..Default::default()
            },
        );
    }

    /// Gets the `synchronize-panes` option for this pane.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux query fails or `synchronize-panes` is not a recognized boolean.
    pub fn synchronize_panes(&self) -> Result<Option<bool>> {
        return self.get("synchronize-panes").and_then(parse_bool);
    }

    /// Sets the `synchronize-panes` option for this pane.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `synchronize-panes` or the daemon cannot be reached.
    pub fn set_synchronize_panes(&self, enabled: bool) -> Result<()> {
        return self.set(
            "synchronize-panes",
            SetOptionOptions {
                value: Some(bool_str(enabled).to_string()),
                ..Default::default()
            },
        );
    }
}
