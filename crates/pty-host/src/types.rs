//! The message types that cross the host boundary. Everything here is plain serialisable data:
//! today it crosses a function call, later a local socket.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::control::Controller;

/// Opaque, globally unique session identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub(crate) fn generate() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifies one attachment (one viewer) of a session.
pub type AttachmentId = u32;

/// A place in a session's output stream: how many items (batches of output, and resizes) it
/// holds up to there. 0 is before anything. Counted per session, from its start, in memory: it
/// means nothing for another session or after the host restarts.
pub type OutputSeq = u64;

/// What a numbered viewer is sent: see [`crate::PtyHost::attach_numbered`]. It begins with a
/// [`Numbered::Snapshot`], or a [`Numbered::Resumed`], then [`Numbered::Control`]; every
/// numbered item after that carries the next number, with no gaps.
///
/// `Control` and `Exited` carry no number. They change nothing on the screen, so a viewer that
/// resumes is not sent the ones it missed: it is sent who controls the session now, and whether
/// it has exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Numbered<'a> {
    /// First, once: the terminal exactly as it stood after item `seq`, at `size`.
    Snapshot {
        seq: OutputSeq,
        size: TermSize,
        bytes: &'a [u8],
    },
    /// First, once, instead of a snapshot: the viewer's screen already shows everything up to
    /// item `seq`, which left the terminal at `size`. The items after it follow, from `seq + 1`.
    Resumed { seq: OutputSeq, size: TermSize },
    /// A batch of the program's output, as it printed it.
    Output { seq: OutputSeq, bytes: &'a [u8] },
    /// The terminal was resized: output after this is drawn at `size`.
    Resized { seq: OutputSeq, size: TermSize },
    /// Who controls the session: once after the first item, then whenever it changes hands,
    /// including when a hold lapses.
    Control(Controller),
    /// The program has ended, and everything it printed has been sent. Nothing follows.
    Exited(ExitInfo),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
}

impl TermSize {
    pub const DEFAULT: Self = Self { cols: 80, rows: 24 };

    /// A PTY with a zero dimension misbehaves on every platform; clamp instead of failing.
    pub(crate) fn sanitized(self) -> Self {
        Self {
            cols: self.cols.max(2),
            rows: self.rows.max(1),
        }
    }
}

impl Default for TermSize {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Everything needed to start a process in a PTY. The program is executed directly with `args`
/// as its argv — never through a shell — so no quoting or escaping is involved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Working directory. `None` inherits the host's.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Environment variables to set, applied on top of the base environment.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Start from an empty environment instead of the host's, so `env` is the whole environment.
    #[serde(default)]
    pub clear_env: bool,
    #[serde(default)]
    pub size: TermSize,
    /// Opaque metadata the host stores and reports back in [`SessionInfo`], never interpreting
    /// it. Lets a client that reconnects — a reloaded webview, or the app attaching to the
    /// daemon after a restart — work out what each session belongs to.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// A first message to type into the program once it is up, for programs that will not take
    /// one on their command line. The host delivers it, so it still arrives if the client that
    /// asked for it goes away in the meantime.
    #[serde(default)]
    pub prompt: Option<PendingPrompt>,
}

/// Text to deliver to a program once it has finished starting up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PendingPrompt {
    pub text: String,
    /// How long the program must stay quiet, after printing something, to count as ready.
    pub quiet_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ExitInfo {
    pub code: u32,
    pub success: bool,
    /// Name of the terminating signal, where the platform reports one.
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum SessionState {
    Running,
    Exited { exit: ExitInfo },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: SessionId,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub pid: Option<u32>,
    pub size: TermSize,
    pub labels: BTreeMap<String, String>,
    pub state: SessionState,
    /// Whether the program has printed anything yet. With `idle_ms` this tells "still starting"
    /// from "started and now waiting", without anyone parsing what it printed.
    pub has_output: bool,
    /// Producing output right now (see [`HostEvent::Busy`] / [`HostEvent::Quiet`]).
    pub busy: bool,
    /// How long the current burst of output has lasted, in milliseconds (saturating); 0 while
    /// quiet. A busy indicator counts up from it instead of animating. A daemon older than the
    /// field sends none, which reads as a burst that has only just begun.
    #[serde(default)]
    pub busy_ms: u32,
    /// Milliseconds since the session last produced output (saturating). Drives "busy / waiting" indicators
    /// without anyone having to parse what the program printed.
    pub idle_ms: u32,
    /// The last stretch of work that ended, for whoever was not listening when
    /// [`HostEvent::Quiet`] said so. None before the first one, and from a daemon older than the
    /// field. Not in the window's types: it has no use for it.
    #[serde(default)]
    #[cfg_attr(feature = "specta", specta(skip))]
    pub last_work: Option<Work>,
}

/// A burst of output that is over, and lasted long enough to have been work
/// ([`crate::DEFAULT_WORK_AFTER`]): a repaint or an echoed key does not take its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    /// How long it lasted, as its [`HostEvent::Quiet`] said.
    pub busy_ms: u32,
    /// When that was said, in milliseconds since the Unix epoch. A time and not an age: a computer
    /// that slept has a longer night than a running clock counts.
    pub quiet_at: i64,
}

/// Host-wide notifications, delivered to the sink given to [`crate::PtyHost::new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum HostEvent {
    /// The session's process ended and all of its output has been delivered.
    Exited { id: SessionId, exit: ExitInfo },
    /// The session started producing output after being quiet.
    Busy { id: SessionId },
    /// The session has printed nothing for the host's quiet period: whatever runs in it is
    /// probably waiting for input. `busy_ms` is how long the burst of activity lasted, which
    /// lets a client tell an agent finishing minutes of work from the echo of a keystroke.
    Quiet { id: SessionId, busy_ms: u32 },
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("no such session: {0}")]
    UnknownSession(SessionId),
    #[error("session has exited: {0}")]
    SessionExited(SessionId),
    #[error("could not open a pseudo-terminal: {0}")]
    OpenPty(String),
    #[error("could not start `{program}`: {reason}")]
    Spawn { program: String, reason: String },
    /// The lease named is not the one in force: control changed hands, or it lapsed.
    #[error("control of session {0} has passed to someone else")]
    LeaseLost(SessionId),
    #[error("someone else controls session {id}")]
    ControlHeld {
        id: SessionId,
        by: crate::Controller,
    },
    /// Input skipped a number under its lease, so nothing more is written until the gap is
    /// filled or a new lease starts afresh.
    #[error("input to session {id} out of order: expected {expected}, got {got}")]
    InputOutOfOrder {
        id: SessionId,
        expected: u64,
        got: u64,
    },
    #[error("a lease holder's name must be 1 to 128 printable characters")]
    InvalidHolder,
    /// This host cannot hand out control or number its output: a daemon from before either
    /// existed.
    #[error("this terminal host cannot share control of its terminals")]
    ControlUnavailable,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, HostError>;
