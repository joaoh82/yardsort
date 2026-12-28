//! Yardsort core.
//!
//! The frontend holds no truth: state lives here and the webview renders it. `commands` is the
//! whole IPC surface and stays thin — real work belongs in the domain modules.

mod activity;
mod assist;
mod at_login;
mod changes;
mod commands;
mod computers;
mod conversations;
mod coordinator;
mod dashboard;
#[cfg(target_os = "linux")]
mod display;
mod draft;
mod drivers;
mod keeper;
mod memory;
mod notifications;
mod one_copy;
mod outcomes;
mod preflight;
mod publish;
mod quit;
mod remote;
mod remote_terminal;
mod schedules;
mod sessions;
mod smoke;
mod state;
mod terminal;
mod triggers;
mod updates;
mod usage;
mod workflows;
mod ys;

// The core is its own crate, so the `ys` CLI can use it without linking a webview — see
// `yardsort_core`. It is re-exported under the names this crate has always used, which is why
// `crate::store`, `crate::git` and the rest still resolve everywhere below.
pub use yardsort_core::{
    daemon, env, error, forge, git, harness, legacy, program, settings, store, tasks, tracked,
};

/// The domain modules whose commands live here but whose logic lives in the core.
mod projects {
    pub mod commands;
    pub use yardsort_core::projects::*;
}

mod workspaces {
    pub mod commands;
    pub use yardsort_core::workspaces::*;
}

pub use yardsort_core::activity::hook::run_hook_and_exit_if_asked;
pub use yardsort_core::daemon::run_daemon_and_exit_if_asked;
pub use yardsort_core::env::print_env_and_exit_if_asked;
pub use yardsort_core::smoke::run_and_exit_if_asked as run_smoke_test_and_exit_if_asked;

/// Be this profile's keeper and never return, when asked to: see [`remote_host::keeper`].
pub fn run_keeper_and_exit_if_asked() {
    // Started by hand, or at a login, it finds the profile as the app does.
    #[cfg(debug_assertions)]
    if std::env::args_os().nth(1).as_deref() == Some(remote_host::keeper::FLAG.as_ref()) {
        use_a_development_profile();
    }
    remote_host::keeper::run_and_exit_if_asked(
        || Box::new(remote::credentials_asked_once),
        keeper::notifier,
        keeper::stay_for_what_was_shown,
    );
}

use tauri::Manager;
use tauri_specta::{collect_commands, collect_events, Builder, Event};

/// Where the generated TypeScript bindings live, relative to this crate.
#[cfg(any(debug_assertions, test))]
const BINDINGS_PATH: &str = "../src/lib/bindings.ts";

