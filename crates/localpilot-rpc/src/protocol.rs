//! The headless-drive wire protocol: newline-delimited JSON over stdio.
//!
//! One JSON object per LF-terminated line in each direction. Every record
//! carries an explicit protocol version; an optional `id` correlates a reply
//! with the command that caused it. The protocol exposes the *existing*
//! runtime — commands in, streamed session events out — and never widens what
//! the permission engine would allow.

use localpilot_core::SessionId;
use serde::{Deserialize, Serialize};

use crate::approver::{AskOutcome, Principal};

/// The current RPC protocol version. Version negotiation happens in `hello`:
/// a client built for a newer version than this build receives a typed error
/// rather than silently mismatched records.
pub const RPC_PROTOCOL_VERSION: u32 = 1;

/// This build's server/protocol crate version, reported in the
/// [`ServerEvent::Attached`] `server_version` field.
///
/// This is deliberately *not* a second negotiated protocol number. Wire
/// compatibility is gated by [`RPC_PROTOCOL_VERSION`]; additive fields instead
/// evolve under `#[serde(default)]` / `#[serde(skip_serializing_if)]`, so a
/// peer that predates a field simply omits it and both sides still parse. This
/// constant is a human-facing build string a bound connection can log or
/// display — it coexists with the version handshake rather than replacing it.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The attach capability that opts a connection into command acknowledgements
/// (`accepted` / `queued` / `rejected`) and `permission_resolved` events. A
/// client that does not declare it receives none of these record types.
pub const CAPABILITY_ACKS: &str = "acks";

/// The attach capability that opts a connection into sequenced recovery: an
/// attach `since` cursor, `snapshot`, `resync_required`, `turn_started` and
/// `session_closed` records.
pub const CAPABILITY_RESUME: &str = "resume";

/// Advertised in `attached`/`hello` when mutating commands accept a retry key
/// (`request`). Using it also needs [`CAPABILITY_ACKS`].
pub const CAPABILITY_RETRY: &str = "retry";

/// Advertised in `attached`/`hello` when the server answers `commands`,
/// `sessions` and `run_command`.
pub const CAPABILITY_COMMANDS: &str = "commands";

/// The opt-ins a served session implements, in the order they are advertised.
pub const SERVER_CAPABILITIES: [&str; 4] = [
    CAPABILITY_ACKS,
    CAPABILITY_RESUME,
    CAPABILITY_RETRY,
    CAPABILITY_COMMANDS,
];

/// A position in a served session's event feed. `epoch` names one unbroken
/// numbering of the feed; `seq` is the last record the client applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCursor {
    pub epoch: String,
    pub seq: u64,
}

/// Makes a mutating command safe to retry on a served session. `instance` is
/// the server instance from `attached`, `client` an id the client chooses, and
/// `n` a number that only increases per client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestKey {
    pub instance: String,
    pub client: String,
    pub n: u64,
}

/// One client-to-agent record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientRecord {
    /// Protocol version the client speaks.
    pub v: u32,
    /// Optional correlation id, echoed on the direct reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional retry key for a mutating command (served sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestKey>,
    pub command: ClientCommand,
}

