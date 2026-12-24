//! The Workflows view's home in the app. What moves the runs on is `yardsort_core::drivers`,
//! lent the app by [`crate::drivers`].

use serde::Serialize;
use specta::Type;

pub mod commands;

/// A workflow run, a device through Remote, or `ys` started a session in a workspace: the window
/// should show it as a tab, and the workspace if it is new.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct SessionStarted {
    pub workspace_id: String,
    pub session_id: String,
}
