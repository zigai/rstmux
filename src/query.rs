//! Query options, listing operations, format expression evaluations, and session creation.

use std::collections::{HashMap, HashSet};

use crate::command::{Command, CommandResult, RunOptions};
use crate::config::StartPolicy;
use crate::create::{NewSessionOptions, build_program_args};
use crate::error::{CreatedObject, Effect, Error, ObjectKind, Outcome, Result};
use crate::handles::inner::Handle;
use crate::handles::{ClientName, PaneId, Session, SessionId, WindowId};
use crate::layout::Layout;
use crate::read::ReadRequest;
use crate::records::{
    ClientInfo, PaneInfo, SelectionInfo, SessionInfo, WindowInfo, WindowLinkInfo,
};
use crate::server::{IDENTITY_FIELDS, Server};
use crate::wire::{
    expressions_format, literal_format, parse_field, parse_optional_field, parse_path_field,
    parse_records, record_format, valid_string, valid_window_name,
};

pub(crate) const SESSION_FIELDS: [&str; 8] = [
    "session_id",
    "session_name",
    "session_path",
    "session_created",
    "session_activity",
    "session_attached",
    "session_windows",
    "session_group",
];

pub(crate) const WINDOW_FIELDS: [&str; 11] = [
    "session_id",
    "window_id",
    "window_name",
    "window_width",
    "window_height",
    "window_panes",
    "window_layout",
    "window_zoomed_flag",
    "window_index",
    "window_active",
    "window_flags",
];

pub(crate) const PANE_FIELDS: [&str; 31] = [
    "pane_id",
    "window_id",
    "session_id",
    "session_name",
    "window_name",
    "window_index",
    "pane_index",
    "pane_title",
    "pane_current_path",
    "pane_current_command",
    "pane_pid",
    "pane_tty",
    "pane_width",
    "pane_height",
    "pane_left",
    "pane_top",
    "pane_active",
    "history_size",
    "alternate_on",
    "pane_dead",
    "pane_dead_status",
    "cursor_x",
    "cursor_y",
    "pane_mode",
    "selection_present",
    "selection_start_x",
    "selection_start_y",
    "selection_end_x",
    "selection_end_y",
    "rectangle_toggle",
    "scroll_position",
];

pub(crate) const CLIENT_FIELDS: [&str; 11] = [
    "client_name",
    "client_tty",
    "client_pid",
    "client_created",
    "client_activity",
    "client_width",
    "client_height",
    "session_id",
    "client_control_mode",
    "client_readonly",
    "client_flags",
];

/// Options for server-side filtering and extra field extraction in queries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryOptions {
    /// Tmux format condition passed via `-f`. If `None`, all matches are returned.
    pub filter: Option<String>,
    /// Additional format variable names captured into the record's raw map.
    pub extra_fields: Vec<String>,
}

impl Server {
    /// Creates a new tmux session via `new-session`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid names or program options, a failed tmux command,
    /// or malformed identity and session records. A transport failure after dispatch
    /// may leave the creation outcome unknown.
    pub fn new_session(&self, opts: NewSessionOptions) -> Result<Session> {
        // Reporting the daemon identity with the new session binds the handle without
        // a second process that could observe a different daemon.
        let mut fields = vec!["session_id"];
        fields.extend(IDENTITY_FIELDS);
        let mut args = vec![
            "-d".to_string(),
            "-P".to_string(),
            "-F".to_string(),
            record_format(&fields),
        ];

        if let Some(name) = &opts.name {
            if !valid_string(name) || name.contains([':', '.', '\\']) {
                let err = Error::InvalidArgument(format!("invalid session name: {name:?}"));
                return Err(err.into_operation("new_session", Outcome::new(Effect::NotSent)));
            }
            args.push("-s".to_string());
            args.push(literal_format(name));
        }

        if let Some(win) = &opts.window {
            if !valid_window_name(win) {
                let err = Error::InvalidArgument("invalid window name".to_string());
                return Err(err.into_operation("new_session", Outcome::new(Effect::NotSent)));
            }
            args.push("-n".to_string());
            args.push(literal_format(win));
        }

        if let Some(size) = opts.size {
            if size.width == 0 || size.height == 0 {
                let err =
                    Error::InvalidArgument("size width and height must be positive".to_string());
                return Err(err.into_operation("new_session", Outcome::new(Effect::NotSent)));
            }
            args.push("-x".to_string());
            args.push(size.width.to_string());
            args.push("-y".to_string());
            args.push(size.height.to_string());
        }

        if let Some(group) = &opts.group {
            let target = match self.exact_group_target(group) {
                Ok(t) => t,
                Err(err) => {
                    let effect = match &err {
                        Error::NotFound(_) => Effect::Rejected,
                        _ => Effect::NotSent,
                    };
                    return Err(err.into_operation("new_session", Outcome::new(effect)));
                }
            };

            args.push("-t".to_string());
            args.push(target);
        }

        let prog_args = match build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.session_env.as_ref(),
            opts.program.as_ref(),
        ) {
            Ok(p) => p,
            Err(err) => {
                return Err(err.into_operation("new_session", Outcome::new(Effect::NotSent)));
            }
        };
        args.extend(prog_args);