/// A typed command from the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientCommand {
    /// Handshake: the agent replies with its protocol version and session info.
    Hello,
    /// Submit user input.
    Prompt {
        text: String,
        #[serde(default)]
        disposition: InputDisposition,
    },
    /// Cancel the running turn.
    Cancel,
    /// Answer a pending permission ask.
    PermissionReply { ask_id: String, allow: bool },
    /// Inspect session, harness-step, and permission state.
    Status,
    /// End the connection.
    Shutdown,
    /// Bind this connection to a session — open a new one, or resume one by id
    /// or name — as the first thing a connection does on the server transport
    /// (one connection names its session once, then is bound to it). The server
    /// confirms with [`ServerEvent::Attached`]. The stdio drive is
    /// one-session-per-process and never uses this handshake.
    Attach {
        target: AttachTarget,
        /// Optional protocol extensions this client understands (see
        /// [`CAPABILITY_ACKS`]). Omitted by older clients.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
        /// Where a reconnecting [`CAPABILITY_RESUME`] client left off. The
        /// server replays what it missed when it still holds it, and sends a
        /// `snapshot` otherwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<FeedCursor>,
    },
    /// List the slash commands a remote client may run with `run_command`.
    Commands,
    /// List the workspace's sessions: live ones first, then recent stored ones.
    Sessions,
    /// Run one advertised slash command (without its `/`) against the session.
    /// Never sent to the model: an unknown command or bad arguments are
    /// refused.
    RunCommand {
        name: String,
        #[serde(default)]
        args: String,
    },
    /// A paired device revokes its own pairing (everywhere); its connection
    /// then ends. Refused for the local machine.
    RevokeSelf,
    /// First record of the gateway's control channel (local only). The reply
    /// carries a capability that is valid while this connection stays open.
    GatewayRegister,
    /// This computer only: stop this workspace's server, the same clean
    /// shutdown as Ctrl-C (sessions are saved first). The reply is
    /// `server_stopping`; the connection then ends.
    ServerStop,
    /// First record of a local connection that starts pairing a device. The
    /// reply carries a single-use pairing code; the connection then ends.
    /// This computer only: which server instance would take a pairing, before
    /// any code exists (`pairing_ready`).
    PairHello,
    /// This computer only: open a pairing this connection owns until it ends.
    /// The request key is (`instance`, `stream`, `n`): `n` increases per
    /// stream, and a key at or below the stream's highest is never minted
    /// again. `receipt` is the issuer's own secret for reconciling this
    /// attempt later (`pair_status`, `pair_cancel_receipt`), known before any
    /// reply.
    PairOpen {
        instance: String,
        stream: String,
        n: u64,
        attempt: String,
        receipt: WireSecret,
        name: String,
        scope: Scope,
        #[serde(default)]
        this_workspace_only: bool,
    },
    /// On the connection that opened it: cancel that attempt.
    PairCancel { attempt: String },
    /// This computer only: what became of the attempt holding `receipt`.
    PairStatus { receipt: WireSecret },
    /// This computer only: cancel the attempt holding `receipt` (or, before it
    /// was opened, make sure it never is).
    PairCancelReceipt {
        instance: String,
        stream: String,
        n: u64,
        receipt: WireSecret,
    },
    PairBegin {
        name: String,
        scope: Scope,
        /// Limit the device to this workspace; by default it reaches every
        /// workspace of this user.
        #[serde(default)]
        this_workspace_only: bool,
    },
    /// First record of a gateway connection exchanging a pairing code for a
    /// device credential. The reply carries the credential once; the
    /// connection then ends.
    PairExchange {
        capability: WireSecret,
        pairing: WireSecret,
    },
    /// First record of a paired device's connection, sent by the gateway: the
    /// gateway's capability, the device's credential, and what an `attach`
    /// would carry. The connection then acts as that device, or is refused —
    /// never as the local machine.
    DeviceAttach {
        capability: WireSecret,
        credential: WireSecret,
        target: AttachTarget,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<FeedCursor>,
    },
    /// First record of a gateway request listing the workspace's sessions for
    /// a paired device, before it attaches: the gateway's capability and the
    /// device's credential. The reply is one `sessions` record (or an
    /// `error`), and the connection then ends; nothing is opened or bound.
    DeviceSessions {
        capability: WireSecret,
        credential: WireSecret,
    },
    /// First record of a gateway request about a paired device's phone
    /// notifications: the gateway's capability, the device's credential and
    /// what it asks. The reply is one `push_key`, `push_saved` or `error`
    /// record, and the connection then ends.
    DevicePush {
        capability: WireSecret,
        credential: WireSecret,
        request: PushRequest,
    },
    /// First record of a local connection publishing a session this process
    /// runs, so paired devices can follow it (a relay). `owner_generation` and
    /// `holder_instance` must match the session's owner record; `share` is the
    /// source's sharing generation, new on every share. After `relay_ready`,
    /// the connection carries [`RelayRecord`](crate::RelayRecord)s.
    RelayHost {
        session: SessionId,
        owner_generation: u64,
        holder_instance: String,
        share: String,
    },
}

/// What a device asks about its phone notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PushRequest {
    /// The public key to subscribe with.
    Key,
    /// Turn notifications on (or replace the subscription) with the browser's
    /// push subscription, made against the key `key_id`.
    Subscribe {
        endpoint: WireSecret,
        p256dh: WireSecret,
        auth: WireSecret,
        key_id: String,
    },
    /// Turn notifications off.
    Unsubscribe,
    /// Send one content-free test notification to this device's saved
    /// subscription, through the real push path.
    Test,
    /// Whether this device has notifications on, read without changing
    /// anything (no key is made).
    Status,
}

