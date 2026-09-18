//! Attached client terminal handle and UI presentation operations.

use crate::clients::{
    DisplayPanesOptions, Menu, MenuOptions, PopupOptions, PromptOptions, RefreshOptions,
};
use crate::create::build_program_args;
use crate::error::{Error, ObjectKind, Result};
use crate::handles::inner::Handle;
use crate::handles::{ClientName, SessionID};
use crate::server::{Server, ServerIdentity};
use crate::wire::valid_string;

/// An opaque handle to an attached client terminal.
#[derive(Debug, Clone)]
pub struct Client {
    handle: Handle,
    name: ClientName,
}

impl Client {
    /// Constructs a client handle from a client terminal identifier and server.
    #[must_use]
    pub fn from_name(server: Server, name: ClientName) -> Self {
        let origin = server.probe().map_or(
            ServerIdentity {
                pid: 0,
                start_time: 0,
                socket_path: String::new(),
                version: String::new(),
            },
            |info| return info.identity,
        );
        return Self {
            handle: Handle::new(server, origin, name.as_str(), ObjectKind::Client),
            name,
        };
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

    /// Detaches this client from its active session via `detach-client`.
    pub fn detach(&self) -> Result<()> {
        self.handle
            .act("detach-client", &["-t", self.name.as_str()])?;
        return Ok(());
    }

    /// Switches this client to display a different session via `switch-client`.
    pub fn switch(&self, target_session: &SessionID) -> Result<()> {
        self.handle.act(
            "switch-client",
            &["-c", self.name.as_str(), "-t", target_session.as_str()],
        )?;
        return Ok(());
    }

    /// Refreshes the client terminal via `refresh-client`.
    pub fn refresh(&self, opts: RefreshOptions) -> Result<()> {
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
        if let Some(size) = opts.size {
            args.push("-C".to_string());
            args.push(format!("{}x{}", size.width, size.height));
        }

        self.handle.act("refresh-client", &args)?;
        return Ok(());
    }

    /// Displays an interactive menu on this client via `display-menu`.
    pub fn menu(&self, menu: &Menu, opts: MenuOptions) -> Result<()> {
        let mut args = vec![
            "-c".to_string(),
            self.name.as_str().to_string(),
            "-T".to_string(),
            menu.title.clone(),
        ];

        if opts.mouse {
            args.push("-M".to_string());
        }
        if opts.require_click {
            args.push("-O".to_string());
        }
        if let Some(x) = &opts.x {
            args.push("-x".to_string());
            args.push(x.clone());
        }
        if let Some(y) = &opts.y {
            args.push("-y".to_string());
            args.push(y.clone());
        }
        if let Some(s) = &opts.style {
            args.push("-s".to_string());
            args.push(s.clone());
        }
        if let Some(bs) = &opts.border_style {
            args.push("-S".to_string());
            args.push(bs.clone());
        }
        if let Some(bl) = &opts.border_lines {
            args.push("-b".to_string());
            args.push(bl.clone());
        }

        for item in &menu.items {
            if item.is_separator() {
                args.push(String::new());
            } else {
                args.push(item.name.clone());
                args.push(
                    item.key
                        .as_ref()
                        .map(|k| return k.to_string())
                        .unwrap_or_default(),
                );
                args.push(item.command.clone().unwrap_or_default());
            }
        }

        self.handle.act("display-menu", &args)?;
        return Ok(());
    }

    /// Displays a popup window on this client via `display-popup`.
    pub fn popup(&self, opts: PopupOptions) -> Result<()> {
        let mut args = vec!["-c".to_string(), self.name.as_str().to_string()];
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
        if let Some(w) = &opts.width {
            args.push("-w".to_string());
            args.push(w.clone());
        }
        if let Some(h) = &opts.height {
            args.push("-h".to_string());
            args.push(h.clone());
        }
        if let Some(x) = &opts.x {
            args.push("-x".to_string());
            args.push(x.clone());
        }
        if let Some(y) = &opts.y {
            args.push("-y".to_string());
            args.push(y.clone());
        }
        if let Some(s) = &opts.style {
            args.push("-s".to_string());
            args.push(s.clone());
        }
        if let Some(bs) = &opts.border_style {
            args.push("-S".to_string());
            args.push(bs.clone());
        }
        if let Some(bl) = &opts.border_lines {
            args.push("-b".to_string());
            args.push(bl.clone());
        }
        if let Some(t) = &opts.title {
            args.push("-T".to_string());
            args.push(t.clone());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            None,
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        self.handle.act("display-popup", &args)?;
        return Ok(());
    }

    /// Closes any currently active popup on this client.
    pub fn close_popup(&self) -> Result<()> {
        self.handle
            .act("display-popup", &["-C", "-c", self.name.as_str()])?;
        return Ok(());
    }

    /// Prompts the user on this client terminal via `command-prompt`.
    pub fn prompt(&self, prompt_text: &str, opts: PromptOptions) -> Result<()> {
        if !valid_string(prompt_text) {
            return Err(Error::InvalidArgument("prompt contains NUL".to_string()));
        }

        let mut args = vec![
            "-c".to_string(),
            self.name.as_str().to_string(),
            "-p".to_string(),
            prompt_text.to_string(),
        ];
        if opts.single_char {
            args.push("-1".to_string());
        }
        if opts.numeric {
            args.push("-N".to_string());
        }
        if let Some(def) = &opts.default_text {
            args.push("-I".to_string());
            args.push(def.clone());
        }
        if let Some(tmpl) = &opts.template {
            args.push(tmpl.clone());
        }

        self.handle.act("command-prompt", &args)?;
        return Ok(());
    }

    /// Displays pane index indicators on this client via `display-panes`.
    pub fn display_panes(&self, opts: DisplayPanesOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.name.as_str().to_string()];
        if opts.background {
            args.push("-b".to_string());
        }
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
    pub fn message(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("message contains NUL".to_string()));
        }

        self.handle
            .act("display-message", &["-c", self.name.as_str(), text])?;
        return Ok(());
    }
}
