//! User settings, in a TOML file people can read, edit, back up and diff.
//!
//! The file holds only what differs from the defaults. Two rules protect it: it is written
//! atomically, and a file we could not parse is never overwritten — it is set aside first.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::assist::Thresholds;
use crate::harness::HarnessOverride;
use crate::instructions::InstructionOverride;

pub const DEFAULT_BRANCH_PREFIX: &str = "ys";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip_serializing_if = "GeneralSettings::is_default")]
    pub general: GeneralSettings,
    pub workspaces: WorkspaceSettings,
    #[serde(skip_serializing_if = "AssistSettings::is_default")]
    pub assist: AssistSettings,
    #[serde(skip_serializing_if = "DraftSettings::is_default")]
    pub draft: DraftSettings,
    #[serde(skip_serializing_if = "ActivitySettings::is_default")]
    pub activity: ActivitySettings,
    #[serde(skip_serializing_if = "UsageSettings::is_default")]
    pub usage: UsageSettings,
    /// What the programs in terminals may use of this computer. See [`TerminalSettings`].
    #[serde(skip_serializing_if = "TerminalSettings::is_default")]
    pub terminals: TerminalSettings,
    #[serde(skip_serializing_if = "RemoteSettings::is_default")]
    pub remote: RemoteSettings,
    /// The host dashboard: a web page this computer serves to itself. See [`DashboardSettings`].
    #[serde(skip_serializing_if = "DashboardSettings::is_default")]
    pub dashboard: DashboardSettings,
    /// How much the Floor Manager may do through `ys`. See [`FloorManagerSettings`].
    #[serde(skip_serializing_if = "FloorManagerSettings::is_default")]
    pub floor_manager: FloorManagerSettings,
    /// Workflow notices. See [`WorkflowSettings`].
    #[serde(skip_serializing_if = "WorkflowSettings::is_default")]
    pub workflows: WorkflowSettings,
    /// Overrides of built-in harnesses, and whole custom ones. See [`HarnessOverride`].
    #[serde(rename = "harness", skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<HarnessOverride>,
    /// Standing instructions for the agents: the user's changes to the built-ins, and their own.
    /// See [`crate::instructions`].
    #[serde(rename = "instruction", skip_serializing_if = "Vec::is_empty")]
    pub instructions: Vec<InstructionOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// The command "Open in editor" runs, e.g. `code` or `zed --new`. It is given the workspace
    /// folder and then the file. `None` tries the common editors in turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor_command: Option<String>,
    /// Send a desktop notification when an agent that was busy for a while goes quiet and
    /// nobody is looking at it.
    pub notify_when_quiet: bool,
    /// Look for a newer release shortly after starting and once a day. Looking is all it does:
    /// nothing is downloaded or installed until the user says so.
    pub check_for_updates: bool,
    /// Whether schedules, triggers, workflows and smoke tests are carried out while the window is
    /// closed, from login. Absent, they are, and the person has not been told so yet. See
    /// [`GeneralSettings::runs_when_closed`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_when_closed: Option<bool>,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            editor_command: None,
            notify_when_quiet: true,
            check_for_updates: true,
            run_when_closed: None,
        }
    }
}

impl GeneralSettings {
    /// Whether this profile's work goes on with the window closed. Only a `false` that was written
    /// says no.
    pub fn runs_when_closed(&self) -> bool {
        self.run_when_closed != Some(false)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The Usage view: what the agents use of this machine, and the tokens they spent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageSettings {
    /// Offer Usage at the foot of the sidebar. The command palette offers it either way.
    pub show_in_sidebar: bool,
    /// Download the public model price list once a day, so new models are priced. Off, the
    /// copy last downloaded is still used, else the rates built into the release.
    pub update_prices: bool,
}

impl Default for UsageSettings {
    fn default() -> Self {
        Self {
            show_in_sidebar: true,
            update_prices: true,
        }
    }
}

impl UsageSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The memory every terminal's programs may use together, agents and their builds. Linux only, and
/// only where systemd keeps the terminals in a scope of their own: see [`crate::daemon::share_out`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    pub limit_memory: bool,
    /// Of the computer's memory, in percent. Read through [`TerminalSettings::memory_share`], or
    /// [`TerminalSettings::percent`] to show it.
    pub memory_percent: u8,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            limit_memory: true,
            memory_percent: 75,
        }
    }
}

