//! Point-in-time observation of all entities on a tmux server.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::error::{Error, ObjectKind, Result};
use crate::guard::ClientCheck;
use crate::handles::inner::Handle;
use crate::handles::{
    Client, ClientName, Pane, PaneId, Session, SessionId, Window, WindowId, WindowLink,
};
use crate::query::QueryOptions;
use crate::read::ReadRequest;
use crate::records::{ClientInfo, PaneInfo, SessionInfo, WindowInfo, WindowLinkInfo};
use crate::server::{Server, ServerIdentity};

const MAX_MISSING_REFERENCES: usize = 128;

/// Consistency state of a snapshot observation graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Consistency {
    /// All observed cross-references resolved cleanly without contradiction.
    #[default]
    Consistent,
    /// Concurrent graph changes occurred during collection, leaving dangling references.
    Incomplete,
}

/// A dangling reference detected during snapshot graph validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingReference {
    /// Object kind where the reference was found.
    pub kind: ObjectKind,
    /// Canonical ID of the referencing object.
    pub id: String,
    /// Expected object kind of the target reference.
    pub referenced_kind: Option<ObjectKind>,
    /// Identifier of the missing referenced object.
    pub referenced_id: String,
    /// Description of the inconsistency.
    pub reason: String,
}

/// A point-in-time observation of all entities on a tmux server.
/// Accessors perform no I/O and return borrowed references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub(crate) started: SystemTime,
    pub(crate) finished: SystemTime,
    pub(crate) identity: ServerIdentity,
    pub(crate) consistency: Consistency,
    pub(crate) missing_count: usize,
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) windows: Vec<WindowInfo>,
    pub(crate) links: Vec<WindowLinkInfo>,
    pub(crate) panes: Vec<PaneInfo>,
    pub(crate) clients: Vec<ClientInfo>,
    pub(crate) missing: Vec<MissingReference>,
}

impl Snapshot {
    /// Constructs a snapshot and validates reference consistency across its entities.
    #[must_use]
    pub fn new(
        started: SystemTime,
        finished: SystemTime,
        identity: ServerIdentity,
        sessions: Vec<SessionInfo>,
        windows: Vec<WindowInfo>,
        links: Vec<WindowLinkInfo>,
        panes: Vec<PaneInfo>,
        clients: Vec<ClientInfo>,
    ) -> Self {
        let mut snap = Self {
            started,
            finished,
            identity,
            consistency: Consistency::Consistent,
            missing_count: 0,
            sessions,
            windows,
            links,
            panes,
            clients,
            missing: Vec::new(),
        };
        snap.assess();
        return snap;
    }

    /// Returns the timestamp when snapshot collection began.
    #[must_use]
    pub const fn started(&self) -> SystemTime {
        return self.started;
    }

    /// Returns the timestamp when snapshot collection finished.
    #[must_use]
    pub const fn finished(&self) -> SystemTime {
        return self.finished;
    }

