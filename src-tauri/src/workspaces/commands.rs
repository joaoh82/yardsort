//! Workspace and harness commands.

use std::path::PathBuf;

use pty_host::{SessionInfo, TermSize};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;

use super::{UntrackedWorktree, Workspaces};
use crate::error::{IpcError, IpcResult};
use crate::git::Git;
use crate::harness::{self, HarnessDef};
use crate::projects::{Projects, Workspace};
use crate::state::{blocking, AppState};
use crate::tasks::delegate::{self, TaskRef};
use crate::terminal::{spawn_in_workspace, HarnessRequest, Launch};
use crate::triggers::commands::PresetPick;
use yardsort_core::instructions::{self, StandingInstruction, StandingInstructionInfo};
use yardsort_core::models::{self, HarnessModels};
use yardsort_core::settings::TerminalSettings;
use yardsort_core::workspaces::naming;

/// A harness definition plus whether its command can be found on this machine.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessInfo {
    #[serde(flatten)]
    pub def: HarnessDef,
    /// Where `command` resolved to on the user's `PATH`; `None` if it is not installed.
    pub resolved_path: Option<String>,
    /// Ships with Yardsort (as opposed to one the user added).
    pub builtin: bool,
    /// A built-in whose definition the user has changed.
    pub modified: bool,
}

/// The exact command lines a definition produces, for the settings form to show.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessPreview {
    pub resolved_path: Option<String>,
    pub start: Vec<String>,
    pub resume: Vec<String>,
    pub fork: Vec<String>,
    /// Why this definition cannot be saved as it stands, if it cannot.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSettingsDto {
    /// `None` uses `default_worktree_root`.
    pub worktree_root: Option<String>,
    pub branch_prefix: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInfo {
    /// The "Open in editor" command; `None` tries the common editors in turn.
    pub editor_command: Option<String>,
    pub notify_when_quiet: bool,
    pub check_for_updates: bool,
    pub workspaces: WorkspaceSettingsDto,
    pub default_worktree_root: String,
    /// Set while `YARDSORT_WORKTREE_ROOT` overrides the setting.
    pub worktree_root_override: Option<String>,
    pub file_path: String,
    /// Why the settings file was ignored, if it was (it is kept, never overwritten).
    pub problem: Option<String>,
    pub activity: ActivitySettingsDto,
    /// Offer Usage at the foot of the sidebar.
    pub show_usage_in_sidebar: bool,
    /// Download the public model price list once a day, for Usage's costs.
    pub update_model_prices: bool,
    /// How much the Floor Manager may do through `ys`.
    pub floor_manager: yardsort_core::coordinator::FloorManagerLevel,
    /// Whether a waiting approval's notification includes the one-time code. The platform
    /// default is included on macOS and Windows, and left out on Linux.
    pub approval_code_in_notification: bool,
    /// Schedules, triggers, workflows and smoke tests go on with the window closed.
    pub runs_when_closed: bool,
    /// They do, something here fires by itself, and the person has not been told yet.
    pub runs_when_closed_untold: bool,
    /// The memory the terminals' programs may use together. `None` where nothing can limit it: only
    /// Linux can, with the terminals in a systemd scope of their own.
    pub terminal_memory: Option<TerminalMemoryDto>,
}

/// See `yardsort_core::settings::TerminalSettings`.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalMemoryDto {
    pub limit: bool,
    /// Of the computer's memory. Always within the two below, whatever the file says.
    pub percent: u8,
    pub min_percent: u8,
    pub max_percent: u8,
    /// The computer's memory, in MiB.
    pub total_mb: u32,
}