        let cmd = match Command::with_args("new-session", &args) {
            Ok(c) => c,
            Err(err) => {
                return Err(err.into_operation("new_session", Outcome::new(Effect::NotSent)));
            }
        };
        let res = match self.run_checked(
            &cmd,
            RunOptions {
                start: opts.start,
                input: None,
            },
        ) {
            Ok(res) => res,
            Err(err) => {
                let effect = match &err {
                    Error::AlreadyExists(_) | Error::NotFound(_) => Effect::Rejected,
                    Error::NoServer | Error::ServerChanged | Error::InvalidArgument(_) => {
                        Effect::NotSent
                    }
                    _ => Effect::Unknown,
                };
                return Err(err.into_operation("new_session", Outcome::new(effect)));
            }
        };

        let parse_result = (|| -> Result<Session> {
            let rows = parse_records(&res.stdout, fields.len())?;
            let row = rows
                .into_iter()
                .next()
                .ok_or_else(|| return Error::Protocol("empty new-session response".to_string()))?;
            let (session_id, identity) = row
                .split_first()
                .ok_or_else(|| return Error::Protocol("empty new-session record".to_string()))?;
            let session_id = SessionId::new(session_id)?;
            let identity = self.verified_identity(identity)?;
            return Ok(Session::from_handle(
                Handle::new(self.clone(), identity),
                session_id,
            ));
        })();
        match parse_result {
            Ok(session) => return Ok(session),
            Err(err) => {
                let mut created = Vec::new();
                if let Ok(rows) = parse_records(&res.stdout, 1)
                    && let Some(row) = rows.first()
                    && let Some(first) = row.first()
                    && !first.is_empty()
                {
                    created.push(CreatedObject {
                        kind: ObjectKind::Session,
                        raw_id: first.clone(),
                    });
                }
                return Err(err.into_operation(
                    "new_session",
                    Outcome::new(Effect::Confirmed).with_created(created),
                ));
            }
        }
    }

    // `new-session -t` resolves its target with tmux's prefix and pattern matching,
    // so `grp` could join `grpbase`. Resolve an exact group or member session ID first.
    pub(crate) fn exact_group_target(&self, group: &str) -> Result<String> {
        if !valid_string(group) || group.is_empty() {
            return Err(Error::InvalidArgument(format!(
                "invalid session group: {group:?}"
            )));
        }
        let sessions = self.sessions()?;
        if let Some(member) = sessions
            .iter()
            .find(|s| return s.group.as_deref() == Some(group))
        {
            return Ok(member.id.as_str().to_string());
        }
        return sessions
            .iter()
            .find(|s| return s.name == group)
            .map(|s| return s.id.as_str().to_string())
            .ok_or_else(|| return Error::NotFound(format!("session group {group:?}")));
    }

    /// Checks if a session with the given name or ID exists via `has-session`.
    ///
    /// Returns `false` only for a missing session; invalid inputs and execution
    /// failures are errors. Tmux target matching (including prefixes) applies.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing target, an unavailable server,
    /// or a tmux execution failure other than a missing session.
    pub fn has_session(&self, name_or_id: &str) -> Result<bool> {
        if !valid_string(name_or_id) || name_or_id.is_empty() {
            return Err(Error::InvalidArgument(
                "invalid session name or ID".to_string(),
            ));
        }

        let cmd = Command::with_args("has-session", &["-t", name_or_id])?;
        let res = self.run_typed(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.server_absent() {
            return Err(Error::NoServer);
        }
        if res.exit_code == Some(1) {
            let stderr = String::from_utf8_lossy(&res.stderr);
            if stderr.trim() == format!("can't find session: {name_or_id}")
                || stderr.trim() == "no sessions"
            {
                return Ok(false);
            }
        }
        res.check_success(cmd.name())?;
        return Ok(true);
    }

    /// Finds an existing session by exact name or ID.
    ///
    /// Returns `Ok(None)` when no session matches. Execution failures remain errors.
    /// Requires a running daemon; an unavailable server is an error.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing target, a failed session
    /// listing, malformed session records, or failure to bind the matching handle.
    pub fn find_session(&self, name_or_id: &str) -> Result<Option<Session>> {
        if !valid_string(name_or_id) || name_or_id.is_empty() {
            return Err(Error::InvalidArgument(
                "invalid session name or ID".to_string(),
            ));
        }
        let sessions = self.sessions()?;
        for s in sessions {
            if s.id.as_str() == name_or_id || s.name == name_or_id {
                return s.handle(self.clone()).map(Some);
            }
        }
        return Ok(None);
    }

    /// Finds a session by exact name or ID, returning [`Error::NotFound`] if absent.
    ///
    /// # Errors
    ///
    /// Returns an error if the target is invalid, listing or decoding sessions
    /// fails, or no session has that exact name or ID.
    pub fn require_session(&self, name_or_id: &str) -> Result<Session> {
        return self.find_session(name_or_id)?.ok_or_else(|| {
            return Error::NotFound(format!("session {name_or_id:?} not found"));
        });
    }

    /// Lists all active sessions on this server.
    ///
    /// # Errors
    ///
    /// Returns an error if the session query fails or its records are malformed.
    pub fn sessions(&self) -> Result<Vec<SessionInfo>> {
        return self.sessions_with(&QueryOptions::default());
    }

    /// Lists active sessions matching the given query options.
    ///
    /// # Errors
    ///
    /// Invalid format fields or filters, a changed daemon, a failed list command,
    /// or malformed records cause an error.
    pub fn sessions_with(&self, opts: &QueryOptions) -> Result<Vec<SessionInfo>> {
        return self
            .read(ReadRequest {
                sessions: Some(opts.clone()),
                ..Default::default()
            })?
            .sessions
            .ok_or_else(|| return Error::Protocol("missing sessions".to_string()));
    }

    /// Lists all deduplicated windows and all window link slots across all sessions.
    ///
    /// # Errors
    ///
    /// Returns an error if the window query fails or its window/link records are malformed.
    pub fn windows_and_links(&self) -> Result<(Vec<WindowInfo>, Vec<WindowLinkInfo>)> {
        return self.windows_and_links_with(&QueryOptions::default());
    }

    /// Lists window links across all sessions on this server.
    ///
    /// # Errors
    ///
    /// Returns an error if the window/link query fails or its records are malformed.
    pub fn window_links(&self) -> Result<Vec<WindowLinkInfo>> {
        return self.windows_and_links().map(|(_, l)| return l);
    }

    /// Lists windows and links matching the query options.
    ///
    /// # Errors
    ///
    /// Invalid format fields or filters, a changed daemon, a failed list command,
    /// or malformed records cause an error.
    pub fn windows_and_links_with(
        &self,
        opts: &QueryOptions,
    ) -> Result<(Vec<WindowInfo>, Vec<WindowLinkInfo>)> {
        let result = self.read(ReadRequest {
            windows: Some(opts.clone()),
            ..Default::default()
        })?;
        return Ok((
            result
                .windows
                .ok_or_else(|| return Error::Protocol("missing windows".to_string()))?,
            result
                .links
                .ok_or_else(|| return Error::Protocol("missing links".to_string()))?,
        ));
    }

    /// Lists all windows across all sessions on this server.
    ///
    /// # Errors
    ///
    /// Returns an error if the window/link query fails or its records are malformed.
    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        return self.windows_with(&QueryOptions::default());
    }

    /// Lists windows matching the query options.
    ///
    /// # Errors
    ///
    /// Returns an error when the underlying window and link query cannot be decoded
    /// or executed against the verified daemon.
    pub fn windows_with(&self, opts: &QueryOptions) -> Result<Vec<WindowInfo>> {
        return self
            .windows_and_links_with(opts)
            .map(|(windows, _)| return windows);
    }

    /// Lists all panes across all windows and sessions.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane query fails or its records are malformed.
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        return self.panes_with(&QueryOptions::default());
    }

    /// Lists panes matching the query options.
    ///
    /// # Errors
    ///
    /// Invalid format fields or filters, a changed daemon, a failed list command,
    /// or malformed records cause an error.
    pub fn panes_with(&self, opts: &QueryOptions) -> Result<Vec<PaneInfo>> {
        return self
            .read(ReadRequest {
                panes: Some(opts.clone()),
                ..Default::default()
            })?
            .panes
            .ok_or_else(|| return Error::Protocol("missing panes".to_string()));
    }

    /// Lists all panes within a specific session.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon changed, tmux rejects the target,
    /// or the pane records are malformed.
    pub fn panes_in_session(&self, session_id: &SessionId) -> Result<Vec<PaneInfo>> {
        return self.panes_in_session_with(session_id, &QueryOptions::default());
    }

    /// Lists all panes within a specific window.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon changed, tmux rejects the target,
    /// or the pane records are malformed.
    pub fn panes_in_window(&self, window_id: &WindowId) -> Result<Vec<PaneInfo>> {
        return self.panes_in_window_with(window_id);
    }
}

