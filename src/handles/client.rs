//! Attached client terminal handle and UI presentation operations.

use crate::clients::{
    DisplayPanesOptions, Menu, MenuOptions, MessageOptions, PopupOptions, PromptOptions,
    RefreshOptions, menu_args, popup_args, prompt_args,
};
use crate::control::PaneOutputAction;
use crate::error::{Error, ObjectKind, Result};
use crate::guard::{GuardSet, format_bytes};
use crate::handles::inner::Handle;
use crate::handles::{ClientName, SessionId};
use crate::query::QueryOptions;
use crate::records::ClientInfo;
use crate::server::Server;
use crate::wire::{literal_time_format, valid_string};
use std::time::Instant;

/// An opaque handle to an attached client terminal.
#[derive(Debug, Clone)]
pub struct Client {
    handle: Handle,
    name: ClientName,
}

impl Client {
    /// Constructs a client handle from a client terminal identifier and server.
    ///
    /// # Errors
    ///
    /// Fails if listing clients fails or yields malformed records, or if the named client is
    /// absent or changes identity.
    pub fn from_name(server: Server, name: ClientName) -> Result<Self> {
        let clients = server.clients()?;
        let info = clients
            .into_iter()
            .find(|c| return c.name == name)
            .ok_or_else(|| return Error::NotFound(name.as_str().to_string()))?;
        return info.handle(server);
    }

    /// Wraps an already verified handle for another object on the same daemon.
    pub(crate) const fn from_handle(handle: Handle, name: ClientName) -> Self {
        return Self { handle, name };
    }

    pub(crate) fn batch_guards(&self, server: &Server) -> Result<GuardSet> {
        if !self.handle.same_origin(server) {
            return Err(Error::ServerChanged);
        }
        return Ok(self.handle.guards());
    }