fn ipc_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::app_info,
            commands::bench_report,
            projects::commands::projects_list,
            projects::commands::project_open,
            projects::commands::project_automation_get,
            projects::commands::project_automation_save,
            projects::commands::workspace_run,
            projects::commands::project_create,
            projects::commands::project_clone,
            projects::commands::forge_repositories,
            projects::commands::forge_search_repositories,
            projects::commands::forge_resolve_link,
            projects::commands::project_remove,
            projects::commands::projects_reorder,
            projects::commands::ui_state_load,
            projects::commands::ui_state_save,
            workspaces::commands::harnesses_list,
            workspaces::commands::harness_models,
            workspaces::commands::harness_save,
            workspaces::commands::harness_reset,
            workspaces::commands::instructions_list,
            workspaces::commands::instruction_save,
            workspaces::commands::instruction_reset,
            workspaces::commands::harness_preview,
            workspaces::commands::harness_test,
            workspaces::commands::settings_get,
            workspaces::commands::settings_save_workspaces,
            workspaces::commands::settings_save_general,
            workspaces::commands::settings_save_runs_when_closed,
            workspaces::commands::settings_save_floor_manager,
            workspaces::commands::settings_save_terminal_memory,
            workspaces::commands::project_branches,
            workspaces::commands::workspace_create,
            workspaces::commands::workspace_delete,
            changes::commands::workspace_changes,
            changes::commands::workspace_diff,
            changes::commands::workspace_files,
            changes::commands::workspace_file,
            changes::commands::workspace_save_file,
            changes::commands::workspace_watch,
            publish::commands::workspace_publish_state,
            publish::commands::workspace_commit,
            publish::commands::workspace_push,
            publish::commands::workspace_open_pull_request,
            publish::commands::workspace_merge_pull_request,
            publish::commands::project_pull_requests,
            publish::tracked::workspace_track_pull_request,
            publish::tracked::workspace_untrack_pull_request,
            publish::tracked::tracked_pull_request_summary,
            publish::tracked::tracked_pull_request_merge,
            publish::tracked::tracked_pull_request_close,
            publish::tracked::tracked_pull_request_reopen,
            publish::tracked::tracked_pull_request_comment,
            publish::tracked::tracked_pull_request_changes,
            publish::tracked::tracked_pull_request_diff,
            publish::tracked::tracked_pull_request_line_comments,
            publish::pull_requests::pull_request_summary,
            publish::pull_requests::pull_request_changes,
            publish::pull_requests::pull_request_diff,
            publish::pull_requests::pull_request_comment,
            publish::pull_requests::pull_request_line_comments,
            publish::pull_requests::pull_request_line_comment,
            publish::pull_requests::pull_request_note_helper,
            publish::pull_requests::pull_request_send_note,
            publish::pull_requests::pull_request_note_text,
            publish::pull_requests::pull_request_merge,
            publish::pull_requests::pull_request_close,
            publish::pull_requests::pull_request_reopen,
            publish::pull_requests::pull_request_prepare_branch,
            publish::tasks::project_tasks,
            publish::tasks::task_detail,
            publish::tasks::task_prompt,
            publish::tasks::task_create,
            publish::tasks::task_comment,
            publish::tasks::task_close,
            publish::tasks::task_reopen,
            publish::tasks::task_edit,
            publish::tasks::project_task_choices,
            publish::conflicts::workspace_conflict_helper,
            publish::conflicts::workspace_resolve_conflicts,
            draft::commands::draft_status,
            draft::commands::workflow_writer_status,
            draft::commands::workflow_save_writer,
            draft::commands::draft_commit_message,
            draft::commands::draft_pull_request,
            draft::commands::draft_save_key,
            draft::commands::draft_forget_key,
            draft::commands::draft_save_settings,
            draft::commands::draft_name_instructions,
            draft::commands::draft_save_name_instructions,
            draft::commands::workspace_suggest_name,
            changes::commands::open_in_editor,
            changes::commands::workspace_reveal_file,
            assist::commands::assist_status,
            assist::commands::assist_save_key,
            assist::commands::assist_forget_key,
            assist::commands::assist_test_key,
            assist::commands::assist_save_settings,
            assist::commands::assist_review,
            assist::commands::assist_suggest,
            activity::activity_timeline,
            activity::activity_diagnostics,
            activity::activity_clear,
            activity::workspace_provenance,
            activity::workspace_handoff,
            remote::remote_status,
            remote::sync::project_sync_get,
            remote::sync::project_sync_on,
            remote::sync::project_sync_offers,
            remote::sync::project_sync_link,
            remote::sync::project_sync_stop,
            remote::sync::project_sync_remove,
            remote::sync::project_sync_workspaces,
            remote::sync::project_sync_check_out,
            remote::remote_sign_in,
            remote::remote_cancel,
            remote::remote_sign_out,
            remote::remote_share,
            remote::remote_keep,
            remote::remote_told_opened,
            remote::remote_set_stay_reachable,
            remote::remote_let_in_meanwhile,
            remote::remote_devices,
            remote::remote_remove_device,
            remote::remote_set_ask_first,
            remote::remote_pair,
            remote::remote_export,
            remote::remote_delete_account,
            remote::remote_requests,
            remote::remote_answer,
            remote::remote_revoke,
            remote::remote_replace_daemon,
            computers::other_computers,
            computers::other_computers_pair,
            computers::other_computers_ask,
            computers::other_host,
            computers::other_host_harnesses,
            computers::other_host_start_workspace,
            computers::other_host_start_session,
            computers::other_host_resume,
            computers::other_host_branches,
            computers::other_host_models,
            computers::other_host_clone,
            computers::other_host_start_shell,
            computers::other_host_rename_workspace,
            computers::other_host_remove_workspace,
            computers::other_host_changes,
            computers::other_host_files,
            computers::other_host_diff,
            computers::other_host_file,
            computers::other_host_publish_state,
            computers::other_host_commit,
            computers::other_host_push,
            computers::other_host_open_pull_request,
            computers::other_host_merge_pull_request,
            computers::project_repository,
            computers::remote_projects_dir,
            computers::remote_set_projects_dir,
            dashboard::dashboard_status,
            dashboard::dashboard_set_enabled,
            dashboard::dashboard_open,
            dashboard::dashboard_sign_in_link,
            dashboard::dashboard_sign_everyone_out,
            remote_terminal::remote_terminal_open,
            remote_terminal::remote_terminal_close,
            remote_terminal::remote_terminal_take_control,
            remote_terminal::remote_terminal_write,
            remote_terminal::remote_terminal_resize,
            activity::workspace_fork,
            memory::memory_get,
            memory::memory_write,
            memory::memory_edit,
            memory::memory_decide,
            memory::memory_settle,
            memory::memory_share,
            memory::conversations_share,
            conversations::conversation_context,
            memory::memory_waiting,
            memory::memory_check,
            outcomes::outcomes_get,
            outcomes::outcome_label,
            outcomes::outcomes_agents,
            activity::settings_save_activity,
            sessions::sessions_list,
            sessions::session_context,
            sessions::session_resume,
            sessions::session_fork,
            sessions::session_forget,
            sessions::session_set_label,
            workspaces::commands::workspace_archive,
            workspaces::commands::workspace_restore,
            workspaces::commands::workspace_rename,
            workspaces::commands::project_untracked_worktrees,
            workspaces::commands::workspaces_import,
            workspaces::commands::workspace_forget,
            preflight::preflight,
            updates::update_check,
            updates::update_install,
            ys::ys_status,
            ys::ys_install,
            terminal::env_info,
            commands::daemon_status,
            quit::app_quit,
            quit::quit_cancelled,
            coordinator::coordinator_status,
            coordinator::coordinator_start,
            coordinator::coordinator_stop,
            coordinator::coordinator_confirmations,
            coordinator::coordinator_answer,
            terminal::pty_spawn,
            terminal::pty_attach,
            terminal::pty_detach,
            terminal::pty_write,
            terminal::pty_resize,
            terminal::pty_kill,
            terminal::pty_close,
            terminal::pty_list,
            workflows::commands::workflow_list,
            workflows::commands::workflow_check,
            workflows::commands::workflow_save,
            workflows::commands::workflow_copy,
            workflows::commands::workflow_remove,
            workflows::commands::workflow_runs,
            workflows::commands::workflow_run_steps,
            workflows::commands::workflow_preview,
            workflows::commands::workflow_preview_new,
            workflows::commands::workflow_start,
            workflows::commands::workflow_start_new,
            workflows::commands::workflow_cancel,
            workflows::commands::workflow_continue,
            workflows::commands::workflow_decide,
            workflows::commands::workflow_answer,
            workflows::commands::workflow_open_waits,
            workflows::commands::workflow_show_approval_code,
            workflows::commands::workflow_describe,
            smoke::commands::test_list,
            smoke::commands::test_catalog,
            smoke::commands::test_describe,
            smoke::commands::test_save,
            smoke::commands::test_runs,
            smoke::commands::test_active_runs,
            smoke::commands::test_runs_by_id,
            smoke::commands::test_run_steps,
            smoke::commands::test_run_start,
            smoke::commands::test_run_approve,
            smoke::commands::test_run_refuse,
            smoke::commands::test_run_cancel,
            smoke::commands::test_step_answer,
            smoke::commands::test_env_get,
            smoke::commands::test_env_save,
            smoke::commands::test_review,
            smoke::commands::test_run_review,
            smoke::commands::test_step_output,
            smoke::commands::test_run_send,
            smoke::commands::test_settings_get,
            smoke::commands::test_settings_save,
            usage::usage_machine,
            usage::usage_tokens,
            usage::settings_save_usage,
            usage::settings_save_update_prices,
            schedules::commands::schedule_list,
            schedules::commands::schedule_runs,
            schedules::commands::schedule_started_runs,
            schedules::commands::schedule_preview,
            schedules::commands::schedule_save,
            schedules::commands::schedule_set_enabled,
            schedules::commands::schedule_remove,
            schedules::commands::schedule_run_now,
            triggers::commands::trigger_list,
            triggers::commands::trigger_fires,
            triggers::commands::trigger_started_runs,
            triggers::commands::trigger_presets,
            triggers::commands::trigger_save,
            triggers::commands::trigger_tell_agents,
            triggers::commands::trigger_set_enabled,
            triggers::commands::trigger_reset,
            triggers::commands::trigger_remove,
            triggers::commands::trigger_remove_many,
            smoke::commands::test_list_in_project,
            notifications::notification_list,
            notifications::notification_seen,
            notifications::notification_seen_there,
            notifications::notification_seen_terminal,
            notifications::notification_seen_all,
        ])
        .events(collect_events![
            terminal::PtyHostEvent,
            changes::commands::WorkspaceFilesChanged,
            activity::ActivityChanged,
            activity::TrackedPullRequestsChanged,
            quit::QuitRequested,
            workflows::SessionStarted,
            workflows::commands::WorkflowRunsChanged,
            smoke::TestRunsChanged,
            smoke::TestRunOutput,
            smoke::TestResultSent,
            schedules::SchedulesChanged,
            triggers::commands::TriggersChanged,
            notifications::NotificationsChanged,
            remote::RemotePairingRequested,
            remote::RemoteDeviceLetIn,
            remote::RemoteChangedProjects,
            remote::sync::SyncChanged,
            computers::OtherComputersChanged
        ])
        // Sent as JSON inside a remote terminal's byte stream, so no command names it.
        .typ::<remote_terminal::RemoteTerminalSeen>()
}