    /// Returns the verified server identity where this snapshot was collected.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.identity;
    }

    /// Reports whether all cross-entity references resolved cleanly without contradiction.
    #[must_use]
    pub const fn consistency(&self) -> Consistency {
        return self.consistency;
    }

    /// Returns the total count of unresolved references detected during validation.
    #[must_use]
    pub const fn missing_count(&self) -> usize {
        return self.missing_count;
    }

    /// Returns all sessions observed in this snapshot.
    #[must_use]
    pub fn sessions(&self) -> &[SessionInfo] {
        return &self.sessions;
    }

    /// Returns all deduplicated windows observed in this snapshot.
    #[must_use]
    pub fn windows(&self) -> &[WindowInfo] {
        return &self.windows;
    }

    /// Returns all window link slots observed in this snapshot.
    #[must_use]
    pub fn links(&self) -> &[WindowLinkInfo] {
        return &self.links;
    }

    /// Returns all panes observed in this snapshot.
    #[must_use]
    pub fn panes(&self) -> &[PaneInfo] {
        return &self.panes;
    }

    /// Returns all client terminals observed in this snapshot.
    #[must_use]
    pub fn clients(&self) -> &[ClientInfo] {
        return &self.clients;
    }

    /// Returns up to 128 dangling references detected during snapshot graph validation.
    #[must_use]
    pub fn missing_references(&self) -> &[MissingReference] {
        return &self.missing;
    }

    /// Looks up a session's point-in-time metadata by its ID in the snapshot.
    #[must_use]
    pub fn session(&self, id: &SessionId) -> Option<&SessionInfo> {
        return self.sessions.iter().find(|s| return &s.id == id);
    }

    /// Looks up a window's point-in-time metadata by its ID in the snapshot.
    #[must_use]
    pub fn window(&self, id: &WindowId) -> Option<&WindowInfo> {
        return self.windows.iter().find(|w| return &w.id == id);
    }

    /// Looks up a pane's point-in-time metadata by its ID in the snapshot.
    #[must_use]
    pub fn pane(&self, id: &PaneId) -> Option<&PaneInfo> {
        return self.panes.iter().find(|p| return &p.id == id);
    }

    /// Looks up an attached client terminal's point-in-time metadata by its name in the snapshot.
    #[must_use]
    pub fn client(&self, name: &ClientName) -> Option<&ClientInfo> {
        return self.clients.iter().find(|c| return &c.name == name);
    }

    /// Looks up a window link slot by session and slot index in the snapshot.
    #[must_use]
    pub fn link(&self, session_id: &SessionId, index: usize) -> Option<&WindowLinkInfo> {
        return self
            .links
            .iter()
            .find(|l| return &l.session_id == session_id && l.index == index);
    }

    /// Looks up a session by ID and returns an executable [`Session`] handle bound to this snapshot's daemon.
    pub fn resolve_session(&self, id: &SessionId, server: &Server) -> Option<Session> {
        self.session(id)?;
        let bound = server.with_bound_identity(self.identity.clone());
        return Some(Session::from_handle(
            Handle::new(bound, self.identity.clone()),
            id.clone(),
        ));
    }

    /// Looks up a window by ID and returns an executable [`Window`] handle bound to this snapshot's daemon.
    pub fn resolve_window(&self, id: &WindowId, server: &Server) -> Option<Window> {
        self.window(id)?;
        let bound = server.with_bound_identity(self.identity.clone());
        return Some(Window::from_handle(
            Handle::new(bound, self.identity.clone()),
            id.clone(),
        ));
    }

    /// Looks up a pane by ID and returns an executable [`Pane`] handle bound to this snapshot's daemon.
    pub fn resolve_pane(&self, id: &PaneId, server: &Server) -> Option<Pane> {
        self.pane(id)?;
        let bound = server.with_bound_identity(self.identity.clone());
        return Some(Pane::from_handle(
            Handle::new(bound, self.identity.clone()),
            id.clone(),
        ));
    }

    /// Looks up a client by name and returns an executable [`Client`] handle bound to this snapshot's daemon.
    pub fn resolve_client(&self, name: &ClientName, server: &Server) -> Option<Client> {
        let info = self.client(name)?;
        let bound = server.with_bound_identity(self.identity.clone());
        let pid = info.pid?;
        let check = ClientCheck {
            name: name.clone(),
            pid,
            created: info.created,
        };
        let handle = Handle::new(bound, self.identity.clone()).with_client(check);
        return Some(Client::from_handle(handle, name.clone()));
    }

    /// Looks up a window link slot and returns an executable [`WindowLink`] handle bound to this snapshot's daemon.
    pub fn resolve_link(
        &self,
        session_id: &SessionId,
        index: usize,
        server: &Server,
    ) -> Option<WindowLink> {
        let info = self.link(session_id, index)?;
        let bound = server.with_bound_identity(self.identity.clone());
        return WindowLink::new(bound, session_id.clone(), info.window_id.clone(), index).ok();
    }

    fn assess(&mut self) {
        let session_ids: HashSet<SessionId> =
            self.sessions.iter().map(|s| return s.id.clone()).collect();
        let window_ids: HashSet<WindowId> =
            self.windows.iter().map(|w| return w.id.clone()).collect();
        let mut session_link_counts: HashMap<SessionId, usize> = HashMap::new();
        let mut window_pane_counts: HashMap<WindowId, usize> = HashMap::new();

        for l in &self.links {
            *session_link_counts.entry(l.session_id.clone()).or_insert(0) += 1;
            if !session_ids.contains(&l.session_id) {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);
                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::WindowLink,
                        id: format!("{}:{}", l.session_id.as_str(), l.index),
                        referenced_kind: Some(ObjectKind::Session),
                        referenced_id: l.session_id.as_str().to_string(),
                        reason: "missing session".to_string(),
                    });
                }
            }

            if !window_ids.contains(&l.window_id) {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);
                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::WindowLink,
                        id: format!("{}:{}", l.session_id.as_str(), l.index),
                        referenced_kind: Some(ObjectKind::Window),
                        referenced_id: l.window_id.as_str().to_string(),
                        reason: "missing window".to_string(),
                    });
                }
            }
        }

        for p in &self.panes {
            *window_pane_counts.entry(p.window_id.clone()).or_insert(0) += 1;
            if !window_ids.contains(&p.window_id) {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);

                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::Pane,
                        id: p.id.as_str().to_string(),
                        referenced_kind: Some(ObjectKind::Window),
                        referenced_id: p.window_id.as_str().to_string(),
                        reason: "missing window".to_string(),
                    });
                }
            }
        }

        for s in &self.sessions {
            let observed = session_link_counts.get(&s.id).copied().unwrap_or(0);

            if observed != s.window_count {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);

                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::Session,
                        id: s.id.as_str().to_string(),
                        referenced_kind: None,
                        referenced_id: String::new(),
                        reason: "observed window count differs from membership count".to_string(),
                    });
                }
            }
        }

        for w in &self.windows {
            let observed = window_pane_counts.get(&w.id).copied().unwrap_or(0);

            if observed != w.pane_count {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);

                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::Window,
                        id: w.id.as_str().to_string(),
                        referenced_kind: None,
                        referenced_id: String::new(),
                        reason: "observed pane count differs from collected panes".to_string(),
                    });
                }
            }
        }

        for c in &self.clients {
            if let Some(sid) = &c.session_id
                && !session_ids.contains(sid)
            {
                self.consistency = Consistency::Incomplete;
                self.missing_count = self.missing_count.saturating_add(1);

                if self.missing.len() < MAX_MISSING_REFERENCES {
                    self.missing.push(MissingReference {
                        kind: ObjectKind::Client,
                        id: c.name.as_str().to_string(),
                        referenced_kind: Some(ObjectKind::Session),
                        referenced_id: sid.as_str().to_string(),
                        reason: "missing client session".to_string(),
                    });
                }
            }
        }
    }
}

impl Server {
    /// Collects a point-in-time observation of all sessions, windows, links, panes, and clients
    /// on the server, validating cross-entity references for consistency.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot read the lists from the verified daemon
    /// or the response contains malformed records. Missing references are reported
    /// in the returned snapshot's consistency state.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let started = SystemTime::now();
        let result = self.read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            windows: Some(QueryOptions::default()),
            panes: Some(QueryOptions::default()),
            clients: Some(QueryOptions::default()),
        })?;
        let finished = SystemTime::now();

        return Ok(Snapshot::new(
            started,
            finished,
            result.server.identity,
            result
                .sessions
                .ok_or_else(|| return Error::Protocol("missing sessions".to_string()))?,
            result
                .windows
                .ok_or_else(|| return Error::Protocol("missing windows".to_string()))?,
            result
                .links
                .ok_or_else(|| return Error::Protocol("missing links".to_string()))?,
            result
                .panes
                .ok_or_else(|| return Error::Protocol("missing panes".to_string()))?,
            result
                .clients
                .ok_or_else(|| return Error::Protocol("missing clients".to_string()))?,
        ));
    }
}
