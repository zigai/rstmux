//! Pane handle operations, terminal interaction, scrolling, and splits.

use crate::buffers::PasteOptions;
use crate::clients::{Menu, MenuOptions, PopupOptions};
use crate::command::{Command, CommandSequence, RunOptions, StartPolicy};
use crate::create::{Direction, RespawnOptions, SplitOptions, SplitSize, build_program_args};
use crate::error::{Error, ObjectKind, Result};
use crate::handles::inner::Handle;
use crate::handles::{PaneID, SessionID, WindowID, WindowLink};
use crate::hooks::HookScope;
use crate::input::{CaptureOptions, CopyAction, CopyModeOptions, Key, SendKeysOptions};
use crate::layout::ResizeDirection;
use crate::operations::{BreakPaneOptions, JoinOptions, PipeOptions};
use crate::options::PaneOptions;
use crate::server::{Server, ServerIdentity};
use crate::wire::valid_string;

/// An opaque handle to a tmux pane inside a window.
#[derive(Debug, Clone)]
pub struct Pane {
    handle: Handle,
    id: PaneID,
}

impl Pane {
    /// Constructs a pane handle from a canonical pane ID and server.
    #[must_use]
    pub fn from_id(server: Server, id: PaneID) -> Self {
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
            handle: Handle::new(server, origin, id.as_str(), ObjectKind::Pane),
            id,
        };
    }

    /// Returns the pane's canonical identifier (e.g. `"%0"`).
    #[must_use]
    pub fn id(&self) -> &PaneID {
        return &self.id;
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Splits this pane into two panes via `split-window`.
    pub fn split(&self, opts: SplitOptions) -> Result<Self> {
        let mut args = vec![
            "-t".to_string(),
            self.id.as_str().to_string(),
            "-P".to_string(),
            "-F".to_string(),
            "#{pane_id}".to_string(),
        ];

        match opts.direction {
            Direction::Horizontal => args.push("-h".to_string()),
            Direction::Vertical => args.push("-v".to_string()),
        }

        if let Some(size) = opts.size {
            match size {
                SplitSize::Cells(c) => {
                    args.push("-l".to_string());
                    args.push(c.to_string());
                }
                SplitSize::Percent(p) => {
                    args.push("-l".to_string());
                    args.push(format!("{p}%"));
                }
            }
        }

        if opts.before {
            args.push("-b".to_string());
        }
        if opts.full_span {
            args.push("-f".to_string());
        }
        if !opts.select {
            args.push("-d".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        let res = self.handle.act("split-window", &args)?;
        let out = res.stdout_string()?;
        let new_pane_id = PaneID::new(out.trim())?;

        return Ok(Self::from_id(self.handle.server().clone(), new_pane_id));
    }

    /// Destroys this pane via `kill-pane`.
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Breaks this pane out of its window into a new window via `break-pane`.
    pub fn break_out(&self, opts: BreakPaneOptions) -> Result<WindowLink> {
        let mut args = vec![
            "-s".to_string(),
            self.id.as_str().to_string(),
            "-P".to_string(),
            "-F".to_string(),
            "#{session_id}:#{window_id}:#{window_index}".to_string(),
        ];

        if let Some(dst) = &opts.dst_window {
            args.push("-t".to_string());
            args.push(dst.clone());
        }
        if let Some(name) = &opts.name {
            if !valid_string(name) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".to_string());
            args.push(name.clone());
        }
        if opts.before {
            args.push("-b".to_string());
        }
        if opts.after {
            args.push("-a".to_string());
        }
        if opts.detached {
            args.push("-d".to_string());
        }

        let res = self.handle.act("break-pane", &args)?;
        let out = res.stdout_string()?;
        let parts: Vec<&str> = out.trim().split(':').collect();

        let s_id_str = parts.first().ok_or_else(|| {
            return Error::Protocol("missing session_id in break-pane output".to_string());
        })?;
        let w_id_str = parts.get(1).ok_or_else(|| {
            return Error::Protocol("missing window_id in break-pane output".to_string());
        })?;
        let idx_str = parts.get(2).ok_or_else(|| {
            return Error::Protocol("missing window_index in break-pane output".to_string());
        })?;

        let sess_id = SessionID::new(*s_id_str)?;
        let win_id = WindowID::new(*w_id_str)?;
        let idx = idx_str
            .parse::<usize>()
            .map_err(|_| return Error::Protocol(format!("invalid index: {idx_str}")))?;

        return Ok(WindowLink::new(
            self.handle.server().clone(),
            sess_id,
            win_id,
            idx,
        ));
    }

    /// Joins this pane into another target pane's window via `join-pane`.
    pub fn join(&self, target: &Self, opts: JoinOptions) -> Result<()> {
        let mut args = vec![
            "-s".to_string(),
            self.id.as_str().to_string(),
            "-t".to_string(),
            target.id.as_str().to_string(),
        ];

        match opts.direction {
            Direction::Horizontal => args.push("-h".to_string()),
            Direction::Vertical => args.push("-v".to_string()),
        }

        if let Some(size) = opts.size {
            match size {
                SplitSize::Cells(c) => {
                    args.push("-l".to_string());
                    args.push(c.to_string());
                }
                SplitSize::Percent(p) => {
                    args.push("-l".to_string());
                    args.push(format!("{p}%"));
                }
            }
        }

        if opts.before {
            args.push("-b".to_string());
        }
        if opts.full_span {
            args.push("-f".to_string());
        }
        if !opts.select {
            args.push("-d".to_string());
        }

        self.handle.act("join-pane", &args)?;
        return Ok(());
    }

    /// Moves this pane into another target pane's window via `move-pane`.
    pub fn move_to(&self, target: &Self, opts: JoinOptions) -> Result<()> {
        let mut args = vec![
            "-s".to_string(),
            self.id.as_str().to_string(),
            "-t".to_string(),
            target.id.as_str().to_string(),
        ];

        match opts.direction {
            Direction::Horizontal => args.push("-h".to_string()),
            Direction::Vertical => args.push("-v".to_string()),
        }

        if let Some(size) = opts.size {
            match size {
                SplitSize::Cells(c) => {
                    args.push("-l".to_string());
                    args.push(c.to_string());
                }
                SplitSize::Percent(p) => {
                    args.push("-l".to_string());
                    args.push(format!("{p}%"));
                }
            }
        }

        if opts.before {
            args.push("-b".to_string());
        }
        if opts.full_span {
            args.push("-f".to_string());
        }
        if !opts.select {
            args.push("-d".to_string());
        }

        self.handle.act("move-pane", &args)?;
        return Ok(());
    }

    /// Swaps this pane with another pane via `swap-pane`.
    pub fn swap_with(&self, other: &Self) -> Result<()> {
        self.handle.act(
            "swap-pane",
            &["-s", self.id.as_str(), "-t", other.id.as_str()],
        )?;
        return Ok(());
    }

    /// Swaps this pane with the previous pane in its window (`swap-pane -U`).
    pub fn swap_up(&self) -> Result<()> {
        self.handle
            .act("swap-pane", &["-U", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Swaps this pane with the next pane in its window (`swap-pane -D`).
    pub fn swap_down(&self) -> Result<()> {
        self.handle
            .act("swap-pane", &["-D", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to this pane via `select-pane`.
    pub fn select(&self) -> Result<()> {
        self.handle.act("select-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to an adjacent pane via `select-pane -U/-D/-L/-R`.
    pub fn select_adjacent(&self, dir: ResizeDirection) -> Result<()> {
        self.handle
            .act("select-pane", &["-t", self.id.as_str(), dir.flag()])?;
        return Ok(());
    }

    /// Sets the pane title string (`select-pane -T`).
    pub fn set_title(&self, title: &str) -> Result<()> {
        if !valid_string(title) {
            return Err(Error::InvalidArgument("title contains NUL".to_string()));
        }
        self.handle
            .act("select-pane", &["-t", self.id.as_str(), "-T", title])?;
        return Ok(());
    }

    /// Toggles zoom state for this pane via `resize-pane -Z`.
    pub fn toggle_zoom(&self) -> Result<()> {
        self.handle
            .act("resize-pane", &["-Z", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Resizes this pane to explicit cell dimensions via `resize-pane -x/-y`.
    pub fn resize(&self, width: Option<usize>, height: Option<usize>) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if let Some(w) = width {
            args.push("-x".to_string());
            args.push(w.to_string());
        }
        if let Some(h) = height {
            args.push("-y".to_string());
            args.push(h.to_string());
        }

        self.handle.act("resize-pane", &args)?;
        return Ok(());
    }

    /// Adjusts pane dimensions relative to its current size via `resize-pane -U/-D/-L/-R`.
    pub fn resize_relative(&self, dir: ResizeDirection, adjustment: usize) -> Result<()> {
        if adjustment == 0 {
            return Err(Error::InvalidArgument(
                "adjustment must be positive".to_string(),
            ));
        }

        self.handle.act(
            "resize-pane",
            &["-t", self.id.as_str(), dir.flag(), &adjustment.to_string()],
        )?;
        return Ok(());
    }

    /// Respawns the process in this pane via `respawn-pane`.
    pub fn respawn(&self, opts: RespawnOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.kill {
            args.push("-k".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        self.handle.act("respawn-pane", &args)?;
        return Ok(());
    }

    /// Pipes pane input/output to or from an external shell command via `pipe-pane`.
    pub fn pipe(&self, command: &str, opts: PipeOptions) -> Result<()> {
        if !valid_string(command) || command.is_empty() {
            return Err(Error::InvalidArgument("invalid pipe command".to_string()));
        }

        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.input {
            args.push("-I".to_string());
        }
        if opts.output {
            args.push("-O".to_string());
        }
        if opts.only_if_closed {
            args.push("-o".to_string());
        }
        args.push(command.to_string());

        self.handle.act("pipe-pane", &args)?;
        return Ok(());
    }

    /// Stops any active pipe on this pane via `pipe-pane`.
    pub fn stop_pipe(&self) -> Result<()> {
        self.handle.act("pipe-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Captures terminal output and scrollback history from this pane via `capture-pane`.
    pub fn capture(&self, opts: CaptureOptions) -> Result<Vec<u8>> {
        let flag_args = opts.to_args()?;
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        args.extend(flag_args);

        let res = self.handle.act("capture-pane", &args)?;
        return Ok(res.stdout);
    }

    /// Captures terminal output from this pane as a UTF-8 string.
    pub fn capture_string(&self, opts: CaptureOptions) -> Result<String> {
        let bytes = self.capture(opts)?;
        return String::from_utf8(bytes)
            .map_err(|_| return Error::Protocol("captured output is not valid utf-8".to_string()));
    }

    /// Sends literal text into this pane without translating key names or pressing Enter (`send-keys -l`).
    pub fn send_text(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument(
                "text contains NUL; use a binary buffer".to_string(),
            ));
        }
        if text.is_empty() {
            return Ok(());
        }

        self.handle
            .act("send-keys", &["-t", self.id.as_str(), "-l", "--", text])?;
        return Ok(());
    }

    /// Transmits one or more key symbols into this pane via `send-keys`.
    pub fn send_keys(&self, keys: &[Key]) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }

        let mut args = vec![
            "-t".to_string(),
            self.id.as_str().to_string(),
            "--".to_string(),
        ];
        for k in keys {
            if !k.is_valid() {
                return Err(Error::InvalidArgument(format!("invalid key: {k:?}")));
            }
            args.push(k.to_string());
        }

        self.handle.act("send-keys", &args)?;
        return Ok(());
    }

    /// Transmits key symbols with explicit options via `send-keys`.
    pub fn send_keys_with(&self, opts: SendKeysOptions, keys: &[Key]) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];

        if opts.hex {
            args.push("-H".to_string());
        }
        if opts.expand_format {
            args.push("-F".to_string());
        }
        if opts.reset {
            args.push("-R".to_string());
        }
        if let Some(n) = opts.repeat {
            args.push("-N".to_string());
            args.push(n.to_string());
        }
        if opts.literal {
            args.push("-l".to_string());
        }

        if !keys.is_empty() {
            args.push("--".to_string());
            for k in keys {
                if !k.is_valid() {
                    return Err(Error::InvalidArgument(format!("invalid key: {k:?}")));
                }
                args.push(k.to_string());
            }
        }

        self.handle.act("send-keys", &args)?;
        return Ok(());
    }

    /// Transmits text with options via `send-keys`.
    pub fn send_text_with(&self, opts: SendKeysOptions, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("text contains NUL".to_string()));
        }

        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.hex {
            args.push("-H".to_string());
        }
        if opts.expand_format {
            args.push("-F".to_string());
        }
        if opts.reset {
            args.push("-R".to_string());
        }
        if let Some(n) = opts.repeat {
            args.push("-N".to_string());
            args.push(n.to_string());
        }
        if !opts.hex && !opts.expand_format {
            args.push("-l".to_string());
        }

        args.push("--".to_string());
        args.push(text.to_string());

        self.handle.act("send-keys", &args)?;
        return Ok(());
    }

    /// Sends literal text followed immediately by Enter in one ordered command queue.
    pub fn submit(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("text contains NUL".to_string()));
        }

        let mut cmds = Vec::new();
        if !text.is_empty() {
            cmds.push(Command::new(
                "send-keys",
                &["-t", self.id.as_str(), "-l", "--", text],
            )?);
        }
        cmds.push(Command::new(
            "send-keys",
            &["-t", self.id.as_str(), "--", "Enter"],
        )?);

        let seq = CommandSequence::new(cmds)?;
        self.server().run_sequence_with(
            seq,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Enters or exits pane copy mode via `copy-mode`.
    pub fn copy_mode(&self, opts: CopyModeOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.page_up {
            args.push("-u".to_string());
        }
        if opts.mouse {
            args.push("-M".to_string());
        }
        if opts.exit {
            args.push("-q".to_string());
        }

        self.handle.act("copy-mode", &args)?;
        return Ok(());
    }

    /// Executes an explicit copy-mode subaction via `send-keys -X`.
    pub fn copy_action(&self, action: CopyAction, extra_args: &[&str]) -> Result<()> {
        let mut args = vec![
            "-t".to_string(),
            self.id.as_str().to_string(),
            "-X".to_string(),
            action.as_str().to_string(),
        ];
        for &a in extra_args {
            if !valid_string(a) {
                return Err(Error::InvalidArgument(
                    "copy action argument contains NUL".to_string(),
                ));
            }
            args.push(a.to_string());
        }

        self.handle.act("send-keys", &args)?;
        return Ok(());
    }

    /// Pastes a buffer into this pane via `paste-buffer`.
    pub fn paste_buffer(&self, opts: PasteOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if let Some(buf) = &opts.buffer {
            if !valid_string(buf) {
                return Err(Error::InvalidArgument("invalid buffer name".to_string()));
            }
            args.push("-b".to_string());
            args.push(buf.clone());
        }
        if opts.delete {
            args.push("-d".to_string());
        }
        if opts.bracketed_paste {
            args.push("-p".to_string());
        }
        if opts.replace_escapes {
            args.push("-r".to_string());
        }
        if let Some(sep) = &opts.separator {
            args.push("-s".to_string());
            args.push(sep.clone());
        }

        self.handle.act("paste-buffer", &args)?;
        return Ok(());
    }

    /// Displays an interactive popup terminal window centered on this pane via `display-popup`.
    pub fn popup(&self, opts: PopupOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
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

    /// Displays an interactive menu over this pane via `display-menu`.
    pub fn menu(&self, menu: &Menu, opts: MenuOptions) -> Result<()> {
        let mut args = vec![
            "-t".to_string(),
            self.id.as_str().to_string(),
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

    /// Displays a status message in the pane via `display-message`.
    pub fn message(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("message contains NUL".to_string()));
        }
        self.handle
            .act("display-message", &["-t", self.id.as_str(), text])?;
        return Ok(());
    }

    /// Marks this pane via `select-pane -m`.
    pub fn mark(&self) -> Result<()> {
        self.handle
            .act("select-pane", &["-m", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Clears the marked pane flag via `select-pane -M`.
    pub fn unmark(&self) -> Result<()> {
        self.handle
            .act("select-pane", &["-M", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Returns an accessor for pane-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> PaneOptions {
        return PaneOptions::new(self.handle.server().clone(), self.id.as_str().to_string());
    }

    /// Returns an accessor for pane-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::pane(self.handle.server().clone(), self.id.as_str().to_string());
    }
}