/// Release builds never write bindings: there is no source tree next to an installed app.
#[cfg(any(debug_assertions, test))]
fn export_bindings(builder: &Builder<tauri::Wry>) {
    builder
        .export(
            specta_typescript::Typescript::default().header("// @ts-nocheck\n/* eslint-disable */"),
            BINDINGS_PATH,
        )
        .expect("failed to export TypeScript bindings");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // First: everything below, and every process started from here, finds the profile by it.
    #[cfg(debug_assertions)]
    use_a_development_profile();

    // Before anything else is started: a copy that gives way should leave no trace.
    let mut claim =
        yardsort_core::paths::data_dir().map(|dir| one_copy::claim(&dir, one_copy::PATIENCE));
    if matches!(claim, Some(one_copy::Claim::Shown)) {
        return;
    }

    // Before anything starts GTK or a thread: the backend is read once, when GTK initialises.
    #[cfg(target_os = "linux")]
    display::choose_backend();

    let builder = ipc_builder();

    // Keep the checked-in bindings fresh while developing. CI verifies they are not stale.
    #[cfg(debug_assertions)]
    export_bindings(&builder);

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::PendingUpdate::default())
        .invoke_handler(builder.invoke_handler())
        .on_page_load(|_, payload| {
            #[cfg(target_os = "linux")]
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                display::window_is_up();
            }
            #[cfg(not(target_os = "linux"))]
            let _ = payload;
        })
        // Agents outlive the window now, so closing it is a decision, not a side effect.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !quit::may_close_now(window.app_handle()) {
                    api.prevent_close();
                }
            }
        })
        .setup(move |app| {
            builder.mount_events(app);
            // Without the profile's lock nothing says this is the one copy, so it drives no runs.
            let mut drives = false;
            match claim.take() {
                Some(one_copy::Claim::Ours(hold)) => {
                    one_copy::watch(hold, app.handle());
                    drives = true;
                }
                Some(one_copy::Claim::Headless) => {
                    refuse_to_start(app.handle(), one_copy::HEADLESS);
                    return Ok(());
                }
                Some(one_copy::Claim::Stuck) => {
                    refuse_to_start(app.handle(), one_copy::STUCK);
                    return Ok(());
                }
                Some(one_copy::Claim::Unguarded(why)) => {
                    eprintln!("could not make sure this is the only copy: {why}");
                }
                Some(one_copy::Claim::Shown) | None => {}
            }
            if let Err(reason) = start(app, drives) {
                refuse_to_start(app.handle(), &reason.to_string());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while running Yardsort")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                // First: what follows can take seconds, and a copy started meanwhile must wait for
                // the profile rather than be shown this window.
                one_copy::leaving();
                dashboard::leaving(app);
                drivers::stop(app);
                keeper::work_changed(app);
            }
            // A start that failed has no window left, only its dialog. Stay until it is closed.
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                if app.try_state::<StartFailed>().is_some() {
                    api.prevent_exit();
                }
            }
        });
}

