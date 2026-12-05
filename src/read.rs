//! Batched tmux list queries and raw record reads.

use std::collections::HashMap;

use crate::command::{Command, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, ObjectKind, Result};
use crate::handles::{SessionId, WindowId};
use crate::query::{
    CLIENT_FIELDS, PANE_FIELDS, QueryOptions, SESSION_FIELDS, WINDOW_FIELDS, decode_clients,
    decode_panes, decode_sessions, decode_windows_and_links,
};
use crate::records::{ClientInfo, PaneInfo, SessionInfo, WindowInfo, WindowLinkInfo};
use crate::server::{IDENTITY_FIELDS, Server, ServerIdentity, ServerInfo};
use crate::wire::records::read_record_bytes_fields;
use crate::wire::{record_format, valid_string};

/// Selects lists to read in one tmux command sequence. `None` skips a list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadRequest {
    /// Options for sessions, or `None` to skip them.
    pub sessions: Option<QueryOptions>,
    /// Options for windows and their session links, or `None` to skip them.
    pub windows: Option<QueryOptions>,
    /// Options for panes, or `None` to skip them.
    pub panes: Option<QueryOptions>,
    /// Options for clients, or `None` to skip them.
    pub clients: Option<QueryOptions>,
}

/// Lists read together with the daemon identity from the same command sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    /// Identity and version observed by this read.
    pub server: ServerInfo,
    /// Requested sessions, including an empty list when none matched.
    pub sessions: Option<Vec<SessionInfo>>,
    /// Requested windows, deduplicated across sessions.
    pub windows: Option<Vec<WindowInfo>>,
    /// Session slots for requested windows.
    pub links: Option<Vec<WindowLinkInfo>>,
    /// Requested panes.
    pub panes: Option<Vec<PaneInfo>>,
    /// Requested clients.
    pub clients: Option<Vec<ClientInfo>>,
}

/// Fields and server-side filter for a raw object list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordQuery {
    /// Object to list; window links are not independently queryable.
    pub kind: ObjectKind,
    /// Tmux format field names to include in each row.
    pub fields: Vec<String>,
    /// Optional tmux filter expression.
    pub filter: Option<String>,
}

/// Raw format records with the identity observed during the query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSet {
    /// Verified daemon identity.
    pub identity: ServerIdentity,
    /// Daemon version.
    pub version: String,
    /// Values keyed by the requested field names.
    pub rows: Vec<HashMap<String, String>>,
}

struct ListRequest {
    kind: ObjectKind,
    fields: Vec<String>,
    options: QueryOptions,
    command: Command,
}

fn valid_field(field: &str) -> bool {
    return !field.is_empty()
        && field.bytes().all(|b| {
            return b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@');
        });
}

fn fields_with_extra(base: &[&str], extra: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    let mut fields = base
        .iter()
        .map(|s| return (*s).to_string())
        .collect::<Vec<_>>();

    let mut added = Vec::new();

    for field in extra {
        if !valid_field(field) {
            return Err(Error::InvalidArgument(
                "invalid format field name".to_string(),
            ));
        }
        fields.push(field.clone());
        added.push(field.clone());
    }
    if fields.is_empty() || fields.len() > 1024 {
        return Err(Error::InvalidArgument(
            "invalid record field count".to_string(),
        ));
    }
    return Ok((fields, added));
}

fn list_request(
    kind: ObjectKind,
    base: &[&str],
    options: &QueryOptions,
    scope: &[&str],
) -> Result<ListRequest> {
    let (fields, extras) = fields_with_extra(base, &options.extra_fields)?;
    let mut args = match kind {
        ObjectKind::Window | ObjectKind::Pane if scope.is_empty() => vec!["-a".to_string()],
        _ => Vec::new(),
    };
    args.extend(scope.iter().map(|s| return (*s).to_string()));
    if let Some(filter) = &options.filter {
        if !valid_string(filter) {
            return Err(Error::InvalidArgument("invalid query filter".to_string()));
        }
        args.push("-f".to_string());
        args.push(filter.clone());
    }
    args.push("-F".to_string());
    args.push(record_format(
        &fields.iter().map(String::as_str).collect::<Vec<_>>(),
    ));

    let name = match kind {
        ObjectKind::Session => "list-sessions",
        ObjectKind::Window => "list-windows",
        ObjectKind::Pane => "list-panes",
        ObjectKind::Client => "list-clients",
        ObjectKind::WindowLink => {
            return Err(Error::InvalidArgument(
                "invalid record object kind".to_string(),
            ));
        }
    };
    return Ok(ListRequest {
        kind,
        fields,
        options: QueryOptions {
            filter: options.filter.clone(),
            extra_fields: extras,
        },
        command: Command::with_args(name, &args)?,
    });
}

fn record_fields(input: &mut &[u8]) -> Result<Vec<String>> {
    let bytes = read_record_bytes_fields(input, input.len())?;
    return bytes
        .into_iter()
        .map(|field| {
            return String::from_utf8(field).map_err(Error::RecordEncoding);
        })
        .collect();
}

