//! Disposable loopback-only hosted protocol peer for the macOS Swift harness.
use rothcold_noise_protocol::v1::{
    self, ApprovalChoice, Capability, Category, Device, ErrorCode, HistoryCursor, Identity,
    LatestHistoryPage, Message, Notification, OrderSeq, Outcome, Page, Profile, Record, Reply,
    Request, Thread, Turn, TurnState, TurnUpdate, UpdateKind, WindowTurn,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    error::Error,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const CAPABILITIES: [Capability; 4] = [
    Capability::HostedAccountV1,
    Capability::AgentPairingV1,
    Capability::HistoryWindowV1,
    Capability::ChangePasswordV1,
];
#[path = "host_ios_knowledge.rs"]
mod knowledge;

const INITIAL_PASSWORD: &str = " fixture password ";
const BASE_TIME: i64 = 1_710_000_000;
const BASE_ORDER: i64 = 9_007_199_254_740_992;
type AnyError = Box<dyn Error>;
type Key = [u8; 32];
type Shared = Arc<Mutex<Fixture>>;

fn uuid(value: usize) -> String {
    format!("00000000-0000-4000-a000-{value:012x}")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn page<T>(items: Vec<T>) -> Page<T> {
    Page { items, next: None }
}

struct Row {
    id: String,
    text: String,
    state: TurnState,
    answer: Option<String>,
    sent_at: Option<i64>,
    answered_at: Option<i64>,
    order: OrderSeq,
    activity: Option<i64>,
    approval: bool,
}

impl Row {
    fn new(id: String, text: String, index: usize, sent_at: Option<i64>) -> Result<Self, AnyError> {
        Ok(Self {
            id,
            text,
            state: TurnState::Queued,
            answer: None,
            sent_at,
            answered_at: None,
            order: OrderSeq::try_from(BASE_ORDER + i64::try_from(index)? + 1)?,
            activity: None,
            approval: false,
        })
    }

    fn turn(&self) -> Turn {
        Turn {
            id: self.id.clone(),
            text: self.text.clone(),
            state: match self.state {
                TurnState::Queued => TurnState::Queued,
                TurnState::Reserved => TurnState::Reserved,
                TurnState::Accepted => TurnState::Accepted,
                TurnState::Unknown => TurnState::Unknown,
                TurnState::Released => TurnState::Released,
                TurnState::Answered => TurnState::Answered,
            },
            answer: self.answer.clone(),
            sent_at: self.sent_at,
            answered_at: self.answered_at,
            attachments: Vec::new(),
        }
    }

    fn window_turn(&self) -> WindowTurn {
        WindowTurn {
            turn: self.turn(),
            order_seq: self.order,
            has_updates: self.activity.is_some(),
        }
    }
}

struct History {
    channel: String,
    title: String,
    rows: Vec<Row>,
    revisions: Vec<usize>,
    min_revision: usize,
}

impl History {
    fn new(channel: String, title: String) -> Self {
        Self {
            channel,
            title,
            rows: Vec::new(),
            revisions: Vec::new(),
            min_revision: 0,
        }
    }

    fn record(&mut self, row: Row) {
        self.revisions.push(self.rows.len());
        self.rows.push(row);
    }

    fn latest(&self, chat: &str, older: Option<HistoryCursor>) -> Result<Dispatch, AnyError> {
        let end = match older {
            None => self.rows.len(),
            Some(older) => match parse_cursor(&older, chat, "older") {
                Some(end) if (1..=self.rows.len()).contains(&end) => end,
                _ => return Ok(Dispatch::invalid("Invalid older cursor")),
            },
        };
        let since = cursor(chat, "since", self.revisions.len());
        let mut start = end.saturating_sub(v1::MAX_HISTORY_ITEMS);
        loop {
            let outcome = Outcome::LatestHistory {
                page: LatestHistoryPage {
                    items: self.rows[start..end].iter().map(Row::window_turn).collect(),
                    older: (start > 0).then(|| cursor(chat, "older", start)),
                    since: since.clone(),
                },
            };
            if fits(&outcome)? {
                return Ok(outcome.into());
            }
            if end - start <= 1 {
                return Ok(Dispatch::limit());
            }
            start += 1;
        }
    }

    fn changes(&self, chat: &str, since: &HistoryCursor) -> Result<Dispatch, AnyError> {
        let Some(begin) =
            parse_cursor(since, chat, "since").filter(|pos| *pos <= self.revisions.len())
        else {
            return Ok(Dispatch::invalid("Invalid change cursor"));
        };
        if begin < self.min_revision {
            return Ok(Outcome::HistoryReset.into());
        }
        // Like the store, select by each turn's current revision, then return rows in insertion order.
        let mut seen = BTreeSet::new();
        let revisions: Vec<_> = self.revisions[begin..]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, index)| seen.insert(**index))
            .collect();
        let mut indices = BTreeSet::new();
        let make = |indices: &BTreeSet<usize>, end: usize| Outcome::HistoryChanges {
            items: indices
                .iter()
                .map(|index| self.rows[*index].window_turn())
                .collect(),
            since: cursor(chat, "since", end),
            more: end < self.revisions.len(),
        };
        let mut end = begin;
        for (pos, index) in revisions.into_iter().rev() {
            indices.insert(*index);
            let next = begin + pos + 1;
            if indices.len() > v1::MAX_HISTORY_ITEMS || !fits(&make(&indices, next))? {
                if end == begin {
                    return Ok(Dispatch::limit());
                }
                indices.remove(index);
                break;
            }
            end = next;
        }
        Ok(make(&indices, end).into())
    }
}

fn cursor(chat: &str, query: &str, index: usize) -> HistoryCursor {
    format!("fixture/{query}/{chat}/{index}").into()
}

fn parse_cursor(cursor: &HistoryCursor, chat: &str, query: &str) -> Option<usize> {
    let index = cursor
        .as_ref()
        .strip_prefix(&format!("fixture/{query}/{chat}/"))?;
    let position: usize = index.parse().ok()?;
    (index == position.to_string()).then_some(position)
}

fn fits(outcome: &Outcome) -> serde_json::Result<bool> {
    Ok(serde_json::to_vec(outcome)?.len() <= v1::MAX_RESULT)
}

