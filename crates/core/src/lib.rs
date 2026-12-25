//! Yardsort's core, with no user interface attached.
//!
//! Everything here is shared by every client: the SQLite store, git, projects and workspaces,
//! settings, the harness definitions, the environment programs are launched in, and the terminal
//! daemon this process talks to. The desktop app ([`yardsort_lib`](../yardsort_lib/index.html))
//! adds the webview and the Tauri commands on top; the `ys` CLI is a second client of the same
//! core.
//!
//! The rule that keeps it that way: **nothing in this crate may depend on Tauri.** Errors are
//! still `serde`/`specta` shaped, because the app's generated TypeScript bindings are built from
//! these types, but that is reflection, not a UI.

pub mod activity;
pub mod assist;
pub mod changes;
pub mod code_note;
pub mod conflicts;
pub mod coordinator;
pub mod daemon;
pub mod draft;
pub mod drivers;
pub mod env;
pub mod error;
pub mod file_tree;
pub mod forge;
pub mod git;
pub mod harness;
pub mod instructions;
pub mod launch;
pub mod legacy;
pub mod memory;
pub mod models;
pub mod notifications;
pub mod notify;
pub mod one_copy;
pub mod outcomes;
#[cfg(target_os = "linux")]
mod own_scope;
pub mod paths;
pub mod presence;
pub mod process;
pub mod program;
pub mod project_automation;
pub mod projects;
pub mod remote;
pub mod repositories;
pub mod runtime;
pub mod schedule;
pub mod sessions;
pub mod settings;
pub mod smoke;
pub mod store;
pub mod sync;
pub mod tasks;
pub mod template;
pub mod tracked;
pub mod trigger;
pub mod usage;
pub mod workflow;
pub mod workspaces;
pub mod yaml;