/// Lists panes with `list-panes` flags `args`, executing through `run`.
///
/// Handles pass their guarded executor so listings are bound to the verified daemon.
///
/// # Errors
///
/// Returns errors from command construction, execution, or malformed pane records.
pub(crate) fn list_panes(
    mut args: Vec<String>,
    extra_fields: &[String],
    run: impl FnOnce(&Command) -> Result<CommandResult>,
) -> Result<Vec<PaneInfo>> {
    let base_fields = PANE_FIELDS;

    let mut fields: Vec<&str> = base_fields.to_vec();
    for f in extra_fields {
        fields.push(f.as_str());
    }

    let fmt = record_format(&fields);

    args.push("-F".to_string());
    args.push(fmt);

    let cmd = Command::with_args("list-panes", &args)?;
    let res = run(&cmd)?;

    let rows = parse_records(&res.stdout, fields.len())?;
    return decode_panes(rows, extra_fields);
}

impl Server {
    /// Lists all attached clients on this server.
    ///
    /// # Errors
    ///
    /// Returns an error if the client query fails or its records are malformed.
    pub fn clients(&self) -> Result<Vec<ClientInfo>> {
        return self.clients_with(&QueryOptions::default());
    }

    /// Lists clients matching the query options.
    ///
    /// # Errors
    ///
    /// Invalid format fields or filters, a changed daemon, a failed list command,
    /// or malformed records cause an error.
    pub fn clients_with(&self, opts: &QueryOptions) -> Result<Vec<ClientInfo>> {
        return self
            .read(ReadRequest {
                clients: Some(opts.clone()),
                ..Default::default()
            })?
            .clients
            .ok_or_else(|| return Error::Protocol("missing clients".to_string()));
    }

