//! The models an agent can run, asked of the agent itself.
//!
//! Which models there are depends on the agent's version, the account it is signed in to and the
//! providers it is set up with, and changes far more often than Yardsort ships. So each built-in
//! is asked: most have a command that prints the list, and Claude Code says it when a program
//! that drives it introduces itself. None of this sends a prompt or starts a conversation.
//!
//! What is printed is another program's, and may change. An agent that cannot be asked, or whose
//! answer is not understood, offers what the settings list for it; and a model can always be
//! named by hand. This is not "parsing agent output" in the sense the architecture forbids:
//! nothing here reads a terminal, and no status depends on it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::env::ShellEnv;
use crate::harness::Resolved;
use crate::process::output_within;
use crate::program::Program;

/// One model to choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    /// What to start the agent with, as `{model}`.
    pub id: String,
    /// What to show: the agent's own name for it, or the id when it gives none.
    pub name: String,
    /// The agent's own line about it, when it has one.
    pub description: Option<String>,
    /// A shorter name that means this model today and a newer one later: `opus`.
    pub alias: Option<String>,
}

impl ModelChoice {
    fn named(id: &str, name: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: if name.is_empty() { id } else { name }.to_owned(),
            description: None,
            alias: None,
        }
    }
}

/// What to offer for one harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModels {
    pub models: Vec<ModelChoice>,
    /// Why the agent's own list is missing, when it should have had one.
    pub problem: Option<String>,
}

/// Long enough for an agent that fetches its list, short of keeping anyone waiting on a hung one.
const LIMIT: Duration = Duration::from_secs(15);
/// How long a list is kept. Models come and go over days; signing in should show soon.
const FRESH: Duration = Duration::from_secs(10 * 60);
const FRESH_PROBLEM: Duration = Duration::from_secs(20);
/// Longest reason shown, in characters.
const MAX_WHY: usize = 200;

/// Introduces this program to Claude Code, which answers with what it can do, its models
/// included. With no message after it, the conversation ends there.
const CLAUDE_HELLO: &str =
    "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";

/// The models to offer for `harness`: those the settings list that the agent does not, which the
/// user put there on purpose, then the agent's own, in its order.
pub fn offered(harness: &Resolved, env: &ShellEnv, home: &Path) -> HarnessModels {
    let (own, problem) = match listed_by_agent(harness, env, home) {
        Some(Ok(own)) => (own, None),
        Some(Err(why)) => (vec![], Some(why)),
        None => (vec![], None),
    };
    let known = |name: &str| {
        own.iter()
            .any(|m| m.id == name || m.alias.as_deref() == Some(name))
    };
    let mut models: Vec<ModelChoice> = harness
        .def
        .models
        .iter()
        .filter(|name| !known(name))
        .map(|name| ModelChoice::named(name, ""))
        .collect();
    models.extend(own);
    HarnessModels { models, problem }
}

type Listed = Result<Vec<ModelChoice>, String>;

/// `None` for a harness there is no way to ask: one the user added, or one not installed.
fn listed_by_agent(harness: &Resolved, env: &ShellEnv, home: &Path) -> Option<Listed> {
    type Key = (String, PathBuf, Option<SystemTime>);
    static ASKED: OnceLock<Mutex<HashMap<Key, (Instant, Listed)>>> = OnceLock::new();

    if !harness.builtin {
        return None;
    }
    let def = &harness.def;
    let asking = Asking::of(&def.id)?;
    let path = env.find_program(&def.command, home)?;
    // An update is a different file, or the same one changed: either way, asked again.
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let key = (def.id.clone(), path.clone(), modified);
    let asked = ASKED.get_or_init(Default::default);
    if let Some((when, listed)) = asked.lock().ok()?.get(&key) {
        let fresh = if listed.is_ok() { FRESH } else { FRESH_PROBLEM };
        if when.elapsed() < fresh {
            return Some(listed.clone());
        }
    }

    let mut command = Program::at(path, env).command(home);
    command
        .args(asking.args)
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR");
    if def.id == "opencode"
        && crate::activity::opencode::major_version(env, &def.command, home).is_some_and(|v| v >= 2)
    {
        // Without it, OpenCode 2 starts its shared service to answer, and leaves it running.
        command.arg("--standalone");
    }
    let listed = match output_within(&mut command, asking.input, LIMIT) {
        None => Err(format!("{} did not answer in time.", def.label)),
        Some(printed) => {
            let models = (asking.read)(&printed.stdout).unwrap_or_default();
            if printed.success && !models.is_empty() {
                Ok(models)
            } else {
                Err(why(&def.label, &printed.stderr))
            }
        }
    };
    if let Ok(mut asked) = asked.lock() {
        asked.insert(key, (Instant::now(), listed.clone()));
    }
    Some(listed)
}

