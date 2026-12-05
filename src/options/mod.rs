//! Scoped tmux configuration options (`ServerOptions`, `SessionOptions`, `WindowOptions`, `PaneOptions`).

mod accessors;

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::{parse_words, valid_string};

/// Scope target for configuration options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Server-wide options (`-s` flag).
    Server,
    /// Default global session options (`-g` flag).
    GlobalSession,
    /// Session-specific options.
    Session,
    /// Default global window options (`-g -w` flags).
    GlobalWindow,
    /// Window-specific options (`-w` flag).
    Window,
    /// Pane-specific options (`-p` flag).
    Pane,
}

/// An element in a tmux array option (e.g. `terminal-features`, `status-format`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayEntry {
    /// Zero-based slot index in the array.
    pub index: usize,
    /// Value stored at this index.
    pub value: String,
}

/// A single modification step for an array option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayUpdate {
    /// Target slot index.
    pub index: usize,
    /// New value to assign, or `None` to unset.
    pub value: Option<String>,
}

/// Options for setting a scalar option via `set-option`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetOptionOptions {
    /// Optional value to assign. If `None`, toggles flag options or restores default.
    pub value: Option<String>,
    /// Appends the value to the current setting (`-a` flag).
    pub append: bool,
    /// Expands tmux format sequences in the value (`-F` flag).
    pub expand_format: bool,
    /// Sets only if not already set in this scope (`-o` flag).
    pub only_if_unset: bool,
}

/// A single option entry returned by listing options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionEntry {
    /// Raw option name (e.g. "base-index", `status-format[0]`, "@my-opt").
    pub name: String,
    /// Value string if set.
    pub value: Option<String>,
    /// Whether the option was inherited from a parent scope (`-A` flag).
    pub inherited: bool,
}

/// Options for listing configuration options via `show-options`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListOptionOptions {
    /// Include inherited options from parent scopes (`-A` flag).
    pub inherited: bool,
    /// Include hook definitions in the listing (`-H` flag).
    pub hooks: bool,
}

// tmux quotes string values in listings. Hook entries hold command text with several
// words, which stays as tmux printed it.
fn decode_option_value(value: &str) -> String {
    return match parse_words(value) {
        Ok(mut words) if words.len() == 1 => words.remove(0),
        _ => value.to_string(),
    };
}

#[derive(Debug, Clone)]
struct OptionTarget {
    server: Server,
    scope: Scope,
    target_id: Option<String>,
}

impl OptionTarget {
    fn scope_args(&self) -> Vec<String> {
        let mut args = Vec::new();

        match self.scope {
            Scope::Server => args.push("-s".to_string()),
            Scope::GlobalSession => args.push("-g".to_string()),
            Scope::Session => {
                if let Some(t) = &self.target_id {
                    args.push("-t".to_string());
                    args.push(t.clone());
                }
            }
            Scope::GlobalWindow => {
                args.push("-g".to_string());
                args.push("-w".to_string());
            }
            Scope::Window => {
                args.push("-w".to_string());
                if let Some(t) = &self.target_id {
                    args.push("-t".to_string());
                    args.push(t.clone());
                }
            }
            Scope::Pane => {
                args.push("-p".to_string());
                if let Some(t) = &self.target_id {
                    args.push("-t".to_string());
                    args.push(t.clone());
                }
            }
        }
        return args;
    }

    fn get(&self, name: &str) -> Result<Option<String>> {
        if !valid_string(name) || name.is_empty() {
            return Err(Error::InvalidArgument("invalid option name".to_string()));
        }

        let mut args = self.scope_args();

        if self.scope != Scope::Server
            && self.scope != Scope::GlobalSession
            && self.scope != Scope::GlobalWindow
        {
            args.push("-A".to_string());
        }
        args.push("-v".to_string());
        args.push(name.to_string());

        let cmd = Command::with_args("show-options", &args)?;
        let res = self.server.run_typed(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0)
            && String::from_utf8_lossy(&res.stderr).trim() == format!("invalid option: {name}")
        {
            return Ok(None);
        }
        res.check_success(cmd.name())?;

        let out = res.stdout_string()?;
        let stripped = out.strip_suffix('\n').unwrap_or(&out);
        let stripped = stripped.strip_suffix('\r').unwrap_or(stripped);
        return Ok(Some(stripped.to_string()));
    }

    fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        if !valid_string(name) || name.is_empty() {
            return Err(Error::InvalidArgument("invalid option name".to_string()));
        }

        let mut args = self.scope_args();

        if opts.append {
            args.push("-a".to_string());
        }
        if opts.expand_format {
            args.push("-F".to_string());
        }
        if opts.only_if_unset {
            args.push("-o".to_string());
        }
        args.push(name.to_string());

        if let Some(v) = opts.value {
            if !valid_string(&v) {
                return Err(Error::InvalidArgument("value contains NUL".to_string()));
            }
            args.push(v);
        }

        let cmd = Command::with_args("set-option", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    fn unset(&self, name: &str, cascade: bool) -> Result<()> {
        if !valid_string(name) || name.is_empty() {
            return Err(Error::InvalidArgument("invalid option name".to_string()));
        }

        let mut args = self.scope_args();
        args.push("-u".to_string());

        if cascade {
            args.push("-U".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::with_args("set-option", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        if !valid_string(name) || name.is_empty() || name.starts_with('-') {
            return Err(Error::InvalidArgument("invalid option name".to_string()));
        }

        let mut args = self.scope_args();
        args.push("-A".to_string());
        args.push("--".to_string());
        args.push(name.to_string());

        let cmd = Command::with_args("show-options", &args)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let out = res.stdout_string()?;

        let mut entries = Vec::new();

        for line in out.lines().filter(|line| return !line.is_empty()) {
            let (key, value) = line
                .split_once(' ')
                .ok_or_else(|| return Error::Protocol(format!("malformed array line: {line:?}")))?;
            let key = key.strip_suffix('*').unwrap_or(key);
            let index = key
                .strip_prefix(name)
                .and_then(|rest| return rest.strip_prefix('['))
                .and_then(|rest| return rest.strip_suffix(']'))
                .ok_or_else(|| {
                    return Error::InvalidArgument(format!("not an array option: {name}"));
                })?
                .parse::<usize>()
                .map_err(|source| {
                    return Error::protocol_source(format!("invalid array index: {key:?}"), source);
                })?;
            let mut words = parse_words(value)?;
            if words.len() != 1 {
                return Err(Error::Protocol(format!("malformed array value: {value:?}")));
            }
            entries.push(ArrayEntry {
                index,
                value: words.remove(0),
            });
        }

        return Ok(entries);
    }

    fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<()> {
        for update in updates {
            let indexed_name = format!("{}[{}]", name, update.index);
            if let Some(val) = &update.value {
                self.set(
                    &indexed_name,
                    SetOptionOptions {
                        value: Some(val.clone()),
                        ..Default::default()
                    },
                )?;
            } else {
                self.unset(&indexed_name, false)?;
            }
        }
        return Ok(());
    }

    fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        let mut args = self.scope_args();

        if opts.inherited {
            args.push("-A".to_string());
        }
        if opts.hooks {
            args.push("-H".to_string());
        }

        let cmd = Command::with_args("show-options", &args)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let out = res.stdout_string()?;

        let mut entries = Vec::new();

        for line in out.lines().filter(|line| return !line.is_empty()) {
            let (raw_name, value) = match line.split_once(' ') {
                Some((name, value)) => (name, Some(decode_option_value(value))),
                None => (line, None),
            };
            let (name, inherited) = raw_name
                .strip_suffix('*')
                .map_or((raw_name, false), |name| return (name, true));
            entries.push(OptionEntry {
                name: name.to_string(),
                value,
                inherited,
            });
        }

        return Ok(entries);
    }
}

/// Configuration options accessor for server-wide settings (`set-option -s`).
#[derive(Debug, Clone)]
pub struct ServerOptions {
    target: OptionTarget,
}

impl ServerOptions {
    #[must_use]
    pub(crate) fn new(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Server,
                target_id: None,
            },
        };
    }

    /// Gets a server option value by name.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        return self.target.get(name);
    }

