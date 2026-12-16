//! Batched tmux list queries and raw record reads.

use std::collections::HashMap;
use std::str;

use crate::buffers::BufferInfo;
use crate::command::{Command, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::environment::{
    EnvironmentEntry, EnvironmentScope, ListEnvironmentOptions, parse_shell_environment,
};
use crate::error::{Error, ObjectKind, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::handles::{Pane, Session, Window};
use crate::handles::{SessionId, WindowId};
use crate::options::{
    ListOptionOptions, OptionEntry, OptionTarget, OptionValue, Scope, parse_option_list,
    validate_user,
};
use crate::query::{
    CLIENT_FIELDS, PANE_FIELDS, QueryOptions, SESSION_FIELDS, WINDOW_FIELDS, decode_clients,
    decode_panes, decode_sessions, decode_windows_and_links,
};
use crate::records::{
    ClientInfo, ObservationOrigin, PaneInfo, SessionInfo, WindowInfo, WindowLinkInfo,
};
use crate::server::{IDENTITY_FIELDS, ReplyMode, Server, ServerIdentity, ServerInfo, Transport};
use crate::version::{Version, parse_version};
use crate::wire::records::read_record_bytes_fields;
use crate::wire::{parse_field, parse_optional_field, record_format, valid_string};
use std::os::unix::ffi::OsStrExt;

/// Selects lists to read in one tmux command sequence. `None` skips a list.
#[derive(Debug, Clone, Default)]
pub struct ReadRequest {
    /// Options for sessions, or `None` to skip them.
    pub sessions: Option<QueryOptions>,
    /// Options for windows and their session links, or `None` to skip them.
    pub windows: Option<QueryOptions>,
    /// Options for panes, or `None` to skip them.
    pub panes: Option<QueryOptions>,
    /// Options for clients, or `None` to skip them.
    pub clients: Option<QueryOptions>,
    /// Include paste buffers.
    pub buffers: bool,
    /// Raw projections, retained in request order.
    pub records: Vec<RecordQuery>,
    /// Server user options, deduplicated by name in the result.
    pub server_user_options: Vec<String>,
    /// Global session user options, deduplicated by name in the result.
    pub global_session_options: Vec<String>,
    /// Scoped scalar option reads.
    pub options: Vec<OptionReadRequest>,
    /// Scoped option listings.
    pub option_lists: Vec<OptionListRequest>,
    /// Scoped environment listings.
    pub environments: Vec<EnvironmentReadRequest>,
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
    /// Requested buffers.
    pub buffers: Option<Vec<BufferInfo>>,
    /// Requested projections in order.
    pub records: Vec<RecordSet>,
    /// Effective server user options.
    pub server_user_options: HashMap<String, Option<String>>,
    /// Effective global session user options.
    pub global_session_options: HashMap<String, Option<String>>,
    /// Scalar options in request order.
    pub options: Vec<OptionValue<String>>,
    /// Option listings in request order.
    pub option_lists: Vec<Vec<OptionEntry>>,
    /// Environment listings in request order.
    pub environments: Vec<Vec<EnvironmentEntry>>,
}

/// Scope for an option read.
#[derive(Debug, Clone)]
pub enum OptionReadTarget {
    /// Server options.
    Server,
    /// Global session defaults.
    GlobalSession,
    /// Global window defaults.
    GlobalWindow,
    /// Options for a session.
    Session(Session),
    /// Options for a window.
    Window(Window),
    /// Options for a pane.
    Pane(Pane),
}

/// A scoped scalar option.
#[derive(Debug, Clone)]
pub struct OptionReadRequest {
    /// Scope in which the option is read.
    pub target: OptionReadTarget,
    /// Native option name.
    pub name: String,
}

/// A scoped option listing.
#[derive(Debug, Clone)]
pub struct OptionListRequest {
    /// Scope to list.
    pub target: OptionReadTarget,
    /// Listing flags.
    pub options: ListOptionOptions,
}

/// Scope for an environment listing.
#[derive(Debug, Clone)]
pub enum EnvironmentReadTarget {
    /// Server-wide environment.
    Global,
    /// Session environment.
    Session(Session),
}

/// A scoped environment listing.
#[derive(Debug, Clone)]
pub struct EnvironmentReadRequest {
    /// Scope to list.
    pub target: EnvironmentReadTarget,
    /// Listing flags.
    pub options: ListEnvironmentOptions,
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
    pub version: Version,
    /// Values keyed by the requested field names.
    pub rows: Vec<HashMap<String, Vec<u8>>>,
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
    let command = Command::with_args(name, &args)?;
    // tmux reports "no sessions" for these global lists instead of returning
    // an empty list. Test the daemon context in the same command queue, so
    // subsequent sections still run and an absent daemon remains an error.
    let command = if scope.is_empty()
        && matches!(
            kind,
            ObjectKind::Session | ObjectKind::Window | ObjectKind::Pane
        ) {
        Command::with_args(
            "if-shell",
            &["-F", "#{!=:#{session_id},}", &command.to_control_line()?],
        )?
    } else {
        command
    };

    return Ok(ListRequest {
        kind,
        fields,
        options: QueryOptions {
            filter: options.filter.clone(),
            extra_fields: extras,
        },
        command,
    });
}

fn record_fields(input: &mut &[u8]) -> Result<Vec<Vec<u8>>> {
    return read_record_bytes_fields(input, input.len());
}

struct Section {
    commands: Vec<Command>,
    fields: Option<usize>,
}

fn target(
    server: &Server,
    target: &OptionReadTarget,
    identity: &mut Option<ServerIdentity>,
) -> Result<OptionTarget> {
    let (scope, id, observed, compatible) = match target {
        OptionReadTarget::Server => (Scope::Server, None, None, true),
        OptionReadTarget::GlobalSession => (Scope::GlobalSession, None, None, true),
        OptionReadTarget::GlobalWindow => (Scope::GlobalWindow, None, None, true),
        OptionReadTarget::Session(handle) => (
            Scope::Session,
            Some(handle.id().to_string()),
            Some(handle.observed_identity()),
            handle.same_origin(server, handle.observed_identity())
                && handle.server().observation_generation() == server.observation_generation(),
        ),
        OptionReadTarget::Window(handle) => (
            Scope::Window,
            Some(handle.id().to_string()),
            Some(handle.observed_identity()),
            handle.same_origin(server, handle.observed_identity())
                && handle.server().observation_generation() == server.observation_generation(),
        ),
        OptionReadTarget::Pane(handle) => (
            Scope::Pane,
            Some(handle.id().to_string()),
            Some(handle.observed_identity()),
            handle.same_origin(server, handle.observed_identity())
                && handle.server().observation_generation() == server.observation_generation(),
        ),
    };
    if !compatible {
        return Err(Error::ServerChanged);
    }
    if let Some(observed) = observed {
        if identity
            .as_ref()
            .is_some_and(|existing| return existing != observed)
        {
            return Err(Error::ServerChanged);
        }
        *identity = Some(observed.clone());
    }

    return Ok(OptionTarget {
        server: server.clone(),
        scope,
        target_id: id,
    });
}

fn marker() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| return Error::protocol_source("random marker", error))?;

    let mut result = String::from("TRST-READ-");
    for byte in bytes {
        use std::fmt::Write;
        write!(&mut result, "{byte:02x}")
            .map_err(|_| return Error::Protocol("marker formatting failed".to_string()))?;
    }

    return Ok(result);
}

