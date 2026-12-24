//! Closing the window when agents are still working.
//!
//! Before the daemon this needed no thought: quitting killed everything, because everything was
//! a child of the app. Now closing the window is a disconnect and the agents carry on — which is
//! the point, but it is also exactly the kind of thing a person should not discover by accident.
//! So a quit with work in flight asks first, and names what is at stake.

use std::sync::atomic::{AtomicBool, Ordering};

use pty_host::{SessionInfo, SessionState};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::error::IpcResult;
use crate::state::{blocking, AppState};
use crate::terminal::HARNESS_LABEL;

/// Asks the webview to put the question to the user. It answers with [`app_quit`].
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitRequested {
    /// The harness sessions still running, as ids the frontend can match to its tabs.
    pub agents: Vec<String>,
    /// The account's other devices go on reaching this computer once the window is closed.
    pub stays_reachable: bool,
    /// Workflow runs and smoke tests under way.
    pub runs: u32,
    /// They are carried on once the window is closed.
    pub runs_go_on: bool,
}

/// Whether the question has already been asked. A second attempt to close — the user clicking
/// the X again because nothing appeared — goes straight through, so a webview that has stopped
/// answering can never trap somebody in their own app.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Called for every close request. Returns true when the window may close straight away.
///
/// Otherwise the close is held and the decision made on a thread of its own: asking the host
/// what is running means a round trip to the daemon, and the window event handler runs on the
/// thread that draws the UI. Either the dialog appears, or the app exits a moment later.
pub fn may_close_now(app: &AppHandle) -> bool {
    if ASKED.swap(true, Ordering::SeqCst) {
        return true;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("quit-check".into())
        .spawn(move || {
            let agents = running_agents(&app);
            // Nothing at stake, or nobody listening to be asked: go. Leaving the agents running
            // is the safe half of the choice anyway.
            if agents.is_empty() || asked(&app, agents).is_err() {
                leave(&app);
            }
        });
    if let Err(error) = spawned {
        eprintln!("could not check what is still running: {error}");
        return true;
    }
    false
}

fn asked(app: &AppHandle, agents: Vec<String>) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let (stays_reachable, runs_go_on) = crate::keeper::goes_on(&state);
    let runs = state.store.under_way().unwrap_or_default();
    QuitRequested {
        agents,
        stays_reachable,
        runs: u32::try_from(runs.workflows + runs.tests).unwrap_or(u32::MAX),
        runs_go_on,
    }
    .emit(app)
}

/// The still-running harness sessions. Shells are not counted: a shell sitting at a prompt is
/// not work in progress, and asking about it would make the question meaningless.
fn running_agents(app: &AppHandle) -> Vec<String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Vec::new();
    };
    agents_among(&state.host.list())
}

/// Which of these sessions are running harnesses.
pub(crate) fn agents_among(sessions: &[SessionInfo]) -> Vec<String> {
    sessions
        .iter()
        .filter(|session| matches!(session.state, SessionState::Running))
        .filter(|session| session.labels.contains_key(HARNESS_LABEL))
        .map(|session| session.id.0.clone())
        .collect()
}

/// Kill everything the daemon runs and stop it.
pub(crate) fn stop_everything(state: &AppState) {
    // Kill by hand as well as asking the daemon to: under `YARDSORT_NO_DAEMON` there is no daemon
    // to ask, and the sessions would otherwise outlive this call by a whisker.
    for session in state.host.list() {
        let _ = state.host.kill(&session.id);
    }
    if let Some(client) = &state.daemon_client {
        let _ = client.shutdown(true);
    }
}

/// Close, with nothing left to ask. The window goes at once: what carries runs out is given a few
/// seconds to end its pass, and a window that waited for it would stand there frozen. Not for the
/// thread that draws the UI.
fn leave(app: &AppHandle) {
    // Before the window goes, so that a copy started from here on does not ask for it back.
    crate::one_copy::leaving();
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    crate::drivers::stop(app);
    app.exit(0);
}

/// The next close goes straight through: the question has been answered another way.
pub(crate) fn past_the_question() {
    ASKED.store(true, Ordering::SeqCst);
}

/// The user's answer. `stop_agents` cancels the runs under way, then kills everything the daemon runs
/// and stops it; otherwise all of it is left to carry on and the app simply lets go. No trigger takes
/// what was stopped here for something that happened.
#[tauri::command]
#[specta::specta]
pub async fn app_quit(app: AppHandle, stop_agents: bool) -> IpcResult<()> {
    let (quitting, stopping) = (app.clone(), app.clone());
    blocking(app, move |state| {
        if stop_agents {
            // Whoever would have carried them on goes first, and then the runs: one whose agent is
            // stopped goes on to its next step, which can be another agent.
            crate::drivers::stop(&stopping);
            if let Err(error) = yardsort_core::trigger::sources::stopped_by_hand(&state.store) {
                eprintln!(
                    "a trigger may take what is stopped now for news: {}",
                    error.message
                );
            }
            if let Err(error) = state.store.cancel_under_way("Stopped as Yardsort closed.") {
                eprintln!("could not cancel the runs under way: {error}");
            }
            stop_everything(state);
        }
        Ok(())
    })
    .await?;
    // Past the question now: let the close through rather than ask it again.
    past_the_question();
    blocking(quitting.clone(), move |_| {
        leave(&quitting);
        Ok(())
    })
    .await
}

/// Let the next close request ask again. Called when the user cancels, so that closing the
/// window later still puts the question.
#[tauri::command]
#[specta::specta]
pub async fn quit_cancelled() -> IpcResult<()> {
    ASKED.store(false, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A webview that has stopped answering must not be able to trap somebody in the app: the
    /// question is asked once, and a second attempt closes.
    #[test]
    fn asking_twice_is_not_asking_at_all() {
        ASKED.store(false, Ordering::SeqCst);
        assert!(!ASKED.swap(true, Ordering::SeqCst), "the first ask");
        assert!(
            ASKED.swap(true, Ordering::SeqCst),
            "the second goes through"
        );
        ASKED.store(false, Ordering::SeqCst);
    }
}