/// A secret carried on the wire (a gateway capability, a device credential, a
/// pairing code). It serializes as its plain text — the one place it must
/// appear — but its `Debug` is redacted and it has no `Display`, so logging or
/// formatting a record never shows it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WireSecret(String);

impl WireSecret {
    /// Wrap a secret for sending.
    #[must_use]
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// The secret's text, for the code that must check or store it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for WireSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// What a device needs to be allowed to send a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Watch: read state and receive events.
    Observe,
    /// Act: prompt, steer, cancel, answer asks, run commands.
    Control,
}

/// One device attached to a shared session, as its source is told. An open
/// connection is membership, not authorization: `standing` says whether the
/// device is still allowed, and `name`/`scope` are `None` when the registry
/// could not say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendedDevice {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    pub standing: DeviceStanding,
}

/// How an owned pairing attempt ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PairingOutcome {
    /// A device was registered with the code.
    Used {
        device_id: String,
        name: String,
        scope: Scope,
    },
    Cancelled,
    Expired,
    /// Withdrawn to make room for a newer code.
    Evicted,
    /// Withdrawn after too many wrong secrets.
    Withdrawn,
    /// Its issuing connection ended.
    IssuerGone,
}

/// What a server knows about a pairing attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairingState {
    /// The code is live.
    Pending,
    Finished {
        outcome: PairingOutcome,
    },
    /// Cancelled before it was opened: it never will be.
    CancelledBeforeOpen,
    /// Not known (forgotten, or never opened here). Says nothing about use.
    Unknown,
}

/// Whether an attached device is still allowed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStanding {
    Active,
    /// Its grant no longer covers this workspace.
    NotGranted,
    /// Revoked everywhere.
    Revoked,
    /// Its pairing no longer exists.
    Removed,
    /// The registry could not be read.
    Unknown,
}

/// Who may send a command on an attached connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// Any principal holding at least this scope (the local machine always may).
    AtLeast(Scope),
    /// Only the local machine, never a device.
    LocalOnly,
}

impl ClientCommand {
    /// What a principal needs to send this command. Exhaustive on purpose: a
    /// new command does not compile until it is classified.
    #[must_use]
    pub fn requirement(&self) -> Requirement {
        match self {
            Self::Hello
            | Self::Status
            | Self::Shutdown
            | Self::Commands
            | Self::Sessions
            | Self::RevokeSelf => Requirement::AtLeast(Scope::Observe),
            Self::Prompt { .. }
            | Self::Cancel
            | Self::PermissionReply { .. }
            | Self::RunCommand { .. } => Requirement::AtLeast(Scope::Control),
            // Connection-binding records are handled before dispatch; on an
            // attached connection they are refused for everyone.
            Self::Attach { .. }
            | Self::GatewayRegister
            | Self::ServerStop
            | Self::DeviceAttach { .. }
            | Self::DeviceSessions { .. }
            | Self::DevicePush { .. }
            | Self::PairBegin { .. }
            | Self::PairHello
            | Self::PairOpen { .. }
            | Self::PairCancel { .. }
            | Self::PairStatus { .. }
            | Self::PairCancelReceipt { .. }
            | Self::PairExchange { .. }
            | Self::RelayHost { .. } => Requirement::LocalOnly,
        }
    }
}

impl AttachTarget {
    /// The scope a device needs to attach this way: watching an existing
    /// session needs `observe`; opening a new one needs `control`.
    #[must_use]
    pub fn requirement(&self) -> Scope {
        match self {
            Self::OpenNew => Scope::Control,
            Self::ResumeId { .. } | Self::ResumeName { .. } => Scope::Observe,
        }
    }
}

/// Where a [`ClientCommand::Attach`] binds the connection: a brand-new session,
/// or an existing one resumed by id or by name. Internally tagged by `mode`,
/// mirroring the `type`-tagged style of the command and event enums.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttachTarget {
    /// Open and bind a brand-new session.
    OpenNew,
    /// Resume and bind the session with this id.
    ResumeId { session_id: SessionId },
    /// Resume and bind the session carrying this name.
    ResumeName { name: String },
}

/// When queued input is admitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputDisposition {
    /// Run now; rejected while a turn is already running (cancel first).
    #[default]
    Immediate,
    /// Inject into the running turn at the next safe provider-turn boundary;
    /// runs immediately when idle.
    Steer,
    /// Queue until the session is idle, then run as its own turn.
    FollowUp,
}

