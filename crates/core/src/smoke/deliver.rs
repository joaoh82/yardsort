//! **Send result to agent**: a run's report typed into an agent's terminal, by the workflow
//! driver's rule — never into a working agent, never over somebody else's control, and only
//! into a session still running. One that is not yet possible is kept in the store
//! ([`Store::keep_waiting`]), and whoever has the profile tries it again on every tick, which the
//! host's quiet and exit events wake.

use std::collections::HashSet;

use pty_host::{HostError, SessionId, SessionState, TerminalHost};

use crate::store::{Store, StoreResult};

/// A message on its way to an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// The smoke test run whose result it is, when it is one.
    pub run_id: Option<String>,
    /// The terminal it is for.
    pub session_id: String,
    pub text: String,
}

/// How one try at a delivery went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    Delivered,
    /// The agent was busy, or controlled from elsewhere: try again when it is quiet.
    NotYet,
    /// It will never go: the session ended, or could not be typed into.
    Gone(String),
}

/// Why nothing can be typed into the agent now, or None when it can.
fn held_up(host: &dyn TerminalHost, id: &SessionId) -> Option<Tried> {
    match host.info(id) {
        Ok(info) if !matches!(info.state, SessionState::Running) => Some(Tried::Gone(
            "The agent's terminal ended before it was quiet.".into(),
        )),
        Err(HostError::UnknownSession(_)) => {
            Some(Tried::Gone("The agent's terminal is gone.".into()))
        }
        // The daemon did not answer: that says nothing of the agent.
        Err(_) => Some(Tried::NotYet),
        Ok(info) => info.busy.then_some(Tried::NotYet),
    }
}

/// Try every waiting message, oldest first, and say how each that is over ended: `None` when it
/// was typed, or why it never will be.
///
/// A message leaves the store just before it is typed, so one that a crash cuts short is lost and
/// never typed twice.
pub fn deliver_waiting(
    host: &dyn TerminalHost,
    store: &Store,
) -> StoreResult<Vec<(Delivery, Option<String>)>> {
    let mut over = Vec::new();
    // The host marks an agent busy only once output comes back, so a second message moments after
    // the first would find it looking quiet still.
    let mut typed_to = HashSet::new();
    for (id, delivery) in store.waiting_messages()? {
        if typed_to.contains(&delivery.session_id)
            || held_up(host, &SessionId(delivery.session_id.clone())) == Some(Tried::NotYet)
            || !store.take_waiting(id)?
        {
            continue;
        }
        match try_deliver(host, &delivery) {
            Tried::NotYet => store.keep_waiting(&delivery)?,
            Tried::Delivered => {
                typed_to.insert(delivery.session_id.clone());
                over.push((delivery, None));
            }
            Tried::Gone(why) => over.push((delivery, Some(why))),
        }
    }
    Ok(over)
}

/// Type the message into the agent now, if it is quiet: the text as one paste, then Enter.
pub fn try_deliver(host: &dyn TerminalHost, delivery: &Delivery) -> Tried {
    let id = SessionId(delivery.session_id.clone());
    if let Some(why) = held_up(host, &id) {
        return why;
    }
    match host.type_unattended(&id, &delivery.text, true) {
        Ok(()) => {}
        Err(HostError::ControlHeld { .. }) => return Tried::NotYet,
        Err(error) => return Tried::Gone(format!("Could not type into the agent: {error}")),
    }
    std::thread::sleep(pty_host::SUBMIT_DELAY);
    match host.type_unattended(&id, "\r", false) {
        Ok(()) => Tried::Delivered,
        Err(error) => Tried::Gone(format!("Could not type into the agent: {error}")),
    }
}