/// The activity switches, as Settings → General shows them. See `crate::activity`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySettingsDto {
    /// Record when a harness, shell or run command starts and exits in a workspace.
    pub record_lifecycle: bool,
    /// Show the experimental activity timeline in a workspace.
    pub show_timeline: bool,
    /// Give Claude Code launches hooks that report what the agent does, as metadata.
    pub capture_claude: bool,
    /// Give Codex launches a `notify` program, and read each turn from its session file.
    pub capture_codex: bool,
    /// Give OpenCode launches a plugin, through their environment, that reports what they do.
    pub capture_opencode: bool,
    /// Read Grok's own session directory for Yardsort's launches of Grok.
    pub capture_grok: bool,
    /// Give OMP launches an extension, on the command line, that reports what they do.
    pub capture_omp: bool,
    /// The same for pi.
    pub capture_pi: bool,
    /// Give Cursor agent launches a plugin directory, on the command line, whose hooks report.
    pub capture_cursor: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub branches: Vec<String>,
    /// The branch to offer first: the remote's default, or the one checked out.
    pub default: Option<String>,
    /// Branches checked out in some worktree already. Git allows a branch in one place only, so
    /// these cannot be opened as a workspace.
    pub checked_out: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewWorkspace {
    pub project_id: String,
    /// `None` starts from the project's default branch.
    pub base_branch: Option<String>,
    /// Open this existing branch instead of creating a new one; `base_branch` is then ignored.
    pub existing_branch: Option<String>,
    pub harness: HarnessRequest,
    pub size: TermSize,
    /// The task this workspace is being started from, when it is: it names the workspace and
    /// is recorded against it. See `crate::tasks::delegate`.
    pub task: Option<TaskRef>,
    /// The name the composer showed, when it showed one: chosen by the user, a model, or the
    /// message's own words. `None` names it from the prompt here. Ignored for a task, which
    /// names its own, and for an existing branch, which is named after itself.
    #[serde(default)]
    pub name: Option<String>,
    /// The presets ticked in the composer: each becomes a trigger on the new workspace before
    /// its agent starts, so the agent is told what it needs to know about them.
    pub presets: Vec<PresetPick>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreatedWorkspace {
    pub workspace: Workspace,
    pub session: SessionInfo,
    /// Why a ticked preset could not be added, one line each. The workspace and its agent
    /// started all the same.
    pub refused_presets: Vec<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn harnesses_list(app: AppHandle) -> IpcResult<Vec<HarnessInfo>> {
    blocking(app, |state| Ok(list_harnesses(state))).await
}

pub(crate) fn list_harnesses(state: &AppState) -> Vec<HarnessInfo> {
    let env = state.env();
    let cwd = std::env::current_dir().unwrap_or_default();
    harness::resolve_all(&state.settings.get().harnesses)
        .into_iter()
        .map(|resolved| HarnessInfo {
            resolved_path: env
                .find_program(&resolved.def.command, &cwd)
                .map(|path| path.to_string_lossy().into_owned()),
            def: resolved.def,
            builtin: resolved.builtin,
            modified: resolved.modified,
        })
        .collect()
}

/// The models to offer for a harness in a workspace, or in a new one of a project: what the agent
/// itself lists, within that project's limits, and what the settings add.
/// Runs the agent's own listing, which can take a few seconds, so it is asked for one harness at
/// a time and apart from [`harnesses_list`]. No prompt is sent.
#[tauri::command]
#[specta::specta]
pub async fn harness_models(
    app: AppHandle,
    id: String,
    project_id: String,
    workspace_id: Option<String>,
) -> IpcResult<HarnessModels> {
    blocking(app, move |state| {
        let harness = harness::resolve_all(&state.settings.get().harnesses)
            .into_iter()
            .find(|resolved| resolved.def.id == id)
            .ok_or_else(|| IpcError::new("unknown_harness", "That harness no longer exists."))?;
        let env = state.env();
        let home = env.home_dir().unwrap_or_else(std::env::temp_dir);
        let folder = match &workspace_id {
            Some(id) => state.store.workspace(id)?.map(|w| w.path),
            None => state.store.project(&project_id)?.map(|p| p.root_path),
        };
        let folder = folder.map(PathBuf::from).filter(|path| path.is_dir());
        Ok(models::offered(&harness, &env, &home, folder.as_deref()))
    })
    .await
}

fn save_failed(error: std::io::Error) -> IpcError {
    IpcError::new(
        "settings_write_failed",
        format!("Could not save settings: {error}"),
    )
}

/// Save a harness definition. For a built-in only the differences from the shipped definition
/// are stored; saving one identical to it removes the override.
#[tauri::command]
#[specta::specta]
pub async fn harness_save(app: AppHandle, def: HarnessDef) -> IpcResult<Vec<HarnessInfo>> {
    blocking(app, move |state| {
        harness::validate(&def).map_err(|why| IpcError::new("invalid_harness", why))?;
        state
            .settings
            .update(|settings| harness::save_override(&mut settings.harnesses, &def))
            .map_err(save_failed)?;
        Ok(list_harnesses(state))
    })
    .await
}

/// Restore a built-in to its shipped definition, or delete a custom harness.
#[tauri::command]
#[specta::specta]
pub async fn harness_reset(app: AppHandle, id: String) -> IpcResult<Vec<HarnessInfo>> {
    blocking(app, move |state| {
        state
            .settings
            .update(|settings| settings.harnesses.retain(|existing| existing.id != id))
            .map_err(save_failed)?;
        Ok(list_harnesses(state))
    })
    .await
}

/// The standing instructions: the built-ins with the user's changes, then the user's own.
#[tauri::command]
#[specta::specta]
pub async fn instructions_list(app: AppHandle) -> IpcResult<Vec<StandingInstructionInfo>> {
    blocking(app, |state| {
        Ok(instructions::resolve_all(
            &state.settings.get().instructions,
        ))
    })
    .await
}

/// Save one standing instruction, a new one when its id is empty. For a built-in only the
/// differences from what ships are stored. Resolves to the new list.
#[tauri::command]
#[specta::specta]
pub async fn instruction_save(
    app: AppHandle,
    instruction: StandingInstruction,
) -> IpcResult<Vec<StandingInstructionInfo>> {
    blocking(app, move |state| {
        instructions::check(&state.settings.get().instructions, &instruction)
            .map_err(|why| IpcError::new("invalid_instruction", why))?;
        let settings = state
            .settings
            .update(|settings| {
                instructions::save(&mut settings.instructions, &instruction);
            })
            .map_err(save_failed)?;
        Ok(instructions::resolve_all(&settings.instructions))
    })
    .await
}

/// Restore a built-in instruction to what ships, or delete one of the user's.
#[tauri::command]
#[specta::specta]
pub async fn instruction_reset(
    app: AppHandle,
    id: String,
) -> IpcResult<Vec<StandingInstructionInfo>> {
    blocking(app, move |state| {
        let settings = state
            .settings
            .update(|settings| instructions::reset(&mut settings.instructions, &id))
            .map_err(save_failed)?;
        Ok(instructions::resolve_all(&settings.instructions))
    })
    .await
}

/// What would run for this — possibly unsaved — definition, with sample values filled in.
#[tauri::command]
#[specta::specta]
pub async fn harness_preview(app: AppHandle, def: HarnessDef) -> IpcResult<HarnessPreview> {
    blocking(app, move |state| {
        let sample = harness::LaunchValues {
            prompt: Some("Fix the login bug".into()),
            model: Some(
                def.models
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "model-name".into()),
            ),
            effort: def.efforts.first().cloned(),
            session_id: Some("0f8fad5b-d9cb-469f-a165-70867728950e".into()),
            new_session_id: Some("7c9e6679-7425-40de-944b-e07fc1f90ae7".into()),
            // A new conversation beside others is given the note this way.
            context: Some("Other agents have worked in this workspace: …".into()),
        };
        let with_command = |args: Vec<String>| {
            std::iter::once(def.command.clone())
                .chain(args)
                .collect::<Vec<_>>()
        };
        let cwd = std::env::current_dir().unwrap_or_default();
        Ok(HarnessPreview {
            resolved_path: state
                .env()
                .find_program(&def.command, &cwd)
                .map(|path| path.to_string_lossy().into_owned()),
            start: with_command(def.start_args(&sample)),
            resume: with_command(def.continue_args(&sample, false)),
            fork: with_command(def.continue_args(&sample, true)),
            problem: harness::validate(&def).err(),
        })
    })
    .await
}

/// Start this — possibly unsaved — definition in the home directory, with no prompt, to see
/// whether it comes up. The caller shows the session and closes it.
#[tauri::command]
#[specta::specta]
pub async fn harness_test(
    app: AppHandle,
    def: HarnessDef,
    size: TermSize,
) -> IpcResult<SessionInfo> {
    blocking(app, move |state| {
        let session_id = (def.session_id_mode == harness::SessionIdMode::Assigned)
            .then(|| uuid::Uuid::new_v4().to_string());
        let args = def.start_args(&harness::LaunchValues {
            session_id,
            ..Default::default()
        });
        let resolved = crate::terminal::ResolvedLaunch {
            program: Some(def.command),
            args,
            labels: Default::default(),
            paste_when_ready: None,
            // A test launch is not a conversation worth remembering.
            record: None,
            env: vec![],
        };
        crate::terminal::start(state, resolved, None, size)
    })
    .await
}

pub(crate) fn settings_info(state: &AppState) -> IpcResult<SettingsInfo> {
    let settings = state.settings.get();
    let workspaces = settings.workspaces;
    Ok(SettingsInfo {
        activity: ActivitySettingsDto {
            record_lifecycle: settings.activity.record_lifecycle,
            show_timeline: settings.activity.show_timeline,
            capture_claude: settings.activity.capture_claude,
            capture_codex: settings.activity.capture_codex,
            capture_opencode: settings.activity.capture_opencode,
            capture_grok: settings.activity.capture_grok,
            capture_omp: settings.activity.capture_omp,
            capture_pi: settings.activity.capture_pi,
            capture_cursor: settings.activity.capture_cursor,
        },
        show_usage_in_sidebar: settings.usage.show_in_sidebar,
        update_model_prices: settings.usage.update_prices,
        notify_when_quiet: settings.general.notify_when_quiet,
        check_for_updates: settings.general.check_for_updates,
        runs_when_closed: settings.general.runs_when_closed(),
        runs_when_closed_untold: settings.general.run_when_closed.is_none()
            && remote_host::keeper::possible()
            && state.store.fires_by_itself()?,
        terminal_memory: state
            .daemon
            .pid
            .and_then(crate::daemon::memory_to_share)
            .map(|total| TerminalMemoryDto {
                limit: settings.terminals.limit_memory,
                percent: settings.terminals.percent(),
                min_percent: *TerminalSettings::PERCENT.start(),
                max_percent: *TerminalSettings::PERCENT.end(),
                total_mb: u32::try_from(total >> 20).unwrap_or(u32::MAX),
            }),
        editor_command: settings.general.editor_command,
        workspaces: WorkspaceSettingsDto {
            worktree_root: workspaces.worktree_root,
            branch_prefix: workspaces.branch_prefix,
        },
        default_worktree_root: state
            .default_worktree_root()?
            .to_string_lossy()
            .into_owned(),
        worktree_root_override: crate::legacy::env_var_os("WORKTREE_ROOT")
            .map(|dir| dir.to_string_lossy().into_owned()),
        file_path: state.settings.path().to_string_lossy().into_owned(),
        problem: state.settings.problem(),
        floor_manager: settings.floor_manager.level,
        approval_code_in_notification: settings.workflows.show_approval_code(),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn settings_get(app: AppHandle) -> IpcResult<SettingsInfo> {
    blocking(app, settings_info).await
}

#[tauri::command]
#[specta::specta]
pub async fn settings_save_workspaces(
    app: AppHandle,
    workspaces: WorkspaceSettingsDto,
) -> IpcResult<SettingsInfo> {
    blocking(app, move |state| {
        let wanted = crate::settings::WorkspaceSettings {
            worktree_root: workspaces
                .worktree_root
                .map(|root| root.trim().to_owned())
                .filter(|root| !root.is_empty()),
            branch_prefix: workspaces.branch_prefix.trim().to_owned(),
        };
        wanted
            .validate()
            .map_err(|why| IpcError::new("invalid_settings", why))?;
        state
            .settings
            .update(|settings| settings.workspaces = wanted)
            .map_err(save_failed)?;
        settings_info(state)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn project_branches(app: AppHandle, project_id: String) -> IpcResult<BranchList> {
    blocking(app, move |state| {
        let project = state
            .store
            .project(&project_id)?
            .ok_or_else(|| IpcError::new("unknown_project", "That project no longer exists."))?;
        let git = Git::new(&state.env())?;
        let root = PathBuf::from(project.root_path);
        Ok(BranchList {
            branches: git.branches(&root)?,
            default: git.default_branch(&root)?,
            checked_out: git
                .worktrees(&root)?
                .into_iter()
                .filter(|entry| !entry.prunable)
                .filter_map(|entry| entry.branch)
                .collect(),
        })
    })
    .await
}

/// The core loop: make a worktree — on a new branch, or for an existing one — and start a harness in it with the user's
/// first message. Once prepared, the worktree is retained if the harness cannot start.
/// A script may have produced work, even if project settings change while it is running.
#[tauri::command]
#[specta::specta]
pub async fn workspace_create(
    app: AppHandle,
    request: NewWorkspace,
) -> IpcResult<CreatedWorkspace> {
    let presets = !request.presets.is_empty();
    let created = blocking(app.clone(), move |state| {
        // Fail before touching git if the harness cannot possibly start.
        harness::find(&request.harness.id, &state.settings.get().harnesses)
            .filter(|def| def.enabled)
            .ok_or_else(|| IpcError::new("unknown_harness", "That harness is not configured."))?;

        // The task comes back from the window, which holds no truth: only one the core read
        // for this project and handed out is recorded. Refused before anything is made.
        if let Some(task) = &request.task {
            if !state.tasks.issued(&request.project_id, task) {
                return Err(IpcError::new(
                    "unknown_task",
                    "That task was not made ready for this project. Press Delegate again.",
                ));
            }
        }

        let git = Git::new(&state.env())?;
        let root = state.worktree_root()?;
        let settings = state.settings.get();
        let workspaces = Workspaces {
            env: &state.env(),
            store: &state.store,
            git: &git,
            worktree_root: &root,
            settings: &settings.workspaces,
        };
        let prompt = request.harness.prompt.clone().unwrap_or_default();
        let row = match request.existing_branch.as_deref() {
            Some(branch) => workspaces.open_branch(&request.project_id, branch)?,
            None => match &request.task {
                Some(task) => workspaces.create_named(
                    &request.project_id,
                    request.base_branch.as_deref(),
                    &delegate::workspace_name(task),
                )?,
                None => match request
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                {
                    // The window holds no truth: what it sends is made a slug again here.
                    Some(given) => workspaces.create_named(
                        &request.project_id,
                        request.base_branch.as_deref(),
                        &naming::slugify_name(given).ok_or_else(|| {
                            IpcError::new(
                                "bad_workspace_name",
                                "A workspace name needs a letter or a digit (a–z, 0–9).",
                            )
                        })?,
                    )?,
                    None => workspaces.create(
                        &request.project_id,
                        request.base_branch.as_deref(),
                        &prompt,
                    )?,
                },
            },
        };
        // Recorded before the agent starts: a workspace that is kept after its agent failed to
        // start was still started from that task.
        if let Some(task) = &request.task {
            state.store.link_task(&row.id, &task.row())?;
        }
        // Before the agent starts: one on `workspace.done` is what tells it about that.
        let refused_presets =
            crate::triggers::commands::add_presets(state, &row.id, &request.presets);

        match spawn_in_workspace(
            state,
            &row.id,
            Launch::Harness(request.harness),
            request.size,
        ) {
            Ok(session) => Ok(CreatedWorkspace {
                workspace: Projects {
                    store: &state.store,
                    git: &git,
                }
                .describe_workspace(row),
                session,
                refused_presets,
            }),
            Err(error) => Err(IpcError::new(
                &error.code,
                format!(
                    "Workspace kept at {}. Agent could not start: {}",
                    row.path, error.message
                ),
            )),
        }
    })
    .await;
    if presets {
        crate::triggers::commands::changed(&app);
    }
    created
}

/// Remove a workspace's worktree. The branch is kept. Fails with `worktree_dirty` unless `force`.
#[tauri::command]
#[specta::specta]
pub async fn workspace_delete(app: AppHandle, id: String, force: bool) -> IpcResult<()> {
    blocking(app.clone(), move |state| {
        let git = Git::new(&state.env())?;
        let root = state.worktree_root()?;
        let settings = state.settings.get();
        Workspaces {
            env: &state.env(),
            store: &state.store,
            git: &git,
            worktree_root: &root,
            settings: &settings.workspaces,
        }
        .delete(&id, force)
    })
    .await?;
    crate::notifications::reread(&app);
    Ok(())
}

fn with_workspaces<T>(
    state: &AppState,
    f: impl FnOnce(&Workspaces<'_>, &Git) -> IpcResult<T>,
) -> IpcResult<T> {
    let git = Git::new(&state.env())?;
    let root = state.worktree_root()?;
    let settings = state.settings.get();
    f(
        &Workspaces {
            env: &state.env(),
            store: &state.store,
            git: &git,
            worktree_root: &root,
            settings: &settings.workspaces,
        },
        &git,
    )
}

/// Put a workspace away: the worktree is removed, the branch and session history stay.
/// Fails with `worktree_dirty` unless `force`.
#[tauri::command]
#[specta::specta]
pub async fn workspace_archive(app: AppHandle, id: String, force: bool) -> IpcResult<()> {
    blocking(app, move |state| {
        with_workspaces(state, |workspaces, _| workspaces.archive(&id, force))
    })
    .await
}

/// Bring back an archived workspace, or one whose folder disappeared, at its old path.
#[tauri::command]
#[specta::specta]
pub async fn workspace_restore(app: AppHandle, id: String) -> IpcResult<Workspace> {
    blocking(app, move |state| {
        with_workspaces(state, |workspaces, git| {
            let row = workspaces.restore(&id)?;
            Ok(Projects {
                store: &state.store,
                git,
            }
            .describe_workspace(row))
        })
    })
    .await
}

/// Worktrees of the project that are not workspaces — made by hand, by another tool, or
/// forgotten here — for the import dialog.
#[tauri::command]
#[specta::specta]
pub async fn project_untracked_worktrees(
    app: AppHandle,
    project_id: String,
) -> IpcResult<Vec<UntrackedWorktree>> {
    blocking(app, move |state| {
        let git = Git::new(&state.env())?;
        super::untracked_worktrees(&state.store, &git, &project_id)
    })
    .await
}

/// Make workspaces of the untracked worktrees at `paths`. Nothing on disk is touched.
#[tauri::command]
#[specta::specta]
pub async fn workspaces_import(
    app: AppHandle,
    project_id: String,
    paths: Vec<String>,
) -> IpcResult<Vec<Workspace>> {
    blocking(app, move |state| {
        let git = Git::new(&state.env())?;
        let rows = super::import_worktrees(&state.store, &git, &project_id, &paths)?;
        let projects = Projects {
            store: &state.store,
            git: &git,
        };
        Ok(rows
            .into_iter()
            .map(|row| projects.describe_workspace(row))
            .collect())
    })
    .await
}

/// Stop showing a workspace. Its folder and branch stay; with `keep_history` its conversations
/// do too, ready for the day it is imported again.
#[tauri::command]
#[specta::specta]
pub async fn workspace_forget(app: AppHandle, id: String, keep_history: bool) -> IpcResult<()> {
    blocking(app.clone(), move |state| {
        with_workspaces(state, |workspaces, _| workspaces.forget(&id, keep_history))
    })
    .await?;
    crate::notifications::reread(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_rename(app: AppHandle, id: String, name: String) -> IpcResult<Workspace> {
    blocking(app, move |state| {
        with_workspaces(state, |workspaces, git| {
            let row = workspaces.rename(&id, &name)?;
            Ok(Projects {
                store: &state.store,
                git,
            }
            .describe_workspace(row))
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn settings_save_general(
    app: AppHandle,
    editor_command: Option<String>,
    notify_when_quiet: bool,
    check_for_updates: bool,
    approval_code_in_notification: bool,
) -> IpcResult<SettingsInfo> {
    blocking(app, move |state| {
        let editor = editor_command
            .map(|command| command.trim().to_owned())
            .filter(|command| !command.is_empty());
        // The platform default is stored as nothing, so the file stays clean.
        let code_notice = (approval_code_in_notification
            != yardsort_core::settings::default_show_approval_code())
        .then_some(approval_code_in_notification);
        state
            .settings
            .update(|settings| {
                settings.general.editor_command = editor;
                settings.general.notify_when_quiet = notify_when_quiet;
                settings.general.check_for_updates = check_for_updates;
                settings.workflows.approval_code_in_notification = code_notice;
            })
            .map_err(save_failed)?;
        settings_info(state)
    })
    .await
}

/// Set whether schedules, triggers and runs go on with the window closed, from login. Also how the
/// person says they were told that they do.
#[tauri::command]
#[specta::specta]
pub async fn settings_save_runs_when_closed(app: AppHandle, on: bool) -> IpcResult<SettingsInfo> {
    let settled = app.clone();
    let info = blocking(app, move |state| {
        state
            .settings
            .update(|settings| settings.general.run_when_closed = Some(on))
            .map_err(save_failed)?;
        settings_info(state)
    })
    .await?;
    crate::keeper::settle(&settled);
    Ok(info)
}

/// The memory the terminals' programs may use together. Set at once, for agents at work too, unless
/// they hold more than that now: it would end some of them.
#[tauri::command]
#[specta::specta]
pub async fn settings_save_terminal_memory(
    app: AppHandle,
    limit: bool,
    percent: u8,
) -> IpcResult<SettingsInfo> {
    use crate::daemon::Share;
    blocking(app, move |state| {
        let range = TerminalSettings::PERCENT;
        if !range.contains(&percent) {
            return Err(IpcError::new(
                "invalid_settings",
                format!(
                    "The limit has to be between {} and {} percent.",
                    range.start(),
                    range.end()
                ),
            ));
        }
        let settings = state
            .settings
            .update(|settings| {
                settings.terminals.limit_memory = limit;
                settings.terminals.memory_percent = percent;
            })
            .map_err(save_failed)?;
        let share = state
            .daemon
            .pid
            .map(|pid| crate::daemon::share_out(pid, &settings.terminals));
        match share {
            Some(Share::InUse) => Err(IpcError::new(
                "terminal_memory_in_use",
                "Saved, but not in effect yet: the programs in your terminals use more than that \
                 now, and some of them would be ended. It takes effect the next time Yardsort \
                 starts and they use less.",
            )),
            Some(Share::Refused) => Err(IpcError::new(
                "terminal_memory_refused",
                "Saved, but systemd would not set it now. Yardsort tries again the next time it \
                 starts.",
            )),
            Some(Share::Set | Share::NoScope) | None => settings_info(state),
        }
    })
    .await
}

/// The Floor Manager's permission. The next `ys` command it runs follows this. Its instructions
/// are rewritten now when its folder exists; a running one reads them the next time it starts.
#[tauri::command]
#[specta::specta]
pub async fn settings_save_floor_manager(
    app: AppHandle,
    level: yardsort_core::coordinator::FloorManagerLevel,
) -> IpcResult<SettingsInfo> {
    blocking(app, move |state| {
        let previous = state.settings.get().floor_manager.level;
        state
            .settings
            .update(|settings| settings.floor_manager.level = level)
            .map_err(save_failed)?;
        if let Err(error) = yardsort_core::coordinator::rewrite_if_present(&state.data_dir, level) {
            // The gate reads the setting, so a failed rewrite must not leave the two apart:
            // put the previous level back and say the save did not take.
            let _ = state
                .settings
                .update(|settings| settings.floor_manager.level = previous);
            return Err(save_failed(error));
        }
        settings_info(state)
    })
    .await
}
