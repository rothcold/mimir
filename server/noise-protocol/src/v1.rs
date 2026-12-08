//! Authoritative production v1 application messages, framing and client handshake.

use crate::{Key, TAG_BYTES};
use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, TransportState};
use zeroize::Zeroize;

pub use crate::{Attachment, CHUNK_BYTES, HANDSHAKE_PACKET, InvalidRecord, Record, seal_chunk};

pub const PROLOGUE: &[u8] = b"rothcold-agent/noise/1";
pub const MAX_PACKET: usize = 65535;
pub const MAX_RESULT: usize = 512 * 1024;
pub const MAX_HISTORY_ITEMS: usize = 20;
pub const VERSION: u16 = 1;
const PROOF_DOMAIN: &[u8] = b"rothcold-agent/noise/1/browser-proof\0";

fn builder() -> Result<Builder<'static>, snow::Error> {
    Builder::new(crate::PATTERN.parse()?).prologue(PROLOGUE)
}

pub fn generate_keypair() -> Result<snow::Keypair, snow::Error> {
    builder()?.generate_keypair()
}

pub fn responder(private: &Key) -> Result<HandshakeState, snow::Error> {
    builder()?.local_private_key(private)?.build_responder()
}

pub struct Initiator {
    handshake: HandshakeState,
    pin: Key,
}

pub struct VerifiedClient {
    transport: TransportState,
    pin: Key,
    binding: Key,
}

impl Initiator {
    /// `pin` must have been independently verified; discovery and TLS do not provision it.
    pub fn start(pin: Key) -> Result<(Self, [u8; HANDSHAKE_PACKET]), snow::Error> {
        let mut handshake = builder()?.remote_public_key(&pin)?.build_initiator()?;
        let mut first = [0; HANDSHAKE_PACKET];
        handshake.write_message(&[], &mut first)?;
        Ok((Self { handshake, pin }, first))
    }

    pub fn verify(mut self, reply: &[u8]) -> Result<VerifiedClient, InvalidRecord> {
        if reply.len() != HANDSHAKE_PACKET
            || self.handshake.read_message(reply, &mut []).ok() != Some(0)
        {
            return Err(InvalidRecord);
        }
        let binding = handshake_binding(&self.handshake)?;
        Ok(VerifiedClient {
            transport: self
                .handshake
                .into_transport_mode()
                .map_err(|_| InvalidRecord)?,
            pin: self.pin,
            binding,
        })
    }
}

impl VerifiedClient {
    pub fn request(&mut self, request: &Request) -> Result<Vec<u8>, InvalidRecord> {
        match request {
            Request::ResumeNative { pin, .. }
            | Request::LoginNativePassword { pin, .. }
            | Request::RegisterBrowser { pin, .. }
            | Request::RegisterBrowserPassword { pin, .. }
            | Request::ResumeBrowser { pin, .. }
            | Request::SignupBegin { pin, .. }
            | Request::SignupResend { pin, .. }
            | Request::SignupVerify { pin, .. }
            | Request::RecoveryBegin { pin, .. }
            | Request::RecoveryResend { pin, .. }
            | Request::RecoveryFinish { pin, .. }
            | Request::GithubBegin { pin, .. }
            | Request::GithubExchange { pin, .. }
            | Request::GithubEnroll { pin, .. }
                if *pin != self.pin =>
            {
                return Err(InvalidRecord);
            }
            _ => (),
        }
        seal_control(&mut self.transport, request)
    }

    pub fn upload_chunk(&mut self, sequence: u32, bytes: &[u8]) -> Result<Vec<u8>, InvalidRecord> {
        seal_chunk(&mut self.transport, sequence, bytes)
    }

    pub fn response(&mut self, packet: &[u8]) -> Result<Record<Reply>, InvalidRecord> {
        open(&mut self.transport, packet)
    }

    pub fn browser_proof(&self, registering: bool, id: &str, public_key: &[u8]) -> Vec<u8> {
        browser_proof(&self.pin, &self.binding, registering, id, public_key)
    }
}