/// What to show when an agent gave no list: its own first words on it, when it had any.
fn why(label: &str, stderr: &str) -> String {
    match stderr.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => {
            let said: String = line.chars().take(MAX_WHY).collect();
            format!("{label} said: {said}")
        }
        None => format!("{label} listed no models."),
    }
}

/// How one agent is asked, and how its answer is read. `None` from `read`: not understood.
struct Asking {
    args: &'static [&'static str],
    input: Option<&'static str>,
    read: fn(&str) -> Option<Vec<ModelChoice>>,
}

impl Asking {
    fn of(harness: &str) -> Option<Self> {
        let plain = |args, read| {
            Some(Self {
                args,
                input: None,
                read,
            })
        };
        match harness {
            "claude" => Some(Self {
                args: &[
                    "--print",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--no-session-persistence",
                    // Opening a list must not run the user's hooks or start their MCP servers.
                    "--strict-mcp-config",
                    "--settings",
                    r#"{"disableAllHooks":true}"#,
                ],
                input: Some(CLAUDE_HELLO),
                read: read_claude,
            }),
            "codex" => plain(&["debug", "models"], read_codex),
            "grok" => plain(&["models"], read_grok),
            "opencode" => plain(&["models"], read_opencode),
            "omp" => plain(&["models", "--json"], read_omp),
            "cursor" => plain(&["models"], read_cursor),
            "pi" => plain(&["--list-models"], read_pi),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeModel {
    value: String,
    resolved_model: Option<String>,
    display_name: Option<String>,
    description: Option<String>,
}

/// The id that names `model` exactly, or the value it is listed under when that says more:
/// `opus[1m]` is a variant its resolved id may not say, and two rows may share one.
fn exact_id<'a>(model: &'a ClaudeModel, all: &[ClaudeModel]) -> &'a str {
    let same = all
        .iter()
        .filter(|m| m.resolved_model == model.resolved_model)
        .count();
    match model.resolved_model.as_deref() {
        Some(id) if same == 1 && model.value.contains('[') == id.contains('[') => id,
        _ => &model.value,
    }
}

/// Each model under the id that will still mean it when a newer one comes out, with the name
/// Claude Code's own picker uses for "the newest of these" beside it.
fn read_claude(printed: &str) -> Option<Vec<ModelChoice>> {
    let reply = printed
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["type"] == "control_response")?;
    let models: Vec<ClaudeModel> =
        serde_json::from_value(reply["response"]["response"]["models"].clone()).ok()?;
    // "Default" is choosing no model, which the picker offers itself.
    let models: Vec<ClaudeModel> = models
        .into_iter()
        .filter(|m| m.value != "default")
        .collect();
    Some(
        models
            .iter()
            .map(|model| {
                let id = exact_id(model, &models);
                ModelChoice {
                    description: model.description.clone().filter(|d| !d.is_empty()),
                    alias: (id != model.value).then(|| model.value.clone()),
                    ..ModelChoice::named(id, model.display_name.as_deref().unwrap_or_default())
                }
            })
            .collect(),
    )
}

