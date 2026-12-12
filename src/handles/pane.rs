//! Pane handle operations, terminal interaction, scrolling, and splits.

use crate::batch::{
    paste_command, resize_args, respawn_command, send_keys_command, send_text_command,
};
use crate::buffers::PasteOptions;
use crate::clients::{Menu, MenuOptions, PopupOptions, menu_args, popup_args};
use crate::command::{Command, CommandSequence};
use crate::create::{Direction, RespawnOptions, SplitOptions, SplitSize, build_program_args};
use crate::error::{CreatedObject, Effect, Error, ObjectKind, Outcome, Result};
use crate::executor::OperationBudget;
use crate::guard::{GUARD_OK, GUARD_OUTPUT_OVERHEAD, GuardSet};
use crate::handles::inner::Handle;
use crate::handles::{PaneId, SessionId, WindowId, WindowLink};
use crate::hooks::HookScope;
use crate::input::{
    CaptureOptions, CaptureResult, CopyAction, CopyModeOptions, Key, SendKeysOptions,
    capture_command, validate_byte_capture,
};
use crate::layout::ResizeDirection;
use crate::operations::{BreakPaneOptions, JoinOptions, PipeOptions};
use crate::options::PaneOptions;
use crate::query::QueryOptions;
use crate::records::PaneInfo;
use crate::server::{Server, ServerIdentity, Transport};
use crate::wire::records::read_record_bytes_fields;
use crate::wire::{literal_format, record_format, valid_string, valid_window_name};
use std::str;
use std::time::Instant;

/// An opaque handle to a tmux pane inside a window.
#[derive(Debug, Clone)]
pub struct Pane {
    handle: Handle,
    id: PaneId,
}

// pipe-pane expands time directives after tmux formats, unlike program launchers.
fn literal_time_format(value: &str) -> String {
    return literal_format(value).replace('%', "%%");
}

impl Pane {
    /// Constructs a pane handle from a canonical pane ID and server.
    ///
    /// # Errors
    ///
    /// Returns an error if the server identity cannot be probed or its response is malformed.
    pub fn from_id(server: Server, id: PaneId) -> Result<Self> {
        return Ok(Self::from_handle(Handle::probe(server)?, id));
    }

    /// Wraps an already verified handle for another object on the same daemon.
    pub(crate) const fn from_handle(handle: Handle, id: PaneId) -> Self {
        return Self { handle, id };
    }

    pub(crate) fn batch_guards(&self, server: &Server) -> Result<GuardSet> {
        if !self.handle.same_origin(server) {
            return Err(Error::ServerChanged);
        }
        return Ok(self.handle.guards());
    }

    pub(crate) fn observed_identity(&self) -> &ServerIdentity {
        return self.handle.origin();
    }

    pub(crate) fn same_origin(&self, server: &Server, identity: &ServerIdentity) -> bool {
        return self.handle.origin() == identity
            && self.handle.server().endpoint() == server.endpoint()
            && self
                .handle
                .server()
                .observation_generation()
                .is_none_or(|generation| {
                    return server.observation_generation() == Some(generation);
                });
    }

    /// Returns the pane's canonical identifier (e.g. `"%0"`).
    #[must_use]
    pub fn id(&self) -> &PaneId {
        return &self.id;
    }

    /// Evaluates an explicit tmux format expression in this pane's context.
    ///
    /// # Errors
    ///
    /// Returns an error if the expression contains NUL, the pane is unavailable, or tmux cannot evaluate it.
    pub fn format(&self, expr: &str) -> Result<Vec<u8>> {
        return self.handle.format(self.id.as_str(), ObjectKind::Pane, expr);
    }

    /// Evaluates multiple explicit tmux format expressions in this pane's context.
    ///
    /// # Errors
    ///
    /// Returns an error if an expression contains NUL, tmux fails, or the returned field count is inconsistent.
    pub fn format_multi(&self, exprs: &[&str]) -> Result<Vec<Vec<u8>>> {
        return self
            .handle
            .format_multi(self.id.as_str(), ObjectKind::Pane, exprs);
    }

    /// Queries the server for current point-in-time metadata of this pane.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is missing, the server query fails, or the response is malformed.
    pub fn info(&self) -> Result<PaneInfo> {
        return self.info_with(&QueryOptions::default());
    }