pub fn handshake_binding(state: &HandshakeState) -> Result<Key, InvalidRecord> {
    if !state.is_handshake_finished() {
        return Err(InvalidRecord);
    }
    state
        .get_handshake_hash()
        .try_into()
        .map_err(|_| InvalidRecord)
}

pub fn browser_proof(
    pin: &Key,
    binding: &Key,
    registering: bool,
    id: &str,
    public_key: &[u8],
) -> Vec<u8> {
    let mut proof = PROOF_DOMAIN.to_vec();
    proof.extend(pin);
    proof.extend(binding);
    proof.push(u8::from(registering));
    proof.extend(public_key);
    proof.extend(id.as_bytes());
    proof
}

pub fn seal_control(
    state: &mut TransportState,
    value: &impl Serialize,
) -> Result<Vec<u8>, InvalidRecord> {
    crate::seal_control_bounded(state, value, MAX_PACKET - TAG_BYTES)
}

pub fn open<T: serde::de::DeserializeOwned>(
    state: &mut TransportState,
    packet: &[u8],
) -> Result<Record<T>, InvalidRecord> {
    crate::open_bounded(state, packet, MAX_PACKET)
}

/// Owned password-change fields are erased even when a request is rejected before dispatch.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub struct PasswordChangeSecret(String);