impl TerminalSettings {
    /// Below the first an agent alone may not fit, and above the last nothing is kept for the rest.
    pub const PERCENT: std::ops::RangeInclusive<u8> = 10..=95;

    /// The percentage in force, or `None` for no limit.
    pub fn memory_share(&self) -> Option<u8> {
        self.limit_memory.then(|| self.percent())
    }

    /// The percentage while there is a limit. One outside the range, which only a hand can have
    /// written, counts as the nearest in it.
    pub fn percent(&self) -> u8 {
        self.memory_percent
            .clamp(*Self::PERCENT.start(), *Self::PERCENT.end())
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Remote: the server and the name this computer was last turned on with, offered again the next
/// time. Kept when Remote is turned off. Whether it is on, and its credential, are not here: see
/// [`crate::remote::host`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The host Remote was turned off as, when the server could not be told. Turned on again at
    /// that server, this computer is that host still, not a second one beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_host: Option<LeftHost>,
    /// Where a repository cloned at another device's asking goes. A leading `~` is this user's
    /// home. Without one, `~/Projects`. See [`crate::remote::start::projects_dir`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects_dir: Option<String>,
    /// Whether a new device of this computer's account waits here for a person's yes. `false`
    /// lets each one in by itself; a new sign-in sets that. Absent, it asks: that is a computer
    /// signed in before there was a choice, or a file that could not be read.
    /// See [`RemoteSettings::asks_first`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask_first: Option<bool>,
    /// Whether this computer stays reachable while Yardsort's window is closed, from login. Absent,
    /// it does, and its person has not been told so yet. See [`RemoteSettings::stays_reachable`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stay_reachable: Option<bool>,
}

/// A host still on a server's books after this computer stopped being it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftHost {
    pub server_id: String,
    pub host_id: String,
    pub device_id: String,
}

impl RemoteSettings {
    /// Whether a person here answers each new device. Only a `false` that was written says no.
    pub fn asks_first(&self) -> bool {
        self.ask_first != Some(false)
    }

    /// Whether the account's devices reach this computer with the window closed too. Only a
    /// `false` that was written says no.
    pub fn stays_reachable(&self) -> bool {
        self.stay_reachable != Some(false)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The port the host dashboard listens on when none is set. Below every system's range of
/// passing ports (32768 up on Linux, 49152 up on macOS and Windows), so that no outgoing
/// connection is ever found holding it, and registered to nothing.
pub const DEFAULT_DASHBOARD_PORT: u16 = 28680;

/// The host dashboard: a web page for looking after this computer as a host, served on
/// 127.0.0.1 only. See `docs/guide/host-dashboard.md`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DashboardSettings {
    /// Whether it is served. Unset, each program has its own answer: `yardsort-host serve`
    /// serves it, and the app does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The port on 127.0.0.1. Unset, [`DEFAULT_DASHBOARD_PORT`]. Taken, the next free one of
    /// the ten from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "TunnelSettings::is_default")]
    pub tunnel: TunnelSettings,
}

impl DashboardSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_DASHBOARD_PORT)
    }
}

/// A rustunnel tunnel to the dashboard, so that it has an address beyond this computer. The
/// tunnel's token is rustunnel's to keep (`~/.rustunnel/config.yml`, or `RUSTUNNEL_TOKEN`), and
/// is never written here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunnelSettings {
    pub enabled: bool,
    /// The subdomain to ask for. Unset, the tunnel's server picks one, new each time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subdomain: Option<String>,
    /// `eu`, `us`, `ap` or `auto`. Unset, what rustunnel's own config says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// A rustunnel server of your own, as `host:port`. Unset, what rustunnel's own config says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

impl TunnelSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Floor Manager permission: how much that agent may do through `ys` without being asked.
///
/// The default, ask first, is what the first slice did by instruction alone. It is now also
/// what `ys` enforces. Destructive commands are refused at every level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FloorManagerSettings {
    pub level: crate::coordinator::FloorManagerLevel,
}

impl Default for FloorManagerSettings {
    fn default() -> Self {
        Self {
            level: crate::coordinator::FloorManagerLevel::Ask,
        }
    }
}

impl FloorManagerSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Whether a workflow notification includes the one-time approval code.
///
/// Left unset, the code is included on macOS and Windows and left out on Linux. A
/// notification on Linux is readable by other programs on the computer through D-Bus, so
/// the default there says to open Yardsort for the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkflowSettings {
    /// `None` uses [`default_show_approval_code`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_code_in_notification: Option<bool>,
}

