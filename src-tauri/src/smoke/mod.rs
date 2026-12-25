//! The Tests view's home in the app: its events and commands. What carries the runs out is
//! `yardsort_core::drivers`, lent the app by [`crate::drivers`].

use serde::Serialize;
use specta::Type;
use tauri::AppHandle;
use tauri_specta::Event;

pub mod commands;

/// Runs changed: one was queued, approved, moved on, finished or cancelled, or a step changed.
/// The window reloads what it shows of them.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct TestRunsChanged {}

/// A step's output file grew. The tab tailing it reads on.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct TestRunOutput {
    pub run_id: String,
    pub step_id: String,
}

/// A run's result typed into an agent once it is quiet — **Send result to agent** — and how
/// that went.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct TestResultSent {
    pub run_id: String,
    pub session_id: String,
    pub delivered: bool,
    /// Why it was not, when it was not.
    pub why: Option<String>,
}

/// Tell the window runs changed, from a command that changed one, and have them looked at now.
pub fn changed(app: &AppHandle) {
    let _ = TestRunsChanged {}.emit(app);
    crate::notifications::look(app);
    if let Some(drivers) = crate::drivers::of(app) {
        drivers.workflows.wake();
    }
}