fn read_codex(printed: &str) -> Option<Vec<ModelChoice>> {
    #[derive(Deserialize)]
    struct Catalog {
        models: Vec<Model>,
    }
    #[derive(Deserialize)]
    struct Model {
        slug: String,
        display_name: Option<String>,
        description: Option<String>,
        /// `hide` for what Codex runs by itself and leaves out of its own picker.
        visibility: Option<String>,
    }
    let catalog: Catalog = serde_json::from_str(printed).ok()?;
    Some(
        catalog
            .models
            .into_iter()
            .filter(|m| m.visibility.as_deref().is_none_or(|v| v == "list"))
            .map(|m| ModelChoice {
                description: m.description.filter(|d| !d.is_empty()),
                ..ModelChoice::named(&m.slug, m.display_name.as_deref().unwrap_or_default())
            })
            .collect(),
    )
}

fn read_omp(printed: &str) -> Option<Vec<ModelChoice>> {
    #[derive(Deserialize)]
    struct Catalog {
        models: Vec<Model>,
    }
    #[derive(Deserialize)]
    struct Model {
        /// `provider/id`: the one form `--model` matches exactly.
        selector: String,
        name: Option<String>,
    }
    let catalog: Catalog = serde_json::from_str(printed).ok()?;
    Some(
        catalog
            .models
            .iter()
            .map(|m| ModelChoice::named(&m.selector, m.name.as_deref().unwrap_or_default()))
            .collect(),
    )
}

/// `  * grok-4.6 (default)` and `  - grok-4.5`, under a heading.
fn read_grok(printed: &str) -> Option<Vec<ModelChoice>> {
    let (_, listed) = printed.split_once("Available models:")?;
    Some(
        listed
            .lines()
            .map(str::trim)
            .filter_map(|line| line.strip_prefix("* ").or(line.strip_prefix("- ")))
            .filter_map(|line| line.split_whitespace().next())
            .map(|id| ModelChoice::named(id, ""))
            .collect(),
    )
}

/// `provider/model`, one to a line and nothing else.
fn read_opencode(printed: &str) -> Option<Vec<ModelChoice>> {
    Some(
        printed
            .lines()
            .map(str::trim)
            .filter(|line| line.contains('/') && !line.contains(char::is_whitespace))
            .map(|id| ModelChoice::named(id, ""))
            .collect(),
    )
}

/// `id - Name (current, default)` between a heading and a tip, the name and the note optional.
fn read_cursor(printed: &str) -> Option<Vec<ModelChoice>> {
    let (_, listed) = printed.split_once("Available models")?;
    Some(
        listed
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take_while(|line| !line.starts_with("Tip:"))
            .filter_map(|line| {
                let line = [" (current, default)", " (current)", " (default)"]
                    .iter()
                    .find_map(|note| line.strip_suffix(note))
                    .unwrap_or(line);
                let (id, name) = line.split_once(" - ").unwrap_or((line, ""));
                (!id.contains(char::is_whitespace)).then(|| ModelChoice::named(id, name))
            })
            .collect(),
    )
}