impl WorkflowSettings {
    fn is_default(&self) -> bool {
        self.approval_code_in_notification.is_none()
    }

    /// Whether the waiting notification should contain the code.
    pub fn show_approval_code(&self) -> bool {
        self.approval_code_in_notification
            .unwrap_or_else(default_show_approval_code)
    }
}

/// The platform default: included everywhere except Linux.
pub fn default_show_approval_code() -> bool {
    !cfg!(target_os = "linux")
}

/// Assist: small judgments by TypeSafe's Jev model. Each feature sends something off the machine,
/// so each is off until the user turns it on. The API key is not here: it lives in the OS
/// credential store (see `assist::key`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistSettings {
    /// Check each changed file against the workspace's task and for risky edits. Sends diffs.
    pub review_changes: bool,
    /// Suggest a harness and an effort in the composer. Sends the message being typed, and the
    /// harnesses' "Good at" descriptions.
    pub suggest_in_composer: bool,
    /// With the review, also tell Jev what the agents reported about each file: reported
    /// written by which agent, written while one ran a command, or reported by none. Only the
    /// words the Changes list shows; no tool, time or command. Off by default: it changes what
    /// leaves the machine.
    pub send_provenance: bool,
    /// Ask Jev whether each memory proposal repeats or contradicts an approved entry. Sends the
    /// proposal and the project's approved entries. Off by default, for the same reason.
    pub check_memory: bool,
    /// How sure the model must be before Yardsort acts on an answer. See [`Thresholds`].
    #[serde(flatten)]
    pub thresholds: Thresholds,
}

impl AssistSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Having a model write a commit message or a pull request. See [`crate::draft`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftSettings {
    /// Offer the button at all. On, because it costs nothing until it is pressed; switching it
    /// off is for people who would rather not be offered.
    pub enabled: bool,
    /// The model the API key path asks for. Ignored when an agent does the writing — that one
    /// uses whatever the agent itself is configured to use.
    pub model: String,
    /// The harness that writes workflow files. None chooses the first installed writer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_harness_id: Option<String>,
    /// The user's own instructions for naming a new workspace, in place of
    /// [`crate::draft::NAME_SYSTEM`]. None follows the built-in, so a change to it reaches
    /// everyone who never edited theirs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_instructions: Option<String>,
}

impl Default for DraftSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: crate::draft::DEFAULT_MODEL.to_owned(),
            workflow_harness_id: None,
            name_instructions: None,
        }
    }
}

impl DraftSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Agent activity: the local record of what was started and how it ended. See
/// [`crate::activity`]. Nothing here leaves the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivitySettings {
    /// Record when a harness, shell or run command starts and exits in a workspace. On by
    /// default: it is what Yardsort already knew, kept.
    pub record_lifecycle: bool,
    /// Show the experimental activity timeline in a workspace's footer.
    pub show_timeline: bool,
    /// Give Yardsort's own launches of Claude Code a settings file whose hooks report what it
    /// does — prompts, tools, turns, the session — as metadata. Off by default: it is the
    /// agent's cooperation, asked for per launch, and needs `record_lifecycle`.
    pub capture_claude: bool,
    /// Give Yardsort's own launches of Codex a `notify` program that reports each turn, and
    /// read the turn's commands, file changes and token usage from Codex's own session file.
    /// Off by default, for the same reasons.
    pub capture_codex: bool,
    /// Give Yardsort's own launches of OpenCode a plugin, through its environment, that
    /// reports what it does. Off by default, for the same reasons.
    pub capture_opencode: bool,
    /// Read Grok's own session directory — its event log, usage and summary — for Yardsort's
    /// own launches of Grok. Nothing is given to Grok; it is read. Off by default all the same.
    pub capture_grok: bool,
    /// Give Yardsort's own launches of OMP an extension, on the command line for that launch,
    /// that reports what it does. Off by default, for the same reasons.
    pub capture_omp: bool,
    /// The same for pi, whose extension API OMP's is a fork of.
    pub capture_pi: bool,
    /// Give Yardsort's own launches of the Cursor agent a plugin directory, on the command line
    /// for that launch, whose hooks report what it does. Off by default, for the same reasons.
    pub capture_cursor: bool,
}