fn command_size(server: &Server, sequence: &CommandSequence) -> usize {
    return server
        .base_args(StartPolicy::ExistingOnly)
        .iter()
        .chain(sequence.to_wire_args().iter())
        .map(|arg| return arg.as_os_str().as_bytes().len() + 1)
        .sum();
}

type RecordRows = Vec<Vec<Vec<u8>>>;

impl Server {
    fn read_sections(
        &self,
        sections: &[Section],
        expected: Option<ServerIdentity>,
        budget: &OperationBudget,
        boundary: &str,
    ) -> Result<(ServerInfo, Vec<Vec<u8>>)> {
        if sections.is_empty() {
            return Err(Error::InvalidArgument("empty read request".to_string()));
        }
        let control = self.transport() == Transport::Control;
        if control
            && sections
                .iter()
                .any(|section| return section.fields.is_none())
        {
            return Err(Error::TransportUnsupported(
                "option and environment reads".to_string(),
            ));
        }
        let cached = if control || self.observation_generation().is_some() {
            Some(self.probe_budget(budget)?)
        } else {
            None
        };
        if cached.as_ref().is_some_and(|info| {
            return expected
                .as_ref()
                .is_some_and(|id| return *id != info.identity);
        }) {
            return Err(Error::ServerChanged);
        }
        let mut info = cached;
        let mut results = Vec::with_capacity(sections.len());
        let mut index = 0;

        while index < sections.len() {
            let first = index;
            let mut commands = Vec::new();

            if info.is_none() {
                commands.push(Command::with_args(
                    "display-message",
                    &["-p", &record_format(&IDENTITY_FIELDS)],
                )?);
            }

            let guard_identity = info
                .as_ref()
                .map(|value| return &value.identity)
                .or(expected.as_ref())
                .or_else(|| return self.bound_identity());
            while let Some(section) = sections.get(index) {
                let terminal = if section.fields.is_some() {
                    "TRST1:0:"
                } else {
                    boundary
                };
                let end = if let Some(pid) = self.control_client_pid() {
                    Command::with_args(
                        "list-clients",
                        &[
                            "-F",
                            terminal,
                            "-f",
                            &format!("#{{==:#{{client_pid}},{pid}}}"),
                        ],
                    )?
                } else {
                    Command::with_args("display-message", &["-p", terminal])?
                };
                let mut candidate = commands.clone();
                candidate.extend(section.commands.iter().cloned());
                candidate.push(end);
                let seq = CommandSequence::new(candidate.clone());
                let wire = if let Some(identity) = guard_identity {
                    CommandSequence::new(vec![guard::wrap(&seq, &GuardSet::new(identity))?])
                } else {
                    seq
                };
                if !control && command_size(self, &wire) > 12 * 1024 {
                    if index == first {
                        return Err(Error::InputLimit);
                    }
                    break;
                }
                commands = candidate;
                index += 1;
            }

            let seq = CommandSequence::new(commands);
            let guarded = guard_identity.is_some();
            let wire = if let Some(identity) = guard_identity {
                CommandSequence::new(vec![guard::wrap(&seq, &GuardSet::new(identity))?])
            } else {
                seq
            };

            let mut response = self.run_dispatched(
                &wire,
                RunOptions {
                    start: StartPolicy::ExistingOnly,
                    input: None,
                },
                budget,
                ReplyMode::Records,
            )?;
            if guarded {
                guard::unwrap(&mut response, GuardScope::Server)?;
            }
            response.check_success("read")?;
            let mut input = response.stdout.as_slice();

            if info.is_none() {
                let row = record_fields(&mut input)?;
                let identity = self.verified_identity(&row)?;
                if expected
                    .as_ref()
                    .is_some_and(|expected| return expected != &identity)
                {
                    return Err(Error::ServerChanged);
                }
                info = Some(ServerInfo {
                    version: parse_version(&identity.version),
                    identity,
                    raw: row,
                });
            }

            for section in sections.iter().skip(first).take(index - first) {
                if let Some(fields) = section.fields {
                    let start = input;

                    loop {
                        let before = input;
                        let row = record_fields(&mut input)?;
                        if row.is_empty() {
                            let consumed = start.len() - before.len();
                            let prefix = start.get(..consumed).ok_or_else(|| {
                                return Error::Record("invalid read boundary".to_string());
                            })?;
                            results.push(prefix.to_vec());
                            break;
                        }
                        if row.len() != fields {
                            return Err(Error::Record(
                                "read record field count mismatch".to_string(),
                            ));
                        }
                    }
                } else {
                    let terminator = format!("{boundary}\n");
                    let pos = input
                        .windows(terminator.len())
                        .enumerate()
                        .find_map(|(index, window)| {
                            return (window == terminator.as_bytes()
                                && (index == 0 || input.get(index - 1) == Some(&b'\n')))
                            .then_some(index);
                        })
                        .ok_or_else(|| return Error::Record("missing read boundary".to_string()))?;
                    let (data, rest) = input.split_at_checked(pos).ok_or_else(|| {
                        return Error::Record("invalid read boundary".to_string());
                    })?;
                    results.push(data.to_vec());
                    input = rest.get(terminator.len()..).ok_or_else(|| {
                        return Error::Record("invalid read boundary".to_string());
                    })?;
                }
            }

            if !input.is_empty() {
                return Err(Error::Record("unexpected read data".to_string()));
            }
        }

        return Ok((
            info.ok_or_else(|| return Error::Record("missing identity".to_string()))?,
            results,
        ));
    }