    /// Evaluates a single format expression string against a target.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid target or expression, failed tmux command,
    /// malformed response, or missing format expansion.
    pub fn format(&self, target: Option<&str>, expr: &str) -> Result<String> {
        let results = self.format_multi(target, &[expr])?;
        return results
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("missing format expansion result".to_string()));
    }

    /// Evaluates multiple format expressions against a target.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid target or generated format argument, a failed
    /// `display-message` command, malformed records, or an empty response.
    pub fn format_multi(&self, target: Option<&str>, exprs: &[&str]) -> Result<Vec<String>> {
        let fmt = expressions_format(exprs);

        let mut args = Vec::new();
        if let Some(t) = target {
            args.push("-t");
            args.push(t);
        }
        args.push("-p");
        args.push(&fmt);

        let cmd = Command::with_args("display-message", &args)?;
        let res = self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let rows = parse_records(&res.stdout, exprs.len())?;

        return rows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("empty format evaluation response".to_string()));
    }
}

pub(crate) fn decode_sessions(
    rows: Vec<Vec<String>>,
    opts: &QueryOptions,
) -> Result<Vec<SessionInfo>> {
    let base_fields = SESSION_FIELDS;
    let mut out = Vec::with_capacity(rows.len());

    for row in rows {
        let id = match row.first() {
            Some(s) => SessionId::new(s)?,
            None => continue,
        };
        let name = row.get(1).cloned().unwrap_or_default();
        let path = parse_path_field(row.get(2).map(String::as_str), "session_path")?;
        let created = parse_field::<i64>(row.get(3).map(String::as_str), "session_created")?;
        let activity = parse_field::<i64>(row.get(4).map(String::as_str), "session_activity")?;
        let attached = parse_field::<usize>(row.get(5).map(String::as_str), "session_attached")?;
        let window_count = parse_field::<usize>(row.get(6).map(String::as_str), "session_windows")?;
        let group = row.get(7).filter(|s| return !s.is_empty()).cloned();

        let mut raw = HashMap::new();
        for (idx, extra_name) in opts.extra_fields.iter().enumerate() {
            if let Some(val) = row.get(base_fields.len().saturating_add(idx)) {
                raw.insert(extra_name.to_string(), val.clone());
            }
        }

        out.push(SessionInfo {
            id,
            name,
            path,
            created,
            activity,
            attached,
            window_count,
            group,
            raw,
        });
    }

    return Ok(out);
}