    /// Sets a server option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the value contains
    /// NUL, or tmux rejects the setting.
    pub fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        return self.target.set(name, opts);
    }

    /// Unsets a server option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, or tmux rejects the
    /// unset command.
    pub fn unset(&self, name: &str) -> Result<()> {
        return self.target.unset(name, false);
    }

    /// Reads an array option.
    ///
    /// # Errors
    /// Returns an error if the name is empty, starts with `-`, or contains NUL; if tmux
    /// rejects the query; or if its output has invalid UTF-8 or malformed array entries.
    pub fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        return self.target.array(name);
    }

    /// Updates slots in an array option.
    ///
    /// # Errors
    /// Returns an error if setting or unsetting any indexed slot fails (for example, for a
    /// name or value containing NUL or a tmux command failure).
    pub fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<()> {
        return self.target.update_array(name, updates);
    }

    /// Lists all server options.
    ///
    /// # Errors
    /// Returns an error if tmux rejects the query or its output is not valid UTF-8.
    pub fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        return self.target.list(opts);
    }

    /// Gets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn user(&self, name: &str) -> Result<Option<String>> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.get(&opt_name);
    }

    /// Sets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name or value contains NUL, or tmux
    /// rejects the setting.
    pub fn set_user(&self, name: &str, value: &str) -> Result<()> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.set(
            &opt_name,
            SetOptionOptions {
                value: Some(value.to_string()),
                ..Default::default()
            },
        );
    }
}

/// Configuration options accessor for session settings.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    target: OptionTarget,
}

impl SessionOptions {
    #[must_use]
    pub(crate) fn global(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::GlobalSession,
                target_id: None,
            },
        };
    }

    #[must_use]
    pub(crate) fn session(server: Server, session_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Session,
                target_id: Some(session_id),
            },
        };
    }

    /// Gets a session option value by name.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        return self.target.get(name);
    }

    /// Sets a session option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the value contains
    /// NUL, or tmux rejects the setting.
    pub fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        return self.target.set(name, opts);
    }

    /// Unsets a session option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, or tmux rejects the
    /// unset command.
    pub fn unset(&self, name: &str) -> Result<()> {
        return self.target.unset(name, false);
    }

    /// Reads an array option.
    ///
    /// # Errors
    /// Returns an error if the name is empty, starts with `-`, or contains NUL; if tmux
    /// rejects the query; or if its output has invalid UTF-8 or malformed array entries.
    pub fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        return self.target.array(name);
    }

    /// Updates slots in an array option.
    ///
    /// # Errors
    /// Returns an error if setting or unsetting any indexed slot fails (for example, for a
    /// name or value containing NUL or a tmux command failure).
    pub fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<()> {
        return self.target.update_array(name, updates);
    }

    /// Lists session options.
    ///
    /// # Errors
    /// Returns an error if tmux rejects the query or its output is not valid UTF-8.
    pub fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        return self.target.list(opts);
    }

    /// Gets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn user(&self, name: &str) -> Result<Option<String>> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.get(&opt_name);
    }

    /// Sets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name or value contains NUL, or tmux
    /// rejects the setting.
    pub fn set_user(&self, name: &str, value: &str) -> Result<()> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.set(
            &opt_name,
            SetOptionOptions {
                value: Some(value.to_string()),
                ..Default::default()
            },
        );
    }
}

/// Configuration options accessor for window settings.
#[derive(Debug, Clone)]
pub struct WindowOptions {
    target: OptionTarget,
}

