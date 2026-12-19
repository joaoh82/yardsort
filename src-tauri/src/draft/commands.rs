//! The drafting IPC surface: who can write, the Anthropic key, and the two things asked for.

use tauri::AppHandle;
use yardsort_core::draft::{self, Want};

use super::anthropic::{self, AnthropicError};
use super::{ask, ask_agent, available_writer, DraftStatus};
use crate::assist::key::{self, KeyStore};
use crate::changes::commands::workspace;
use crate::changes::{Changes, Scope};
use crate::error::{IpcError, IpcResult};
use crate::git::Git;
use crate::harness::HarnessDef;
use crate::program::Program;
use crate::state::{blocking, AppState};

fn failed(error: AnthropicError) -> IpcError {
    IpcError::new(error.code(), error.to_string())
}

fn store() -> key::Keychain {
    key::Keychain(key::ANTHROPIC.0)
}

/// The Anthropic key in force, from the credential store or `ANTHROPIC_API_KEY`.
fn anthropic_key(state: &AppState) -> (Option<String>, Option<String>) {
    let (found, _, problem) = key::resolve(&store(), state.env().get(key::ANTHROPIC.1));
    (found, problem)
}

/// Every harness as configured, so drafting sees the user's own overrides and custom ones.
fn harnesses(state: &AppState) -> Vec<HarnessDef> {
    crate::harness::resolve_all(&state.settings.get().harnesses)
        .into_iter()
        .map(|resolved| resolved.def)
        .collect()
}

fn status(state: &AppState, preferred: Option<&str>) -> DraftStatus {
    status_for(state, preferred, false)
}

fn status_for(state: &AppState, preferred: Option<&str>, strict: bool) -> DraftStatus {
    let settings = state.settings.get().draft;
    let all = harnesses(state);
    let selected = available_writer(&all, &state.env(), preferred, strict);
    let selection_problem = selected.as_ref().err().map(|error| error.message.clone());
    let harness = selected.ok().flatten().map(|(_, def)| def.label);
    let (found, _) = anthropic_key(state);
    let key = found.is_some();
    let problem = selection_problem.or_else(|| match (&harness, key) {
        (None, false) => Some(
            "No agent here can write one, and there is no Anthropic API key. Give a harness its \
             non-interactive arguments in Settings → Harnesses, or add a key in Settings → Assist."
                .to_owned(),
        ),
        _ => None,
    });
    DraftStatus {
        enabled: settings.enabled,
        available: settings.enabled && problem.is_none() && (harness.is_some() || key),
        harness,
        key,
        model: settings.model,
        problem,
    }
}

/// Who would write, for this workspace. `harnessId` is the agent the workspace is using.
#[tauri::command]
#[specta::specta]
pub async fn draft_status(app: AppHandle, harness_id: Option<String>) -> IpcResult<DraftStatus> {
    blocking(app, move |state| Ok(status(state, harness_id.as_deref()))).await
}

/// Workflow writing has its own harness preference; commit and PR writers stay workspace-based.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowWriterStatus {
    pub harness_id: Option<String>,
    pub status: DraftStatus,
}

fn workflow_status(state: &AppState) -> WorkflowWriterStatus {
    let harness_id = state.settings.get().draft.workflow_harness_id;
    let status = status_for(state, harness_id.as_deref(), true);
    WorkflowWriterStatus { harness_id, status }
}

#[tauri::command]
#[specta::specta]
pub async fn workflow_writer_status(app: AppHandle) -> IpcResult<WorkflowWriterStatus> {
    blocking(app, |state| Ok(workflow_status(state))).await
}

#[tauri::command]
#[specta::specta]
pub async fn workflow_save_writer(
    app: AppHandle,
    harness_id: Option<String>,
) -> IpcResult<WorkflowWriterStatus> {
    blocking(app, move |state| {
        available_writer(&harnesses(state), &state.env(), harness_id.as_deref(), true)?;
        state
            .settings
            .update(|settings| {
                settings.draft.workflow_harness_id = harness_id;
            })
            .map_err(|error| {
                IpcError::new(
                    "settings_write_failed",
                    format!("Could not save settings: {error}"),
                )
            })?;
        Ok(workflow_status(state))
    })
    .await
}

pub(crate) fn workflow_writers(state: &AppState) -> IpcResult<Writers> {
    let preferred = state.settings.get().draft.workflow_harness_id;
    writers_for(state, preferred.as_deref(), true)
}