#[derive(Default)]
struct Stats {
    bad_handshakes: usize,
    unverified_application_bytes: usize,
    password_logins: usize,
    owner_logins: usize,
    password_changes: usize,
    latest_history: usize,
    history_changes: usize,
    turn_updates: usize,
    reads: usize,
    sends: usize,
    idempotent_sends: usize,
    releases: usize,
}

#[derive(Default)]
enum PasswordReceipt {
    #[default]
    Success,
    Drop,
    Storage,
}

struct Pairing {
    code: String,
    instance_name: String,
    generation: String,
    expires_at: i64,
    status: Option<v1::AgentPairProgress>,
}

#[derive(Default)]
struct KnowledgeChecks {
    offline: bool,
    listings: usize,
    merged_save: bool,
    search_error: Option<ErrorCode>,
    searches: usize,
    saves: usize,
    rejected_save: Option<String>,
    refuse_save: bool,
    disk_full: bool,
    refuse_import: bool,
    refuse_attachment: bool,
    previews: usize,
    confirms: usize,
    uploads: usize,
    key_adds: usize,
    rebuilding: bool,
    attachment: Option<(String, String, String, u64)>,
    archive: Option<(String, String)>,
    preview: Option<(String, String, Option<String>)>,
    choice: Option<v1::KnowledgePairChoice>,
}

struct Fixture {
    pin: Key,
    capabilities: Vec<Capability>,
    password: String,
    attempts: VecDeque<Instant>,
    devices: BTreeMap<Key, Device>,
    agent: Option<String>,
    agent_generation: u64,
    pairing: Option<Pairing>,
    last_seen: Option<i64>,
    threads: BTreeMap<String, History>,
    inbox: Vec<Notification>,
    fail_history_changes: bool,
    now: i64,
    next_device: usize,
    stats: Stats,
    password_receipt: PasswordReceipt,
    drop_send_receipt: bool,
    knowledge: knowledge::Knowledge,
    checks: KnowledgeChecks,
}

enum Dispatch {
    Result(Outcome),
    Upload(String, v1::KnowledgeUploadPurpose, v1::Attachment),
    Error(ErrorCode, &'static str),
    Drop,
}

impl From<Outcome> for Dispatch {
    fn from(outcome: Outcome) -> Self {
        Self::Result(outcome)
    }
}

impl Dispatch {
    fn unauthorized() -> Self {
        Self::Error(ErrorCode::Unauthorized, "Not authorized")
    }
    fn invalid(detail: &'static str) -> Self {
        Self::Error(ErrorCode::Invalid, detail)
    }
    fn missing() -> Self {
        Self::Error(ErrorCode::Missing, "Not found")
    }
    fn limit() -> Self {
        Self::Error(ErrorCode::Limit, "Workspace record exceeds response limit")
    }
    fn rate_limited() -> Self {
        Self::Error(ErrorCode::RateLimited, "Too many failed sign-ins")
    }
}

impl Fixture {
    fn new(pin: Key) -> Self {
        Self {
            pin,
            capabilities: CAPABILITIES.to_vec(),
            password: INITIAL_PASSWORD.into(),
            attempts: VecDeque::new(),
            devices: BTreeMap::new(),
            agent: None,
            agent_generation: 1,
            pairing: None,
            last_seen: None,
            threads: BTreeMap::new(),
            inbox: Vec::new(),
            fail_history_changes: false,
            now: BASE_TIME,
            next_device: 10_000,
            stats: Stats::default(),
            password_receipt: PasswordReceipt::default(),
            drop_send_receipt: false,
            knowledge: knowledge::Knowledge::default(),
            checks: KnowledgeChecks::default(),
        }
    }

    fn time(&mut self) -> i64 {
        self.now += 1;
        self.now
    }

    fn rate_limited(&mut self) -> bool {
        let now = Instant::now();
        self.attempts
            .retain(|attempt| now.duration_since(*attempt) < Duration::from_secs(60));
        self.attempts.len() >= 8
    }

    fn dispatch(
        &mut self,
        session: &mut Option<Key>,
        request: Request,
    ) -> Result<Dispatch, AnyError> {
        if self.checks.offline {
            return Ok(Dispatch::Drop);
        }
        let outcome = match request {
            Request::Status => Outcome::Status {
                service: "rothcold-agent".into(),
                version: v1::VERSION,
                capabilities: self.capabilities.clone(),
            },
            Request::LoginNative { .. } => {
                self.stats.owner_logins += 1;
                return Ok(Dispatch::unauthorized());
            }
            Request::LoginNativePassword {
                pin,
                username,
                password,
                name,
            } => {
                self.stats.password_logins += 1;
                if !self.capabilities.contains(&Capability::HostedAccountV1) || self.pin != pin {
                    return Ok(Dispatch::unauthorized());
                }
                if self.rate_limited() {
                    return Ok(Dispatch::rate_limited());
                }
                if username != "fixture-owner"
                    || password != self.password
                    || name.trim().is_empty()
                {
                    self.attempts.push_back(Instant::now());
                    return Ok(Dispatch::unauthorized());
                }
                let credential: Key = v1::generate_keypair()?.public.as_slice().try_into()?;
                let created_at = self.time();
                let device = Device {
                    id: uuid(self.next_device),
                    name,
                    created_at,
                    // The app checks offline enrollment expiry against wall time, not the history fixture clock.
                    expires_at: i64::try_from(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)?
                            .as_secs(),
                    )? + 86_400,
                    kind: Some(v1::DeviceKind::Native),
                    last_active_at: Some(created_at),
                };
                self.next_device += 1;
                self.devices.insert(credential, device.clone());
                *session = Some(credential);
                Outcome::NativeLogin {
                    pin,
                    credential,
                    device,
                }
            }
            Request::ResumeNative { pin, credential } => {
                let Some(device) = self
                    .devices
                    .get(&credential)
                    .filter(|device| device.expires_at > self.now && pin == self.pin)
                else {
                    return Ok(Dispatch::unauthorized());
                };
                *session = Some(credential);
                Outcome::Device {
                    device: device.clone(),
                }
            }
            request => {
                let Some(credential) = *session else {
                    return Ok(Dispatch::unauthorized());
                };
                let Some(device) = self
                    .devices
                    .get(&credential)
                    .filter(|device| device.expires_at > self.now)
                    .cloned()
                else {
                    return Ok(Dispatch::unauthorized());
                };
                return self.authorized(credential, device, request);
            }
        };
        Ok(outcome.into())
    }