impl PasswordChangeSecret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for PasswordChangeSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    LoginNative {
        owner_token: String,
        name: String,
    },
    LoginNativePassword {
        pin: Key,
        username: String,
        password: String,
        name: String,
    },
    ResumeNative {
        pin: Key,
        credential: Key,
    },
    RegisterBrowser {
        pin: Key,
        owner_token: String,
        name: String,
        public_key: Vec<u8>,
        signature: Vec<u8>,
    },
    RegisterBrowserPassword {
        pin: Key,
        username: String,
        password: String,
        name: String,
        public_key: Vec<u8>,
        signature: Vec<u8>,
    },
    ResumeBrowser {
        pin: Key,
        id: String,
        public_key: Vec<u8>,
        signature: Vec<u8>,
    },
    Me,
    ChangePassword {
        current_password: PasswordChangeSecret,
        new_password: PasswordChangeSecret,
    },
    SetPassword {
        new_password: PasswordChangeSecret,
    },
    DeleteAccount {
        password: PasswordChangeSecret,
    },
    SignupBegin {
        pin: Key,
        username: String,
        password: PasswordChangeSecret,
        email: String,
        /// Required only when the server advertises `hosted_invites_v1`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invite: Option<String>,
    },
    SignupResend {
        pin: Key,
        challenge: String,
    },
    SignupVerify {
        pin: Key,
        challenge: String,
        code: String,
    },
    RecoveryBegin {
        pin: Key,
        email: String,
    },
    RecoveryResend {
        pin: Key,
        challenge: String,
    },
    RecoveryFinish {
        pin: Key,
        challenge: String,
        code: String,
        new_password: PasswordChangeSecret,
    },
    AccountEmail,
    Invites {},
    InviteCreate {},
    InviteRevoke {
        id: String,
    },
    EmailBindBegin {
        email: String,
    },
    EmailBindResend {
        challenge: String,
    },
    EmailBindVerify {
        challenge: String,
        code: String,
    },
    GithubBegin {
        pin: Key,
        client_nonce: Key,
    },
    GithubExchange {
        pin: Key,
        client_nonce: Key,
        state: String,
        code: String,
    },
    GithubEnroll {
        pin: Key,
        client_nonce: Key,
        proof: String,
        username: Option<String>,
        /// Required for a new account when the server advertises `hosted_invites_v1`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invite: Option<String>,
        device: OnboardingDevice,
    },
    Logout,
    Devices {
        #[serde(default)]
        after: Option<Cursor>,
    },
    RevokeDevice {
        id: String,
    },
    IntegrationStatus,
    IssueIntegration,
    RevokeIntegration,
    AgentPairPreview {
        user_code: String,
    },
    AgentPairDecide {
        user_code: String,
        generation: String,
        decision: AgentPairDecision,
    },
    AgentPairProgress {
        user_code: String,
    },
    AgentPairCancel {
        user_code: String,
    },
    AgentConnection {},
    AgentDisconnect {
        generation: String,
    },
    Profile,
    ProfileBackends {
        #[serde(default)]
        after: Option<Cursor>,
    },
    UpdateProfile {
        #[serde(default)]
        owner: Option<IdentityPatch>,
        #[serde(default)]
        agent: Option<IdentityPatch>,
    },
    SyncProfile {
        #[serde(default)]
        backend: Option<String>,
    },
    SlashCatalog,
    Categories {
        include_archived: bool,
        #[serde(default)]
        after: Option<Cursor>,
    },
    Threads {
        include_archived: bool,
        #[serde(default)]
        after: Option<Cursor>,
    },
    CreateCategory {
        name: String,
    },
    RenameCategory {
        id: String,
        name: String,
    },
    ArchiveCategory {
        id: String,
        archived: bool,
    },
    StartThread {
        channel: String,
        message: Message,
    },
    RenameThread {
        id: String,
        title: String,
    },
    MoveThread {
        id: String,
        channel: String,
    },
    ArchiveThread {
        id: String,
        archived: bool,
    },
    History {
        chat: String,
        #[serde(default)]
        after: Option<Cursor>,
    },
    LatestHistory {
        chat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        older: Option<HistoryCursor>,
    },
    HistoryChanges {
        chat: String,
        since: HistoryCursor,
    },
    TurnUpdates {
        chat: String,
        turn: String,
        #[serde(default)]
        after: Option<Cursor>,
    },
    SendTurn {
        chat: String,
        message: Message,
    },
    ReleaseTurn {
        chat: String,
        id: String,
    },
    DecideApproval {
        chat: String,
        id: String,
        choice: ApprovalChoice,
    },
    Inbox {
        #[serde(default)]
        after: Option<Cursor>,
    },
    ReadThread {
        chat: String,
    },
    ReadReply {
        chat: String,
        id: String,
    },
    Upload {
        purpose: UploadPurpose,
        filename: String,
        size: u64,
        #[serde(default)]
        mime: Option<String>,
    },
    UploadFinish,
    UploadCancel,
    Download {
        id: String,
    },
    DownloadNext,
    DownloadCancel,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<AvatarPatch>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AvatarPatch {
    Clear,
    Set { id: String },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadPurpose {
    Turn,
    Avatar,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalChoice {
    Once,
    Session,
    Deny,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum OnboardingDevice {
    Native {
        name: String,
    },
    Browser {
        name: String,
        public_key: Vec<u8>,
        signature: Vec<u8>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    ResultStart { size: u64 },
    ResultComplete,
    UploadReady,
    UploadChunkAccepted { sequence: u32 },
    UploadComplete { attachment: Attachment },
    UploadCancelled,
    DownloadStart { attachment: Attachment },
    DownloadComplete,
    DownloadCancelled,
    Error { code: ErrorCode, message: String },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unauthorized,
    Invalid,
    Busy,
    Missing,
    Conflict,
    Limit,
    RateLimited,
    Storage,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    HostedAccountV1,
    HermesIntegrationV1,
    AgentPairingV1,
    HistoryWindowV1,
    ChangePasswordV1,
    SetPasswordV1,
    DeleteAccountV1,
    HostedAccountMetadataV1,
    HostedRegistrationV1,
    HostedEmailOnlyV1,
    PasswordRecoveryV1,
    HostedInvitesV1,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPairPlatform {
    Hermes,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPairDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPairProgress {
    Waiting,
    Connecting,
    Connected,
    Denied,
    Expired,
    Superseded,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPresence {
    Disconnected,
    Waiting,
    Connecting,
    Connected,
    Offline,
}

/// Typed JSON of a bounded `ResultStart`/chunks/`ResultComplete` sequence.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    Status {
        service: String,
        version: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<Capability>,
    },
    NativeLogin {
        pin: Key,
        credential: Key,
        device: Device,
    },
    Device {
        device: Device,
    },
    Devices {
        current: String,
        page: Page<Device>,
    },
    Revoked {
        current: bool,
    },
    PasswordChanged,
    PasswordSet,
    AccountDeleted,
    SignupChallenge {
        challenge: String,
        expires_at: i64,
        resend_at: i64,
        delivery_accepted: bool,
    },
    SignupVerified,
    RecoveryChallenge {
        challenge: String,
        expires_at: i64,
        resend_at: i64,
    },
    PasswordRecovered,
    AccountEmail {
        email: Option<String>,
        has_password: bool,
    },
    Invites {
        allowance: u32,
        available: u32,
        invites: Vec<Invite>,
    },
    InviteCreated {
        code: String,
        invite: Invite,
    },
    EmailBindChallenge {
        challenge: String,
        expires_at: i64,
        resend_at: i64,
        delivery_accepted: bool,
    },
    GithubAuthorize {
        url: String,
        expires_at: i64,
    },
    GithubVerified {
        proof: String,
        needs_username: bool,
        expires_at: i64,
    },
    IntegrationStatus {
        bound: bool,
        last_seen: Option<i64>,
    },
    IntegrationIssued {
        token: String,
    },
    AgentPairPreview {
        instance_name: String,
        platform: AgentPairPlatform,
        user_code: String,
        expires_at: i64,
        workspace: String,
        replacing: bool,
        generation: String,
    },
    AgentPairProgress {
        status: AgentPairProgress,
    },
    AgentConnection {
        generation: String,
        bound: bool,
        instance_name: Option<String>,
        last_seen: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        presence: Option<AgentPresence>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_ip: Option<std::net::IpAddr>,
    },
    Profile {
        profile: Profile,
    },
    ProfileBackends {
        page: Page<BackendProfile>,
    },
    SlashCatalog {
        catalog: Option<SlashCatalog>,
    },
    Categories {
        page: Page<Category>,
    },
    Threads {
        page: Page<Thread>,
    },
    CategoryCreated {
        id: String,
    },
    CategoryRenamed {
        name: String,
    },
    Archived {
        archived: bool,
    },
    ThreadStarted {
        id: String,
        title: String,
        channel: String,
        fresh: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent_at: Option<i64>,
    },
    ThreadRenamed {
        title: String,
    },
    ThreadMoved {
        id: String,
        channel: String,
    },
    History {
        page: Page<Turn>,
    },
    LatestHistory {
        page: LatestHistoryPage,
    },
    HistoryChanges {
        items: Vec<WindowTurn>,
        since: HistoryCursor,
        more: bool,
    },
    HistoryReset,
    TurnUpdates {
        page: Page<TurnUpdate>,
    },
    TurnSent {
        id: String,
        fresh: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent_at: Option<i64>,
    },
    Inbox {
        page: Page<Notification>,
    },
    Ok,
}

#[derive(Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<Cursor>,
}

#[derive(Serialize, Deserialize)]
pub struct LatestHistoryPage {
    pub items: Vec<WindowTurn>,
    pub older: Option<HistoryCursor>,
    /// Change watermark. Clients seed it from the initial page, never from older pages.
    pub since: HistoryCursor,
}

/// A server-issued token scoped to the workspace, chat and history query.
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(transparent)]
pub struct HistoryCursor(String);

impl From<String> for HistoryCursor {
    fn from(token: String) -> Self {
        Self(token)
    }
}

impl AsRef<str> for HistoryCursor {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// An opaque SQLite order position encoded as decimal text to preserve 64-bit values in JS.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Cursor(i64);

impl Cursor {
    pub fn from_rowid(rowid: i64) -> Self {
        Self(rowid)
    }
    pub fn rowid(self) -> i64 {
        self.0
    }
}

impl TryFrom<String> for Cursor {
    type Error = std::num::ParseIntError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse().map(Self)
    }
}

impl From<Cursor> for String {
    fn from(cursor: Cursor) -> Self {
        cursor.0.to_string()
    }
}

/// An invite created by the signed-in account. The code itself is returned only once.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    pub id: String,
    /// Last four characters of the code.
    pub hint: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub redeemed_at: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<DeviceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Browser,
    Native,
}

#[derive(Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub archived: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub archived: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Turn {
    pub id: String,
    pub text: String,
    pub state: TurnState,
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize, Deserialize)]
pub struct WindowTurn {
    #[serde(flatten)]
    pub turn: Turn,
    pub order_seq: OrderSeq,
    /// Hint for lazy TurnUpdates reads, not a live approval decision or authority.
    pub has_updates: bool,
}