pub(crate) fn decode_windows_and_links(
    rows: Vec<Vec<String>>,
    opts: &QueryOptions,
) -> Result<(Vec<WindowInfo>, Vec<WindowLinkInfo>)> {
    let base_fields = WINDOW_FIELDS;
    let mut windows = Vec::new();
    let mut links = Vec::with_capacity(rows.len());
    let mut seen = HashSet::new();

    for row in rows {
        let session_id = match row.first() {
            Some(s) => SessionId::new(s)?,
            None => continue,
        };
        let window_id = match row.get(1) {
            Some(w) => WindowId::new(w)?,
            None => continue,
        };
        let name = row.get(2).cloned().unwrap_or_default();
        let width = parse_field::<usize>(row.get(3).map(String::as_str), "window_width")?;
        let height = parse_field::<usize>(row.get(4).map(String::as_str), "window_height")?;
        let pane_count = parse_field::<usize>(row.get(5).map(String::as_str), "window_panes")?;
        let layout = parse_field::<Layout>(row.get(6).map(String::as_str), "window_layout")?;
        let zoomed = row.get(7).is_some_and(|s| return s == "1");
        let index = parse_field::<usize>(row.get(8).map(String::as_str), "window_index")?;
        let active = row.get(9).is_some_and(|s| return s == "1");
        let flags = row.get(10).cloned().unwrap_or_default();

        let mut raw = HashMap::new();
        for (idx, extra_name) in opts.extra_fields.iter().enumerate() {
            if let Some(val) = row.get(base_fields.len().saturating_add(idx)) {
                raw.insert(extra_name.to_string(), val.clone());
            }
        }

        if seen.insert(window_id.clone()) {
            windows.push(WindowInfo {
                id: window_id.clone(),
                name: name.clone(),
                width,
                height,
                pane_count,
                layout,
                zoomed,
                raw: raw.clone(),
            });
        }

        links.push(WindowLinkInfo {
            session_id,
            window_id,
            window_name: name,
            index,
            active,
            flags,
            raw,
        });
    }

    return Ok((windows, links));
}