/// One agent-to-client record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerRecord {
    pub v: u32,
    /// Correlation id of the command this record directly replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The record's position in the session's event feed (served sessions
    /// only). Records a connection is not sent leave gaps; a gap is not a lost
    /// record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    pub event: ServerEvent,
}

/// A typed event to the client. Streaming events mirror the runtime's session
/// events; the durable forms of the same vocabulary live in the session event
/// log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServerEvent {
    Hello {
        protocol_version: u32,
        session_id: String,
        model: String,
        /// The opt-ins this server implements (served sessions).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
    },
    /// Confirms a [`ClientCommand::Attach`]: the connection is now bound to
    /// `session_id`. `server_version` names the server build (see
    /// [`SERVER_VERSION`]); it is `#[serde(default)]` so a record written by an
    /// older server predating the field still deserializes (the field fills in
    /// empty), and skipped when empty so a default value never bloats the wire.
    Attached {
        session_id: SessionId,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        server_version: String,
        /// The feed epoch this connection is reading (served sessions).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        epoch: String,
        /// This server process's instance id, for request keys (served
        /// sessions).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        instance: String,
        /// The opt-ins this server implements (served sessions).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
    },
    TextDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    ToolStarted {
        id: String,
        name: String,
    },
    ToolFinished {
        id: String,
        name: String,
        is_error: bool,
        output: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    ContextUsage {
        used: usize,
        limit: usize,
    },
    /// Context was compacted automatically (the pre-request budget check or an
    /// overflow retry), not by a manual command: `dropped_exchanges` were trimmed
    /// and the projection now uses `context_used` of `limit` tokens.
    Compacted {
        dropped_exchanges: usize,
        context_used: usize,
        limit: usize,
    },
    Warning {
        message: String,
    },
    Plan {
        steps: Vec<PlanStepWire>,
    },
    QuotaPaused {
        reset: String,
    },
    Recovery {
        health: String,
    },
    /// The turn loop stopped; `reason` is the stop reason in snake case.
    Stopped {
        reason: String,
    },
    /// A permission decision needs the client: answer with
    /// `permission_reply`. An unanswered ask is denied, exactly like
    /// non-interactive mode.
    PermissionAsk {
        ask_id: String,
        tool: String,
        detail: String,
        risk: String,
        /// When the ask expires unanswered, in milliseconds since the Unix
        /// epoch. Zero (and omitted) from older servers.
        #[serde(default, skip_serializing_if = "is_zero")]
        expires_at_ms: u64,
    },
    /// An ask ended: answered by a client, expired, or cancelled with its turn.
    /// Sent to every attached client that declared [`CAPABILITY_ACKS`].
    PermissionResolved {
        ask_id: String,
        outcome: AskOutcome,
        /// Who answered; absent when the ask expired or was cancelled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Principal>,
    },
    /// Reply to `status`.
    Status {
        session_id: String,
        model: String,
        profile: String,
        busy: bool,
        pending_asks: Vec<String>,
        next_step: Option<String>,
        /// The pending asks with full detail, so a client that attached late
        /// can render them. Empty (and omitted) from older servers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        asks: Vec<AskDetail>,
    },
    /// Queued input was accepted with the given disposition.
    Queued {
        disposition: InputDisposition,
    },
    /// A command was accepted and is being acted on now. Sent only to clients
    /// that declared [`CAPABILITY_ACKS`]. For a `cancel`,
    /// `dropped_follow_ups` counts the queued follow-ups it discarded.
    Accepted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dropped_follow_ups: Option<usize>,
    },
    /// Reply to `pair_begin`: the single-use code to show the device (in a QR
    /// code or typed), valid for `expires_in_secs`.
    PairingCode {
        code: WireSecret,
        expires_in_secs: u64,
    },
    /// Reply to `server_stop`: the server is shutting down.
    ServerStopping,
    /// Reply to `pair_hello`: the server instance a pairing would be bound to.
    PairingReady {
        instance: String,
    },
    /// Reply to `pair_open`: the code, valid for `expires_in_secs`, owned by
    /// this connection until `pairing_finished`.
    PairingOpened {
        attempt: String,
        code: WireSecret,
        expires_in_secs: u64,
        instance: String,
    },
    /// How an owned pairing attempt ended, exactly once.
    PairingFinished {
        attempt: String,
        outcome: PairingOutcome,
        instance: String,
    },
    /// Reply to `pair_status`, `pair_cancel_receipt`, or a `pair_open` whose key
    /// was already used.
    PairingStatus {
        instance: String,
        state: PairingState,
    },
    /// Reply to `pair_exchange`: the new device's credential, sent once.
    DevicePaired {
        device_id: String,
        credential: WireSecret,
        scope: Scope,
    },
    /// Reply to `relay_host`: the relay is registered under `relay`; send the
    /// snapshot next.
    RelayReady {
        relay: String,
    },
    /// To a relay's source only: which paired devices are attached to its
    /// shared session now. Never part of a session's feed and never sent to a
    /// device. `version` increases strictly per relay; the first record is the
    /// `baseline` (version 1). `attaches` and `detaches` count devices whose
    /// first connection opened or whose last one closed, so activity a later
    /// list no longer shows is still counted. `devices` is `None` when the
    /// list could not be sent (unknown, not empty).
    RelayDevices {
        relay: String,
        share: String,
        version: u64,
        #[serde(default)]
        baseline: bool,
        attaches: u64,
        detaches: u64,
        devices: Option<Vec<AttendedDevice>>,
    },
    /// To a relay's source: command `n` from paired device `device`, already
    /// admitted by the server. The source decides it finally and answers with
    /// a `relay_result`.
    RelayCommand {
        relay: String,
        share: String,
        device: String,
        n: u64,
        command: Box<ClientCommand>,
    },
    /// To a relay's source only: the server's mirror of the shared session
    /// lost its order (a gap, or a snapshot that did not verify) and knows
    /// nothing until the source sends a fresh snapshot. Sent once per loss.
    /// A source that does not know this record ignores it.
    RelaySnapshotWanted {
        relay: String,
        share: String,
    },
    /// Reply to `gateway_register`: the capability the gateway presents on
    /// each device connection. Valid while the registering connection stays
    /// open.
    GatewayRegistered {
        capability: WireSecret,
        /// The server's workspace discovery id, so a gateway routing to
        /// several workspaces can confirm it reached the one it meant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<String>,
    },
    /// Reply to `commands`.
    Commands {
        items: Vec<CommandInfo>,
    },
    /// Reply to `sessions`.
    Sessions {
        items: Vec<SessionInfo>,
    },
    /// Reply to a `device_push` key request: this computer's notification
    /// public key (uncompressed P-256, base64url) and its id.
    PushKey {
        public_key: String,
        key_id: String,
    },
    /// Reply to a `device_push` subscribe or unsubscribe: whether the device
    /// now has notifications on.
    PushSaved {
        subscribed: bool,
    },
    /// Reply to a `device_push` status request: `state` is `on`, `off`,
    /// `lapsed` (the push service ended the subscription or the key changed;
    /// turn notifications on again) or `unavailable` (notifications are off
    /// on this computer).
    PushStatus {
        state: String,
    },
    /// Reply to a device's test notification: `outcome` is `sent`,
    /// `no_subscription`, `off` (notifications are off on this computer),
    /// `too_soon` (with `retry_after_secs`), `gone` (the browser's
    /// subscription no longer exists and was removed), `not_allowed`, or
    /// `failed`.
    PushTested {
        outcome: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_secs: Option<u64>,
    },
    /// Reply to a `run_command` that ran.
    CommandResult {
        name: String,
        message: String,
    },
    /// A turn began on the session. [`CAPABILITY_RESUME`] clients only.
    TurnStarted,
    /// The state of the session at feed position `seq` of `epoch`, sent on
    /// attach (and after `resync_required`) when the client's cursor cannot be
    /// replayed. Live records follow with `seq` greater than this one.
    /// [`CAPABILITY_RESUME`] clients only.
    Snapshot {
        epoch: String,
        seq: u64,
        /// `running`, `idle`, or `unknown` (after a server-side loss of events,
        /// until the next turn starts or stops — never treat it as idle).
        turn: TurnState,
        /// Whether the session has work now: a running turn, or accepted input
        /// about to start. Read from the server's admission state when the
        /// snapshot is taken, so it can be true while `turn` is still `idle`.
        /// Never offer "start a turn" controls while it is true.
        busy: bool,
        /// Follow-ups waiting behind the running turn, read with `busy`.
        queued: usize,
        /// The latest plan, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<Vec<PlanStepWire>>,
        asks: Vec<AskDetail>,
        /// The current (or last) turn's assistant text, when known. Absent when
        /// it was lost; `turn_text_truncated` when only its tail is kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_text: Option<String>,
        #[serde(default)]
        turn_text_truncated: bool,
        /// The running turn's reasoning so far (its tail), when the model has
        /// produced any. Absent when the turn is not running or has none.
        /// Additive: a client that does not know it ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_reasoning: Option<String>,
        /// The session's stored transcript tail. It may not include the
        /// current turn.
        history: Vec<HistoryMessage>,
        #[serde(default)]
        history_truncated: bool,
        /// The session's name, when it has one (`/name`, `/rename`). A
        /// rename in the sharing terminal reaches devices as a new snapshot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// The connection (or the server) lost feed records it cannot replay. A
    /// `snapshot` follows for [`CAPABILITY_RESUME`] clients.
    ResyncRequired {
        epoch: String,
        seq: u64,
    },
    /// The server closed the session (reaped after inactivity, or the server
    /// is shutting down). Attach again by id to resume it.
    SessionClosed {
        reason: String,
    },
    /// The client fell behind and missed ask events. `asks` is the complete set
    /// of asks pending now: show exactly these, and drop any other ask still
    /// shown. Sent only to clients that declared [`CAPABILITY_ACKS`].
    AsksResync {
        asks: Vec<AskDetail>,
    },
    /// A command was refused; the connection stays open. Sent only to clients
    /// that declared [`CAPABILITY_ACKS`] (others receive [`ServerEvent::Error`]).
    Rejected {
        code: RejectCode,
        message: String,
    },
    /// A command could not be honored; the connection stays open.
    Error {
        message: String,
    },
    /// The agent is closing the connection.
    Closed,
    /// A tool has failed repeatedly; the agent is switching strategy.
    ToolStuck {
        name: String,
        count: u32,
    },
}