/// A development build keeps to a profile of its own unless `YARDSORT_DATA_DIR` names one. It can
/// carry migrations no release has yet, and a database it upgrades is one the installed release
/// then refuses: on 2026-09-29 that kept 0.12.0 from starting at all. Setting the variable, not
/// just using the directory, is what makes the daemon, agents' hooks and `ys` agree with the app.
#[cfg(debug_assertions)]
fn use_a_development_profile() {
    if legacy::env_var_os("DATA_DIR").is_some() {
        return;
    }
    let Some(dir) = yardsort_core::paths::development_data_dir() else {
        return;
    };
    eprintln!(
        "development build: using the profile in {} (set YARDSORT_DATA_DIR to choose another)",
        dir.display()
    );
    std::env::set_var("YARDSORT_DATA_DIR", dir);
    // Settings for this profile sit beside its database. A config directory inherited
    // from the shell (a Floor Manager workspace, or a parent that set one) would make
    // `ys` read the release settings while this database is the development one.
    yardsort_core::paths::clear_config_dir_env();
}

/// Everything the app needs before its window can be used. An error here is shown to the user by
/// [`refuse_to_start`], so say what failed in words they can act on.
fn start(app: &mut tauri::App, drives: bool) -> Result<(), Box<dyn std::error::Error>> {
    // `YARDSORT_DATA_DIR` keeps experiments and tests away from the real database (and
    // settings, which then sit next to it instead of in the OS config directory).
    let profile = legacy::env_var_os("DATA_DIR").map(std::path::PathBuf::from);
    // A named data directory is that whole profile. Drop a config directory from
    // another launch before anything reads `paths`, so the window and `ys` open the
    // same settings file. With no data directory, a config directory the user set is
    // the one to use: that is the case the comparison below is checking.
    if profile.is_some() {
        yardsort_core::paths::clear_config_dir_env();
    }
    let data_dir = match &profile {
        Some(dir) => dir.clone(),
        None => app.path().app_data_dir()?,
    };
    let config_dir = match &profile {
        Some(dir) => dir.clone(),
        None => match legacy::env_var_os("CONFIG_DIR") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => app.path().app_config_dir()?,
        },
    };
    // First launch after the rename from Switchyard: bring the user's data along.
    if profile.is_none() {
        match legacy::adopt_switchyard_data(&data_dir, "yardsort.db", &config_dir) {
            Ok(adopted) => adopted
                .iter()
                .for_each(|what| eprintln!("carried over from Switchyard: {what}")),
            Err(error) => eprintln!("could not carry Switchyard data over: {error}"),
        }
    }
    // The `ys` CLI has to find this same directory without Tauri to ask, so it works the
    // rules out itself (`yardsort_core::paths`). If the two ever disagree the CLI would
    // quietly look at the wrong database, so say so loudly here rather than there.
    for (what, ours, theirs) in [
        ("data", &data_dir, yardsort_core::paths::data_dir()),
        ("config", &config_dir, yardsort_core::paths::config_dir()),
    ] {
        if theirs.as_ref() != Some(ours) {
            eprintln!(
                "warning: the {what} directory is {} but yardsort_core::paths says {:?} — \
                 the ys CLI will need --data-dir",
                ours.display(),
                theirs,
            );
        }
    }

    // A launcher points the app's standard error at nothing: what Remote's link says goes to a
    // file in the profile too, so why it stopped can be read afterwards.
    remote_host::log::write_to(data_dir.join("remote.log"));

    let database = data_dir.join("yardsort.db");
    let store = store::Store::open(&database).map_err(|e| store_failure(&database, &e))?;
    let settings = settings::SettingsFile::load(config_dir.join("settings.toml"));

    // Find the daemon for this profile, or start one. Agents from a previous run of the
    // app are still in it, which is why this comes before the records are settled.
    let handle = app.handle().clone();
    let spool_root = data_dir.clone();
    let heard = std::sync::Arc::new(terminal::Heard::default());
    let hearing = heard.clone();
    let connected = daemon::connect(
        &data_dir,
        &settings.get().terminals,
        std::sync::Arc::new(move |event| {
            // Settle the record first, so a client reacting to the event reads the truth.
            let mut ended = None;
            if let pty_host::HostEvent::Exited { id, exit } = &event {
                if let Some(state) = handle.try_state::<state::AppState>() {
                    ended = yardsort_core::runtime::exited(&state.store, &spool_root, &id.0, exit);
                    activity::drain_inbox(&handle, &state.store, &spool_root);
                }
            }
            // The Notifications list hears of a turn that ended and of an agent that stopped.
            notifications::observe(&handle, &event, ended.as_deref());
            // A workflow waiting for an agent to settle hears it here, before the window, and so
            // does a trigger waiting for one to finish a turn or to go back to work.
            if let Some(drivers) = drivers::of(&handle) {
                drivers.observe(&event);
            }
            // A session `ys` started gets a tab, the first time it is heard from. Finding out
            // asks the daemon, which cannot answer on the thread that delivers its events.
            if let Some(id) = hearing.first(&event) {
                let (handle, id) = (handle.clone(), id.to_owned());
                std::thread::spawn(move || terminal::announce_if_cli(&handle, &id));
            }
            let _ = terminal::PtyHostEvent(event).emit(&handle);
        }),
    );
    // What happened while no window was open, and what died with the previous run.
    let alive: Vec<String> = connected
        .host
        .list()
        .into_iter()
        .map(|session| session.id.0)
        .collect();
    heard.already(alive.iter().cloned());
    let settled = yardsort_core::runtime::settle_at_start(&store, &data_dir, &alive)?;

    app.manage(state::AppState::new(
        data_dir.clone(),
        connected,
        store,
        settings,
    ));
    // Pull requests agents opened while the app was closed: tracked now that git can be found.
    activity::track_settled(app.handle(), settled);
    // The Notifications list starts from here: what agents report from now on is news.
    notifications::start(app.handle());

    // Hooks write to the inbox whenever an agent does something; watch it, so the
    // timeline moves while the agent works rather than when it exits.
    match activity::watch_inbox(app.handle().clone(), &data_dir) {
        Ok(watcher) => {
            *app.state::<state::AppState>().inbox_watcher.lock().unwrap() = Some(watcher);
        }
        Err(error) => eprintln!("not watching the activity inbox: {error}"),
    }

    // Workflow runs and smoke tests, queued here or by `ys`, are carried out in the copy that has
    // the profile, and nowhere else; so are schedules and triggers fired.
    if drives {
        drivers::start(app.handle());
    }

    // Remote, when it is on: the link to the server's relay.
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move { remote::connect(&handle) });
    // And the account's other computers, which this one reaches.
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move { computers::start(&handle) });
    // The host dashboard, when it was turned on.
    dashboard::start_if_wanted(app.handle());

    // Warm the login-shell environment now, so the first terminal doesn't wait for it.
    // Then bring a `ys` an older version installed up to this one. Not from a development
    // build, which would put itself on the user's PATH, unless `YARDSORT_YS_DIR` says where.
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        let env = handle.state::<state::AppState>().env();
        if cfg!(debug_assertions) && legacy::env_var_os("YS_DIR").is_none() {
            return;
        }
        if let Some(what) = ys::refresh(&ys::Layout::detect(&env), &env) {
            eprintln!("ys: {what}");
        }
    });
    Ok(())
}