impl Default for ActivitySettings {
    fn default() -> Self {
        Self {
            record_lifecycle: true,
            show_timeline: false,
            capture_claude: false,
            capture_codex: false,
            capture_opencode: false,
            capture_grok: false,
            capture_omp: false,
            capture_pi: false,
            capture_cursor: false,
        }
    }
}

impl ActivitySettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSettings {
    /// Where worktrees are created: `<root>/<project>/<workspace>`. `None` means
    /// `~/yardsort`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_root: Option<String>,
    /// New branches are named `<prefix>/<workspace>`; empty means no prefix.
    pub branch_prefix: String,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            worktree_root: None,
            branch_prefix: DEFAULT_BRANCH_PREFIX.to_owned(),
        }
    }
}

impl WorkspaceSettings {
    /// The message to show if these cannot be saved.
    pub fn validate(&self) -> Result<(), String> {
        let prefix = &self.branch_prefix;
        let bad_ref = prefix.starts_with(['/', '-', '.'])
            || prefix.ends_with(['/', '.'])
            || prefix.contains("..")
            || prefix.contains("//")
            || prefix.ends_with(".lock")
            || prefix
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\@{".contains(c));
        if bad_ref {
            return Err(format!("\"{prefix}\" cannot be part of a git branch name."));
        }
        if let Some(root) = &self.worktree_root {
            if !Path::new(root).is_absolute() {
                return Err("The worktree folder must be an absolute path.".into());
            }
        }
        Ok(())
    }

    /// The full branch name for a workspace called `name`.
    pub fn branch_for(&self, name: &str) -> String {
        if self.branch_prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.branch_prefix)
        }
    }

    /// The workspace name a branch suggests: the branch without our prefix.
    pub fn name_from_branch<'a>(&self, branch: &'a str) -> &'a str {
        if self.branch_prefix.is_empty() {
            return branch;
        }
        branch
            .strip_prefix(&self.branch_prefix)
            .and_then(|rest| rest.strip_prefix('/'))
            // Branches from when the app was Switchyard and the prefix `sy`.
            .or_else(|| crate::legacy::strip_old_branch_prefix(branch))
            .unwrap_or(branch)
    }
}

pub struct SettingsFile {
    path: PathBuf,
    state: Mutex<Loaded>,
}

struct Loaded {
    settings: Settings,
    /// Why the file on disk was not used, if it was not.
    problem: Option<String>,
}

impl SettingsFile {
    /// Read `path`. A missing file means defaults; an unreadable one means defaults *and* a
    /// reported problem, with the file left untouched until the user saves something.
    pub fn load(path: PathBuf) -> Self {
        let (settings, problem) = match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Settings>(&text) {
                Ok(settings) => (settings, None),
                Err(error) => (
                    Settings::default(),
                    Some(format!("{} could not be read: {error}", path.display())),
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Settings::default(), None)
            }
            Err(error) => (
                Settings::default(),
                Some(format!("{} could not be read: {error}", path.display())),
            ),
        };
        Self {
            path,
            state: Mutex::new(Loaded { settings, problem }),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.lock().problem.clone()
    }

    /// Change the settings and write them out. Nothing changes in memory unless the write
    /// succeeded.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> std::io::Result<Settings> {
        let mut state = self.lock();
        let mut next = state.settings.clone();
        change(&mut next);

        if state.problem.is_some() && self.path.exists() {
            // Never destroy a file we failed to understand; the user may want their edits back.
            std::fs::rename(&self.path, self.path.with_extension("toml.unreadable"))?;
        }
        write_atomically(&self.path, &render(&next))?;
        state.settings = next.clone();
        state.problem = None;
        Ok(next)
    }

    fn lock(&self) -> MutexGuard<'_, Loaded> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn render(settings: &Settings) -> String {
    let body = toml::to_string_pretty(settings).expect("settings are plain data");
    format!(
        "# Yardsort settings. Edited by the app — comments here are not preserved.\n\
         # Only values that differ from the defaults are stored; delete an entry to restore it.\n\n{body}"
    )
}