/// A pending permission ask with everything needed to render it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskDetail {
    pub ask_id: String,
    pub tool: String,
    pub detail: String,
    pub risk: String,
    pub expires_at_ms: u64,
}

/// One slash command a remote client may run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    /// `none`, `optional`, or `required`.
    pub args: String,
    /// The device scope the command needs (`control` for every command today).
    pub scope: String,
}

/// One session in a `sessions` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Hosted by this server right now.
    pub live: bool,
    pub message_count: usize,
    pub updated_unix: u64,
}

/// Whether a turn is running, as known to a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    Running,
    Idle,
    Unknown,
}

/// One stored transcript message in a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryMessage {
    /// `user`, `assistant`, `tool`, or `system`.
    pub role: String,
    pub text: String,
}

/// Why a command was rejected. A closed set: clients may match on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectCode {
    /// A turn is already running; cancel it, steer, or send a follow-up.
    Busy,
    /// `cancel` with no turn running.
    NoTurnRunning,
    /// The follow-up queue is full.
    QueueFull,
    /// No such permission ask.
    UnknownAsk,
    /// The ask was already answered, expired, or cancelled.
    AlreadyResolved,
    /// The reply arrived after the ask's deadline.
    Expired,
    /// A second `attach` on a bound connection.
    AlreadyAttached,
    /// The session has been closed (reaped after inactivity); attach again to
    /// resume it.
    SessionClosed,
    /// The record could not be parsed.
    Malformed,
    /// The record's protocol version is newer than this server supports.
    UnsupportedVersion,
    /// A retried request whose outcome the server cannot tell: issued to an
    /// earlier server instance, or older than it remembers. Nothing ran.
    OutcomeUnknown,
    /// A copy of this request is still being handled.
    InProgress,
    /// The request key was already used for a different command.
    IdReused,
    /// The session tracks the maximum number of client request streams.
    TooManyClients,
    /// `run_command` named a command that is not available here.
    UnknownCommand,
    /// `run_command` arguments do not fit the command.
    InvalidArguments,
    /// The device is not allowed to send this command.
    Forbidden,
    /// This server does not understand the command.
    UnsupportedCommand,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// One plan step on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStepWire {
    pub title: String,
    pub status: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_carrying_secrets_never_print_them() {
        let sentinel = "SENTINEL-secret-value";
        let commands = [
            ClientCommand::DeviceAttach {
                capability: WireSecret::new(sentinel),
                credential: WireSecret::new(sentinel),
                target: AttachTarget::OpenNew,
                capabilities: Vec::new(),
                since: None,
            },
            ClientCommand::PairExchange {
                capability: WireSecret::new(sentinel),
                pairing: WireSecret::new(sentinel),
            },
            ClientCommand::DeviceSessions {
                capability: WireSecret::new(sentinel),
                credential: WireSecret::new(sentinel),
            },
            ClientCommand::DevicePush {
                capability: WireSecret::new(sentinel),
                credential: WireSecret::new(sentinel),
                request: PushRequest::Subscribe {
                    endpoint: WireSecret::new(sentinel),
                    p256dh: WireSecret::new(sentinel),
                    auth: WireSecret::new(sentinel),
                    key_id: "k".to_string(),
                },
            },
        ];
        for command in &commands {
            assert!(!format!("{command:?}").contains(sentinel));
            let record = ClientRecord {
                v: RPC_PROTOCOL_VERSION,
                id: None,
                request: None,
                command: command.clone(),
            };
            assert!(!format!("{record:?}").contains(sentinel));
            // On the wire it is the plain secret, and it reads back intact.
            let line = serde_json::to_string(&record).unwrap();
            assert!(line.contains(sentinel));
            assert_eq!(serde_json::from_str::<ClientRecord>(&line).unwrap(), record);
        }
        for event in [
            ServerEvent::GatewayRegistered {
                capability: WireSecret::new(sentinel),
                workspace: None,
            },
            ServerEvent::PairingCode {
                code: WireSecret::new(sentinel),
                expires_in_secs: 300,
            },
            ServerEvent::DevicePaired {
                device_id: "d".to_string(),
                credential: WireSecret::new(sentinel),
                scope: Scope::Control,
            },
        ] {
            assert!(!format!("{event:?}").contains(sentinel));
            assert!(serde_json::to_string(&event).unwrap().contains(sentinel));
        }
    }

    #[test]
    fn client_records_roundtrip() {
        let records = vec![
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: Some("1".to_string()),
                command: ClientCommand::Hello,
            },
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: None,
                command: ClientCommand::Prompt {
                    text: "fix the bug".to_string(),
                    disposition: InputDisposition::Steer,
                },
            },
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: None,
                command: ClientCommand::PermissionReply {
                    ask_id: "ask-1".to_string(),
                    allow: true,
                },
            },
        ];
        for record in records {
            let line = serde_json::to_string(&record).unwrap();
            let back: ClientRecord = serde_json::from_str(&line).unwrap();
            assert_eq!(record, back);
        }
    }

    #[test]
    fn disposition_defaults_to_immediate() {
        let record: ClientRecord =
            serde_json::from_str(r#"{"v":1,"command":{"type":"prompt","text":"hi"}}"#).unwrap();
        assert_eq!(
            record.command,
            ClientCommand::Prompt {
                text: "hi".to_string(),
                disposition: InputDisposition::Immediate,
            }
        );
    }

    #[test]
    fn server_records_roundtrip() {
        let record = ServerRecord {
            seq: None,
            v: RPC_PROTOCOL_VERSION,
            id: None,
            event: ServerEvent::PermissionAsk {
                ask_id: "ask-1".to_string(),
                tool: "run_shell".to_string(),
                detail: "rm -rf build".to_string(),
                risk: "run a command".to_string(),
                expires_at_ms: 1_700_000_000_000,
            },
        };
        let line = serde_json::to_string(&record).unwrap();
        let back: ServerRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(record, back);
    }

    // --- attach handshake round-trips ---------------------------------------

    #[test]
    fn attach_commands_roundtrip_for_every_target() {
        let id = localpilot_core::SessionId::new();
        let records = vec![
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: Some("a1".to_string()),
                command: ClientCommand::Attach {
                    since: None,
                    target: AttachTarget::OpenNew,
                    capabilities: Vec::new(),
                },
            },
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: None,
                command: ClientCommand::Attach {
                    since: None,
                    target: AttachTarget::ResumeId { session_id: id },
                    capabilities: Vec::new(),
                },
            },
            ClientRecord {
                request: None,
                v: RPC_PROTOCOL_VERSION,
                id: None,
                command: ClientCommand::Attach {
                    since: None,
                    target: AttachTarget::ResumeName {
                        name: "nightly".to_string(),
                    },
                    capabilities: vec![CAPABILITY_ACKS.to_string()],
                },
            },
        ];
        for record in records {
            let line = serde_json::to_string(&record).unwrap();
            let back: ClientRecord = serde_json::from_str(&line).unwrap();
            assert_eq!(record, back);
        }
    }

    #[test]
    fn attach_target_uses_the_mode_internal_tag() {
        let id = localpilot_core::SessionId::new();
        let json = serde_json::to_value(ClientCommand::Attach {
            since: None,
            target: AttachTarget::ResumeId { session_id: id },
            capabilities: Vec::new(),
        })
        .unwrap();
        assert_eq!(json["type"], "attach");
        assert_eq!(json["target"]["mode"], "resume_id");
        assert_eq!(json["target"]["session_id"], id.to_string());
    }

    #[test]
    fn attached_event_roundtrips_with_server_version() {
        let record = ServerRecord {
            seq: None,
            v: RPC_PROTOCOL_VERSION,
            id: Some("a1".to_string()),
            event: ServerEvent::Attached {
                capabilities: Vec::new(),
                instance: String::new(),
                epoch: String::new(),
                session_id: localpilot_core::SessionId::new(),
                server_version: SERVER_VERSION.to_string(),
            },
        };
        let line = serde_json::to_string(&record).unwrap();
        assert!(
            line.contains(SERVER_VERSION),
            "a populated server_version is written to the wire"
        );
        let back: ServerRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(record, back);
    }

    // --- additive evolution: older-shaped payloads still deserialize --------

    #[test]
    fn attached_payload_without_server_version_still_deserializes() {
        // An older server that predates `server_version` emits an `attached`
        // event without it. It must still parse into the current type, with the
        // field defaulted — forward/backward compatibility without a second
        // version handshake.
        let id = localpilot_core::SessionId::new();
        let older = format!(r#"{{"v":1,"event":{{"type":"attached","session_id":"{id}"}}}}"#);
        let record: ServerRecord = serde_json::from_str(&older).unwrap();
        assert_eq!(
            record.event,
            ServerEvent::Attached {
                capabilities: Vec::new(),
                instance: String::new(),
                epoch: String::new(),
                session_id: id,
                server_version: String::new(),
            },
            "the missing field defaulted to empty instead of failing to parse"
        );
    }

    #[test]
    fn empty_server_version_is_omitted_from_the_wire() {
        // The skip-serializing half of the discipline: a default-valued field
        // does not bloat the wire, so it round-trips through the empty default.
        let event = ServerEvent::Attached {
            capabilities: Vec::new(),
            instance: String::new(),
            epoch: String::new(),
            session_id: localpilot_core::SessionId::new(),
            server_version: String::new(),
        };
        let line = serde_json::to_string(&event).unwrap();
        assert!(
            !line.contains("server_version"),
            "an empty server_version must be skipped: {line}"
        );
        let back: ServerEvent = serde_json::from_str(&line).unwrap();
        assert_eq!(event, back);
    }

    // --- compatibility: pre-attach records are unaffected -------------------

    #[test]
    fn pre_attach_records_are_unaffected_by_the_new_variants() {
        // A record using none of the new variants still decodes from its
        // historical shape and re-encodes without any attach-related key: the
        // additions are purely additive to the existing stdio/ACP vocabulary.
        let client: ClientRecord =
            serde_json::from_str(r#"{"v":1,"command":{"type":"prompt","text":"run the tests"}}"#)
                .unwrap();
        let encoded = serde_json::to_string(&client).unwrap();
        assert!(
            !encoded.contains("attach"),
            "unexpected attach key: {encoded}"
        );
        assert_eq!(
            serde_json::from_str::<ClientRecord>(&encoded).unwrap(),
            client,
            "re-decoding a pre-attach client record is stable"
        );

        // A server `hello` has no defaulted/skipped fields, so it stays
        // byte-for-byte identical across a decode/encode round-trip.
        let hello =
            r#"{"v":1,"event":{"type":"hello","protocol_version":1,"session_id":"s","model":"m"}}"#;
        let decoded: ServerRecord = serde_json::from_str(hello).unwrap();
        let re_encoded = serde_json::to_string(&decoded).unwrap();
        assert_eq!(
            re_encoded, hello,
            "pre-attach server record is byte-identical"
        );
        assert!(!re_encoded.contains("attached"));
    }
}