/// Managed only when [`start`] failed: the app is waiting for its error dialog to be closed.
struct StartFailed;

/// Tauri turns an error from the setup hook into a panic, and release builds abort on panic: the
/// process dies without a word, and when it was started from a launcher nobody sees its stderr.
/// That is how a database written by a newer Yardsort once looked like a crash on every start.
/// So say why in a dialog instead, and exit once it is closed.
fn refuse_to_start(app: &tauri::AppHandle, reason: &str) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

    eprintln!("yardsort: cannot start: {reason}");
    // Whatever failed, it was not the display server: do not pin this version to X11 for it.
    #[cfg(target_os = "linux")]
    display::start_failed();
    app.manage(StartFailed);
    // Nothing behind the window works without the state `start` did not finish, so no page.
    for window in app.webview_windows().into_values() {
        let _ = window.destroy();
    }
    let handle = app.clone();
    app.dialog()
        .message(reason)
        .title("Yardsort cannot start")
        .kind(MessageDialogKind::Error)
        .show(move |_| {
            // Not `handle.exit(1)`: under `run` the code does not reach the process, and a
            // launcher or script should see that the start failed.
            handle.cleanup_before_exit();
            std::process::exit(1);
        });
}

/// Why the database would not open, for the person looking at the dialog.
fn store_failure(database: &std::path::Path, error: &store::StoreError) -> String {
    match error {
        // Only an older Yardsort opening data a newer one has upgraded gets here. The store
        // refuses before it writes anything, so the data is as the newer version left it.
        store::StoreError::TooNew { .. } => {
            let copy = store::readable_copy_before_upgrade(database)
                .map(|copy| {
                    format!(
                        "To keep using this version instead, there is a copy from before the \
                         upgrade at {}. It has nothing done since; Troubleshooting → \
                         \"Yardsort cannot start\" explains how to use it.\n\n",
                        copy.display()
                    )
                })
                .unwrap_or_default();
            format!(
                "Your projects and workspaces were last opened by a newer version of Yardsort, \
                 and this one ({}) cannot read them.\n\n\
                 Install the latest Yardsort from https://yardsort.sh to carry on. Nothing has \
                 been changed or lost.\n\n\
                 {copy}{}: {error}",
                env!("CARGO_PKG_VERSION"),
                database.display()
            )
        }
        _ => format!("cannot open {}: {error}", database.display()),
    }
}