/// Immutable positive insertion position, encoded as a decimal string to preserve i64 in JS.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OrderSeq(i64);

impl OrderSeq {
    pub fn sequence(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for OrderSeq {
    type Error = &'static str;
    fn try_from(value: i64) -> Result<Self, Self::Error> {
        if value > 0 {
            Ok(Self(value))
        } else {
            Err("Invalid history insertion position")
        }
    }
}

impl TryFrom<String> for OrderSeq {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.starts_with('0') || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Invalid history insertion position");
        }
        Self::try_from(
            value
                .parse::<i64>()
                .map_err(|_| "Invalid history insertion position")?,
        )
    }
}

impl From<OrderSeq> for String {
    fn from(value: OrderSeq) -> Self {
        value.0.to_string()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    Queued,
    Reserved,
    Accepted,
    Unknown,
    Released,
    Answered,
}

#[derive(Serialize, Deserialize)]
pub struct TurnUpdate {
    pub id: String,
    pub kind: UpdateKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<i64>,
    #[serde(default)]
    pub choices: Vec<ApprovalChoice>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateKind {
    Progress,
    Commentary,
}

#[derive(Serialize, Deserialize)]
pub struct Notification {
    pub request: String,
    pub chat: String,
    pub channel: String,
    pub unread: bool,
    pub title: String,
    pub preview: String,
}

#[derive(Serialize, Deserialize)]
pub struct Profile {
    pub owner: Identity,
    pub agent: Identity,
    pub sync: Option<ProfileSync>,
}

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct BackendProfile {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub avatar: Option<String>,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize)]
pub struct ProfileSync {
    pub backend: String,
    pub refresh: Refresh,
    pub name: bool,
    pub avatar: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refresh {
    Refreshed,
    TimedOut,
    Offline,
}

#[derive(Serialize, Deserialize)]
pub struct SlashCatalog {
    pub commands: Vec<String>,
    pub skills: Vec<String>,
}

/// Bounded result reader. Do not expose the result until `finish` succeeds.
pub struct ResultReader {
    size: usize,
    sequence: u32,
    bytes: Vec<u8>,
}

impl ResultReader {
    pub fn new(size: u64) -> Result<Self, InvalidRecord> {
        if !(1..=MAX_RESULT as u64).contains(&size) {
            return Err(InvalidRecord);
        }
        Ok(Self {
            size: size as usize,
            sequence: 0,
            bytes: Vec::with_capacity(size as usize),
        })
    }

    pub fn chunk(&mut self, sequence: u32, data: &[u8]) -> Result<(), InvalidRecord> {
        if sequence != self.sequence
            || data.is_empty()
            || data.len() != (self.size - self.bytes.len()).min(CHUNK_BYTES)
        {
            return Err(InvalidRecord);
        }
        self.sequence += 1;
        self.bytes.extend_from_slice(data);
        Ok(())
    }

    /// Call only when the separately authenticated `ResultComplete` has arrived.
    pub fn finish(self) -> Result<Outcome, InvalidRecord> {
        if self.bytes.len() != self.size {
            return Err(InvalidRecord);
        }
        serde_json::from_slice(&self.bytes).map_err(|_| InvalidRecord)
    }
}