    fn authorized(
        &mut self,
        credential: Key,
        device: Device,
        request: Request,
    ) -> Result<Dispatch, AnyError> {
        let capability = match &request {
            Request::ChangePassword { .. } => Some(Capability::ChangePasswordV1),
            Request::AgentPairPreview { .. }
            | Request::AgentPairDecide { .. }
            | Request::AgentPairProgress { .. }
            | Request::AgentPairCancel { .. }
            | Request::AgentConnection {}
            | Request::AgentDisconnect { .. } => Some(Capability::AgentPairingV1),
            Request::LatestHistory { .. } | Request::HistoryChanges { .. } => {
                Some(Capability::HistoryWindowV1)
            }
            _ => None,
        };
        if capability.is_some_and(|capability| !self.capabilities.contains(&capability)) {
            return Ok(Dispatch::invalid("Unsupported capability"));
        }
        let knowledge = self.capabilities.contains(&Capability::KnowledgeBaseV1);
        let request = match request {
            Request::AgentPairDecide {
                user_code,
                generation,
                decision,
                library: Some(choice),
            } if knowledge => {
                if decision == v1::AgentPairDecision::Allow {
                    self.checks.choice = Some(choice);
                }
                Request::AgentPairDecide {
                    user_code,
                    generation,
                    decision,
                    library: None,
                }
            }
            request => request,
        };
        if knowledge && let Some(result) = self.knowledge_check(&request) {
            return Ok(result);
        }
        let mut request = request;
        // Simulate the Host's clean merge: a save receipt contains only the commit, not the merged body.
        if knowledge
            && self.checks.merged_save
            && let Request::KnowledgeSave { changes, .. } = &mut request
            && let [
                v1::KnowledgeEdit::Write {
                    content: v1::KnowledgeContent::Inline { text },
                    ..
                },
            ] = changes.as_mut_slice()
        {
            self.checks.merged_save = false;
            text.push_str("\nPeer addition.\n");
        }
        if let Some(answer) = self.knowledge.handle(&request) {
            if !knowledge {
                return Ok(Dispatch::invalid("Unsupported capability"));
            }
            return Ok(match answer {
                Ok(mut outcome) => {
                    if let Request::KnowledgeList {
                        path,
                        after,
                        commit,
                        ..
                    } = &request
                        && path == "work"
                        && let Outcome::KnowledgeEntries {
                            commit: head, page, ..
                        } = &mut outcome
                        && page.items.len() > 1
                    {
                        if commit != head {
                            return Ok(Dispatch::invalid("Stale directory revision"));
                        }
                        if let Some(cursor) = after {
                            if cursor.as_ref() != "work-more" {
                                return Ok(Dispatch::invalid("Wrong directory cursor"));
                            }
                            page.items.remove(0);
                        } else {
                            page.items.truncate(1);
                            page.next = Some(String::from("work-more").into());
                        }
                    }
                    if let Outcome::KnowledgeFile {
                        library,
                        text: Some(body),
                        references,
                        ..
                    } = &mut outcome
                    {
                        *references =
                            (!self.checks.rebuilding).then(|| self.references(library, body));
                    }
                    outcome.into()
                }
                Err((code, message)) => Dispatch::Error(code, message),
            });
        }
        let outcome = match request {
            Request::Me => Outcome::Device { device },
            Request::Devices { .. } => Outcome::Devices {
                current: device.id,
                page: page(self.devices.values().cloned().collect()),
            },
            Request::RevokeDevice { id } => {
                let before = self.devices.len();
                self.devices.retain(|_, device| device.id != id);
                if before == self.devices.len() {
                    return Ok(Dispatch::missing());
                }
                Outcome::Revoked {
                    current: device.id == id,
                }
            }
            Request::Logout => {
                self.devices.remove(&credential);
                Outcome::Ok
            }
            Request::ChangePassword {
                current_password,
                new_password,
            } => {
                self.stats.password_changes += 1;
                let current = current_password.as_str();
                let new = new_password.as_str();
                if !(1..=512).contains(&current.len())
                    || new.len() > 512
                    || new.chars().count() < 12
                {
                    return Ok(Dispatch::invalid(
                        "New password must use at least 12 characters and at most 512 UTF-8 bytes",
                    ));
                }
                if self.rate_limited() {
                    return Ok(Dispatch::rate_limited());
                }
                if current != self.password {
                    self.attempts.push_back(Instant::now());
                    return Ok(Dispatch::invalid("Current password did not match"));
                }
                self.password = new.into();
                self.devices.clear();
                self.attempts.clear();
                match std::mem::take(&mut self.password_receipt) {
                    PasswordReceipt::Success => Outcome::PasswordChanged,
                    PasswordReceipt::Drop => return Ok(Dispatch::Drop),
                    PasswordReceipt::Storage => {
                        return Ok(Dispatch::Error(ErrorCode::Storage, "Unconfirmed commit"));
                    }
                }
            }
            Request::AgentConnection {} => {
                let bound = self.agent.is_some();
                let waiting = self
                    .pairing
                    .as_ref()
                    .is_some_and(|pairing| pairing.status == Some(v1::AgentPairProgress::Waiting));
                let presence = match (bound, self.last_seen) {
                    (true, Some(_)) => v1::AgentPresence::Connected,
                    (true, None) => v1::AgentPresence::Connecting,
                    (false, _) if waiting => v1::AgentPresence::Waiting,
                    (false, _) => v1::AgentPresence::Disconnected,
                };
                Outcome::AgentConnection {
                    generation: format!("g{}", self.agent_generation),
                    bound,
                    instance_name: self.agent.clone(),
                    last_seen: self.last_seen.filter(|_| bound),
                    presence: Some(presence),
                    source_ip: self
                        .last_seen
                        .filter(|_| bound)
                        .map(|_| std::net::IpAddr::from([127, 0, 0, 1])),
                }
            }
            Request::AgentDisconnect { generation } => {
                if self.agent.is_none() || generation != format!("g{}", self.agent_generation) {
                    return Ok(Dispatch::Error(ErrorCode::Conflict, "Connection changed"));
                }
                self.agent = None;
                self.last_seen = None;
                self.agent_generation += 1;
                Outcome::Ok
            }
            Request::AgentPairPreview { user_code } => match &self.pairing {
                Some(pairing) if pairing.code == user_code && pairing.status.is_none() => {
                    Outcome::AgentPairPreview {
                        instance_name: pairing.instance_name.clone(),
                        platform: v1::AgentPairPlatform::Hermes,
                        user_code,
                        expires_at: pairing.expires_at,
                        workspace: "Fixture workspace".into(),
                        replacing: self.agent.is_some(),
                        generation: pairing.generation.clone(),
                    }
                }
                _ => return Ok(Dispatch::missing()),
            },
            Request::AgentPairDecide {
                user_code,
                generation,
                decision,
                library: None,
            } => match &mut self.pairing {
                Some(pairing)
                    if pairing.code == user_code
                        && pairing.generation == generation
                        && pairing.status.is_none() =>
                {
                    pairing.status = Some(match decision {
                        v1::AgentPairDecision::Allow => v1::AgentPairProgress::Waiting,
                        v1::AgentPairDecision::Deny => v1::AgentPairProgress::Denied,
                    });
                    Outcome::Ok
                }
                _ => {
                    return Ok(Dispatch::Error(
                        ErrorCode::Conflict,
                        "Pairing request changed",
                    ));
                }
            },
            Request::AgentPairProgress { user_code } => match &self.pairing {
                Some(Pairing {
                    code,
                    status: Some(status),
                    ..
                }) if *code == user_code => Outcome::AgentPairProgress { status: *status },
                _ => return Ok(Dispatch::missing()),
            },
            Request::AgentPairCancel { user_code } => match &mut self.pairing {
                Some(pairing)
                    if pairing.code == user_code
                        && pairing.status == Some(v1::AgentPairProgress::Waiting) =>
                {
                    pairing.status = Some(v1::AgentPairProgress::Denied);
                    Outcome::Ok
                }
                _ => {
                    return Ok(Dispatch::Error(
                        ErrorCode::Conflict,
                        "Pairing already settled",
                    ));
                }
            },
            Request::Categories { .. } => Outcome::Categories {
                page: page(vec![Category {
                    id: "general".into(),
                    name: "General".into(),
                    archived: false,
                }]),
            },
            Request::Threads { .. } => Outcome::Threads {
                page: page(
                    self.threads
                        .iter()
                        .map(|(id, history)| Thread {
                            id: id.clone(),
                            title: history.title.clone(),
                            channel: history.channel.clone(),
                            archived: false,
                            activity_seq: None,
                        })
                        .collect(),
                ),
            },
            Request::Profile => Outcome::Profile {
                profile: Profile {
                    owner: Identity {
                        name: "Fixture Owner".into(),
                        avatar: None,
                    },
                    agent: Identity {
                        name: "Fixture Hermes".into(),
                        avatar: None,
                    },
                    sync: None,
                },
            },
            Request::ProfileBackends { .. } => Outcome::ProfileBackends {
                page: page(Vec::new()),
            },
            Request::Inbox { .. } => Outcome::Inbox {
                page: page(
                    self.inbox
                        .iter()
                        .rev()
                        .map(|entry| Notification {
                            request: entry.request.clone(),
                            chat: entry.chat.clone(),
                            channel: entry.channel.clone(),
                            unread: entry.unread,
                            title: entry.title.clone(),
                            preview: entry.preview.clone(),
                        })
                        .collect(),
                ),
            },
            Request::ReadReply { chat, id } => {
                self.stats.reads += 1;
                for entry in self
                    .inbox
                    .iter_mut()
                    .filter(|entry| entry.chat == chat && entry.request == id)
                {
                    entry.unread = false;
                }
                Outcome::Ok
            }
            Request::ReadThread { chat } => {
                self.stats.reads += 1;
                for entry in self.inbox.iter_mut().filter(|entry| entry.chat == chat) {
                    entry.unread = false;
                }
                Outcome::Ok
            }
            Request::LatestHistory { chat, older } => {
                self.stats.latest_history += 1;
                return match self.threads.get(&chat) {
                    Some(history) => history.latest(&chat, older),
                    None => Ok(Dispatch::missing()),
                };
            }
            Request::HistoryChanges { chat, since } => {
                self.stats.history_changes += 1;
                if std::mem::take(&mut self.fail_history_changes) {
                    return Ok(Dispatch::Error(
                        ErrorCode::Storage,
                        "Fixture history temporarily unavailable",
                    ));
                }
                return match self.threads.get(&chat) {
                    Some(history) => history.changes(&chat, &since),
                    None => Ok(Dispatch::missing()),
                };
            }
            Request::TurnUpdates { chat, turn, after } => {
                self.stats.turn_updates += 1;
                let Some(row) = self
                    .threads
                    .get(&chat)
                    .and_then(|history| history.rows.iter().find(|row| row.id == turn))
                else {
                    return Ok(Dispatch::missing());
                };
                let updates = row
                    .activity
                    .filter(|_| after.is_none())
                    .map(|time| TurnUpdate {
                        id: uuid(200_000),
                        kind: UpdateKind::Progress,
                        text: "Fixture activity".into(),
                        choices: if row.approval {
                            vec![ApprovalChoice::Once, ApprovalChoice::Deny]
                        } else {
                            Vec::new()
                        },
                        recorded_at: Some(time),
                    });
                Outcome::TurnUpdates {
                    page: page(updates.into_iter().collect()),
                }
            }
            Request::StartThread { channel, message } => {
                let id = message.id.clone();
                let now = self.time();
                let history = self
                    .threads
                    .entry(id.clone())
                    .or_insert_with(|| History::new(channel, "Fixture thread".into()));
                let (fresh, sent_at) = match Self::send(history, message, now)? {
                    Ok(value) => value,
                    Err(error) => return Ok(error),
                };
                let outcome = Outcome::ThreadStarted {
                    id,
                    title: history.title.clone(),
                    channel: history.channel.clone(),
                    fresh,
                    sent_at,
                };
                if std::mem::take(&mut self.drop_send_receipt) {
                    return Ok(Dispatch::Drop);
                }
                outcome
            }
            Request::SendTurn { chat, message } => {
                self.stats.sends += 1;
                let id = message.id.clone();
                let now = self.time();
                let Some(history) = self.threads.get_mut(&chat) else {
                    return Ok(Dispatch::missing());
                };
                let (fresh, sent_at) = match Self::send(history, message, now)? {
                    Ok(value) => value,
                    Err(error) => return Ok(error),
                };
                if std::mem::take(&mut self.drop_send_receipt) {
                    return Ok(Dispatch::Drop);
                }
                if !fresh {
                    self.stats.idempotent_sends += 1;
                }
                Outcome::TurnSent { id, fresh, sent_at }
            }
            Request::ReleaseTurn { chat, id } => {
                self.stats.releases += 1;
                let Some(history) = self.threads.get_mut(&chat) else {
                    return Ok(Dispatch::missing());
                };
                let Some(index) = history.rows.iter().position(|row| row.id == id) else {
                    return Ok(Dispatch::missing());
                };
                let row = &mut history.rows[index];
                if !matches!(row.state, TurnState::Unknown) {
                    return Ok(Dispatch::invalid("Only unknown turns can be released"));
                }
                row.state = TurnState::Released;
                row.approval = false;
                history.revisions.push(index);
                Outcome::Ok
            }
            _ => return Ok(Dispatch::invalid("Unsupported fixture request")),
        };
        Ok(outcome.into())
    }