impl WindowOptions {
    #[must_use]
    pub(crate) fn global(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::GlobalWindow,
                target_id: None,
            },
        };
    }

    #[must_use]
    pub(crate) fn window(server: Server, window_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Window,
                target_id: Some(window_id),
            },
        };
    }

    /// Gets a window option value by name.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        return self.target.get(name);
    }

    /// Sets a window option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the value contains
    /// NUL, or tmux rejects the setting.
    pub fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        return self.target.set(name, opts);
    }

    /// Unsets a window option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, or tmux rejects the
    /// unset command.
    pub fn unset(&self, name: &str, cascade: bool) -> Result<()> {
        return self.target.unset(name, cascade);
    }

    /// Reads an array option.
    ///
    /// # Errors
    /// Returns an error if the name is empty, starts with `-`, or contains NUL; if tmux
    /// rejects the query; or if its output has invalid UTF-8 or malformed array entries.
    pub fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        return self.target.array(name);
    }

    /// Updates slots in an array option.
    ///
    /// # Errors
    /// Returns an error if setting or unsetting any indexed slot fails (for example, for a
    /// name or value containing NUL or a tmux command failure).
    pub fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<()> {
        return self.target.update_array(name, updates);
    }

    /// Lists window options.
    ///
    /// # Errors
    /// Returns an error if tmux rejects the query or its output is not valid UTF-8.
    pub fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        return self.target.list(opts);
    }

    /// Gets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn user(&self, name: &str) -> Result<Option<String>> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.get(&opt_name);
    }

    /// Sets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name or value contains NUL, or tmux
    /// rejects the setting.
    pub fn set_user(&self, name: &str, value: &str) -> Result<()> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.set(
            &opt_name,
            SetOptionOptions {
                value: Some(value.to_string()),
                ..Default::default()
            },
        );
    }
}

/// Configuration options accessor for pane settings (`set-option -p`).
#[derive(Debug, Clone)]
pub struct PaneOptions {
    target: OptionTarget,
}

impl PaneOptions {
    #[must_use]
    pub(crate) fn new(server: Server, pane_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Pane,
                target_id: Some(pane_id),
            },
        };
    }

    /// Gets a pane option value by name.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        return self.target.get(name);
    }

    /// Sets a pane option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, the value contains
    /// NUL, or tmux rejects the setting.
    pub fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        return self.target.set(name, opts);
    }

    /// Unsets a pane option.
    ///
    /// # Errors
    /// Returns an error if the option name is empty or contains NUL, or tmux rejects the
    /// unset command.
    pub fn unset(&self, name: &str) -> Result<()> {
        return self.target.unset(name, false);
    }

    /// Reads an array option.
    ///
    /// # Errors
    /// Returns an error if the name is empty, starts with `-`, or contains NUL; if tmux
    /// rejects the query; or if its output has invalid UTF-8 or malformed array entries.
    pub fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        return self.target.array(name);
    }

    /// Updates slots in an array option.
    ///
    /// # Errors
    /// Returns an error if setting or unsetting any indexed slot fails (for example, for a
    /// name or value containing NUL or a tmux command failure).
    pub fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<()> {
        return self.target.update_array(name, updates);
    }

    /// Lists pane options.
    ///
    /// # Errors
    /// Returns an error if tmux rejects the query or its output is not valid UTF-8.
    pub fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        return self.target.list(opts);
    }

    /// Gets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name contains NUL, the tmux query fails,
    /// or its output is not valid UTF-8.
    pub fn user(&self, name: &str) -> Result<Option<String>> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.get(&opt_name);
    }

    /// Sets a custom `@user` option.
    ///
    /// # Errors
    /// Returns an error if the derived `@` option name or value contains NUL, or tmux
    /// rejects the setting.
    pub fn set_user(&self, name: &str, value: &str) -> Result<()> {
        let opt_name = if name.starts_with('@') {
            name.to_string()
        } else {
            format!("@{name}")
        };
        return self.set(
            &opt_name,
            SetOptionOptions {
                value: Some(value.to_string()),
                ..Default::default()
            },
        );
    }
}

impl Server {
    /// Returns an accessor for server-wide configuration options (`set-option -s`).
    #[must_use]
    pub fn options(&self) -> ServerOptions {
        return ServerOptions::new(self.clone());
    }

    /// Returns an accessor for default session options inherited by newly created sessions (`set-option -g`).
    #[must_use]
    pub fn global_session_options(&self) -> SessionOptions {
        return SessionOptions::global(self.clone());
    }

    /// Returns an accessor for default window options inherited by newly created windows (`set-option -g -w`).
    #[must_use]
    pub fn global_window_options(&self) -> WindowOptions {
        return WindowOptions::global(self.clone());
    }
}
