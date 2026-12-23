//! The host's outbound connector: this computer's link to its server's relay, and the devices
//! that come through it.
//!
//! [`Connector::start`] keeps one link open for as long as Remote is on: it asks for a host
//! ticket, opens the relay, and serves each device the relay connects as a channel of its own
//! ([`yardsort_core::remote::serve::Visitor`]). When the link fails — the network, the relay, a
//! server restart — it closes every channel and connects again, waiting longer each time up to
//! [`MAX_BACKOFF`].
//!
//! **A dead link says nothing.** A computer that slept, changed network or lost a router on the
//! way has a socket that looks open and carries nothing, and nobody tells it. So a link that has
//! been quiet for longer than the relay's pings allow ([`Timing::quiet`]) is asked whether it is
//! there, and so is every link after a sleep ([`slept`]); one that does not answer within
//! [`Timing::answer`] is given up, and a new one opened. Until then every device is told this
//! computer is offline, while it is not.
//!
//! **The terminals outlive all of it.** They belong to the daemon. Closing a channel detaches
//! what its device watched and releases what it controlled; nothing else changes, and the person
//! here can type on as before. Nothing a device typed is ever sent again after a reconnect.
//!
//! **Nothing waits on a slow device.** Each channel's output is bounded
//! ([`remote_proto::MAX_QUEUED_OUTPUT`]): past it, the stream is detached and the device told to
//! attach again. Activity a device follows goes only while less than [`ACTIVITY_WAITING`] waits
//! for it, and the rest at a later look. Each channel's requests are answered on a thread of its
//! own, in order, so a device's slow request holds up only that device. The same thread looks
//! for new activity about every [`POLL_EVERY`], while its device follows some.
//!
//! **The relay's notices** come on the link's own channel ([`NOTICE_CHANNEL`]) and go to
//! [`Serving::told`]: a device asking to pair, so the person here hears of it at once.
//!
//! **Grants are checked here too.** A channel opens only when this host's record has the grant
//! the relay names, every request looks it up again, and every [`RECHECK_EVERY`] — or at once,
//! with [`Connector::recheck`] — a channel whose grant is gone here is closed.

pub mod account;
pub mod computer;
pub mod delete;
pub mod export;
pub mod keeper;
pub mod log;
pub mod sync;
pub mod windowless;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use remote_client::{Client, ClientError, Incoming, RelayLink};
use remote_proto::account::Secret;
use remote_proto::relay::{
    CloseReason, HostNotice, LinkFrame, TicketRequest, NOTICE_CHANNEL, PING_EVERY_MS,
};
use remote_proto::{ErrorCode, HostId, MAX_QUEUED_OUTPUT};
use tokio::sync::{mpsc as tokio_mpsc, Notify};
use yardsort_core::remote::serve::{Context, Outbound, Visitor, ACTIVITY_WAITING, POLL_EVERY};

/// How often every channel's grant is checked against this host's record.
pub const RECHECK_EVERY: Duration = Duration::from_secs(5);
/// The longest wait between attempts to connect. While it waits, this computer is offline to every
/// device, so it is short.
pub const MAX_BACKOFF: Duration = Duration::from_secs(15);
/// The first wait after a link fails.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// A link that lasted this long was a good one: the next failure starts the waits over.
const STEADY: Duration = Duration::from_secs(60);
/// How much further than the time this process ran the clock on the wall has to go, between two
/// looks, to say the computer slept.
const ASLEEP: Duration = Duration::from_secs(10);
/// How long a new link waits for what the last one's channels were still doing.
const LETTING_GO: Duration = Duration::from_secs(2);

/// How a link is watched. The defaults are what every host uses; a test uses shorter ones.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How often the link and its channels are looked at.
    pub look: Duration,
    /// How long the relay may say nothing before it is asked whether it is there.
    pub quiet: Duration,
    /// How long it has to answer that.
    pub answer: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            look: RECHECK_EVERY,
            // One ping missed, and some slack.
            quiet: Duration::from_millis(PING_EVERY_MS + 5_000),
            answer: Duration::from_secs(10),
        }
    }
}