    fn send(
        history: &mut History,
        message: Message,
        now: i64,
    ) -> Result<Result<(bool, Option<i64>), Dispatch>, AnyError> {
        if !message.attachments.is_empty() {
            return Ok(Err(Dispatch::invalid("No staged fixture attachments")));
        }
        if let Some(row) = history.rows.iter().find(|row| row.id == message.id) {
            if row.text != message.text {
                return Ok(Err(Dispatch::Error(
                    ErrorCode::Conflict,
                    "Turn ID already used",
                )));
            }
            return Ok(Ok((false, row.sent_at)));
        }
        history.record(Row::new(
            message.id,
            message.text,
            history.rows.len(),
            Some(now),
        )?);
        Ok(Ok((true, Some(now))))
    }

    fn references(&self, library: &str, body: &str) -> Vec<v1::KnowledgeReference> {
        let mut result = Vec::new();
        for tail in body.split("mimir://attachment/").skip(1) {
            let Some(id) = tail.get(..36) else { continue };
            if result.iter().any(|r: &v1::KnowledgeReference| r.id == id) {
                continue;
            }
            let attachment = self
                .checks
                .attachment
                .as_ref()
                .filter(|(scope, uploaded, ..)| scope == library && uploaded == id)
                .map(|(_, _, name, size)| v1::Attachment {
                    id: id.into(),
                    filename: name.clone(),
                    size: *size,
                    kind: "file".into(),
                    mime: "application/octet-stream".into(),
                });
            result.push(v1::KnowledgeReference {
                id: id.into(),
                attachment,
            });
        }
        result
    }

