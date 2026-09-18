//! Query options, listing operations, format expression evaluations, and session creation.

use std::collections::HashMap;

use crate::command::{Command, RunOptions, StartPolicy};
use crate::create::{NewSessionOptions, build_program_args};
use crate::error::{Error, Result};
use crate::handles::{ClientName, PaneID, Session, SessionID, WindowID};
use crate::layout::Layout;
use crate::records::{ClientInfo, PaneInfo, SelectionInfo, SessionInfo, WindowInfo};
use crate::server::Server;
use crate::wire::{expressions_format, literal_format, parse_records, record_format, valid_string};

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
    pub fn new_session(&self, opts: NewSessionOptions) -> Result<Session> {
        let mut args = vec![
            "-d".to_string(),
            "-P".to_string(),
            "-F".to_string(),
            "#{session_id}".to_string(),
        ];

        if let Some(name) = &opts.name {
            if !valid_string(name) || name.contains([':', '.', '\\']) {
                return Err(Error::InvalidArgument(format!(
                    "invalid session name: {name:?}"
                )));
            }
            args.push("-s".to_string());
            args.push(literal_format(name));
        }

        if let Some(win) = &opts.window {
            if !valid_string(win) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".to_string());
            args.push(literal_format(win));
        }

        if let Some(size) = opts.size {
            if size.width > 0 {
                args.push("-x".to_string());
                args.push(size.width.to_string());
            }
            if size.height > 0 {
                args.push("-y".to_string());
                args.push(size.height.to_string());
            }
        }

        if let Some(grp) = &opts.group {
            args.push("-t".to_string());
            args.push(grp.clone());
        }

        if opts.attach_if_exists {
            args.push("-A".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.session_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        let cmd = Command::new("new-session", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: opts.start,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "new-session".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        let out = res.stdout_string()?;
        let id_str = out.trim();
        let session_id = SessionID::new(id_str)?;

        return Ok(Session::from_id(self.clone(), session_id));
    }

    /// Checks if a session with the given name or ID exists via `has-session`.
    pub fn has_session(&self, name_or_id: &str) -> Result<bool> {
        if !valid_string(name_or_id) || name_or_id.is_empty() {
            return Ok(false);
        }

        let cmd = Command::new("has-session", &["-t", name_or_id])?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(res.exit_code == Some(0));
    }

    /// Finds an existing session by name or ID.
    pub fn find_session(&self, name_or_id: &str) -> Result<Session> {
        let sessions = self.sessions()?;
        for s in sessions {
            if s.id.as_str() == name_or_id || s.name == name_or_id {
                return Ok(s.handle(self.clone()));
            }
        }
        return Err(Error::NotFound(format!("session {name_or_id:?} not found")));
    }

    /// Lists all active sessions on this server.
    pub fn sessions(&self) -> Result<Vec<SessionInfo>> {
        return self.sessions_with(&QueryOptions::default());
    }

    /// Lists active sessions matching the given query options.
    pub fn sessions_with(&self, opts: &QueryOptions) -> Result<Vec<SessionInfo>> {
        let base_fields = [
            "session_id",
            "session_name",
            "session_path",
            "session_created",
            "session_activity",
            "session_attached",
            "session_windows",
            "session_group",
        ];
        let mut fields: Vec<&str> = base_fields.to_vec();
        for f in &opts.extra_fields {
            fields.push(f.as_str());
        }

        let fmt = record_format(&fields);
        let mut args = vec!["-F".to_string(), fmt];
        if let Some(f) = &opts.filter {
            args.push("-f".to_string());
            args.push(f.clone());
        }

        let cmd = Command::new("list-sessions", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let id = match row.first() {
                Some(s) => SessionID::new(s)?,
                None => continue,
            };
            let name = row.get(1).cloned().unwrap_or_default();
            let path = row.get(2).cloned().unwrap_or_default();
            let created = row
                .get(3)
                .and_then(|s| return s.parse::<i64>().ok())
                .unwrap_or(0);
            let activity = row
                .get(4)
                .and_then(|s| return s.parse::<i64>().ok())
                .unwrap_or(0);
            let attached = row
                .get(5)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let window_count = row
                .get(6)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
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

    /// Lists all windows across all sessions on this server.
    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        return self.windows_with(&QueryOptions::default());
    }

    /// Lists windows matching the query options.
    pub fn windows_with(&self, opts: &QueryOptions) -> Result<Vec<WindowInfo>> {
        let base_fields = [
            "window_id",
            "window_name",
            "window_width",
            "window_height",
            "window_panes",
            "window_layout",
            "window_zoomed_flag",
        ];
        let mut fields: Vec<&str> = base_fields.to_vec();
        for f in &opts.extra_fields {
            fields.push(f.as_str());
        }

        let fmt = record_format(&fields);
        let mut args = vec!["-a".to_string(), "-F".to_string(), fmt];
        if let Some(f) = &opts.filter {
            args.push("-f".to_string());
            args.push(f.clone());
        }

        let cmd = Command::new("list-windows", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let id = match row.first() {
                Some(w) => WindowID::new(w)?,
                None => continue,
            };
            let name = row.get(1).cloned().unwrap_or_default();
            let width = row
                .get(2)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let height = row
                .get(3)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let pane_count = row
                .get(4)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let layout = row
                .get(5)
                .cloned()
                .and_then(|s| return Layout::new(s).ok())
                .unwrap_or_default();
            let zoomed = row.get(6).is_some_and(|s| return s == "1");

            let mut raw = HashMap::new();
            for (idx, extra_name) in opts.extra_fields.iter().enumerate() {
                if let Some(val) = row.get(base_fields.len().saturating_add(idx)) {
                    raw.insert(extra_name.to_string(), val.clone());
                }
            }

            out.push(WindowInfo {
                id,
                name,
                width,
                height,
                pane_count,
                layout,
                zoomed,
                raw,
            });
        }

        return Ok(out);
    }

    /// Lists all panes across all windows and sessions.
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        return self.panes_with(&QueryOptions::default());
    }

    /// Lists panes matching the query options.
    pub fn panes_with(&self, opts: &QueryOptions) -> Result<Vec<PaneInfo>> {
        let mut args = vec!["-a".to_string()];
        if let Some(f) = &opts.filter {
            args.push("-f".to_string());
            args.push(f.clone());
        }
        return self.list_panes_internal(args, &opts.extra_fields);
    }

    /// Lists all panes within a specific session.
    pub fn panes_in_session(&self, session_id: &SessionID) -> Result<Vec<PaneInfo>> {
        let args = vec![
            "-s".to_string(),
            "-t".to_string(),
            session_id.as_str().to_string(),
        ];
        return self.list_panes_internal(args, &[]);
    }

    /// Lists all panes within a specific window.
    pub fn panes_in_window(&self, window_id: &WindowID) -> Result<Vec<PaneInfo>> {
        let args = vec!["-t".to_string(), window_id.as_str().to_string()];
        return self.list_panes_internal(args, &[]);
    }

    fn list_panes_internal(
        &self,
        mut args: Vec<String>,
        extra_fields: &[String],
    ) -> Result<Vec<PaneInfo>> {
        let base_fields = [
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

        let mut fields: Vec<&str> = base_fields.to_vec();
        for f in extra_fields {
            fields.push(f.as_str());
        }

        let fmt = record_format(&fields);
        args.push("-F".to_string());
        args.push(fmt);

        let cmd = Command::new("list-panes", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let id = match row.first() {
                Some(p) => PaneID::new(p)?,
                None => continue,
            };
            let win_id = match row.get(1) {
                Some(w) => WindowID::new(w)?,
                None => continue,
            };

            let session_id = row.get(2).and_then(|s| return SessionID::new(s).ok());
            let session_name = row.get(3).filter(|s| return !s.is_empty()).cloned();
            let window_name = row.get(4).filter(|s| return !s.is_empty()).cloned();
            let window_index = row.get(5).and_then(|s| return s.parse::<usize>().ok());
            let index = row
                .get(6)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let title = row.get(7).cloned().unwrap_or_default();
            let current_path = row.get(8).cloned().unwrap_or_default();
            let current_command = row.get(9).cloned().unwrap_or_default();
            let pid = row.get(10).and_then(|s| return s.parse::<u32>().ok());
            let tty = row.get(11).cloned().unwrap_or_default();
            let width = row
                .get(12)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let height = row
                .get(13)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let left = row
                .get(14)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let top = row
                .get(15)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let active = row.get(16).is_some_and(|s| return s == "1");
            let history_size = row
                .get(17)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let alternate = row.get(18).is_some_and(|s| return s == "1");
            let dead = row.get(19).is_some_and(|s| return s == "1");
            let dead_status = row.get(20).and_then(|s| return s.parse::<i32>().ok());
            let cursor_x = row
                .get(21)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let cursor_y = row
                .get(22)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let mode = row.get(23).filter(|s| return !s.is_empty()).cloned();

            let selection_present = row.get(24).is_some_and(|s| return s == "1");
            let selection = if selection_present {
                Some(SelectionInfo {
                    start_x: row
                        .get(25)
                        .and_then(|s| return s.parse::<usize>().ok())
                        .unwrap_or(0),
                    start_y: row
                        .get(26)
                        .and_then(|s| return s.parse::<usize>().ok())
                        .unwrap_or(0),
                    end_x: row
                        .get(27)
                        .and_then(|s| return s.parse::<usize>().ok())
                        .unwrap_or(0),
                    end_y: row
                        .get(28)
                        .and_then(|s| return s.parse::<usize>().ok())
                        .unwrap_or(0),
                    rectangle: row.get(29).is_some_and(|s| return s == "1"),
                    scroll_position: row
                        .get(30)
                        .and_then(|s| return s.parse::<usize>().ok())
                        .unwrap_or(0),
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

    /// Lists all attached clients on this server.
    pub fn clients(&self) -> Result<Vec<ClientInfo>> {
        return self.clients_with(&QueryOptions::default());
    }

    /// Lists clients matching the query options.
    pub fn clients_with(&self, opts: &QueryOptions) -> Result<Vec<ClientInfo>> {
        let base_fields = [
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

        let mut fields: Vec<&str> = base_fields.to_vec();
        for f in &opts.extra_fields {
            fields.push(f.as_str());
        }

        let fmt = record_format(&fields);
        let mut args = vec!["-F".to_string(), fmt];
        if let Some(f) = &opts.filter {
            args.push("-f".to_string());
            args.push(f.clone());
        }

        let cmd = Command::new("list-clients", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let Some(name_str) = row.first() else {
                continue;
            };
            let name = ClientName::new(name_str)?;
            let tty = row.get(1).cloned().unwrap_or_default();
            let pid = row.get(2).and_then(|s| return s.parse::<u32>().ok());
            let created = row
                .get(3)
                .and_then(|s| return s.parse::<i64>().ok())
                .unwrap_or(0);
            let activity = row
                .get(4)
                .and_then(|s| return s.parse::<i64>().ok())
                .unwrap_or(0);
            let width = row
                .get(5)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let height = row
                .get(6)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let session_id = row.get(7).and_then(|s| return SessionID::new(s).ok());
            let control = row.get(8).is_some_and(|s| return s == "1");
            let read_only = row.get(9).is_some_and(|s| return s == "1");
            let flags_str = row.get(10).cloned().unwrap_or_default();
            let flags = flags_str.split(',').map(String::from).collect();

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

    /// Evaluates a single format expression string against a target.
    pub fn format(&self, target: Option<&str>, expr: &str) -> Result<String> {
        let results = self.format_multi(target, &[expr])?;
        return results
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("missing format expansion result".to_string()));
    }

    /// Evaluates multiple format expressions against a target.
    pub fn format_multi(&self, target: Option<&str>, exprs: &[&str]) -> Result<Vec<String>> {
        let fmt = expressions_format(exprs);
        let mut args = Vec::new();
        if let Some(t) = target {
            args.push("-t");
            args.push(t);
        }
        args.push("-p");
        args.push(&fmt);

        let cmd = Command::new("display-message", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "display-message".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        let rows = parse_records(&res.stdout, exprs.len())?;
        return rows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("empty format evaluation response".to_string()));
    }
}