// The tests drive real PTYs with `cat`, `sh` and `true`, so they are Unix-only. Gating the
// whole module keeps its imports and helpers from being dead code on Windows, where `-D
// warnings` would fail the build.
#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use pty_host::{LaunchPlan, PtyHost, TermSize};

    use super::*;

    fn host() -> PtyHost {
        PtyHost::new(Arc::new(|_| {})).with_quiet_after(Duration::from_millis(200))
    }

    fn plan(program: &str, args: &[&str]) -> LaunchPlan {
        LaunchPlan {
            program: program.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
            clear_env: false,
            size: TermSize { cols: 80, rows: 24 },
            labels: Default::default(),
            prompt: None,
        }
    }

    fn delivery(session_id: &str, text: &str) -> Delivery {
        Delivery {
            run_id: Some("r1".into()),
            session_id: session_id.into(),
            text: text.into(),
        }
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting until {what}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_quiet_session_gets_the_text_and_an_enter_a_busy_one_waits_an_ended_one_never() {
        let host = host();
        // `cat` echoes what it is given: what the agent would have received.
        let quiet = host.spawn(plan("cat", &[])).unwrap();
        let heard = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = Arc::clone(&heard);
        host.attach(
            &quiet.id,
            Box::new(move |bytes| {
                sink.lock().unwrap().extend_from_slice(bytes);
                true
            }),
        )
        .unwrap();
        until("the session is quiet", || {
            !host.info(&quiet.id).unwrap().busy
        });
        assert_eq!(
            try_deliver(&host, &delivery(&quiet.id.0, "failed  login  (1 of 2)")),
            Tried::Delivered
        );
        until("cat echoes the result", || {
            String::from_utf8_lossy(&heard.lock().unwrap()).contains("failed  login  (1 of 2)")
        });
        host.kill(&quiet.id).unwrap();

        // A session printing without pause is busy: the text waits rather than interrupts.
        let busy = host
            .spawn(plan("sh", &["-c", "while :; do echo working; done"]))
            .unwrap();
        until("the session is busy", || host.info(&busy.id).unwrap().busy);
        assert_eq!(
            try_deliver(&host, &delivery(&busy.id.0, "later")),
            Tried::NotYet
        );
        host.kill(&busy.id).unwrap();

        // One that ended will never read it.
        let ended = host.spawn(plan("true", &[])).unwrap();
        until("the session ends", || {
            !matches!(host.info(&ended.id).unwrap().state, SessionState::Running)
        });
        assert!(matches!(
            try_deliver(&host, &delivery(&ended.id.0, "never")),
            Tried::Gone(_)
        ));
        assert!(matches!(
            try_deliver(&host, &delivery("no-such-session", "never")),
            Tried::Gone(_)
        ));
    }

    /// The profile changes hands while an agent is busy: the message is in the store, and the next
    /// program to have it types it, once.
    #[test]
    #[cfg(unix)]
    fn a_waiting_message_is_typed_by_whoever_has_the_profile_next_and_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        let done = dir.path().join("done");
        let host = host();
        // It works without a pause until it is told that it is done, and then listens.
        let agent = host
            .spawn(plan(
                "sh",
                &[
                    "-c",
                    "while [ ! -e \"$0\" ]; do echo working; done; exec cat",
                    &done.to_string_lossy(),
                ],
            ))
            .unwrap();
        let heard = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = Arc::clone(&heard);
        host.attach(
            &agent.id,
            Box::new(move |bytes| {
                sink.lock().unwrap().extend_from_slice(bytes);
                true
            }),
        )
        .unwrap();
        until("it works", || host.info(&agent.id).unwrap().busy);
        {
            let before = Store::open(&path).unwrap();
            for text in ["first result", "second result"] {
                before.keep_waiting(&delivery(&agent.id.0, text)).unwrap();
            }
            before
                .keep_waiting(&delivery("no-such-session", "x"))
                .unwrap();
            let over = deliver_waiting(&host, &before).unwrap();
            assert_eq!(over.len(), 1, "only the one that is gone: {over:?}");
            assert_eq!(over[0].0.session_id, "no-such-session");
            assert!(over[0].1.is_some());
        }
        std::fs::write(&done, "").unwrap();
        let next = Store::open(&path).unwrap();
        until("it is quiet", || !host.info(&agent.id).unwrap().busy);
        let over = deliver_waiting(&host, &next).unwrap();
        assert_eq!(over.len(), 1, "one message a quiet: {over:?}");
        assert_eq!(over[0], (delivery(&agent.id.0, "first result"), None));
        until("both are typed", || {
            deliver_waiting(&host, &next).unwrap();
            next.waiting_messages().unwrap().is_empty()
        });
        let text = || String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
        until("the second is heard", || text().contains("second result"));
        // The terminal echoes what is typed, and `cat` prints it again: twice for each once.
        until("cat has said it too", || {
            text().matches("second result").count() == 2
        });
        assert_eq!(text().matches("first result").count(), 2, "{}", text());
        host.kill(&agent.id).unwrap();
    }
}
