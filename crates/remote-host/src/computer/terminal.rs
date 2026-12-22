//! One terminal on another computer, watched through that host's link, and typed into. See
//! docs/design/51-one-sign-in.md §6.
//!
//! **Watching takes nothing; typing takes control.** Attached, the terminal shows at the host's
//! size, whoever controls it. The first thing typed acquires a lease, from whoever has it, and is
//! then sent under it, with what was typed while the host answered. Typing there takes it back.
//!
//! **Half of what was typed never arrives.** When control is lost or refused while somebody types,
//! the rest of that stretch of typing is dropped: only typing after a pause ([`PAUSE`]) takes
//! control again. Two people who type at once then take turns, and neither gets the other's
//! terminal in the middle of a word.
//!
//! **Nothing is sent twice.** Input is numbered within the lease. When the link drops while input
//! is on its way, whether it arrived is not known, and the person is told so; what was waiting is
//! dropped. Control ends with the link, and is taken again by typing once it is back.
//!
//! **After a drop it resumes** from the last item drawn, on the next channel to the host; a host
//! that no longer has what came after, a gap, or a new epoch starts over from a snapshot, which
//! [`Seen::Reset`] announces so the view clears first.

use std::sync::Arc;
use std::time::{Duration, Instant};

use remote_client::channel::{AttachmentEnd, ChannelError, Control, ControlLoss, Watched};
use remote_client::Channel;
use remote_proto::{
    AttachStart, Controller, DeviceId, ErrorCode, ProgramExit, StreamPosition, TermSize,
    TerminalId, MAX_INPUT_BYTES,
};
use tokio::sync::{mpsc, watch};

use super::{lock, ComputerHome};
use crate::account::Failure;

/// How long to wait before attaching again after the host refused for a reason that may pass.
const RETRY: Duration = Duration::from_secs(2);
/// How long nobody types here before what is typed next counts as new typing, which takes control
/// again after it was lost or refused.
pub const PAUSE: Duration = Duration::from_secs(1);

/// What watching a terminal shows, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// Start over: clear the view, at this size; a snapshot follows.
    Reset { size: TermSize },
    /// The terminal's own bytes, for the renderer unchanged.
    Output(Vec<u8>),
    /// The terminal is this size from here on.
    Resized(TermSize),
    /// Who controls it now, by the host's word.
    Controller(Controller),
    /// The program ended; its last screen stays.
    Exited(ProgramExit),
    /// Control is this computer's now.
    Held,
    /// Control is not this computer's, or no longer: why, when the person should know.
    NotHeld(Option<String>),
    /// Not reached just now: why, in a few words. It is attached again when the host is back.
    Away(String),
    /// It cannot be watched any more: why. Nothing more comes.
    Gone(String),
}

enum Ask {
    Take,
    /// What was typed, and when: the host may take long enough to answer that the two differ.
    Input(String, Instant),
    Resize(TermSize),
}

/// One terminal watched. Once this and every [`Asker`] of it are dropped, control is handed back
/// and the terminal detached.
pub struct Watching {
    seen: mpsc::UnboundedReceiver<Seen>,
    asks: Asker,
}

impl Watching {
    /// What it shows next; `None` once it is gone.
    pub async fn next(&mut self) -> Option<Seen> {
        self.seen.recv().await
    }

    /// What asks things of it, to keep apart from what it shows.
    pub fn asker(&self) -> Asker {
        self.asks.clone()
    }
}

/// What the person here asks of a watched terminal.
#[derive(Clone)]
pub struct Asker {
    asks: mpsc::UnboundedSender<Ask>,
}

impl Asker {
    /// Ask for control: answered by [`Seen::Held`], or [`Seen::NotHeld`] with why not.
    pub fn take_control(&self) {
        let _ = self.asks.send(Ask::Take);
    }

    /// Type: takes control when this computer has not got it. In the order given, each once. Only
    /// what a person typed belongs here, never what a terminal answers by itself.
    pub fn input(&self, data: String) {
        let _ = self.asks.send(Ask::Input(data, Instant::now()));
    }

    /// Fit the terminal to this view, while control is held; dropped otherwise.
    pub fn resize(&self, size: TermSize) {
        let _ = self.asks.send(Ask::Resize(size));
    }
}