    // Inject typed failures only after device authentication. A denied mutation never reaches the store.
    fn knowledge_check(&mut self, request: &Request) -> Option<Dispatch> {
        let checks = &mut self.checks;
        let limit = || Dispatch::Error(ErrorCode::Limit, "Workspace limit exceeded");
        match request {
            Request::KnowledgeDecideProposal {
                decision: v1::KnowledgeDecision::Approve,
                ..
            }
            | Request::KnowledgeConflictPreview { .. }
            | Request::KnowledgePublishResolution { .. }
            | Request::KnowledgeImportConfirm { .. }
                if checks.disk_full =>
            {
                return Some(limit());
            }
            Request::KnowledgeList { path, commit, .. } => {
                if !path.is_empty() && commit.is_none() {
                    return Some(Dispatch::invalid("Unversioned directory read"));
                }
                checks.listings += 1;
            }
            Request::KnowledgeSearch { .. } => {
                checks.searches += 1;
                if let Some(code) = checks.search_error.take() {
                    return Some(if code == ErrorCode::RateLimited {
                        Dispatch::Error(code, "Try again later")
                    } else {
                        limit()
                    });
                }
            }
            Request::KnowledgeSave {
                request, changes, ..
            } => {
                checks.saves += 1;
                if checks.rejected_save.as_ref() == Some(request) {
                    return Some(Dispatch::invalid("Reused a rejected save ID"));
                }
                let deletion = changes
                    .iter()
                    .all(|c| matches!(c, v1::KnowledgeEdit::Delete { .. }));
                if std::mem::take(&mut checks.refuse_save) || checks.disk_full && !deletion {
                    checks.rejected_save = Some(request.clone());
                    return Some(limit());
                }
            }
            Request::KnowledgeUpload {
                library,
                purpose,
                size,
                filename,
                ..
            } => {
                checks.uploads += 1;
                if *purpose == v1::KnowledgeUploadPurpose::Attachment
                    && std::mem::take(&mut checks.refuse_attachment)
                {
                    return Some(limit());
                }
                if matches!(
                    purpose,
                    v1::KnowledgeUploadPurpose::Import | v1::KnowledgeUploadPurpose::Attachment
                ) && (1..=32 * 1024 * 1024).contains(size)
                {
                    return Some(Dispatch::Upload(
                        library.clone(),
                        *purpose,
                        v1::Attachment {
                            id: uuid(500_000 + checks.uploads),
                            filename: filename.clone(),
                            mime: "application/octet-stream".into(),
                            kind: "file".into(),
                            size: *size,
                        },
                    ));
                }
            }
            Request::KnowledgeImportPreview { library, upload } => {
                checks.previews += 1;
                if checks.archive.take() != Some((library.clone(), upload.clone())) {
                    return Some(Dispatch::missing());
                }
                if std::mem::take(&mut checks.refuse_import) {
                    return Some(limit());
                }
                // Fixed synthetic notes.zip; ZIP validation is a real Host test, not a client assertion.
                let Some(Ok(Outcome::KnowledgeLibraries { libraries })) =
                    self.knowledge.handle(&Request::KnowledgeLibraries {})
                else {
                    return Some(Dispatch::missing());
                };
                let base = libraries.into_iter().find(|l| &l.id == library)?.head;
                let preview = uuid(700_000 + checks.previews);
                checks.preview = Some((preview.clone(), library.clone(), base.clone()));
                return Some(
                    Outcome::KnowledgeImportPreview {
                        preview,
                        library: library.clone(),
                        base,
                        files: 2,
                        skipped: 1,
                        page: v1::KnowledgePage {
                            items: vec![
                                v1::KnowledgeImportEntry {
                                    path: "note.md".into(),
                                    action: v1::KnowledgeImportAction::Add,
                                    rule: None,
                                },
                                v1::KnowledgeImportEntry {
                                    path: "archive/note.md".into(),
                                    action: v1::KnowledgeImportAction::Add,
                                    rule: None,
                                },
                                v1::KnowledgeImportEntry {
                                    path: "photo.bin".into(),
                                    action: v1::KnowledgeImportAction::Skip,
                                    rule: Some(v1::KnowledgeRule::Binary),
                                },
                            ],
                            next: None,
                        },
                    }
                    .into(),
                );
            }
            Request::KnowledgeImportCancel { preview }
                if checks.preview.as_ref().is_some_and(|p| &p.0 == preview) =>
            {
                checks.preview = None;
                return Some(Outcome::Ok.into());
            }
            Request::KnowledgeImportConfirm { request, preview } => {
                checks.confirms += 1;
                let Some((id, library, base)) = checks.preview.take() else {
                    return Some(Dispatch::missing());
                };
                if &id != preview {
                    return Some(Dispatch::missing());
                }
                let save = Request::KnowledgeSave {
                    request: request.clone(),
                    library,
                    base,
                    changes: [
                        ("note.md", "synthetic attachment"),
                        ("archive/note.md", "old note"),
                    ]
                    .into_iter()
                    .map(|(path, text)| v1::KnowledgeEdit::Write {
                        path: path.into(),
                        content: v1::KnowledgeContent::Inline { text: text.into() },
                    })
                    .collect(),
                };
                return Some(match self.knowledge.handle(&save)? {
                    Ok(outcome) => outcome.into(),
                    Err((code, error)) => Dispatch::Error(code, error),
                });
            }
            Request::KnowledgeAddKey { .. } => {
                checks.key_adds += 1;
                if let Some(Ok(Outcome::KnowledgeKeys { keys, .. })) =
                    self.knowledge.handle(&Request::KnowledgeKeys {})
                    && keys.len() >= 10
                {
                    return Some(limit());
                }
            }
            _ => {}
        }
        None
    }

