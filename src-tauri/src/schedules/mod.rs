//! The Schedules view's home in the app. What fires them is `yardsort_core::drivers`, lent the
//! app by [`crate::drivers`].

use serde::Serialize;
use specta::Type;

pub mod commands;

/// Schedules changed: one was added, changed, switched, removed or fired, or a run one started
/// ended. The window reloads what it shows of them.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct SchedulesChanged {}