pub(crate) fn decode_panes(
    rows: Vec<Vec<String>>,
    extra_fields: &[String],
) -> Result<Vec<PaneInfo>> {
    let base_fields = PANE_FIELDS;
    let mut out = Vec::with_capacity(rows.len());

    for row in rows {
        let id = match row.first() {
            Some(p) => PaneId::new(p)?,
            None => continue,
        };
        let win_id = match row.get(1) {
            Some(w) => WindowId::new(w)?,
            None => continue,
        };

        let session_id =
            parse_optional_field::<SessionId>(row.get(2).map(String::as_str), "session_id")?;
        let session_name = row.get(3).filter(|s| return !s.is_empty()).cloned();
        let window_name = row.get(4).filter(|s| return !s.is_empty()).cloned();
        let window_index =
            parse_optional_field::<usize>(row.get(5).map(String::as_str), "window_index")?;
        let index = parse_field::<usize>(row.get(6).map(String::as_str), "pane_index")?;
        let title = row.get(7).cloned().unwrap_or_default();
        let current_path = parse_path_field(row.get(8).map(String::as_str), "pane_current_path")?;
        let current_command = row.get(9).cloned().unwrap_or_default();
        let pid = parse_optional_field::<u32>(row.get(10).map(String::as_str), "pane_pid")?;
        let tty = row.get(11).cloned().unwrap_or_default();
        let width = parse_field::<usize>(row.get(12).map(String::as_str), "pane_width")?;
        let height = parse_field::<usize>(row.get(13).map(String::as_str), "pane_height")?;
        let left = parse_field::<usize>(row.get(14).map(String::as_str), "pane_left")?;
        let top = parse_field::<usize>(row.get(15).map(String::as_str), "pane_top")?;
        let active = row.get(16).is_some_and(|s| return s == "1");
        let history_size = parse_field::<usize>(row.get(17).map(String::as_str), "history_size")?;
        let alternate = row.get(18).is_some_and(|s| return s == "1");
        let dead = row.get(19).is_some_and(|s| return s == "1");
        let dead_status =
            parse_optional_field::<i32>(row.get(20).map(String::as_str), "pane_dead_status")?;
        let cursor_x = parse_field::<usize>(row.get(21).map(String::as_str), "cursor_x")?;
        let cursor_y = parse_field::<usize>(row.get(22).map(String::as_str), "cursor_y")?;
        let mode = row.get(23).filter(|s| return !s.is_empty()).cloned();

        let selection_present = row.get(24).is_some_and(|s| return s == "1");
        let selection = if selection_present {
            Some(SelectionInfo {
                start_x: parse_field::<usize>(
                    row.get(25).map(String::as_str),
                    "selection_start_x",
                )?,
                start_y: parse_field::<usize>(
                    row.get(26).map(String::as_str),
                    "selection_start_y",
                )?,
                end_x: parse_field::<usize>(row.get(27).map(String::as_str), "selection_end_x")?,
                end_y: parse_field::<usize>(row.get(28).map(String::as_str), "selection_end_y")?,
                rectangle: row.get(29).is_some_and(|s| return s == "1"),
                scroll_position: parse_field::<usize>(
                    row.get(30).map(String::as_str),
                    "scroll_position",
                )?,
            })
        } else {
            None
        };

        let mut raw = HashMap::new();
        for (idx, extra_name) in extra_fields.iter().enumerate() {
            if let Some(val) = row.get(base_fields.len().saturating_add(idx)) {
                raw.insert(extra_name.clone(), val.clone());
            }
        }

        out.push(PaneInfo {
            id,
            window_id: win_id,
            session_id,
            session_name,
            window_name,
            window_index,
            index,
            title,
            current_path,
            current_command,
            pid,
            tty,
            width,
            height,
            left,
            top,
            active,
            history_size,
            alternate,
            dead,
            dead_status,
            cursor_x,
            cursor_y,
            mode,
            selection,
            raw,
        });
    }

    return Ok(out);
}

pub(crate) fn decode_clients(
    rows: Vec<Vec<String>>,
    opts: &QueryOptions,
) -> Result<Vec<ClientInfo>> {
    let base_fields = CLIENT_FIELDS;
    let mut out = Vec::with_capacity(rows.len());

    for row in rows {
        let Some(name_str) = row.first() else {
            continue;
        };
        let name = ClientName::new(name_str)?;
        let tty = row.get(1).cloned().unwrap_or_default();
        let pid = parse_optional_field::<u32>(row.get(2).map(String::as_str), "client_pid")?;
        let created = parse_field::<i64>(row.get(3).map(String::as_str), "client_created")?;
        let activity = parse_field::<i64>(row.get(4).map(String::as_str), "client_activity")?;
        // Control clients can omit terminal dimensions. Preserve zero for absence,
        // but reject malformed nonempty values.
        let width = parse_optional_field::<usize>(row.get(5).map(String::as_str), "client_width")?
            .unwrap_or(0);
        let height =
            parse_optional_field::<usize>(row.get(6).map(String::as_str), "client_height")?
                .unwrap_or(0);
        let session_id =
            parse_optional_field::<SessionId>(row.get(7).map(String::as_str), "session_id")?;
        let control = row.get(8).is_some_and(|s| return s == "1");
        let read_only = row.get(9).is_some_and(|s| return s == "1");
        let flags_str = row.get(10).cloned().unwrap_or_default();
        let flags = flags_str
            .split(',')
            .filter(|flag| return !flag.is_empty())
            .map(String::from)
            .collect();

        let mut raw = HashMap::new();
        for (idx, extra_name) in opts.extra_fields.iter().enumerate() {
            if let Some(val) = row.get(base_fields.len().saturating_add(idx)) {
                raw.insert(extra_name.to_string(), val.clone());
            }
        }

        out.push(ClientInfo {
            name,
            tty,
            pid,
            created,
            activity,
            width,
            height,
            session_id,
            control,
            read_only,
            flags,
            raw,
        });
    }

    return Ok(out);
}