    fn read_lists(&self, requests: &[ListRequest]) -> Result<(ServerInfo, Vec<RecordRows>)> {
        let sections: Vec<_> = requests
            .iter()
            .map(|request| {
                return Section {
                    commands: vec![request.command.clone()],
                    fields: Some(request.fields.len()),
                };
            })
            .collect();
        let budget = OperationBudget::new(self.limits())?;
        let boundary = marker()?;
        let execute = || return self.read_sections(&sections, None, &budget, &boundary);
        let (info, outputs) = match execute() {
            Err(error) if matches!(error.root_cause(), Error::Record(_)) => execute()?,
            result => result?,
        };
        let groups = outputs
            .into_iter()
            .map(|output| {
                let mut input = output.as_slice();
                let mut rows = Vec::new();
                while !input.is_empty() {
                    rows.push(record_fields(&mut input)?);
                }
                return Ok(rows);
            })
            .collect::<Result<Vec<_>>>()?;

        return Ok((info, groups));
    }

    /// Reads selected object lists in one command sequence with a verified identity record.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty request, invalid query options, a changed daemon,
    /// a failed tmux command, or malformed response records.
    pub fn read(&self, request: ReadRequest) -> Result<ReadResult> {
        let budget = OperationBudget::new(self.limits())?;
        return self.read_with_budget(request, &budget);
    }