    fn control(&mut self, target: &str) -> Result<Value, AnyError> {
        let parts: Vec<_> = target.split('/').skip(1).collect();
        match parts.as_slice() {
            ["stats"] => {
                let stats = &self.stats;
                return Ok(json!({ "bad_handshakes": stats.bad_handshakes,
                    "unverified_application_bytes": stats.unverified_application_bytes,
                    "password_logins": stats.password_logins, "owner_logins": stats.owner_logins,
                    "password_changes": stats.password_changes, "latest_history": stats.latest_history,
                    "history_changes": stats.history_changes, "turn_updates": stats.turn_updates,
                    "reads": stats.reads, "sends": stats.sends,
                    "idempotent_sends": stats.idempotent_sends, "releases": stats.releases }));
            }
            ["capabilities", mode] => {
                self.capabilities = match *mode {
                    "hosted" => CAPABILITIES.to_vec(),
                    "knowledge" => [&CAPABILITIES[..], &[Capability::KnowledgeBaseV1]].concat(),
                    "legacy" => Vec::new(),
                    "account-only" => vec![Capability::HostedAccountV1],
                    _ => return Err("unknown capability mode".into()),
                }
            }
            ["device-live", id] => {
                return Ok(
                    json!({"live": self.devices.values().any(|device| device.id == *id && device.expires_at > self.now)}),
                );
            }
            ["knowledge", "reset"] => {
                self.knowledge = knowledge::Knowledge::default();
                self.checks = KnowledgeChecks::default();
            }
            ["knowledge", "offline"] => self.checks.offline = true,
            ["knowledge", "online"] => self.checks.offline = false,
            ["knowledge", "merge-next"] => self.checks.merged_save = true,
            ["knowledge", "advance"] => {
                let Some(Ok(Outcome::KnowledgeLibraries { libraries })) =
                    self.knowledge.handle(&Request::KnowledgeLibraries {})
                else {
                    return Err("missing fixture libraries".into());
                };
                let base = libraries
                    .into_iter()
                    .find(|l| l.id == knowledge::GLOBAL)
                    .ok_or("missing global library")?
                    .head;
                let peer = Request::KnowledgeSave {
                    request: uuid(800_001),
                    library: knowledge::GLOBAL.into(),
                    base,
                    changes: vec![v1::KnowledgeEdit::Write {
                        path: "b.md".into(),
                        content: v1::KnowledgeContent::Inline {
                            text: "A peer revision.\n".into(),
                        },
                    }],
                };
                if !matches!(
                    self.knowledge.handle(&peer),
                    Some(Ok(Outcome::KnowledgeSaved { .. }))
                ) {
                    return Err("fixture peer edit failed".into());
                }
            }
            ["knowledge", "listings", expected] => {
                if self.checks.listings != expected.parse::<usize>()? {
                    return Err("unexpected directory read count".into());
                }
            }
            ["knowledge", "saves", expected] => {
                if self.checks.saves != expected.parse::<usize>()? {
                    return Err("unexpected save count".into());
                }
            }
            ["knowledge", "rebuilding"] => self.checks.rebuilding = true,
            ["knowledge", "ready"] => self.checks.rebuilding = false,
            ["knowledge", "search-timeout"] => self.checks.search_error = Some(ErrorCode::Limit),
            ["knowledge", "search-rate"] => self.checks.search_error = Some(ErrorCode::RateLimited),
            ["knowledge", "save-limit"] => self.checks.refuse_save = true,
            ["knowledge", "disk-full"] => self.checks.disk_full = true,
            ["knowledge", "disk-ready"] => self.checks.disk_full = false,
            ["knowledge", "import-limit"] => self.checks.refuse_import = true,
            ["knowledge", "attachment-limit"] => self.checks.refuse_attachment = true,
            ["knowledge", "key-adds", expected] => {
                if self.checks.key_adds != expected.parse::<usize>()? {
                    return Err("unexpected Git key registration count".into());
                }
            }
            ["knowledge", "full-keys"] => {
                for i in 1..=9 {
                    self.knowledge
                        .handle(&Request::KnowledgeAddKey {
                            request: uuid(600_000 + i),
                            public_key: format!("ssh-ed25519 SyntheticPublicBody{i} test-{i}"),
                        })
                        .ok_or("missing key handler")?
                        .map_err(|(_, message)| message)?;
                }
            }
            [
                "knowledge",
                "counts",
                search,
                save,
                upload,
                preview,
                confirm,
                key,
            ] => {
                let c = &self.checks;
                let expected =
                    [search, save, upload, preview, confirm, key].map(|n| n.parse::<usize>().ok());
                if expected
                    != [
                        c.searches, c.saves, c.uploads, c.previews, c.confirms, c.key_adds,
                    ]
                    .map(Some)
                {
                    return Err("unexpected knowledge request counts".into());
                }
            }
            ["knowledge", "empty-global"] => self
                .knowledge
                .empty_global()
                .map_err(|(_, message)| message)?,
            ["reset-attempts"] => self.attempts.clear(),
            ["drop-password"] => self.password_receipt = PasswordReceipt::Drop,
            ["storage-password"] => self.password_receipt = PasswordReceipt::Storage,
            ["drop-send"] => self.drop_send_receipt = true,
            ["storage-history-changes"] => self.fail_history_changes = true,
            ["pair-code", code, host] => {
                self.checks.choice = None;
                self.pairing = Some(Pairing {
                    code: (*code).into(),
                    instance_name: format!("Hermes · {host}"),
                    generation: format!("p{}", self.agent_generation),
                    // Clients compare pairing expiry with the real clock, unlike the synthetic message times.
                    expires_at: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_secs()
                        .try_into()
                        .map(|now: i64| now + 600)?,
                    status: None,
                });
            }
            ["pair-activate"] => {
                let pairing = self.pairing.as_mut().ok_or("no pairing request")?;
                if pairing.status != Some(v1::AgentPairProgress::Waiting) {
                    return Err("pairing is not approved".into());
                }
                if let Some(choice) = self.checks.choice.take() {
                    self.knowledge
                        .pair(&choice)
                        .map_err(|(_, message)| message)?;
                }
                pairing.status = Some(v1::AgentPairProgress::Connected);
                self.agent = Some(pairing.instance_name.clone());
                self.agent_generation += 1;
                self.last_seen = None;
            }
            ["contact"] => {
                if self.agent.is_none() {
                    return Err("no connected agent".into());
                }
                self.last_seen = Some(self.time());
            }
            ["seed", count] | ["seed", count, "timed-first"] => {
                let count: usize = count.parse()?;
                if ![48, 128].contains(&count) {
                    return Err("seed 48 or 128 turns".into());
                }
                let chat = uuid(count * 1000);
                let mut history = History::new("general".into(), format!("Fixture {count}"));
                for index in 0..count {
                    let sent = BASE_TIME - 1000 + i64::try_from(index)?;
                    let mut row = Row::new(
                        uuid(count * 1000 + index + 1),
                        format!("Turn {}", index + 1),
                        index,
                        Some(sent),
                    )?;
                    if index == 0 {
                        row.state = TurnState::Released;
                        if parts.len() == 2 {
                            row.sent_at = None;
                        }
                    } else {
                        row.state = TurnState::Answered;
                        row.answer = Some(format!("Reply {}", index + 1));
                        row.answered_at = Some(sent + 1);
                    }
                    history.rows.push(row);
                }
                self.threads.insert(chat.clone(), history);
                return Ok(json!({"chat": chat}));
            }
            ["reset-history", chat] => {
                let history = self.threads.get_mut(*chat).ok_or("missing thread")?;
                if !history.rows.is_empty() {
                    history.revisions.push(0);
                }
                history.min_revision = history.revisions.len();
            }
            ["final" | "activity" | "unknown", chat, id] => {
                let now = self.time();
                let history = self.threads.get_mut(*chat).ok_or("missing thread")?;
                let index = history
                    .rows
                    .iter()
                    .position(|row| row.id == *id)
                    .ok_or("missing turn")?;
                let row = &mut history.rows[index];
                if parts[0] == "final" {
                    if !matches!(row.state, TurnState::Released | TurnState::Unknown) {
                        return Err("turn cannot receive a late final".into());
                    }
                    let answer = if matches!(row.state, TurnState::Released) {
                        "Fixture late final"
                    } else {
                        row.state = TurnState::Answered;
                        "Fixture recovered final"
                    };
                    row.answer = Some(answer.into());
                    row.answered_at = Some(now);
                    row.approval = false;
                    self.inbox.push(Notification {
                        request: (*id).into(),
                        chat: (*chat).into(),
                        channel: history.channel.clone(),
                        unread: true,
                        title: history.title.clone(),
                        preview: answer.into(),
                    });
                } else if parts[0] == "unknown" {
                    row.state = TurnState::Unknown;
                    row.answer = None;
                    row.answered_at = None;
                    row.approval = false;
                } else {
                    row.activity = Some(now);
                }
                history.revisions.push(index);
            }
            ["live-approval", chat, id] => {
                let now = self.time();
                let history = self.threads.get_mut(*chat).ok_or("missing thread")?;
                let index = history
                    .rows
                    .iter()
                    .position(|row| row.id == *id)
                    .ok_or("missing turn")?;
                let row = &mut history.rows[index];
                row.state = TurnState::Accepted;
                row.answer = None;
                row.answered_at = None;
                row.activity = Some(now);
                row.approval = true;
                history.revisions.push(index);
            }
            ["push", chat, id] => {
                let now = self.time();
                let history = self.threads.get_mut(*chat).ok_or("missing thread")?;
                if history.rows.iter().any(|row| row.id == *id) {
                    return Err("turn already exists".into());
                }
                let mut row = Row::new((*id).into(), String::new(), history.rows.len(), None)?;
                row.state = TurnState::Answered;
                row.answer = Some("Fixture proactive push".into());
                row.answered_at = Some(now);
                history.record(row);
            }
            _ => return Err("unknown control operation".into()),
        }
        Ok(json!({"ok": true}))
    }
}