/// A table, its first two columns the provider and the model.
fn read_pi(printed: &str) -> Option<Vec<ModelChoice>> {
    let mut lines = printed.lines();
    lines.find(|line| line.split_whitespace().take(2).eq(["provider", "model"]))?;
    Some(
        lines
            .filter_map(|line| {
                let mut columns = line.split_whitespace();
                let (provider, model) = (columns.next()?, columns.next()?);
                Some(ModelChoice::named(&format!("{provider}/{model}"), ""))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each agent really printed: `fixtures/models/README.txt`.
    macro_rules! printed {
        ($file:literal) => {
            include_str!(concat!("../fixtures/models/", $file))
        };
    }

    fn ids(models: &[ModelChoice]) -> Vec<&str> {
        models.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn claude_code_names_each_version_and_keeps_the_alias_beside_it() {
        let models = read_claude(printed!("claude-2.1.346.jsonl")).unwrap();
        assert_eq!(
            ids(&models)[..5],
            [
                "claude-opus-5-5",
                "claude-fable-5-2",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "claude-fable-5-1",
            ]
        );
        assert_eq!(models[0].name, "Opus 5.5");
        assert_eq!(models[0].alias.as_deref(), Some("opus"));
        assert_eq!(
            models[0].description.as_deref(),
            Some("For complex work and everyday tasks")
        );
        assert_eq!(models[4].alias, None);
        assert!(!ids(&models).contains(&"default"));
    }

    #[test]
    fn a_claude_code_variant_keeps_the_value_that_says_it() {
        let reply = |models: &str| {
            format!(
                r#"{{"type":"control_response","response":{{"response":{{"models":[{models}]}}}}}}"#
            )
            .replace('\n', " ")
        };
        let models = read_claude(&reply(
            r#"{"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus 5.5"},
               {"value":"opus[1m]","resolvedModel":"claude-opus-5-5","displayName":"Opus (1M)"},
               {"value":"mine"}"#,
        ))
        .unwrap();
        assert_eq!(ids(&models), ["opus", "opus[1m]", "mine"]);
        assert_eq!(models[2].name, "mine");
        assert_eq!(read_claude("Not logged in\n"), None);
    }

    #[test]
    fn codex_lists_what_its_own_picker_does() {
        let models = read_codex(printed!("codex-0.177.3.json")).unwrap();
        assert_eq!(models.len(), 9);
        assert_eq!(models[0].id, "gpt-6.2-sol");
        assert_eq!(models[0].name, "GPT-6.2-Sol");
        assert!(!ids(&models).contains(&"codex-auto-review"));
        assert_eq!(read_codex("error: unrecognized subcommand"), None);
    }

    #[test]
    fn the_others_give_what_their_model_option_takes() {
        let grok = read_grok(printed!("grok-1.0.106.txt")).unwrap();
        assert_eq!(ids(&grok), ["grok-4.6", "grok-4.5"]);

        let opencode = read_opencode(printed!("opencode-2.5.1.txt")).unwrap();
        assert_eq!(opencode[0].id, "opencode/big-pickle");
        assert_eq!(
            opencode.len(),
            printed!("opencode-2.5.1.txt").lines().count()
        );

        let omp = read_omp(printed!("omp-19.5.1.json")).unwrap();
        assert_eq!(omp[0].id, "openrouter/~anthropic/claude-fable-latest");
        assert_eq!(omp[0].name, "Claude Fable Latest");

        let pi = read_pi(printed!("pi-1.10.0.txt")).unwrap();
        assert_eq!(pi.len(), 5);
        assert_eq!(pi[0].id, "openrouter/~anthropic/claude-fable-latest");

        let cursor = read_cursor(printed!("cursor-2026.11.05-86047df.txt")).unwrap();
        let named: Vec<_> = cursor.iter().map(|m| (&*m.id, &*m.name)).collect();
        assert_eq!(
            named,
            [
                ("auto", "Auto"),
                ("claude-opus-4-8", "Claude Opus 4.8 (Thinking)"),
                ("gpt-5.5", "gpt-5.5"),
            ]
        );
    }

    #[test]
    fn every_built_in_can_be_asked() {
        for def in crate::harness::builtin() {
            assert!(Asking::of(&def.id).is_some(), "{}", def.id);
        }
    }

    /// Real processes: a stand-in that prints what the real agent printed.
    #[cfg(unix)]
    mod asked {
        use super::*;
        use crate::harness::resolve_all;
        use crate::program::testing::executable;

        fn env() -> ShellEnv {
            ShellEnv {
                vars: std::env::vars().collect(),
                source: crate::env::EnvSource::Process,
                warning: None,
            }
        }

        fn harness(id: &str, command: &Path, models: &[&str]) -> Resolved {
            let mut found = resolve_all(&[])
                .into_iter()
                .find(|h| h.def.id == id)
                .unwrap();
            found.def.command = command.to_string_lossy().into_owned();
            found.def.models = models.iter().map(|m| (*m).to_owned()).collect();
            found
        }

        fn fixture(file: &str) -> String {
            format!("{}/fixtures/models/{file}", env!("CARGO_MANIFEST_DIR"))
        }

        #[test]
        fn claude_code_is_greeted_without_hooks_and_the_settings_own_models_come_first() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("claude");
            executable(
                &stub,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\ncat > '{0}/input'\ncat '{1}'\n",
                    dir.path().display(),
                    fixture("claude-2.1.346.jsonl")
                ),
            );
            let harness = harness("claude", &stub, &["opus", "claude-opus-5", "my-gateway"]);
            let offered = offered(&harness, &env(), dir.path());
            assert_eq!(offered.problem, None);
            assert_eq!(
                ids(&offered.models)[..2],
                ["my-gateway", "claude-opus-5-5"],
                "a name the agent lists, or its alias, is not offered twice"
            );
            let read = |file: &str| std::fs::read_to_string(dir.path().join(file)).unwrap();
            assert_eq!(read("input"), CLAUDE_HELLO);
            assert!(read("args").contains(r#"{"disableAllHooks":true}"#));
        }

        #[test]
        fn an_agent_that_gives_no_list_says_why_and_the_settings_list_stays() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("cursor-agent");
            executable(
                &stub,
                "#!/bin/sh\necho \"Error: Authentication required. Run 'agent login'.\" >&2\nexit 1\n",
            );
            let offered = offered(&harness("cursor", &stub, &["auto"]), &env(), dir.path());
            assert_eq!(ids(&offered.models), ["auto"]);
            assert_eq!(
                offered.problem.as_deref(),
                Some("Cursor said: Error: Authentication required. Run 'agent login'.")
            );
        }

        #[test]
        fn a_list_is_asked_for_once_while_it_is_fresh_and_opencode_2_leaves_no_service() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("opencode");
            executable(
                &stub,
                format!(
                    "#!/bin/sh\n[ \"$1\" = --version ] && echo 'opencode v2.5.1' && exit\necho \"$@\" >> '{}/asked'\ncat '{}'\n",
                    dir.path().display(),
                    fixture("opencode-2.5.1.txt")
                ),
            );
            let harness = harness("opencode", &stub, &[]);
            let env = env();
            let first = offered(&harness, &env, dir.path());
            assert!(!first.models.is_empty());
            assert_eq!(first, offered(&harness, &env, dir.path()));
            assert_eq!(
                std::fs::read_to_string(dir.path().join("asked")).unwrap(),
                "models --standalone\n"
            );
        }

        #[test]
        fn a_harness_the_user_added_is_never_run_to_be_asked() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("claude");
            executable(
                &stub,
                format!("#!/bin/sh\ntouch '{}/ran'\n", dir.path().display()),
            );
            let mut harness = harness("claude", &stub, &["large"]);
            harness.builtin = false;
            let offered = offered(&harness, &env(), dir.path());
            assert_eq!(ids(&offered.models), ["large"]);
            assert_eq!(offered.problem, None);
            assert!(!dir.path().join("ran").exists());
        }

        /// Asks the agents installed here: `cargo test -p yardsort-core real_agents -- --ignored
        /// --nocapture`. For checking the formats again when an agent changes.
        #[test]
        #[ignore = "needs the agents installed"]
        fn real_agents() {
            let env = ShellEnv::resolve();
            let home = env.home_dir().unwrap();
            for harness in resolve_all(&[]) {
                let started = Instant::now();
                let offered = offered(&harness, &env, &home);
                println!(
                    "{}: {} models in {:?}, {:?}",
                    harness.def.id,
                    offered.models.len(),
                    started.elapsed(),
                    offered.problem
                );
                for model in offered.models.iter().take(4) {
                    println!("    {} = {} {:?}", model.name, model.id, model.alias);
                }
            }
        }
    }
}