    pub(crate) fn read_with_budget(
        &self,
        request: ReadRequest,
        budget: &OperationBudget,
    ) -> Result<ReadResult> {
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

        let boundary = marker()?;
        let pair_boundary = format!("{boundary}-PAIR");
        let mut sections: Vec<Section> = requests
            .iter()
            .map(|part| {
                return Section {
                    commands: vec![part.command.clone()],
                    fields: Some(part.fields.len()),
                };
            })
            .collect();
        if request.buffers {
            let format = record_format(&["buffer_name", "buffer_size", "buffer_created"]);
            sections.push(Section {
                commands: vec![Command::with_args("list-buffers", &["-F", &format])?],
                fields: Some(3),
            });
        }

        let mut projections = Vec::new();

        for query in &request.records {
            let (fields, _) = fields_with_extra(&[], &query.fields)?;
            let references: Vec<_> = fields.iter().map(String::as_str).collect();
            let options = QueryOptions {
                filter: query.filter.clone(),
                extra_fields: Vec::new(),
            };
            let part = list_request(query.kind, &references, &options, &[])?;
            sections.push(Section {
                commands: vec![part.command],
                fields: Some(fields.len()),
            });
            projections.push(fields);
        }

        let mut expected = self.bound_identity().cloned();
        let mut scalar_targets = Vec::new();
        for (scope, names) in [
            (OptionReadTarget::Server, &request.server_user_options),
            (
                OptionReadTarget::GlobalSession,
                &request.global_session_options,
            ),
        ] {
            for name in names {
                validate_user(name)?;

                let t = target(self, &scope, &mut expected)?;
                sections.push(Section {
                    commands: vec![
                        t.scalar_command(name, false)?,
                        Command::with_args("display-message", &["-p", &pair_boundary])?,
                        t.scalar_command(name, true)?,
                    ],
                    fields: None,
                });
                scalar_targets.push((t, name.clone()));
            }
        }

        for option in &request.options {
            let t = target(self, &option.target, &mut expected)?;
            sections.push(Section {
                commands: vec![
                    t.scalar_command(&option.name, false)?,
                    Command::with_args("display-message", &["-p", &pair_boundary])?,
                    t.scalar_command(&option.name, true)?,
                ],
                fields: None,
            });
            scalar_targets.push((t, option.name.clone()));
        }

        for listing in &request.option_lists {
            let t = target(self, &listing.target, &mut expected)?;
            sections.push(Section {
                commands: vec![t.list_command(listing.options)?],
                fields: None,
            });
        }

        for environment in &request.environments {
            let scope = match &environment.target {
                EnvironmentReadTarget::Global => EnvironmentScope::global(self.clone()),
                EnvironmentReadTarget::Session(handle) => {
                    target(
                        self,
                        &OptionReadTarget::Session(handle.clone()),
                        &mut expected,
                    )?;
                    EnvironmentScope::session(self.clone(), handle.id().clone())
                }
            };
            sections.push(Section {
                commands: vec![scope.list_command(environment.options)?],
                fields: None,
            });
        }

        let execute = || return self.read_sections(&sections, expected.clone(), budget, &boundary);
        let (server, output) = match execute() {
            Err(error) if matches!(error.root_cause(), Error::Record(_)) => execute()?,
            result => result?,
        };
        let mut output = output.into_iter();
        let mut groups = Vec::with_capacity(requests.len());

        for _ in &requests {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing list".to_string()))?;

            let mut input = bytes.as_slice();
            let mut rows = Vec::new();
            while !input.is_empty() {
                rows.push(record_fields(&mut input)?);
            }
            groups.push(rows);
        }

        let buffers = if request.buffers {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing buffers".to_string()))?;
            let mut input = bytes.as_slice();
            let mut buffers = Vec::new();

            while !input.is_empty() {
                let row = record_fields(&mut input)?;
                let text = |index: usize| -> Result<&str> {
                    let field = row.get(index).ok_or_else(|| {
                        return Error::Record("buffer record field count mismatch".to_string());
                    })?;
                    return str::from_utf8(field).map_err(|error| {
                        return Error::protocol_source("invalid UTF-8 in buffer record", error);
                    });
                };
                let size = parse_field(Some(text(1)?), "buffer_size")?;
                let created = parse_optional_field(Some(text(2)?), "buffer_created")?;
                buffers.push(BufferInfo {
                    name: text(0)?.to_string(),
                    size,
                    created,
                });
            }

            Some(buffers)
        } else {
            None
        };

        let mut records = Vec::new();

        for fields in projections {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing projection".to_string()))?;

            let mut input = bytes.as_slice();
            let mut rows = Vec::new();
            while !input.is_empty() {
                rows.push(
                    fields
                        .iter()
                        .cloned()
                        .zip(record_fields(&mut input)?)
                        .collect(),
                );
            }
            records.push(RecordSet {
                identity: server.identity.clone(),
                version: server.version.clone(),
                rows,
            });
        }

        let mut scalar_values = Vec::new();

        for (target, name) in scalar_targets {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing scalar".to_string()))?;
            let text = str::from_utf8(&bytes).map_err(|error| {
                return Error::protocol_source("invalid UTF-8 in scalar option", error);
            })?;
            let (local, effective) = text
                .split_once(&format!("{pair_boundary}\n"))
                .ok_or_else(|| return Error::Record("missing scalar boundary".to_string()))?;
            scalar_values.push(target.scalar_value(&name, local, effective)?);
        }

        let mut scalars = scalar_values.into_iter();
        let mut server_user_options = HashMap::new();
        for name in &request.server_user_options {
            server_user_options.insert(
                name.clone(),
                scalars
                    .next()
                    .ok_or_else(|| return Error::Record("missing scalar".to_string()))?
                    .effective,
            );
        }

        let mut global_session_options = HashMap::new();
        for name in &request.global_session_options {
            global_session_options.insert(
                name.clone(),
                scalars
                    .next()
                    .ok_or_else(|| return Error::Record("missing scalar".to_string()))?
                    .effective,
            );
        }

        let options = scalars.collect();
        let mut option_lists = Vec::new();

        for _ in &request.option_lists {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing option list".to_string()))?;
            option_lists.push(parse_option_list(str::from_utf8(&bytes).map_err(
                |error| return Error::protocol_source("invalid UTF-8 in option list", error),
            )?));
        }

        let mut environments = Vec::new();

        for environment in &request.environments {
            let bytes = output
                .next()
                .ok_or_else(|| return Error::Record("missing environment".to_string()))?;
            environments.push(parse_shell_environment(
                str::from_utf8(&bytes).map_err(|error| {
                    return Error::protocol_source("invalid UTF-8 in environment", error);
                })?,
                environment.options.hidden,
            )?);
        }

        let origin = ObservationOrigin {
            identity: server.identity.clone(),
            endpoint: self.endpoint().clone(),
            generation: self.observation_generation(),
        };
        let mut sessions = None;
        let mut windows = None;
        let mut links = None;
        let mut panes = None;

        let mut clients = None;
        for (part, rows) in requests.iter().zip(groups) {
            match part.kind {
                ObjectKind::Session => {
                    sessions = Some(decode_sessions(&origin, rows, &part.options)?);
                }
                ObjectKind::Window => {
                    let (win, linked) = decode_windows_and_links(&origin, rows, &part.options)?;
                    windows = Some(win);
                    links = Some(linked);
                }
                ObjectKind::Pane => {
                    panes = Some(decode_panes(&origin, rows, &part.options.extra_fields)?);
                }
                ObjectKind::Client => clients = Some(decode_clients(&origin, rows, &part.options)?),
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
            buffers,
            records,
            server_user_options,
            global_session_options,
            options,
            option_lists,
            environments,
        });
    }

    /// Reads named format fields without decoding them into typed objects.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid field names or object kinds, a changed daemon,
    /// a failed tmux command, or malformed response records.
    pub fn query_records(&self, query: RecordQuery) -> Result<RecordSet> {
        let result = self.read(ReadRequest {
            records: vec![query],
            ..Default::default()
        })?;
        return result
            .records
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Record("missing projection".to_string()));
    }

    fn panes_in_scope_with(&self, scope: &[&str], options: &QueryOptions) -> Result<Vec<PaneInfo>> {
        let part = list_request(ObjectKind::Pane, &PANE_FIELDS, options, scope)?;
        let extra_fields = part.options.extra_fields.clone();
        let (server, groups) = self.read_lists(&[part])?;
        let origin = ObservationOrigin {
            identity: server.identity,
            endpoint: self.endpoint().clone(),
            generation: self.observation_generation(),
        };
        let rows = groups.into_iter().next().ok_or_else(|| {
            return Error::Protocol("missing pane query result".to_string());
        })?;

        return decode_panes(&origin, rows, &extra_fields);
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