fn fixture(shared: &Shared) -> io::Result<std::sync::MutexGuard<'_, Fixture>> {
    shared
        .lock()
        .map_err(|_| io::Error::other("fixture state poisoned"))
}

fn read_packet(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let mut packet = vec![0; usize::from(u16::from_be_bytes(length))];
    stream.read_exact(&mut packet)?;
    Ok(packet)
}

fn write_packet(stream: &mut TcpStream, packet: &[u8]) -> Result<(), AnyError> {
    stream.write_all(&u16::try_from(packet.len())?.to_be_bytes())?;
    stream.write_all(packet)?;
    Ok(())
}

fn native(mut stream: TcpStream, key: Key, shared: &Shared) -> Result<(), AnyError> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut handshake = v1::responder(&key)?;
    let first = read_packet(&mut stream)?;
    if first.len() != v1::HANDSHAKE_PACKET
        || handshake.read_message(&first, &mut []).ok() != Some(0)
    {
        stream.shutdown(Shutdown::Write)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut rest = Vec::new();
        let _ = (&mut stream).take(1024 * 1024).read_to_end(&mut rest);
        let mut state = fixture(shared)?;
        state.stats.bad_handshakes += 1;
        state.stats.unverified_application_bytes += rest.len();
        return Ok(());
    }
    let mut reply = [0; v1::HANDSHAKE_PACKET];
    handshake.write_message(&[], &mut reply)?;
    write_packet(&mut stream, &reply)?;
    let mut link = handshake.into_transport_mode()?;
    let invalid = |_| io::Error::other("invalid fixture Noise record");
    let mut session = None;
    loop {
        let packet = match read_packet(&mut stream) {
            Ok(packet) => packet,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let Record::Control(request) = v1::open::<Request>(&mut link, &packet).map_err(invalid)?
        else {
            return Err("expected fixture control request".into());
        };
        let result = fixture(shared)?.dispatch(&mut session, request)?;
        match result {
            Dispatch::Drop => return Ok(()),
            Dispatch::Upload(library, purpose, attachment) => {
                write_packet(
                    &mut stream,
                    &v1::seal_control(&mut link, &Reply::UploadReady).map_err(invalid)?,
                )?;
                let mut left = usize::try_from(attachment.size)?;
                let mut expected = 0;
                while left > 0 {
                    let packet = read_packet(&mut stream)?;
                    let Record::Chunk { sequence, data } =
                        v1::open::<Request>(&mut link, &packet).map_err(invalid)?
                    else {
                        return Err("expected upload chunk".into());
                    };
                    if sequence != expected || data.len() != left.min(v1::CHUNK_BYTES) {
                        return Err("invalid upload chunk".into());
                    }
                    left -= data.len();
                    expected += 1;
                    let ack = Reply::UploadChunkAccepted { sequence };
                    write_packet(
                        &mut stream,
                        &v1::seal_control(&mut link, &ack).map_err(invalid)?,
                    )?;
                }
                let packet = read_packet(&mut stream)?;
                if !matches!(
                    v1::open::<Request>(&mut link, &packet).map_err(invalid)?,
                    Record::Control(Request::UploadFinish)
                ) {
                    return Err("expected upload finish".into());
                }
                if purpose == v1::KnowledgeUploadPurpose::Import {
                    fixture(shared)?.checks.archive = Some((library, attachment.id.clone()));
                } else if purpose == v1::KnowledgeUploadPurpose::Attachment {
                    fixture(shared)?.checks.attachment = Some((
                        library,
                        attachment.id.clone(),
                        attachment.filename.clone(),
                        attachment.size,
                    ));
                }
                let reply = Reply::UploadComplete { attachment };
                write_packet(
                    &mut stream,
                    &v1::seal_control(&mut link, &reply).map_err(invalid)?,
                )?;
            }
            Dispatch::Error(code, message) => {
                let reply = Reply::Error {
                    code,
                    message: message.into(),
                };
                write_packet(
                    &mut stream,
                    &v1::seal_control(&mut link, &reply).map_err(invalid)?,
                )?;
            }
            Dispatch::Result(outcome) => {
                let body = serde_json::to_vec(&outcome)?;
                if body.len() > v1::MAX_RESULT {
                    return Err("fixture result too large".into());
                }
                let begin = Reply::ResultStart {
                    size: u64::try_from(body.len())?,
                };
                write_packet(
                    &mut stream,
                    &v1::seal_control(&mut link, &begin).map_err(invalid)?,
                )?;
                for (sequence, chunk) in body.chunks(v1::CHUNK_BYTES).enumerate() {
                    let packet = v1::seal_chunk(&mut link, u32::try_from(sequence)?, chunk)
                        .map_err(invalid)?;
                    write_packet(&mut stream, &packet)?;
                }
                let end = v1::seal_control(&mut link, &Reply::ResultComplete).map_err(invalid)?;
                write_packet(&mut stream, &end)?;
            }
        }
    }
}