#[cfg(test)]
mod tests {
    /// `bun run bindings` runs this to regenerate `src/lib/bindings.ts` without launching the app.
    #[test]
    fn export_bindings() {
        super::export_bindings(&super::ipc_builder());
    }

    /// Opening a link in the browser needs a URL **scope**, not just the command.
    ///
    /// `opener:allow-open-url` on its own enables the command with an empty scope, which denies
    /// every URL — and denies it silently, in the webview console, where nothing in CI looks.
    /// That shipped: release notes, the welcome screen's install links and Ctrl+clicking a URL
    /// in a terminal were all dead. This is the guard, because the failure has no other alarm.
    #[test]
    fn opening_a_url_is_allowed_for_http_and_https() {
        let capabilities = include_str!("../capabilities/default.json");
        let parsed: serde_json::Value = serde_json::from_str(capabilities).expect("valid JSON");
        let opener = parsed["permissions"]
            .as_array()
            .expect("permissions is a list")
            .iter()
            .find(|entry| entry["identifier"] == "opener:allow-open-url")
            .expect("opener:allow-open-url must carry a scope, not be a bare string");

        let allowed: Vec<&str> = opener["allow"]
            .as_array()
            .expect("an allow list")
            .iter()
            .filter_map(|entry| entry["url"].as_str())
            .collect();
        assert!(allowed.contains(&"https://*"), "got {allowed:?}");
        assert!(allowed.contains(&"http://*"), "got {allowed:?}");
    }