    /// Queries the server for metadata of this pane with custom query options.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is missing, the filtered server query fails, or its response is malformed.
    pub fn info_with(&self, opts: &QueryOptions) -> Result<PaneInfo> {
        let mut opts = opts.clone();
        opts.filter = Some(format!("#{{==:#{{pane_id}},{}}}", self.id.as_str()));
        let panes = self.handle.bound_server().panes_with(&opts)?;
        return panes
            .into_iter()
            .next()
            .ok_or_else(|| return Error::NotFound(self.id.as_str().to_string()));
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Splits this pane into two panes via `split-window`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid split options, a stale pane, or a failed tmux split or pane ID response.
    pub fn split(&self, opts: SplitOptions) -> Result<Self> {
        opts.validate()?;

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
        if opts.zoom {
            args.push("-Z".to_string());
        }
        for (flag, value, literal) in [
            ("-T", opts.title.as_deref(), true),
            ("-m", opts.message.as_deref(), true),
            ("-B", opts.border_lines.as_deref(), false),
            ("-s", opts.style.as_deref(), false),
            ("-S", opts.active_border_style.as_deref(), false),
            ("-R", opts.inactive_border_style.as_deref(), false),
        ] {
            if let Some(value) = value {
                args.push(flag.to_string());
                args.push(if literal {
                    literal_format(value)
                } else {
                    value.to_string()
                });
            }
        }

        let dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let prog_args = build_program_args(
            dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;

        let mut split = Command::with_args("split-window", &args)?;
        for value in prog_args {
            split.arg_value(value)?;
        }
        let mut commands = vec![split];
        if opts.kill_target {
            commands.push(Command::with_args("kill-pane", &["-t", self.id.as_str()])?);
        }

        let res = match self.handle.act_sequence(&CommandSequence::new(commands)) {
            Ok(result) => result,
            Err(error) => {
                let created = error
                    .command_result()
                    .and_then(|result| return str::from_utf8(&result.stdout).ok())
                    .and_then(|stdout| return PaneId::new(stdout.trim()).ok())
                    .map(|id| {
                        return vec![CreatedObject {
                            kind: ObjectKind::Pane,
                            raw_id: id.as_str().to_string(),
                        }];
                    })
                    .unwrap_or_default();
                let effect = if created.is_empty() {
                    error.effect()
                } else if error
                    .command_result()
                    .is_some_and(|result| return result.exit_code.is_some())
                {
                    Effect::Confirmed
                } else {
                    Effect::Unknown
                };
                return Err(
                    error.into_operation("split", Outcome::new(effect).with_created(created))
                );
            }
        };
        let out = match res.stdout_string() {
            Ok(s) => s,
            Err(err) => {
                return Err(err.into_operation("split", Outcome::new(Effect::Confirmed)));
            }
        };
        let trimmed = out.trim();
        let new_pane_id = match PaneId::new(trimmed) {
            Ok(id) => id,
            Err(err) => {
                let created = if !trimmed.is_empty() {
                    vec![CreatedObject {
                        kind: ObjectKind::Pane,
                        raw_id: trimmed.to_string(),
                    }]
                } else {
                    Vec::new()
                };
                return Err(err.into_operation(
                    "split",
                    Outcome::new(Effect::Confirmed).with_created(created),
                ));
            }
        };

        return Ok(Self::from_handle(self.handle.sibling(), new_pane_id));
    }

    /// Destroys this pane via `kill-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to destroy it.
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Breaks this pane out of its window into a new window via `break-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid window name, a changed daemon or pane,
    /// a failed command, or a malformed link record.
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
            if !valid_window_name(name) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            // Unlike new-window, break-pane does not expand formats in -n.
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

        let sess_id = SessionId::new(*s_id_str)?;
        let win_id = WindowId::new(*w_id_str)?;
        let idx = idx_str.parse::<usize>().map_err(|source| {
            return Error::protocol_source(format!("invalid index: {idx_str}"), source);
        })?;

        return Ok(WindowLink::from_handle(
            self.handle.sibling(),
            sess_id,
            win_id,
            idx,
        ));
    }

    /// Joins this pane into another target pane's window via `join-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error if either pane is stale, join options are invalid, or tmux refuses the move.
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
    ///
    /// # Errors
    ///
    /// Returns an error if either pane is stale, move options are invalid, or tmux refuses the move.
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
    ///
    /// # Errors
    ///
    /// Returns an error if either pane is stale or tmux refuses the swap.
    pub fn swap_with(&self, other: &Self) -> Result<()> {
        self.handle.act(
            "swap-pane",
            &["-s", self.id.as_str(), "-t", other.id.as_str()],
        )?;
        return Ok(());
    }

    /// Swaps this pane with the previous pane in its window (`swap-pane -U`).
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux cannot swap it upward.
    pub fn swap_up(&self) -> Result<()> {
        self.handle
            .act("swap-pane", &["-U", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Swaps this pane with the next pane in its window (`swap-pane -D`).
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux cannot swap it downward.
    pub fn swap_down(&self) -> Result<()> {
        self.handle
            .act("swap-pane", &["-D", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to this pane via `select-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to select it.
    pub fn select(&self) -> Result<()> {
        self.handle.act("select-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to an adjacent pane via `select-pane -U/-D/-L/-R`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux cannot select a pane in that direction.
    pub fn select_adjacent(&self, dir: ResizeDirection) -> Result<()> {
        self.handle
            .act("select-pane", &["-t", self.id.as_str(), dir.flag()])?;
        return Ok(());
    }

    /// Sets the pane title string (`select-pane -T`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for a title containing NUL, or a tmux error if the pane cannot be updated.
    pub fn set_title(&self, title: &str) -> Result<()> {
        if !valid_string(title) {
            return Err(Error::InvalidArgument("title contains NUL".to_string()));
        }
        self.handle.act(
            "select-pane",
            &["-t", self.id.as_str(), "-T", &literal_format(title)],
        )?;
        return Ok(());
    }

    /// Toggles zoom state for this pane via `resize-pane -Z`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to change its zoom state.
    pub fn toggle_zoom(&self) -> Result<()> {
        self.handle
            .act("resize-pane", &["-Z", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Resizes this pane to explicit cell dimensions via `resize-pane -x/-y`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux rejects the requested dimensions.
    pub fn resize(&self, width: Option<usize>, height: Option<usize>) -> Result<()> {
        let args = resize_args(self.id.as_str(), width, height)?;
        self.handle.act("resize-pane", &args)?;
        return Ok(());
    }

    /// Adjusts pane dimensions relative to its current size via `resize-pane -U/-D/-L/-R`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for a zero adjustment, or a tmux error if resizing fails.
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
    ///
    /// # Errors
    ///
    /// Returns an error for invalid program settings, a stale pane, or a failed tmux respawn.
    pub fn respawn(&self, mut opts: RespawnOptions) -> Result<()> {
        opts.dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let command = respawn_command(self.id.as_str(), &opts)?;
        self.handle
            .act_sequence(&CommandSequence::new(vec![command]))?;
        return Ok(());
    }

    /// Pipes pane input/output to or from an external shell command via `pipe-pane`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for an empty or NUL-containing command, or a tmux error if piping fails.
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
        args.push("--".to_string());
        args.push(literal_time_format(command));

        self.handle.act("pipe-pane", &args)?;
        return Ok(());
    }

    /// Stops any active pipe on this pane via `pipe-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to stop piping.
    pub fn stop_pipe(&self) -> Result<()> {
        self.handle.act("pipe-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Captures terminal output and scrollback history from this pane via `capture-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid capture options, a byte limit violation, a stale pane, or a failed tmux capture.
    pub fn capture(&self, opts: CaptureOptions) -> Result<Vec<u8>> {
        let max = validate_byte_capture(&opts, self.server().limits().output_bytes)?;

        if self.server().transport() == Transport::Control {
            return Err(Error::TransportUnsupported("pane capture".to_string()));
        }
        let command = capture_command(self.id.as_str(), &opts)?;
        let budget = OperationBudget::new_with_stdout_limit(
            self.server().limits(),
            max.saturating_add(GUARD_OUTPUT_OVERHEAD),
        )?;
        let result = self
            .handle
            .act_sequence_budget(&CommandSequence::new(vec![command]), &budget);

        return match result {
            Ok(result) if result.stdout.len() <= max => Ok(result.stdout),
            Ok(mut result) => {
                result.stdout.truncate(max);
                Err(Error::Capture {
                    result: Box::new(CaptureResult {
                        output: result.stdout,
                        title: String::new(),
                    }),
                    source: Box::new(Error::OutputLimit),
                })
            }
            Err(error) if matches!(error.root_cause(), Error::OutputLimit) => {
                let output = error
                    .command_result()
                    .and_then(|result| return result.stdout.strip_prefix(GUARD_OK))
                    .unwrap_or_default();
                let output = output.iter().take(max).copied().collect();
                Err(Error::Capture {
                    result: Box::new(CaptureResult {
                        output,
                        title: String::new(),
                    }),
                    source: Box::new(error),
                })
            }
            Err(error) => Err(error),
        };
    }

    /// Captures terminal output and its title in one tmux command list.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid capture options, a changed daemon,
    /// a failed capture, or an invalid title record.
    pub fn capture_with_title(&self, opts: CaptureOptions) -> Result<CaptureResult> {
        let max = validate_byte_capture(&opts, self.server().limits().output_bytes)?;

        if self.server().transport() == Transport::Control {
            return Err(Error::TransportUnsupported("pane capture".to_string()));
        }

        let title = Command::with_args(
            "display-message",
            &[
                "-p",
                "-t",
                self.id.as_str(),
                &record_format(&["pane_title"]),
            ],
        )?;
        let capture = capture_command(self.id.as_str(), &opts)?;
        let result = self
            .handle
            .act_sequence(&CommandSequence::new(vec![title, capture]));
        let (bytes, failure) = match result {
            Ok(result) => (result.stdout, None),
            Err(error) if matches!(error.root_cause(), Error::OutputLimit) => {
                let bytes = error
                    .command_result()
                    .and_then(|result| return result.stdout.strip_prefix(GUARD_OK))
                    .unwrap_or_default()
                    .to_vec();
                (bytes, Some(error))
            }
            Err(error) => return Err(error),
        };
        let mut output = bytes.as_slice();
        let fields = match read_record_bytes_fields(&mut output, bytes.len()) {
            Ok(fields) => fields,
            Err(_) if failure.is_some() => {
                return Err(Error::Capture {
                    result: Box::new(CaptureResult {
                        output: Vec::new(),
                        title: String::new(),
                    }),
                    source: Box::new(failure.unwrap_or(Error::OutputLimit)),
                });
            }
            Err(error) => return Err(error),
        };

        if fields.len() != 1 {
            return Err(Error::Protocol("invalid capture title record".to_string()));
        }
        let title = String::from_utf8(fields.into_iter().next().unwrap_or_default())
            .map_err(Error::RecordEncoding)?;
        let exceeded = output.len() > max;
        let output = output.iter().take(max).copied().collect();
        let captured = CaptureResult { output, title };

        if failure.is_some() || exceeded {
            return Err(Error::Capture {
                result: Box::new(captured),
                source: Box::new(failure.unwrap_or(Error::OutputLimit)),
            });
        }
        return Ok(captured);
    }

    /// Captures pane content directly into a named tmux buffer.
    ///
    /// # Errors
    ///
    /// Requires a valid named buffer and forbids `max_bytes`, since server-side
    /// buffer storage cannot be bounded by that limit.
    pub fn capture_to_buffer(&self, opts: CaptureOptions) -> Result<()> {
        if opts.buffer.is_none() {
            return Err(Error::InvalidArgument(
                "capture_to_buffer requires a buffer".to_string(),
            ));
        }
        if opts.max_bytes.is_some() {
            return Err(Error::InvalidArgument(
                "capture_to_buffer cannot enforce max_bytes".to_string(),
            ));
        }
        let command = capture_command(self.id.as_str(), &opts)?;

        if self.server().transport() == Transport::Control {
            return Err(Error::TransportUnsupported("pane capture".to_string()));
        }
        self.handle
            .act_sequence(&CommandSequence::new(vec![command]))?;
        return Ok(());
    }

    /// Captures terminal output from this pane as a UTF-8 string.
    ///
    /// # Errors
    ///
    /// Returns an error if capture fails or the captured bytes are not valid UTF-8.
    pub fn capture_string(&self, opts: CaptureOptions) -> Result<String> {
        let bytes = self.capture(opts)?;
        return String::from_utf8(bytes).map_err(|source| {
            return Error::protocol_source("captured output is not valid utf-8", source);
        });
    }

    /// Sends literal text into this pane without translating key names or pressing Enter (`send-keys -l`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if text contains NUL, or a tmux error if sending fails.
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
    ///
    /// # Errors
    ///
    /// Returns an error if tmux refuses the key sequence or the pane is stale.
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
    ///
    /// # Errors
    ///
    /// Returns an error if key options or names are invalid, the pane is stale, or tmux rejects the sequence.
    pub fn send_keys_with(&self, opts: SendKeysOptions, keys: &[Key]) -> Result<()> {
        let command = send_keys_command(self.id.as_str(), &opts, keys)?;
        self.handle
            .act_sequence(&CommandSequence::new(vec![command]))?;
        return Ok(());
    }

    /// Transmits text with options via `send-keys`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if text contains NUL, or a tmux error if sending fails.
    pub fn send_text_with(&self, opts: SendKeysOptions, text: &str) -> Result<()> {
        let command = send_text_command(self.id.as_str(), text, &opts)?;
        self.handle
            .act_sequence(&CommandSequence::new(vec![command]))?;
        return Ok(());
    }

    /// Sends literal text followed immediately by Enter in one ordered command queue.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if text contains NUL, or a tmux error if the ordered send fails.
    pub fn submit(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("text contains NUL".to_string()));
        }

        let mut cmds = Vec::new();

        if !text.is_empty() {
            cmds.push(Command::with_args(
                "send-keys",
                &["-t", self.id.as_str(), "-l", "--", text],
            )?);
        }
        cmds.push(Command::with_args(
            "send-keys",
            &["-t", self.id.as_str(), "--", "Enter"],
        )?);

        self.handle.act_sequence(&CommandSequence::new(cmds))?;
        return Ok(());
    }

    /// Enters or exits pane copy mode via `copy-mode`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to enter or exit copy mode.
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
    ///
    /// # Errors
    ///
    /// Returns an error for invalid extra arguments or if tmux rejects the copy mode action.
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
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid buffer name, a stale pane, or a failed tmux paste.
    pub fn paste_buffer(&self, opts: PasteOptions) -> Result<()> {
        let command = paste_command(self.id.as_str(), &opts)?;
        self.handle
            .act_sequence(&CommandSequence::new(vec![command]))?;
        return Ok(());
    }

    /// Displays an interactive popup terminal window centered on this pane via `display-popup`.
    ///
    /// # Errors
    ///
    /// Returns an error if the options are invalid, the daemon or pane changed,
    /// tmux rejects the popup, or the caller's deadline expires. An early dismissal succeeds.
    pub fn popup(&self, mut opts: PopupOptions, deadline: Instant) -> Result<()> {
        opts.dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let args = vec!["-t".to_string(), self.id.as_str().to_string()];
        self.handle.act_values(
            "display-popup",
            &args,
            popup_args(&opts)?,
            Some(deadline),
            true,
        )?;
        return Ok(());
    }

    /// Displays an interactive menu over this pane via `display-menu`.
    ///
    /// # Errors
    ///
    /// Returns an error if the menu is invalid, the daemon or pane changed,
    /// tmux rejects the menu, or the caller's deadline expires.
    pub fn menu(&self, menu: &Menu, opts: MenuOptions, deadline: Instant) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        args.extend(menu_args(menu, &opts)?);
        self.handle
            .act_until("display-menu", &args, deadline, false)?;
        return Ok(());
    }

    /// Displays a status message in the pane via `display-message`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the message contains NUL, or a tmux error if display fails.
    pub fn message(&self, text: &str) -> Result<()> {
        if !valid_string(text) {
            return Err(Error::InvalidArgument("message contains NUL".to_string()));
        }
        self.handle.act(
            "display-message",
            &["-t", self.id.as_str(), "--", &literal_format(text)],
        )?;
        return Ok(());
    }

    /// Marks this pane via `select-pane -m`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to mark it.
    pub fn mark(&self) -> Result<()> {
        self.handle
            .act("select-pane", &["-m", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Clears the marked pane flag via `select-pane -M`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is stale or tmux refuses to clear its mark.
    pub fn unmark(&self) -> Result<()> {
        self.handle
            .act("select-pane", &["-M", "-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Returns an accessor for pane-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> PaneOptions {
        return PaneOptions::new(self.handle.bound_server(), self.id.as_str().to_string());
    }

    /// Returns an accessor for pane-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::pane(self.handle.bound_server(), self.id.clone());
    }
}