fn http_control(mut stream: TcpStream, shared: &Shared) -> Result<(), AnyError> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut request_line = String::new();
    BufReader::new((&mut stream).take(2048)).read_line(&mut request_line)?;
    let fields: Vec<_> = request_line.split_ascii_whitespace().collect();
    let result = match fields.as_slice() {
        ["GET", "/stats", _] => fixture(shared)?.control("/stats"),
        ["POST", target, _] => fixture(shared)?.control(target),
        _ => Err("invalid fixture control request".into()),
    };
    let (status, body) = match result {
        Ok(value) => ("200 OK", serde_json::to_vec(&value)?),
        Err(error) => (
            "400 Bad Request",
            serde_json::to_vec(&json!({"error": error.to_string()}))?,
        ),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    Ok(())
}

fn main() -> Result<(), AnyError> {
    let key = v1::generate_keypair()?;
    let pin: Key = key.public.as_slice().try_into()?;
    let private: Key = key.private.as_slice().try_into()?;
    let noise = TcpListener::bind("127.0.0.1:0")?;
    let control = TcpListener::bind("127.0.0.1:0")?;
    let startup = json!({"address": noise.local_addr()?.to_string(), "pin": hex(&pin), "control": control.local_addr()?.to_string()});
    println!("{startup}");
    io::stdout().flush()?;
    let shared = Arc::new(Mutex::new(Fixture::new(pin)));
    let controls = Arc::clone(&shared);
    thread::spawn(move || {
        for stream in control.incoming().flatten() {
            if let Err(error) = http_control(stream, &controls) {
                eprintln!("Hosted fixture control: {error}");
            }
        }
    });
    for stream in noise.incoming() {
        let stream = stream?;
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            if let Err(error) = native(stream, private, &shared) {
                eprintln!("Hosted fixture Noise: {error}");
            }
        });
    }
    Ok(())
}