/// Watch `terminal` on `host`, through the link to it. Needs a Tokio runtime.
pub fn watch<H: ComputerHome>(
    home: &Arc<H>,
    host: &str,
    terminal: &str,
) -> std::result::Result<Watching, Failure> {
    let terminal = TerminalId::new(terminal.to_owned())
        .map_err(|_| Failure::new("remote_terminal", "No such terminal."))?;
    let me = super::device(home.as_ref());
    let open = {
        let known = lock(home.computer());
        known
            .links
            .iter()
            .find(|(id, _)| id.as_str() == host)
            .map(|(_, link)| link.channel.subscribe())
    };
    let Some(open) = open else {
        return Err(Failure::new(
            "remote_not_paired",
            "This computer is not let in to that one.",
        ));
    };
    let (shown, seen) = mpsc::unbounded_channel();
    let (asks, asked) = mpsc::unbounded_channel();
    tokio::spawn(follow(terminal, me, open, shown, asked));
    Ok(Watching {
        seen,
        asks: Asker { asks },
    })
}

struct Follower {
    terminal: TerminalId,
    me: Option<DeviceId>,
    shown: mpsc::UnboundedSender<Seen>,
    controller: Controller,
    control: Option<Control>,
    /// The host has said in the stream that control is this computer's. Until it has, who else it
    /// names had control before the lease, and is no loss of it.
    named: bool,
    typing: Typing,
}

/// The stretch of typing under way here, to tell the rest of one from new typing.
#[derive(Default)]
struct Typing {
    last: Option<Instant>,
    /// Control was lost or refused since typing began: the rest of it goes nowhere.
    cut: bool,
}

impl Typing {
    /// Something was typed at `at`. Whether it may take control: not as the rest of what was cut.
    fn typed(&mut self, at: Instant) -> bool {
        let new = self
            .last
            .is_none_or(|last| at.saturating_duration_since(last) >= PAUSE);
        self.last = Some(at);
        if new {
            self.cut = false;
        }
        !self.cut
    }

    fn cut(&mut self) {
        self.cut = true;
    }
}

impl Follower {
    fn show(&self, seen: Seen) -> bool {
        self.shown.send(seen).is_ok()
    }

    /// Control is no longer this computer's: nothing waiting goes anywhere.
    fn lose(&mut self, why: Option<String>) {
        if self.control.take().is_some() {
            self.typing.cut();
            self.show(Seen::NotHeld(why));
        }
    }

    /// Ask the host for control, and say how it went. Whether this computer has it.
    async fn acquire(&mut self, channel: &Channel, take_over: bool) -> bool {
        match channel.acquire(self.terminal.clone(), take_over).await {
            Ok(control) => {
                self.control = Some(control);
                self.named = self.me.is_none() || self.names_me();
                self.show(Seen::Held);
                true
            }
            Err(error) => {
                self.typing.cut();
                let why = self.refusal(&error);
                self.show(Seen::NotHeld(Some(why)));
                false
            }
        }
    }

    /// Asked for while that computer is not reached: nothing can be done with it.
    fn unreached(&mut self, ask: &Ask) {
        match ask {
            Ask::Take => {
                self.show(Seen::NotHeld(Some(
                    "That computer is not reached just now.".to_owned(),
                )));
            }
            // The view says it is away. What follows in one go stays unsent once it is back.
            Ask::Input(_, at) => {
                self.typing.typed(*at);
                self.typing.cut();
            }
            Ask::Resize(_) => {}
        }
    }

    fn names_me(&self) -> bool {
        matches!(&self.controller, Controller::Device { device, .. } if Some(device) == self.me.as_ref())
    }

    fn held_by_another(&self) -> bool {
        matches!(&self.controller, Controller::Device { device, .. } if Some(device) != self.me.as_ref())
    }

    /// Why control went, by who has it now. Said of the past: it stays in view after they leave.
    fn took_it(&self) -> String {
        match &self.controller {
            Controller::Local => {
                "The person at that computer took over. Type to take it back.".to_owned()
            }
            Controller::Device { device, name } if Some(device) != self.me.as_ref() => {
                format!(
                    "{} took over here. Type to take it back.",
                    device_name(name)
                )
            }
            _ => "This computer no longer has control. Type to take it back.".to_owned(),
        }
    }