/// Keep an Anthropic API key in the OS credential store. Never read back into the webview.
#[tauri::command]
#[specta::specta]
pub async fn draft_save_key(app: AppHandle, key: String) -> IpcResult<DraftStatus> {
    let key = key.trim().to_owned();
    if key.is_empty() {
        return Err(IpcError::new("draft_no_key", "Paste an API key first."));
    }
    blocking(app, move |state| {
        store()
            .set(&key)
            .map_err(|problem| IpcError::new("draft_key_store", problem))?;
        Ok(status(state, None))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn draft_forget_key(app: AppHandle) -> IpcResult<DraftStatus> {
    blocking(app, move |state| {
        store()
            .delete()
            .map_err(|problem| IpcError::new("draft_key_store", problem))?;
        Ok(status(state, None))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn draft_save_settings(
    app: AppHandle,
    enabled: bool,
    model: String,
) -> IpcResult<DraftStatus> {
    let model = model.trim().to_owned();
    if model.is_empty() {
        return Err(IpcError::new("draft_no_model", "Name a model to ask."));
    }
    blocking(app, move |state| {
        state
            .settings
            .update(|settings| {
                settings.draft.enabled = enabled;
                settings.draft.model = model.clone();
            })
            .map_err(|error| {
                IpcError::new(
                    "settings_write_failed",
                    format!("Could not save settings: {error}"),
                )
            })?;
        Ok(status(state, None))
    })
    .await
}

/// The instructions a model is given to name a new workspace, and the built-in ones beside them
/// so Settings can offer to restore those.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NameInstructions {
    /// The instructions in force.
    pub text: String,
    /// Yardsort's own.
    pub builtin: String,
    /// The user has written their own.
    pub custom: bool,
}

fn name_instructions(state: &AppState) -> NameInstructions {
    let custom = state.settings.get().draft.name_instructions;
    NameInstructions {
        text: draft::name_system(custom.as_deref()).to_owned(),
        builtin: draft::NAME_SYSTEM.to_owned(),
        custom: custom.is_some_and(|text| !text.trim().is_empty()),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn draft_name_instructions(app: AppHandle) -> IpcResult<NameInstructions> {
    blocking(app, |state| Ok(name_instructions(state))).await
}

/// Keep the user's own naming instructions; `None` restores the built-in ones.
#[tauri::command]
#[specta::specta]
pub async fn draft_save_name_instructions(
    app: AppHandle,
    text: Option<String>,
) -> IpcResult<NameInstructions> {
    let stored = match text {
        Some(text) => draft::custom_name_system(&text)
            .map_err(|problem| IpcError::new("draft_name_instructions", problem))?,
        None => None,
    };
    blocking(app, move |state| {
        state
            .settings
            .update(|settings| settings.draft.name_instructions = stored.clone())
            .map_err(|error| {
                IpcError::new(
                    "settings_write_failed",
                    format!("Could not save settings: {error}"),
                )
            })?;
        Ok(name_instructions(state))
    })
    .await
}

/// What a draft needs before anything leaves the machine: who writes, what they are told, and
/// where the agent stands while it writes.
pub(crate) struct Prepared {
    pub(crate) agent: Option<(Program, HarnessDef)>,
    pub(crate) key: Option<String>,
    pub(crate) root: std::path::PathBuf,
    pub(crate) system: &'static str,
    pub(crate) prompt: String,
}

/// An agent that can write, found on `PATH`, and the Anthropic key in force.
pub(crate) type Writers = (Option<(Program, HarnessDef)>, Option<String>);

/// Who can write here: the agent, the key, or neither — in which case this is the error that
/// says so. The switch in settings is checked first: off means nobody.
pub(crate) fn writers(state: &AppState, harness_id: Option<&str>) -> IpcResult<Writers> {
    writers_for(state, harness_id, false)
}

fn writers_for(state: &AppState, harness_id: Option<&str>, strict: bool) -> IpcResult<Writers> {
    if !state.settings.get().draft.enabled {
        return Err(IpcError::new(
            "draft_off",
            "Writing with a model is switched off in Settings → Assist.",
        ));
    }
    let all = harnesses(state);
    let env = state.env();
    let agent = available_writer(&all, &env, harness_id, strict)?;
    let (key, _) = anthropic_key(state);
    if agent.is_none() && key.is_none() {
        return Err(IpcError::new(
            "draft_nobody_can_write",
            "No agent here can write one, and there is no Anthropic API key. Give a harness its \
             non-interactive arguments in Settings → Harnesses, or add a key in Settings → Assist.",
        ));
    }
    Ok((agent, key))
}

/// Who a draft would be written by, in words: the agent's label, or the model the key asks.
pub(crate) fn writer_label(state: &AppState, agent: Option<&(Program, HarnessDef)>) -> String {
    match agent {
        Some((_, def)) => def.label.clone(),
        None => state.settings.get().draft.model,
    }
}

/// Gather it all on the blocking side — settings, git, the credential store — so the async half
/// only makes the call.
fn prepare(
    state: &AppState,
    workspace_id: &str,
    harness_id: Option<&str>,
    want: Want,
) -> IpcResult<Prepared> {
    let (agent, key) = writers(state, harness_id)?;
    let (row, root) = workspace(state, workspace_id)?;
    let git = Git::new(&state.env())?;
    let changes = Changes {
        git: &git,
        root: &root,
        base_branch: row.base_branch.as_deref(),
    };

    // A commit message describes what is not committed; a pull request, what the branch has done.
    let scope = match want {
        Want::CommitMessage => Scope::Uncommitted,
        Want::PullRequest => Scope::Committed,
    };
    let diff = changes.combined_patch(scope)?;
    if diff.trim().is_empty() {
        return Err(IpcError::new(
            "draft_nothing_to_describe",
            match want {
                Want::CommitMessage => "There are no uncommitted changes to describe.",
                Want::PullRequest => "This branch has no commits to describe yet.",
            },
        ));
    }

    // What the agent was asked to do, which is what turns "describe this diff" into
    // "explain this change". Same source Assist uses for its off-task question.
    let task = state.store.session_prompts(workspace_id)?.join("\n\n");
    let task = Some(task).filter(|task| !task.trim().is_empty());
    let (system, prompt) = ask(want, task.as_deref(), &diff);
    Ok(Prepared {
        agent,
        key,
        root,
        system,
        prompt,
    })
}

/// Run whichever backend can answer: the agent first, the key second.
///
/// A failing agent falls through to the key rather than ending there — an agent that is not
/// logged in is exactly when the other path earns its place — and if there is no key, the
/// agent's own complaint is what the user sees.
pub(crate) async fn run(app: AppHandle, prepared: Prepared) -> IpcResult<String> {
    let Prepared {
        agent,
        key,
        root,
        system,
        prompt,
    } = prepared;

    let mut first: Option<IpcError> = None;
    if let Some((program, def)) = agent {
        let prompt = prompt.clone();
        let written =
            tauri::async_runtime::spawn_blocking(move || ask_agent(&program, &def, &root, &prompt))
                .await
                .map_err(|error| IpcError::internal(error.to_string()))?;
        match written {
            Ok(written) => return Ok(written),
            Err(error) if key.is_none() => return Err(error),
            Err(error) => first = Some(error),
        }
    }

    let Some(key) = key else {
        return Err(first.unwrap_or_else(|| {
            IpcError::new("draft_nobody_can_write", "Nothing here can write one.")
        }));
    };
    let model = blocking(app, |state| Ok(state.settings.get().draft.model)).await?;
    match anthropic::write(&key, &model, system, &prompt).await {
        Ok(written) => Ok(draft::tidy(&written)),
        // The agent was tried first, so its failure is the one that explains the most.
        Err(error) => Err(first.unwrap_or_else(|| failed(error))),
    }
}

/// Write a commit message for what the workspace has not committed.
#[tauri::command]
#[specta::specta]
pub async fn draft_commit_message(
    app: AppHandle,
    workspace_id: String,
    harness_id: Option<String>,
) -> IpcResult<String> {
    let handle = app.clone();
    let prepared = blocking(app, move |state| {
        prepare(
            state,
            &workspace_id,
            harness_id.as_deref(),
            Want::CommitMessage,
        )
    })
    .await?;
    let written = run(handle, prepared).await?;
    Ok(draft::clamp(&written, draft::MAX_COMMIT_CHARS))
}

/// A pull request's title and description, from the commits the branch has made.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftedPullRequest {
    pub title: String,
    pub body: String,
}

#[tauri::command]
#[specta::specta]
pub async fn draft_pull_request(
    app: AppHandle,
    workspace_id: String,
    harness_id: Option<String>,
) -> IpcResult<DraftedPullRequest> {
    let handle = app.clone();
    let prepared = blocking(app, move |state| {
        prepare(
            state,
            &workspace_id,
            harness_id.as_deref(),
            Want::PullRequest,
        )
    })
    .await?;
    let written = run(handle, prepared).await?;
    let (title, body) = draft::split_pull_request(&written);
    Ok(DraftedPullRequest { title, body })
}

/// How long naming may take before the composer goes ahead with the message's own words. A name
/// is waited on by someone who has pressed Start; a draft is not.
const NAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// A name for a new workspace, and who chose it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedName {
    /// A slug, ready to be a folder and a branch. `None` when the message yields none, in which
    /// case the workspace gets a station name.
    pub name: Option<String>,
    /// The agent or model that chose it; `None` when it is the message's own words.
    pub by: Option<String>,
    /// Why a model was asked and did not name it, when that happened.
    pub problem: Option<String>,
}

/// Name a workspace from the message it is being started with.
///
/// Without `ask_model`, or with writing switched off or nobody able to write, this is the message's own
/// words (see `yardsort_core::workspaces::naming`) and nothing leaves the machine. With it, a
/// model is told the project, the names already in use there and the message, and asked for the
/// subject. Unlike a draft, the **API key goes first**: a name is waited on, and one request is
/// quicker than starting an agent. Anything going wrong falls back to the message's words.
#[tauri::command]
#[specta::specta]
pub async fn workspace_suggest_name(
    app: AppHandle,
    project_id: String,
    message: String,
    ask_model: bool,
    harness_id: Option<String>,
) -> IpcResult<SuggestedName> {
    use yardsort_core::workspaces::naming;

    let words = naming::slugify(&message);
    let plain = |problem: Option<String>| SuggestedName {
        name: words.clone(),
        by: None,
        problem,
    };
    if !ask_model || message.trim().is_empty() {
        return Ok(plain(None));
    }

    let asked = blocking(app, move |state| {
        let (agent, key) = match writers(state, harness_id.as_deref()) {
            Ok(found) => found,
            Err(_) => return Ok(None),
        };
        let project = state
            .store
            .project(&project_id)?
            .ok_or_else(|| IpcError::new("unknown_project", "That project no longer exists."))?;
        let taken: Vec<String> = state
            .store
            .workspaces()?
            .into_iter()
            .filter(|row| row.project_id == project_id && row.kind != "local" && !row.forgotten)
            .map(|row| row.name)
            .collect();
        let prompt = draft::name_prompt(&project.name, &taken, &message);
        let settings = state.settings.get().draft;
        let system = draft::name_system(settings.name_instructions.as_deref()).to_owned();
        Ok(Some((
            agent,
            key,
            std::path::PathBuf::from(project.root_path),
            prompt,
            settings.model,
            system,
        )))
    })
    .await?;
    let Some((agent, key, root, prompt, model, system)) = asked else {
        return Ok(plain(None));
    };
    let mut problem = None;
    if let Some(key) = key {
        match anthropic::write(&key, &model, &system, &prompt).await {
            Ok(answer) => match naming::from_answer(&answer) {
                Some(name) => {
                    return Ok(SuggestedName {
                        name: Some(name),
                        by: Some(model),
                        problem: None,
                    })
                }
                None => problem = Some(format!("{model} did not answer with a name.")),
            },
            Err(error) => problem = Some(failed(error).message),
        }
    }
    if let Some((program, def)) = agent {
        // The agent gets the instruction and the request as one message: its own system prompt
        // is the one it was built with.
        let whole = format!("{system}\n\n{prompt}");
        let label = def.label.clone();
        let answered = tauri::async_runtime::spawn_blocking(move || {
            super::ask_agent_within(&program, &def, &root, &whole, NAME_TIMEOUT)
        })
        .await
        .map_err(|error| IpcError::internal(error.to_string()))?;
        match answered.map(|answer| naming::from_answer(&answer)) {
            Ok(Some(name)) => {
                return Ok(SuggestedName {
                    name: Some(name),
                    by: Some(label),
                    problem: None,
                })
            }
            Ok(None) => problem = Some(format!("{label} did not answer with a name.")),
            Err(error) => problem = Some(error.message),
        }
    }
    Ok(plain(problem))
}