/// Write to a sibling file, then rename over the target, so a crash never leaves half a file.
fn write_atomically(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, contents)?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("settings.toml");
        (dir, path)
    }

    #[test]
    fn terminals_have_a_ceiling_unless_it_is_turned_off() {
        let read = |text: &str| toml::from_str::<Settings>(text).unwrap().terminals;
        assert_eq!(read("").memory_share(), Some(75));
        assert_eq!(
            read("[terminals]\nmemory_percent = 50").memory_share(),
            Some(50)
        );
        assert_eq!(
            read("[terminals]\nlimit_memory = false").memory_share(),
            None
        );
        // Only a hand writes these.
        assert_eq!(
            read("[terminals]\nmemory_percent = 0").memory_share(),
            Some(10)
        );
        assert_eq!(
            read("[terminals]\nmemory_percent = 200").memory_share(),
            Some(95)
        );
        // What Settings shows, and sends back when the switch is turned: always one it can save.
        let off = read("[terminals]\nlimit_memory = false\nmemory_percent = 5");
        assert_eq!((off.memory_share(), off.percent()), (None, 10));
        assert!(!render(&Settings::default()).contains("[terminals]"));
    }

    #[test]
    fn legacy_custom_harnesses_keep_their_identity_and_blank_fields_after_an_upgrade() {
        use crate::harness::{self, HarnessDef, LaunchValues};
        let (dir, _) = file();
        let path = dir.path().join("settings.toml");
        // This is what the old save path wrote: only differences from HarnessDef::custom.
        std::fs::write(&path, "[[harness]]\nid = \"omp\"\n[[harness]]\nid = \"cursor\"\n[[harness]]\nid = \"pi\"\nresume_args = [\"--continue\"]\n").unwrap();
        let file = SettingsFile::load(path.clone());
        assert!(file.problem().is_none());
        for id in ["omp", "cursor", "pi"] {
            let resolved = harness::resolve_all(&file.get().harnesses)
                .into_iter()
                .find(|h| h.def.id == id)
                .unwrap();
            assert!(!resolved.builtin && !resolved.modified);
            let mut expected = HarnessDef::custom(id);
            if id == "pi" {
                expected.resume_args = vec!["--continue".into()];
            }
            assert_eq!(resolved.def, expected);
            assert_eq!(
                resolved.def.continue_args(&LaunchValues::default(), false),
                expected.resume_args
            );
            expected.label = format!("My {id}");
            file.update(|s| harness::save_override(&mut s.harnesses, &expected))
                .unwrap();
            let reloaded = SettingsFile::load(path.clone());
            assert_eq!(harness::find(id, &reloaded.get().harnesses), Some(expected));
            assert_eq!(
                reloaded
                    .get()
                    .harnesses
                    .iter()
                    .find(|h| h.id == id)
                    .unwrap()
                    .builtin,
                Some(false)
            );
        }
    }

    #[test]
    fn new_builtin_overrides_follow_builtin_defaults_after_saving_and_reloading() {
        use crate::harness;
        let (_dir, path) = file();
        let file = SettingsFile::load(path.clone());
        for id in ["omp", "cursor", "pi"] {
            let base = harness::find(id, &[]).unwrap();
            let mut wanted = base.clone();
            wanted.label = format!("My {id}");
            file.update(|s| harness::save_override(&mut s.harnesses, &wanted))
                .unwrap();
            let loaded = SettingsFile::load(path.clone());
            let settings = loaded.get();
            let resolved = harness::resolve_all(&settings.harnesses)
                .into_iter()
                .find(|h| h.def.id == id)
                .unwrap();
            assert!(resolved.builtin && resolved.modified);
            assert_eq!(resolved.def, wanted);
            let entry = settings.harnesses.iter().find(|h| h.id == id).unwrap();
            assert_eq!(entry.builtin, Some(true));
            assert_eq!(entry.session_args, None);
            file.update(|s| harness::save_override(&mut s.harnesses, &base))
                .unwrap();
            assert!(!file.get().harnesses.iter().any(|h| h.id == id));
        }
    }

    #[test]
    fn a_missing_file_means_defaults_and_is_not_created_by_reading() {
        let (_dir, path) = file();
        let settings = SettingsFile::load(path.clone());
        assert_eq!(settings.get(), Settings::default());
        assert_eq!(settings.get().workspaces.branch_prefix, "ys");
        assert_eq!(settings.problem(), None);
        assert!(!path.exists());
    }

    #[test]
    fn changes_survive_a_reload_and_only_differences_are_written() {
        let (_dir, path) = file();
        SettingsFile::load(path.clone())
            .update(|s| {
                s.workspaces.branch_prefix = "wip".into();
                s.harnesses.push(HarnessOverride {
                    id: "claude".into(),
                    command: Some("/opt/claude".into()),
                    ..Default::default()
                });
            })
            .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("branch_prefix = \"wip\"") && text.contains("[[harness]]"),
            "{text}"
        );
        assert!(
            !text.contains("worktree_root") && !text.contains("model_args"),
            "{text}"
        );

        let reloaded = SettingsFile::load(path).get();
        assert_eq!(reloaded.workspaces.branch_prefix, "wip");
        assert_eq!(
            reloaded.harnesses[0].command.as_deref(),
            Some("/opt/claude")
        );
    }

    #[test]
    fn assist_switches_and_thresholds_round_trip_and_stay_out_of_the_file_until_changed() {
        let (_dir, path) = file();
        let settings = SettingsFile::load(path.clone());
        assert_eq!(settings.get().assist.thresholds, Thresholds::default());

        settings
            .update(|s| {
                s.assist.review_changes = true;
                s.assist.thresholds.flag_at_percent = 80;
            })
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("review_changes = true"), "{text}");
        assert!(text.contains("flag_at_percent = 80"), "{text}");

        let reloaded = SettingsFile::load(path).get().assist;
        assert!(reloaded.review_changes && !reloaded.suggest_in_composer);
        assert_eq!(reloaded.thresholds.flag_at_percent, 80);
        assert_eq!(
            reloaded.thresholds.off_task_at_percent,
            Thresholds::default().off_task_at_percent,
            "a threshold nobody touched keeps the default"
        );
    }

    #[test]
    fn workflow_writer_defaults_to_automatic_and_survives_reload() {
        let (_dir, path) = file();
        let file = SettingsFile::load(path.clone());
        assert_eq!(file.get().draft.workflow_harness_id, None);
        file.update(|s| s.draft.workflow_harness_id = Some("codex".into()))
            .unwrap();
        assert_eq!(
            SettingsFile::load(path.clone())
                .get()
                .draft
                .workflow_harness_id
                .as_deref(),
            Some("codex")
        );
        file.update(|s| s.draft.workflow_harness_id = None).unwrap();
        assert_eq!(
            SettingsFile::load(path.clone())
                .get()
                .draft
                .workflow_harness_id,
            None
        );
        assert!(!std::fs::read_to_string(path)
            .unwrap()
            .contains("workflow_harness_id"));
    }

    #[test]
    fn the_dashboard_is_left_out_until_it_is_set_so_each_program_keeps_its_own_default() {
        let (_dir, path) = file();
        let file = SettingsFile::load(path.clone());
        // Unset, and so neither on nor off: `yardsort-host` serves it, the app does not.
        assert_eq!(file.get().dashboard.enabled, None);
        assert_eq!(file.get().dashboard.port(), DEFAULT_DASHBOARD_PORT);
        file.update(|s| s.general.notify_when_quiet = false)
            .unwrap();
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("dashboard"));

        file.update(|s| {
            s.dashboard.enabled = Some(false);
            s.dashboard.tunnel = TunnelSettings {
                enabled: true,
                subdomain: Some("build-box".into()),
                ..TunnelSettings::default()
            };
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[dashboard]\nenabled = false\n"), "{text}");
        assert!(
            text.contains("[dashboard.tunnel]\nenabled = true\nsubdomain = \"build-box\"\n"),
            "{text}"
        );
        // No token is kept: there is no place for one.
        assert!(!text.contains("token"), "{text}");
        let kept = SettingsFile::load(path.clone()).get().dashboard;
        assert_eq!(kept, file.get().dashboard);

        // Written by hand, with only a port.
        std::fs::write(&path, "[dashboard]\nport = 30000\n").unwrap();
        let by_hand = SettingsFile::load(path).get().dashboard;
        assert_eq!((by_hand.enabled, by_hand.port()), (None, 30000));
        assert!(!by_hand.tunnel.enabled);
    }

    #[test]
    fn the_remote_server_last_used_is_kept_under_its_own_heading() {
        let (_dir, path) = file();
        let file = SettingsFile::load(path.clone());
        assert!(!std::fs::read_to_string(&path)
            .unwrap_or_default()
            .contains("[remote]"));
        file.update(|s| {
            s.remote = RemoteSettings {
                server_url: Some("https://remote.example.com".into()),
                name: Some("Workstation".into()),
                left_host: Some(LeftHost {
                    server_id: "srv".into(),
                    host_id: "h".into(),
                    device_id: "d".into(),
                }),
                projects_dir: None,
                ask_first: None,
                stay_reachable: None,
            }
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(
            "[remote]\nserver_url = \"https://remote.example.com\"\nname = \"Workstation\""
        ));
        let kept = SettingsFile::load(path).get().remote;
        assert_eq!(kept.name.as_deref(), Some("Workstation"));
        assert_eq!(kept.left_host.unwrap().host_id, "h");
    }

    #[test]
    fn a_computer_asks_before_a_device_gets_in_unless_a_file_that_reads_says_not_to() {
        let (_dir, path) = file();
        assert!(RemoteSettings::default().asks_first());
        let file = SettingsFile::load(path.clone());
        file.update(|s| s.remote.ask_first = Some(false)).unwrap();
        assert!(!SettingsFile::load(path.clone()).get().remote.asks_first());
        // The same file, no longer readable: every device waits for a person again.
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{text}\n[broken")).unwrap();
        assert!(SettingsFile::load(path).get().remote.asks_first());
    }

    #[test]
    fn a_hand_written_file_with_unknown_keys_and_gaps_still_loads() {
        let (_dir, path) = file();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "future_feature = true\n\n[[harness]]\nid = \"aider\"\ncommand = \"aider\"\nprompt_args = [\"--message\", \"{prompt}\"]\n",
        )
        .unwrap();
        let settings = SettingsFile::load(path);
        assert_eq!(settings.problem(), None);
        assert_eq!(settings.get().harnesses[0].id, "aider");
        assert_eq!(settings.get().workspaces, WorkspaceSettings::default());
    }

    #[test]
    fn a_broken_file_is_reported_and_set_aside_not_overwritten() {
        let (_dir, path) = file();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[workspaces\nbranch_prefix = ").unwrap();

        let settings = SettingsFile::load(path.clone());
        assert!(settings.problem().unwrap().contains("could not be read"));
        assert_eq!(settings.get(), Settings::default());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[workspaces\nbranch_prefix = ",
            "untouched"
        );

        settings
            .update(|s| s.workspaces.branch_prefix = "x".into())
            .unwrap();
        assert_eq!(settings.problem(), None);
        let kept = std::fs::read_to_string(path.with_extension("toml.unreadable")).unwrap();
        assert_eq!(kept, "[workspaces\nbranch_prefix = ");
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("branch_prefix = \"x\""));
    }

    #[test]
    fn floor_manager_permission_is_ask_until_it_is_changed_and_then_it_round_trips() {
        let (_dir, path) = file();
        let settings = SettingsFile::load(path.clone());
        assert_eq!(
            settings.get().floor_manager.level,
            crate::coordinator::FloorManagerLevel::Ask
        );
        assert!(!path.exists(), "the default is not written");

        settings
            .update(|s| s.floor_manager.level = crate::coordinator::FloorManagerLevel::ReadOnly)
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("level = \"read-only\""), "{text}");
        assert_eq!(
            SettingsFile::load(path.clone()).get().floor_manager.level,
            crate::coordinator::FloorManagerLevel::ReadOnly
        );

        // Back to the default: the section leaves the file, as every other default does.
        SettingsFile::load(path.clone())
            .update(|s| s.floor_manager.level = crate::coordinator::FloorManagerLevel::Ask)
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("floor_manager"), "{text}");
    }

    #[test]
    fn branch_prefixes_are_checked_and_applied() {
        let with = |prefix: &str| WorkspaceSettings {
            branch_prefix: prefix.into(),
            ..Default::default()
        };
        for ok in ["ys", "", "joao/wip", "feature"] {
            assert!(with(ok).validate().is_ok(), "{ok:?}");
        }
        for bad in ["has space", "/lead", "trail/", "a..b", "x~y", "-dash", "q?"] {
            assert!(with(bad).validate().is_err(), "{bad:?}");
        }
        assert_eq!(with("ys").branch_for("fix"), "ys/fix");
        assert_eq!(with("").branch_for("fix"), "fix");
        assert_eq!(with("ys").name_from_branch("ys/fix"), "fix");
        assert_eq!(
            with("ys").name_from_branch("system"),
            "system",
            "a prefix is a whole path part"
        );
        assert_eq!(with("").name_from_branch("ys/fix"), "ys/fix");

        let relative = WorkspaceSettings {
            worktree_root: Some("relative/dir".into()),
            ..Default::default()
        };
        assert!(relative.validate().is_err());
    }
}