impl Server {
    fn read_lists(&self, requests: &[ListRequest]) -> Result<(ServerInfo, Vec<Vec<Vec<String>>>)> {
        if requests.is_empty() {
            return Err(Error::InvalidArgument("empty read request".to_string()));
        }
        let identity =
            Command::with_args("display-message", &["-p", &record_format(&IDENTITY_FIELDS)])?;
        let boundary = Command::with_args("display-message", &["-p", "TRST1:0:"])?;
        let mut commands = Vec::with_capacity(requests.len().saturating_mul(2));
        commands.push(identity);

        for (index, request) in requests.iter().enumerate() {
            if index > 0 {
                commands.push(boundary.clone());
            }
            commands.push(request.command.clone());
        }
        let sequence = CommandSequence::new(commands);
        let result = self.run_sequence_with(
            &sequence,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        result.check_success("read")?;
        let mut input = result.stdout.as_slice();
        let identity = record_fields(&mut input)?;
        let verified = self.verified_identity(&identity)?;
        let info = ServerInfo {
            version: verified.version.clone(),
            identity: verified,
            raw: identity,
        };
        let mut groups = vec![Vec::new(); requests.len()];

        let mut current = 0usize;

        while !input.is_empty() {
            let row = record_fields(&mut input)?;
            if row.is_empty() {
                current += 1;
                if current >= requests.len() {
                    return Err(Error::Protocol("unexpected read boundary".to_string()));
                }
                continue;
            }

            let request = requests.get(current).ok_or_else(|| {
                return Error::Protocol("unexpected read record".to_string());
            })?;
            if row.len() != request.fields.len() {
                return Err(Error::Protocol(
                    "read record field count mismatch".to_string(),
                ));
            }
            let group = groups.get_mut(current).ok_or_else(|| {
                return Error::Protocol("unexpected read record".to_string());
            })?;
            group.push(row);
        }

        if current + 1 != requests.len() {
            return Err(Error::Protocol("missing read boundary".to_string()));
        }
        return Ok((info, groups));
    }

    /// Reads selected object lists in one command sequence with a verified identity record.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty request, invalid query options, a changed daemon,
    /// a failed tmux command, or malformed response records.
    pub fn read(&self, request: ReadRequest) -> Result<ReadResult> {
        let mut requests = Vec::new();

        if let Some(options) = &request.sessions {
            requests.push(list_request(
                ObjectKind::Session,
                &SESSION_FIELDS,
                options,
                &[],
            )?);
        }
        if let Some(options) = &request.windows {
            requests.push(list_request(
                ObjectKind::Window,
                &WINDOW_FIELDS,
                options,
                &[],
            )?);
        }
        if let Some(options) = &request.panes {
            requests.push(list_request(ObjectKind::Pane, &PANE_FIELDS, options, &[])?);
        }
        if let Some(options) = &request.clients {
            requests.push(list_request(
                ObjectKind::Client,
                &CLIENT_FIELDS,
                options,
                &[],
            )?);
        }
        let (server, groups) = self.read_lists(&requests)?;
        let mut sessions = None;
        let mut windows = None;
        let mut links = None;
        let mut panes = None;

        let mut clients = None;
        for (part, rows) in requests.iter().zip(groups) {
            match part.kind {
                ObjectKind::Session => sessions = Some(decode_sessions(rows, &part.options)?),
                ObjectKind::Window => {
                    let (win, linked) = decode_windows_and_links(rows, &part.options)?;
                    windows = Some(win);
                    links = Some(linked);
                }
                ObjectKind::Pane => panes = Some(decode_panes(rows, &part.options.extra_fields)?),
                ObjectKind::Client => clients = Some(decode_clients(rows, &part.options)?),
                ObjectKind::WindowLink => {
                    return Err(Error::InvalidArgument(
                        "invalid record object kind".to_string(),
                    ));
                }
            }
        }
        return Ok(ReadResult {
            server,
            sessions,
            windows,
            links,
            panes,
            clients,
        });
    }

    /// Reads named format fields without decoding them into typed objects.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid field names or object kinds, a changed daemon,
    /// a failed tmux command, or malformed response records.
    pub fn query_records(&self, query: RecordQuery) -> Result<RecordSet> {
        let (fields, _) = fields_with_extra(&[], &query.fields)?;
        let options = QueryOptions {
            filter: query.filter,
            extra_fields: Vec::new(),
        };
        let field_refs = fields.iter().map(String::as_str).collect::<Vec<_>>();
        let part = list_request(query.kind, &field_refs, &options, &[])?;
        let (server, groups) = self.read_lists(&[part])?;
        let rows = groups.into_iter().next().ok_or_else(|| {
            return Error::Protocol("missing record query result".to_string());
        })?;

        return Ok(RecordSet {
            version: server.version,
            identity: server.identity,
            rows: rows
                .into_iter()
                .map(|row| return fields.iter().cloned().zip(row).collect())
                .collect(),
        });
    }

    fn panes_in_scope_with(&self, scope: &[&str], options: &QueryOptions) -> Result<Vec<PaneInfo>> {
        let part = list_request(ObjectKind::Pane, &PANE_FIELDS, options, scope)?;
        let extra_fields = part.options.extra_fields.clone();
        let (_, groups) = self.read_lists(&[part])?;
        let rows = groups.into_iter().next().ok_or_else(|| {
            return Error::Protocol("missing pane query result".to_string());
        })?;

        return decode_panes(rows, &extra_fields);
    }

    pub(crate) fn panes_in_session_with(
        &self,
        session: &SessionId,
        options: &QueryOptions,
    ) -> Result<Vec<PaneInfo>> {
        return self.panes_in_scope_with(&["-s", "-t", session.as_str()], options);
    }

    pub(crate) fn panes_in_window_with(&self, window: &WindowId) -> Result<Vec<PaneInfo>> {
        return self.panes_in_scope_with(&["-t", window.as_str()], &QueryOptions::default());
    }
}