    fn refusal(&self, error: &ChannelError) -> String {
        match error.code() {
            Some(ErrorCode::ControlConflict) => match self.controller {
                Controller::Local => {
                    "Somebody is typing at that computer. Type again once they stop.".to_owned()
                }
                _ => "Another device has control of this terminal.".to_owned(),
            },
            Some(ErrorCode::Forbidden) => {
                "That computer lets this one watch, but not type.".to_owned()
            }
            _ if matches!(error, ChannelError::Closed(_)) => {
                "The connection dropped before that computer answered.".to_owned()
            }
            _ => error.to_string(),
        }
    }
}

fn device_name(name: &str) -> &str {
    if name.is_empty() {
        "Another device"
    } else {
        name
    }
}

/// How one attachment ended, for what comes next.
enum Next {
    /// Attach again, resuming after this when the host still can.
    Again(Option<StreamPosition>),
    /// The person closed it here.
    Stop,
}

async fn follow(
    terminal: TerminalId,
    me: Option<DeviceId>,
    mut open: watch::Receiver<Option<Arc<Channel>>>,
    shown: mpsc::UnboundedSender<Seen>,
    mut asked: mpsc::UnboundedReceiver<Ask>,
) {
    let mut f = Follower {
        terminal,
        me,
        shown,
        controller: Controller::Nobody,
        control: None,
        named: false,
        typing: Typing::default(),
    };
    let mut drawn: Option<StreamPosition> = None;
    loop {
        // The next channel to the host; none while it is away, and none ever once unpaired.
        let channel = loop {
            let current = open.borrow_and_update().clone();
            match current {
                Some(channel) if channel.is_open() => break channel,
                _ => {}
            }
            // Asked for meanwhile: nothing can be done with it yet.
            while let Ok(ask) = asked.try_recv() {
                f.unreached(&ask);
            }
            tokio::select! {
                changed = open.changed() => if changed.is_err() {
                    f.show(Seen::Gone("This computer is no longer let in to that one.".to_owned()));
                    return;
                },
                ask = asked.recv() => match ask {
                    None => return,
                    Some(ask) => f.unreached(&ask),
                },
            }
        };
        let mut attachment = match channel.attach(f.terminal.clone(), drawn).await {
            Ok(attachment) => attachment,
            Err(error) => match error.code() {
                Some(ErrorCode::NotFound) => {
                    f.show(Seen::Gone(
                        "That terminal is no longer on that computer.".to_owned(),
                    ));
                    return;
                }
                Some(ErrorCode::Forbidden) => {
                    f.show(Seen::Gone(
                        "That computer does not let this one watch its terminals.".to_owned(),
                    ));
                    return;
                }
                _ => {
                    f.show(Seen::Away(error.to_string()));
                    if !matches!(error, ChannelError::Closed(_)) {
                        tokio::time::sleep(RETRY).await;
                    }
                    continue;
                }
            },
        };
        let attached = attachment.attached().clone();
        if attached.start == AttachStart::Snapshot {
            f.show(Seen::Reset {
                size: attached.size,
            });
        } else {
            f.show(Seen::Resized(attached.size));
        }
        f.controller = attached.controller.clone();
        f.show(Seen::Controller(attached.controller));

        let next = 'attached: loop {
            let lost = async {
                match f.control.as_ref() {
                    Some(control) => control.lost().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                item = attachment.next() => match item {
                    Some(Watched::Output { bytes, .. }) => {
                        if !f.show(Seen::Output(bytes)) {
                            break 'attached Next::Stop;
                        }
                    }
                    Some(Watched::Resized { size, .. }) => {
                        f.show(Seen::Resized(size));
                    }
                    Some(Watched::Control(controller)) => {
                        let told = controller != f.controller;
                        f.controller = controller.clone();
                        f.show(Seen::Controller(controller));
                        f.named |= f.names_me();
                        // Nobody is not a loss by itself: a lapse is found at the next renewal.
                        if told && f.named && f.control.is_some()
                            && (f.controller == Controller::Local || f.held_by_another())
                        {
                            let why = f.took_it();
                            f.lose(Some(why));
                        }
                    }
                    Some(Watched::Exited(exit)) => {
                        f.lose(None);
                        f.show(Seen::Exited(exit));
                    }
                    Some(Watched::Ended(end)) => {
                        break 'attached match end {
                            // Fell behind, or out of order: from a snapshot.
                            AttachmentEnd::Detached(_) | AttachmentEnd::Gap { .. } => Next::Again(None),
                            AttachmentEnd::DetachedHere => Next::Stop,
                            AttachmentEnd::Closed(_) => {
                                f.lose(Some("The connection dropped while you were typing here. Type again once it is back.".to_owned()));
                                f.show(Seen::Away("The connection dropped.".to_owned()));
                                Next::Again(attachment.drawn())
                            }
                        };
                    }
                    None => break 'attached Next::Again(attachment.drawn()),
                },
                why = lost => {
                    let why = match why {
                        ControlLoss::Released => None,
                        ControlLoss::Lost(_) => Some(f.took_it()),
                        ControlLoss::Closed(_) => Some("The connection dropped while you were typing here. Type again once it is back.".to_owned()),
                    };
                    f.lose(why);
                }
                ask = asked.recv() => match ask {
                    None => break 'attached Next::Stop,
                    Some(Ask::Take) => {
                        if f.control.is_some() {
                            f.show(Seen::Held);
                            continue;
                        }
                        let take_over = f.held_by_another();
                        f.acquire(&channel, take_over).await;
                    }
                    Some(Ask::Input(data, at)) => {
                        let may_take = f.typing.typed(at);
                        if f.control.is_none() && !(may_take && f.acquire(&channel, true).await) {
                            continue;
                        }
                        let Some(control) = f.control.as_ref() else { continue };
                        let mut failed = None;
                        for piece in pieces(&data) {
                            if let Err(error) = control.input(piece, false).await {
                                failed = Some(error);
                                break;
                            }
                        }
                        if let Some(error) = failed {
                            let why = match &error {
                                ChannelError::Closed(_) => "The connection dropped while typing: what was typed last may not have arrived.".to_owned(),
                                _ if error.code() == Some(ErrorCode::LeaseLost) => f.took_it(),
                                _ => error.to_string(),
                            };
                            f.lose(Some(why));
                        }
                    }
                    Some(Ask::Resize(size)) => {
                        if let Some(control) = f.control.as_ref() {
                            let _ = control.resize(size).await;
                        }
                    }
                },
            }
        };
        match next {
            Next::Stop => {
                if let Some(control) = f.control.take() {
                    let _ = control.release().await;
                }
                let _ = attachment.detach().await;
                return;
            }
            // Control is the channel's, not the attachment's: it outlives a new snapshot.
            Next::Again(position) => drawn = position,
        }
    }
}

/// `data` in pieces the host takes, each whole characters.
fn pieces(data: &str) -> impl Iterator<Item = &str> {
    let mut rest = data;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = rest.len().min(MAX_INPUT_BYTES);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, after) = rest.split_at(end);
        rest = after;
        Some(piece)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_of_what_was_cut_takes_nothing_until_a_pause() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut typing = Typing::default();
        assert!(typing.typed(at(0)));
        assert!(typing.typed(at(200)));
        // Somebody there took it in the middle of a word.
        typing.cut();
        assert!(!typing.typed(at(400)));
        assert!(!typing.typed(at(1_300)), "still the same go");
        assert!(typing.typed(at(2_300)), "a pause begins a new one");
        assert!(typing.typed(at(2_400)));
        // Lost while nobody typed here: the next thing typed is new already.
        typing.cut();
        assert!(typing.typed(at(9_000)));
    }

    #[test]
    fn a_long_paste_goes_in_pieces_of_whole_characters() {
        let text = "é".repeat(MAX_INPUT_BYTES);
        let sent: Vec<&str> = pieces(&text).collect();
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|p| p.len() <= MAX_INPUT_BYTES));
        assert_eq!(sent.concat(), text);
        assert_eq!(pieces("").count(), 0);
    }
}
