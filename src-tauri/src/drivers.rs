//! The app as the home of what carries work out by itself: workflow runs, smoke tests, schedules
//! and triggers. The threads and their rules are the core's (`yardsort_core::drivers`); this
//! lends them the app's state, tells the window what moved, and shows notifications.
//!
//! They run only in the copy that holds the profile's app lock (`yardsort_core::presence`). That
//! is also how `ys` knows there is somebody to carry a run out, and it keeps two apps on one
//! profile from driving the same run twice.

use std::path::Path;
use std::sync::Arc;

use pty_host::TerminalHost;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;
use yardsort_core::drivers::{Change, Drivers, Home, Looking};
use yardsort_core::env::ShellEnv;
use yardsort_core::settings::Settings;
use yardsort_core::store::Store;

use crate::schedules::SchedulesChanged;
use crate::smoke::{TestResultSent, TestRunOutput, TestRunsChanged};
use crate::state::AppState;
use crate::triggers::commands::TriggersChanged;
use crate::workflows::commands::WorkflowRunsChanged;
use crate::workflows::SessionStarted;

/// Start driving. Only for the copy holding the profile (`one_copy`), once its state is managed.
pub fn start(app: &AppHandle) {
    app.manage(Drivers::start(Arc::new(AppHome(app.clone()))));
}

/// The threads, in the copy that drives.
pub fn of(app: &AppHandle) -> Option<&Drivers> {
    app.try_state::<Drivers>().map(|state| state.inner())
}

/// What the app answers when a run is queued: the agents set up here and found on `PATH`, and
/// the pull request from `gh`.
pub(crate) fn look(state: &AppState) -> Looking<'_> {
    Looking {
        store: &state.store,
        env: state.env(),
        harnesses: state.settings.get().harnesses,
    }
}

struct AppHome(AppHandle);

impl AppHome {
    fn state(&self) -> &AppState {
        self.0.state::<AppState>().inner()
    }
}

impl Home for AppHome {
    fn store(&self) -> &Store {
        &self.state().store
    }

    fn data_dir(&self) -> &Path {
        &self.state().data_dir
    }

    fn terminals(&self) -> &dyn TerminalHost {
        self.state().host.as_ref()
    }

    fn env(&self) -> Arc<ShellEnv> {
        self.state().env()
    }

    fn settings(&self) -> Settings {
        self.state().settings.get()
    }

    fn changed(&self, change: Change) {
        let app = &self.0;
        // Whether the Notifications list may have something new to say of it.
        let mut news = false;
        let _ = match change {
            Change::WorkflowFiles => WorkflowRunsChanged {}.emit(app),
            Change::WorkflowRuns => {
                news = true;
                WorkflowRunsChanged {}.emit(app)
            }
            Change::SessionStarted {
                workspace_id,
                session_id,
            } => {
                crate::activity::launched(self.state());
                SessionStarted {
                    workspace_id,
                    session_id,
                }
                .emit(app)
            }
            Change::TestRuns => {
                news = true;
                TestRunsChanged {}.emit(app)
            }
            Change::TestOutput { run_id, step_id } => TestRunOutput { run_id, step_id }.emit(app),
            Change::TestResultSent {
                run_id,
                session_id,
                failed,
            } => TestResultSent {
                run_id,
                session_id,
                delivered: failed.is_none(),
                why: failed,
            }
            .emit(app),
            Change::Schedules => {
                news = true;
                SchedulesChanged {}.emit(app)
            }
            Change::Triggers => {
                news = true;
                TriggersChanged {}.emit(app)
            }
        };
        if news {
            crate::notifications::look(app);
        }
    }

    fn notify(&self, title: &str, body: Option<&str>) -> Result<(), String> {
        let mut notification = self.0.notification().builder().title(title);
        if let Some(body) = body {
            notification = notification.body(body);
        }
        notification
            .show()
            .map_err(|error| format!("Could not show the notification: {error}"))
    }
}