    /// An older Yardsort started on data a newer one upgraded used to abort without a word. What
    /// it says instead has to tell the person what to do, and that their data is safe.
    #[test]
    fn a_database_from_a_newer_version_is_explained_not_just_reported() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("yardsort.db");
        drop(super::store::Store::open(&database).unwrap());
        rusqlite::Connection::open(&database)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();

        let error = match super::store::Store::open(&database) {
            Err(error) => error,
            Ok(_) => panic!("a database from the future must be refused"),
        };
        let message = super::store_failure(&database, &error);

        assert!(message.contains("newer version of Yardsort"), "{message}");
        assert!(message.contains(env!("CARGO_PKG_VERSION")), "{message}");
        assert!(message.contains("Install the latest Yardsort"), "{message}");
        assert!(
            message.contains("Nothing has been changed or lost"),
            "{message}"
        );
        assert!(
            message.contains(&database.display().to_string()),
            "{message}"
        );
        assert!(
            !message.contains("copy from before"),
            "there is none: {message}"
        );
    }

    /// With a copy from before the upgrade, the dialog says there is a way back to this version.
    #[test]
    fn a_database_from_a_newer_version_points_at_the_copy_from_before() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("yardsort.db");
        let copy = super::store::copy_before_upgrade(&database);
        drop(super::store::Store::open(&copy).unwrap());
        drop(super::store::Store::open(&database).unwrap());
        rusqlite::Connection::open(&database)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();

        let error = match super::store::Store::open(&database) {
            Err(error) => error,
            Ok(_) => panic!("a database from the future must be refused"),
        };
        let message = super::store_failure(&database, &error);

        assert!(
            message.contains("copy from before the upgrade"),
            "{message}"
        );
        assert!(message.contains(&copy.display().to_string()), "{message}");
    }
}