/// Why an access credential could not be had.
#[derive(Debug, Clone)]
pub enum AccessError {
    /// Signed out, or the host is no longer registered: trying again will not help.
    SignedOut(String),
    /// Anything else, such as the network: try again later.
    Unavailable(String),
}

pub type AccessFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(Client, Secret), AccessError>> + Send + 'a>>;

/// The host's credentials, as the app or a headless host keeps them.
pub trait Access: Send + Sync + 'static {
    /// The server's client and an access credential good for at least a minute.
    fn access(&self) -> AccessFuture<'_>;
}

/// This host's records and terminals, as a channel needs them.
pub trait Serving: Send + Sync + 'static {
    /// Run `f` with what a channel answers from. Blocking: called on a channel's own thread.
    fn with(&self, f: &mut dyn FnMut(&Context<'_>));

    /// The link is up, at first or again: what the relay would have told this host while it was
    /// down was not. Called on the link's own task, so it must not block.
    fn linked(&self) {}

    /// The relay told this host something: a hint to ask the server again, such as a device
    /// asking to pair. Called on the link's own task, so it must not block. A notice this build
    /// does not know never arrives here.
    fn told(&self, notice: HostNotice) {
        let _ = notice;
    }
}

/// Where the link stands, for the person here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected {
        devices: usize,
    },
    /// Not connected; trying again in `retry_in`.
    Waiting {
        why: String,
        retry_in: Duration,
    },
    /// Stopped for good: signed out, or the host was removed.
    Stopped {
        why: String,
    },
}