    /// Returns the client terminal identifier (e.g. `"/dev/pts/1"`).
    #[must_use]
    pub fn name(&self) -> &ClientName {
        return &self.name;
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Evaluates an explicit tmux format expression in this client's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed client or daemon, a failed tmux query,
    /// or malformed format output.
    pub fn format(&self, expr: &str) -> Result<Vec<u8>> {
        return self
            .handle
            .format(self.name.as_str(), ObjectKind::Client, expr);
    }

    /// Evaluates multiple explicit tmux format expressions in this client's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed client or daemon, a failed tmux query,
    /// or malformed format output.
    pub fn format_multi(&self, exprs: &[&str]) -> Result<Vec<Vec<u8>>> {
        return self
            .handle
            .format_multi(self.name.as_str(), ObjectKind::Client, exprs);
    }

    /// Queries the server for current point-in-time metadata of this client.
    ///
    /// # Errors
    ///
    /// Fails if the client is absent, listing clients fails, or the returned client records are
    /// malformed.
    pub fn info(&self) -> Result<ClientInfo> {
        return self.info_with(&QueryOptions::default());
    }

    /// Queries the server for metadata of this client with custom query options.
    ///
    /// # Errors
    ///
    /// Fails for invalid query options, a failed client query, malformed records, or an absent
    /// client.
    pub fn info_with(&self, opts: &QueryOptions) -> Result<ClientInfo> {
        let mut opts = opts.clone();
        let filter = format!(
            "#{{==:#{{client_name}},{}}}",
            format_bytes(self.name.as_str())
        );
        opts.filter = Some(filter);
        let clients = self.handle.bound_server().clients_with(&opts)?;
        return clients
            .into_iter()
            .next()
            .ok_or_else(|| return Error::NotFound(self.name.as_str().to_string()));
    }

    /// Detaches this client from its active session via `detach-client`.
    ///
    /// # Errors
    ///
    /// Fails if the client or daemon changed, or tmux rejects `detach-client`.
    pub fn detach(&self) -> Result<()> {
        self.handle
            .act("detach-client", &["-t", self.name.as_str()])?;
        return Ok(());
    }

    /// Switches this client to display a different session via `switch-client`.
    ///
    /// # Errors
    ///
    /// Fails if the client or daemon changed, or tmux rejects the target session in
    /// `switch-client`.
    pub fn switch(&self, target_session: &SessionId) -> Result<()> {
        self.handle.act(
            "switch-client",
            &["-c", self.name.as_str(), "-t", target_session.as_str()],
        )?;
        return Ok(());
    }

    /// Refreshes the client terminal via `refresh-client`.
    ///
    /// # Errors
    ///
    /// Fails if the client or daemon changed, or tmux rejects `refresh-client`.
    pub fn refresh(&self, opts: RefreshOptions) -> Result<()> {
        for flag in &opts.flags {
            if flag.is_empty() || !valid_string(flag) || flag.contains(',') {
                return Err(Error::InvalidArgument(
                    "invalid refresh client flag".to_string(),
                ));
            }
        }

        for setting in &opts.pane_actions {
            if !setting
                .pane
                .same_origin(self.handle.server(), self.handle.origin())
            {
                return Err(Error::ServerChanged);
            }
        }
        if self
            .handle
            .server()
            .refresh_client(&self.name, &opts)?
            .is_some()
        {
            return Ok(());
        }
        let mut args = vec!["-t".to_string(), self.name.as_str().to_string()];
        if opts.status {
            args.push("-S".to_string());
        }
        if opts.cursor {
            args.push("-c".to_string());
        }
        if opts.clipboard {
            args.push("-l".to_string());
        }
        if let Some(d) = opts.scroll_down {
            args.push("-D".to_string());
            args.push(d.to_string());
        }
        if let Some(u) = opts.scroll_up {
            args.push("-U".to_string());
            args.push(u.to_string());
        }
        if let Some(l) = opts.scroll_left {
            args.push("-L".to_string());
            args.push(l.to_string());
        }
        if let Some(r) = opts.scroll_right {
            args.push("-R".to_string());
            args.push(r.to_string());
        }
        if !opts.flags.is_empty() {
            args.push("-f".to_string());
            args.push(opts.flags.join(","));
        }

        for setting in &opts.pane_actions {
            let action = match setting.action {
                PaneOutputAction::On => "on",
                PaneOutputAction::Off => "off",
                PaneOutputAction::Pause => "pause",
                PaneOutputAction::Continue => "continue",
            };

            args.push("-A".to_string());
            args.push(format!("{}:{action}", setting.pane.id()));
        }

        if let Some(size) = opts.size {
            args.push("-C".to_string());
            args.push(format!("{}x{}", size.width, size.height));
        }

        self.handle.act("refresh-client", &args)?;
        return Ok(());
    }

    /// Displays an interactive menu on this client via `display-menu`.
    ///
    /// # Errors
    ///
    /// Returns an error if the menu is invalid, the bound client changed,
    /// tmux rejects it, or the caller's deadline expires.
    pub fn menu(&self, menu: &Menu, opts: MenuOptions, deadline: Instant) -> Result<()> {
        let mut args = vec!["-c".to_string(), self.name.as_str().to_string()];
        args.extend(menu_args(menu, &opts)?);
        self.handle
            .act_until("display-menu", &args, deadline, false)?;
        return Ok(());
    }

    /// Displays a popup window on this client via `display-popup`.
    ///
    /// # Errors
    ///
    /// Returns an error if the client is in control mode, the options are invalid, the bound
    /// client changed, tmux rejects it, or the caller's deadline expires. An early dismissal succeeds.
    pub fn popup(&self, mut opts: PopupOptions, deadline: Instant) -> Result<()> {
        if self.info()?.control {
            return Err(Error::TransportUnsupported(
                "popups require an interactive client".to_string(),
            ));
        }
        opts.dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let args = vec!["-c".to_string(), self.name.as_str().to_string()];
        self.handle.act_values(
            "display-popup",
            &args,
            popup_args(&opts)?,
            Some(deadline),
            true,
        )?;
        return Ok(());
    }

    /// Closes any currently active popup on this client.
    ///
    /// # Errors
    ///
    /// Fails if the client or daemon changed, or tmux rejects `display-popup -C`.
    pub fn close_popup(&self) -> Result<()> {
        self.handle
            .act("display-popup", &["-C", "-c", self.name.as_str()])?;
        return Ok(());
    }

    /// Shows a prompt on this client terminal via `command-prompt -b`.
    ///
    /// Returns once the prompt is displayed; the template runs when the user submits it.
    ///
    /// # Errors
    ///
    /// Fails for invalid prompt arguments, a changed client or daemon, or a rejected
    /// `command-prompt`.
    pub fn prompt(&self, prompt_text: &str, opts: PromptOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.name.as_str().to_string()];
        args.extend(prompt_args(prompt_text, &opts)?);
        self.handle.act("command-prompt", &args)?;
        return Ok(());
    }

    /// Displays pane index indicators on this client via `display-panes`.
    ///
    /// # Errors
    ///
    /// Fails if the client or daemon changed, or tmux rejects `display-panes`.
    pub fn display_panes(&self, opts: DisplayPanesOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.name.as_str().to_string()];
        if opts.ignore_keys {
            args.push("-N".to_string());
        }
        if let Some(d) = opts.duration_ms {
            args.push("-d".to_string());
            args.push(d.to_string());
        }
        if let Some(tmpl) = &opts.template {
            args.push(tmpl.clone());
        }

        self.handle.act("display-panes", &args)?;
        return Ok(());
    }

    /// Displays a message on this client's status line via `display-message`.
    ///
    /// # Errors
    ///
    /// Fails if the message contains NUL, the client or daemon changed, or tmux rejects
    /// `display-message`.
    pub fn message(&self, text: &str) -> Result<()> {
        return self.message_with(text, MessageOptions::default());
    }

    /// Displays a message on this client's status line with explicit options via `display-message`.
    ///
    /// # Errors
    ///
    /// Fails if the message contains NUL, the client or daemon changed, or tmux rejects
    /// `display-message`.
    pub fn message_with(&self, text: &str, opts: MessageOptions) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("message contains NUL".to_string()));
        }

        let mut args = vec!["-c".to_string(), self.name.as_str().to_string()];
        if let Some(duration) = opts.duration
            && !duration.is_zero()
        {
            let millis = duration.as_nanos().div_ceil(1_000_000);

            args.push("-d".to_string());
            args.push(millis.to_string());
        }
        args.push("--".to_string());
        args.push(literal_time_format(text));

        self.handle.act("display-message", &args)?;
        return Ok(());
    }
}