/// The running connector. Dropping it stops it.
pub struct Connector {
    status: Arc<Mutex<Status>>,
    recheck: Arc<Notify>,
    stop: Arc<Notify>,
    task: Option<tokio::task::JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connector {
    /// Start keeping `host`'s link, on the current Tokio runtime.
    pub fn start(host: HostId, access: Arc<dyn Access>, serving: Arc<dyn Serving>) -> Self {
        Self::with_timing(host, access, serving, Timing::default())
    }

    /// [`start`](Self::start), watching the link by `timing`.
    pub fn with_timing(
        host: HostId,
        access: Arc<dyn Access>,
        serving: Arc<dyn Serving>,
        timing: Timing,
    ) -> Self {
        let status = Arc::new(Mutex::new(Status::Connecting));
        let recheck = Arc::new(Notify::new());
        let stop = Arc::new(Notify::new());
        let task = tokio::spawn(keep(
            host,
            access,
            serving,
            Arc::clone(&status),
            Arc::clone(&recheck),
            Arc::clone(&stop),
            timing,
        ));
        Self {
            status,
            recheck,
            stop,
            task: Some(task),
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Check every channel's grant now: one was just revoked here.
    pub fn recheck(&self) {
        self.recheck.notify_one();
    }

    /// Close the link and every channel, and stop.
    pub async fn stop(mut self) {
        self.stop.notify_one();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for Connector {
    fn drop(&mut self) {
        self.stop.notify_one();
    }
}

async fn keep(
    host: HostId,
    access: Arc<dyn Access>,
    serving: Arc<dyn Serving>,
    status: Arc<Mutex<Status>>,
    recheck: Arc<Notify>,
    stop: Arc<Notify>,
    timing: Timing,
) {
    let set = |s: Status| *lock(&status) = s;
    let mut backoff = FIRST_BACKOFF;
    log::note(&format!("remote: connecting to the relay as host {host}"));
    loop {
        set(Status::Connecting);
        let opened = tokio::select! {
            opened = open(&host, access.as_ref()) => opened,
            () = stop.notified() => return,
        };
        let why = match opened {
            Ok(link) => {
                log::note("remote: connected to the relay");
                let since = Instant::now();
                let Some(reason) = serve(link, &serving, &status, &recheck, &stop, timing).await
                else {
                    return;
                };
                if since.elapsed() >= STEADY {
                    backoff = FIRST_BACKOFF;
                }
                format!("The relay closed the link: {reason}.")
            }
            Err(AccessError::SignedOut(why)) => {
                log::note(&format!("remote: not connecting to the relay again: {why}"));
                set(Status::Stopped { why });
                return;
            }
            Err(AccessError::Unavailable(why)) => why,
        };
        // Said only for a moment in Settings: kept here, for a link that drops now and then.
        log::note(&format!(
            "remote: not connected to the relay, trying again in {} s: {why}",
            backoff.as_secs()
        ));
        set(Status::Waiting {
            why,
            retry_in: backoff,
        });
        tokio::select! {
            () = tokio::time::sleep(backoff) => {}
            () = stop.notified() => return,
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

async fn open(host: &HostId, access: &dyn Access) -> Result<RelayLink, AccessError> {
    let (client, secret) = access.access().await?;
    let request = TicketRequest::Host {
        host: host.clone(),
        protocol: Some(remote_proto::ProtocolVersion::CURRENT),
    };
    client
        .open_relay(&secret, &request)
        .await
        .map_err(|error| match error.code() {
            Some(ErrorCode::NotFound | ErrorCode::Forbidden) => {
                AccessError::SignedOut(NO_LONGER_A_HOST.into())
            }
            _ => error.into(),
        })
}

/// The server refused this computer's credential. Its own words are for any client ("Sign in
/// again."); these say what it means for a host.
const SIGNED_OUT: &str = "This computer was signed out at the server.";
/// The server has no such host for this computer's account.
const NO_LONGER_A_HOST: &str = "This computer is no longer a host at the server.";
/// The server refused it because the account itself was deleted.
pub(crate) const ACCOUNT_DELETED: &str =
    "This computer's account was deleted at the server. Everything on this computer is still here.";

impl From<ClientError> for AccessError {
    fn from(error: ClientError) -> Self {
        match error.code() {
            _ if error.account_deleted() => Self::SignedOut(ACCOUNT_DELETED.into()),
            Some(ErrorCode::Unauthenticated) => Self::SignedOut(SIGNED_OUT.into()),
            _ => Self::Unavailable(error.to_string()),
        }
    }
}

/// Whether the computer slept while this process ran for `ran` and the clock on the wall went on
/// by `passed`: a process does not run in a sleep. Where its own clock counts a sleep too, as on
/// Windows, the link's silence says it instead. A clock that was only set asks a needless
/// question of the link, no more.
fn slept(passed: Duration, ran: Duration) -> bool {
    passed > ran + ASLEEP
}

/// Something to write on the link.
enum Out {
    /// A frame, and the channel output it counts against.
    Frame {
        frame: Vec<u8>,
        counted: Option<(Arc<AtomicUsize>, usize)>,
    },
    /// Ask the relay whether it is there.
    Ping,
}

/// A channel's way to the link.
struct ChannelOut {
    channel: u32,
    link: tokio_mpsc::UnboundedSender<Out>,
    queued: Arc<AtomicUsize>,
}

impl Outbound for ChannelOut {
    fn text(&self, text: String) {
        let frame = LinkFrame::Text(self.channel, text.as_bytes()).encode();
        let _ = self.link.send(Out::Frame {
            frame,
            counted: None,
        });
    }

    fn output(&self, frame: Vec<u8>) -> bool {
        let size = frame.len();
        if self.queued.load(Ordering::SeqCst) + size > MAX_QUEUED_OUTPUT {
            return false;
        }
        let frame = LinkFrame::Binary(self.channel, &frame).encode();
        self.counted(frame, size)
    }

    fn activity(&self, text: String) -> bool {
        if self.queued.load(Ordering::SeqCst) > ACTIVITY_WAITING {
            return false;
        }
        let frame = LinkFrame::Text(self.channel, text.as_bytes()).encode();
        self.counted(frame, text.len())
    }
}

impl ChannelOut {
    /// Queue a frame, counting `size` as waiting for the device until it is written.
    fn counted(&self, frame: Vec<u8>, size: usize) -> bool {
        self.queued.fetch_add(size, Ordering::SeqCst);
        self.link
            .send(Out::Frame {
                frame,
                counted: Some((Arc::clone(&self.queued), size)),
            })
            .is_ok()
    }
}

/// What a channel's thread is handed.
enum Inbox {
    Text(String),
    Recheck,
}

/// Serve one link until it closes (`Some(why)`) or the connector stops (`None`).
async fn serve(
    link: RelayLink,
    serving: &Arc<dyn Serving>,
    status: &Mutex<Status>,
    recheck: &Notify,
    stop: &Notify,
    timing: Timing,
) -> Option<String> {
    let RelayLink {
        mut reader,
        mut writer,
        ..
    } = link;
    let (to_link, mut outgoing) = tokio_mpsc::unbounded_channel::<Out>();
    let writing = tokio::spawn(async move {
        while let Some(out) = outgoing.recv().await {
            let sent = match out {
                Out::Ping => writer.ping().await,
                Out::Frame { frame, counted } => {
                    let sent = writer.binary(frame).await;
                    if let Some((queued, size)) = counted {
                        queued.fetch_sub(size, Ordering::SeqCst);
                    }
                    sent
                }
            };
            if sent.is_err() {
                break;
            }
        }
        writer.close().await;
    });

    let mut channels: HashMap<u32, mpsc::Sender<Inbox>> = HashMap::new();
    let mut threads = Vec::new();
    let mut round = tokio::time::interval(timing.look);
    let mut looked = (SystemTime::now(), Instant::now());
    let connected = |n: usize| *lock(status) = Status::Connected { devices: n };
    connected(0);
    serving.linked();
    let ended = loop {
        tokio::select! {
            incoming = reader.next() => {
                let bytes = match incoming {
                    Ok(Incoming::Binary(bytes)) => bytes,
                    Ok(Incoming::Text(_)) => break Some(CloseReason::Invalid.text().to_owned()),
                    Err(reason) => break Some(reader.describe(reason)),
                };
                let Ok(frame) = LinkFrame::decode(&bytes) else {
                    break Some(CloseReason::Invalid.text().to_owned());
                };
                match frame {
                    LinkFrame::Open(channel, open) => {
                        let (inbox, messages) = mpsc::channel();
                        channels.insert(channel, inbox);
                        let out = ChannelOut {
                            channel,
                            link: to_link.clone(),
                            queued: Arc::new(AtomicUsize::new(0)),
                        };
                        let serving = Arc::clone(serving);
                        let to_link = to_link.clone();
                        threads.push(std::thread::Builder::new()
                            .name(format!("remote-channel-{channel}"))
                            .spawn(move || visit(channel, open, out, messages, serving, to_link))
                            .expect("a thread for a channel"));
                    }
                    LinkFrame::Close(channel, _) => {
                        channels.remove(&channel);
                    }
                    LinkFrame::Text(NOTICE_CHANNEL, text) => {
                        match serde_json::from_slice::<HostNotice>(text) {
                            Ok(HostNotice::Unknown) | Err(_) => {}
                            Ok(notice) => serving.told(notice),
                        }
                    }
                    LinkFrame::Text(channel, text) => {
                        let text = String::from_utf8_lossy(text).into_owned();
                        if let Some(inbox) = channels.get(&channel) {
                            if inbox.send(Inbox::Text(text)).is_err() {
                                channels.remove(&channel);
                            }
                        }
                    }
                    // Nothing a device sends is binary; the relay does not pass it on.
                    LinkFrame::Binary(..) => {}
                }
                connected(channels.len());
            }
            _ = round.tick() => {
                channels.retain(|_, inbox| inbox.send(Inbox::Recheck).is_ok());
                connected(channels.len());
                let since = std::mem::replace(&mut looked, (SystemTime::now(), Instant::now()));
                let passed = looked.0.duration_since(since.0).unwrap_or_default();
                let slept = slept(passed, looked.1 - since.1);
                if slept {
                    log::note("remote: this computer slept, checking the link to the relay");
                }
                if slept || reader.quiet_for() >= timing.quiet {
                    let _ = to_link.send(Out::Ping);
                    reader.expect_within(timing.answer);
                }
            }
            () = recheck.notified() => {
                channels.retain(|_, inbox| inbox.send(Inbox::Recheck).is_ok());
            }
            () = stop.notified() => break None,
        }
    };
    // Every channel closes, letting go of what it watched and controlled, before this returns: a
    // reconnect starts with nothing held. One still at something long, such as a clone, lets go
    // when that is done: waiting for it would leave this computer offline to every other device.
    drop(channels);
    drop(to_link);
    let closing = tokio::task::spawn_blocking(move || {
        for thread in threads {
            let _ = thread.join();
        }
    });
    if ended.is_some() {
        let _ = tokio::time::timeout(LETTING_GO, closing).await;
    } else {
        let _ = closing.await;
    }
    writing.abort();
    ended
}

/// One channel, on its own thread: open it, answer it in order, close it.
fn visit(
    channel: u32,
    open: remote_proto::relay::ChannelOpen,
    out: ChannelOut,
    messages: mpsc::Receiver<Inbox>,
    serving: Arc<dyn Serving>,
    to_link: tokio_mpsc::UnboundedSender<Out>,
) {
    let close = |reason: CloseReason| {
        let _ = to_link.send(Out::Frame {
            frame: LinkFrame::Close(channel, reason).encode(),
            counted: None,
        });
    };
    let mut opened = None;
    serving.with(&mut |context| {
        opened = Some(
            Visitor::open(
                context.store,
                open.device.clone(),
                open.grant.clone(),
                Arc::new(ChannelOut {
                    channel: out.channel,
                    link: out.link.clone(),
                    queued: Arc::clone(&out.queued),
                }),
            )
            .map(|mut visitor| {
                visitor.set_kind(context.store, open.kind);
                visitor
            }),
        );
    });
    let visitor = match opened {
        Some(Ok(visitor)) => visitor,
        Some(Err(reason)) => return close(reason),
        None => return close(CloseReason::Gone),
    };
    // While the device follows activity, look for more at least this often, however busy the
    // channel is otherwise.
    let mut next_poll = Instant::now() + POLL_EVERY;
    loop {
        let message = if visitor.following() {
            match messages.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match messages.recv() {
                Ok(message) => Some(message),
                Err(mpsc::RecvError) => break,
            }
        };
        let poll = Instant::now() >= next_poll;
        if poll {
            next_poll = Instant::now() + POLL_EVERY;
        }
        let mut outcome = Ok(());
        serving.with(&mut |context| {
            outcome = match &message {
                Some(Inbox::Text(text)) => visitor.handle(context, text),
                Some(Inbox::Recheck) if !visitor.allowed(context.store) => {
                    Err(CloseReason::Revoked)
                }
                Some(Inbox::Recheck) | None => Ok(()),
            };
            if outcome.is_ok() && poll {
                visitor.poll(context);
            }
        });
        if let Err(reason) = outcome {
            close(reason);
            break;
        }
    }
    serving.with(&mut |context| visitor.close(context.terminals));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_ran_on_without_this_process_says_the_computer_slept() {
        let look = RECHECK_EVERY;
        assert!(!slept(look, look), "an ordinary look");
        assert!(
            !slept(look + Duration::from_secs(2), look),
            "a busy machine"
        );
        assert!(slept(Duration::from_secs(7 * 3600), look), "a night");
        // The clock was set back, or counts the sleep itself: the link's silence says it.
        assert!(!slept(Duration::ZERO, look));
        let night = Duration::from_secs(7 * 3600);
        assert!(!slept(night, night));
    }
}
