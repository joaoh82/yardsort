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
use serde_json::{Map, Value};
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

/// The models to offer for `harness` in `folder`, the workspace or project it would start in:
/// those the user added to its settings, then the agent's own, in its order. The models a
/// built-in ships with are only a guess at the agent's, so they stand in when it gives none.
///
/// No code of the project's is run for it, as starting the agent there might: a project is often
/// someone else's, and this happens when the composer opens. What its files say about models is
/// read as data instead ([`claude_settings`], [`OpencodeLimits`]).
pub fn offered(
    harness: &Resolved,
    env: &ShellEnv,
    home: &Path,
    folder: Option<&Path>,
) -> HarnessModels {
    let (own, problem) = match listed_by_agent(harness, env, home, folder) {
        Some(Ok(own)) => (own, None),
        Some(Err(why)) => (vec![], Some(why)),
        None => {
            return HarnessModels {
                models: named(&harness.def.models),
                problem: None,
            }
        }
    };
    if problem.is_some() {
        return HarnessModels {
            models: named(&harness.def.models),
            problem,
        };
    }
    let shipped = crate::harness::builtin()
        .into_iter()
        .find(|def| def.id == harness.def.id)
        .map(|def| def.models)
        .unwrap_or_default();
    let mut models = named(&harness.def.models);
    models.retain(|added| {
        !shipped.contains(&added.id)
            && !own
                .iter()
                .any(|m| m.id == added.id || m.alias.as_ref() == Some(&added.id))
    });
    models.extend(own);
    HarnessModels { models, problem }
}

fn named(ids: &[String]) -> Vec<ModelChoice> {
    ids.iter().map(|id| ModelChoice::named(id, "")).collect()
}

type Listed = Result<Vec<ModelChoice>, String>;

/// `None` for a harness there is no way to ask: one the user added, or one not installed.
fn listed_by_agent(
    harness: &Resolved,
    env: &ShellEnv,
    home: &Path,
    folder: Option<&Path>,
) -> Option<Listed> {
    if !harness.builtin {
        return None;
    }
    let def = &harness.def;
    let asking = Asking::of(&def.id)?;
    let project = folder.unwrap_or(home);
    // Claude Code is told to leave the project's settings alone, and Codex reads them only once
    // the user trusts the project. The others would load plugins and extensions from it.
    let cwd = match def.id.as_str() {
        "claude" | "codex" => project,
        _ => home,
    };
    let path = env.find_program(&def.command, cwd)?;

    let mut args: Vec<String> = vec![];
    if def.id == "claude" {
        args.extend(asking.args.iter().map(|arg| (*arg).to_owned()));
        match claude_settings(&def.base_args, project) {
            Ok(settings) => args.extend(settings),
            Err(why) => return Some(Err(why)),
        }
    } else {
        // A launch can start with a subcommand such as `codex exec` or a prompt option.
        // Only forward options known to leave this agent in its model-listing mode.
        if !listing_base_args(&def.id, &def.base_args) {
            return Some(Err(format!(
                "{} has custom base arguments. Using its configured model suggestions.",
                def.label
            )));
        }
        args.extend(def.base_args.iter().cloned());
        args.extend(asking.args.iter().map(|arg| (*arg).to_owned()));
    }
    if def.id == "opencode" {
        match crate::activity::opencode::major_version(env, &def.command, cwd) {
            // Without it, OpenCode 2 starts its shared service to answer, and leaves it running.
            Some(major) if major >= 2 => {
                if !args.iter().any(|arg| arg == "--standalone") {
                    args.push("--standalone".into());
                }
            }
            Some(_) => {}
            None => {
                return Some(Err(format!(
                    "Which version of {} this is could not be told, so it was not asked for its models.",
                    def.label
                )))
            }
        }
    }
    let listed = ask(&def.label, path, args, &asking, env, cwd);
    if def.id != "opencode" {
        return Some(listed);
    }
    Some(listed.and_then(|models| {
        let models = OpencodeLimits::of(project).apply(models);
        if models.is_empty() {
            return Err(format!(
                "This project's settings leave {} no models.",
                def.label
            ));
        }
        Ok(models)
    }))
}

fn listing_base_args(agent: &str, args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match (agent, arg.split_once('=').map_or(arg, |(name, _)| name)) {
            ("codex", "-p" | "--profile" | "-c" | "--config") => {
                let value = arg
                    .split_once('=')
                    .map(|(_, value)| value)
                    .or_else(|| args.next());
                if value.is_none_or(|value| value.is_empty() || value.starts_with('-')) {
                    return false;
                }
            }
            ("opencode", "--standalone") if arg == "--standalone" => {}
            _ => return false,
        }
    }
    true
}

/// What the agent lists, asked again only once the last answer to the same question is old.
fn ask(
    label: &str,
    path: PathBuf,
    args: Vec<String>,
    asking: &Asking,
    env: &ShellEnv,
    cwd: &Path,
) -> Listed {
    type Key = (PathBuf, Option<SystemTime>, Vec<String>, PathBuf);
    type Asked = HashMap<Key, (Instant, Listed)>;
    static ASKED: OnceLock<Mutex<Asked>> = OnceLock::new();
    let fresh = |(when, listed): &(Instant, Listed)| {
        when.elapsed() < if listed.is_ok() { FRESH } else { FRESH_PROBLEM }
    };

    // An update is a different file, or the same one changed: either way, asked again.
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let key = (path.clone(), modified, args, cwd.to_path_buf());
    let asked = ASKED.get_or_init(Default::default);
    if let Ok(asked) = asked.lock() {
        if let Some(answer) = asked.get(&key).filter(|answer| fresh(answer)) {
            return answer.1.clone();
        }
    }
    let mut command = Program::at(path, env).command(cwd);
    command
        .args(&key.2)
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR");
    let listed = match output_within(&mut command, asking.input, LIMIT) {
        None => Err(format!("{label} did not answer in time.")),
        Some(printed) if printed.success => {
            (asking.read)(&printed.stdout).ok_or_else(|| why(label, &printed.stderr))
        }
        Some(printed) => Err(why(label, &printed.stderr)),
    };
    if let Ok(mut asked) = asked.lock() {
        // One entry per folder and settings: let go of those nothing will read again.
        asked.retain(|_, answer| fresh(answer));
        asked.insert(key, (Instant::now(), listed.clone()));
    }
    listed
}

/// The options that give Claude Code the settings a launch in `project` would have, as far as
/// they bear on models. Only the user's own settings are loaded by it: a project's can name
/// programs to run (`apiKeyHelper`), which `--print` runs without asking about trust. The limit a
/// project puts on models is read here and passed on, with the file or text the harness's own
/// `--settings` names. Hooks are off.
fn claude_settings(base_args: &[String], project: &Path) -> Result<Vec<String>, String> {
    let given = |name: &str| {
        base_args.iter().enumerate().rev().find_map(|(i, arg)| {
            if arg == name {
                return base_args.get(i + 1).map(String::as_str);
            }
            arg.strip_prefix(name)?.strip_prefix('=')
        })
    };
    let mut settings = match given("--settings") {
        None => Map::new(),
        Some(text) => {
            let text = if text.trim_start().starts_with('{') {
                text.to_owned()
            } else {
                std::fs::read_to_string(project.join(text)).map_err(|error| {
                    format!("{text}, its --settings, could not be read: {error}")
                })?
            };
            match serde_json::from_str(&text) {
                // A file may also contain credentials or a command to obtain them. Only
                // carry model data into this automatic probe's process arguments.
                Ok(Value::Object(settings)) if settings.keys().all(|key| {
                    matches!(key.as_str(), "model" | "availableModels" | "modelOverrides" | "disableAllHooks")
                }) => settings,
                Ok(Value::Object(_)) => return Err(
                    "The Claude Code --settings include additional settings. Using the configured model suggestions.".into()
                ),
                _ => return Err("Its --settings are not JSON settings.".into()),
            }
        }
    };
    let sources = given("--setting-sources").unwrap_or("user,project,local");
    let loads = |source: &str| sources.split(',').any(|s| s.trim() == source);
    for (source, file) in [
        ("project", "settings.json"),
        ("local", "settings.local.json"),
    ] {
        if !loads(source) {
            continue;
        }
        let read = read_config(&project.join(".claude").join(file));
        if let Some(Value::Array(limit)) =
            read.and_then(|mut v| Some(v.get_mut("availableModels")?.take()))
        {
            // Claude Code puts lists from several settings together.
            let all = settings
                .entry("availableModels")
                .or_insert_with(|| Value::Array(vec![]));
            if let Value::Array(all) = all {
                let more: Vec<Value> = limit.into_iter().filter(|m| !all.contains(m)).collect();
                all.extend(more);
            }
        }
    }
    settings.insert("disableAllHooks".into(), Value::Bool(true));
    Ok(vec![
        "--setting-sources".into(),
        if loads("user") { "user" } else { "" }.into(),
        "--settings".into(),
        Value::Object(settings).to_string(),
    ])
}

/// What a project's OpenCode config says about which models there are. OpenCode itself is asked
/// outside the project, whose plugins it would otherwise load and run.
#[derive(Debug, Default)]
struct OpencodeLimits {
    disabled: Vec<String>,
    /// When given, the only providers there are.
    enabled: Option<Vec<String>>,
    /// Models of providers the project sets up itself.
    added: Vec<ModelChoice>,
}

impl OpencodeLimits {
    fn of(project: &Path) -> Self {
        let strings = |value: &Value| -> Option<Vec<String>> {
            let list = value.as_array()?.iter();
            Some(list.filter_map(|v| v.as_str().map(str::to_owned)).collect())
        };
        let mut limits = Self::default();
        for dir in [project.to_path_buf(), project.join(".opencode")] {
            for file in ["opencode.json", "opencode.jsonc"] {
                let Some(config) = read_config(&dir.join(file)) else {
                    continue;
                };
                limits
                    .disabled
                    .extend(strings(&config["disabled_providers"]).unwrap_or_default());
                limits.enabled = strings(&config["enabled_providers"]).or(limits.enabled);
                for (provider, set_up) in config["provider"].as_object().into_iter().flatten() {
                    for (model, about) in set_up["models"].as_object().into_iter().flatten() {
                        limits.added.push(ModelChoice::named(
                            &format!("{provider}/{model}"),
                            about["name"].as_str().unwrap_or_default(),
                        ));
                    }
                }
            }
        }
        limits
    }

    fn apply(self, mut models: Vec<ModelChoice>) -> Vec<ModelChoice> {
        for added in self.added {
            if !models.iter().any(|m| m.id == added.id) {
                models.push(added);
            }
        }
        models.retain(|model| {
            let provider = model.id.split('/').next().unwrap_or_default();
            !self.disabled.iter().any(|p| p == provider)
                && self
                    .enabled
                    .as_ref()
                    .is_none_or(|only| only.iter().any(|p| p == provider))
        });
        models
    }
}

/// A JSON file, with the comments and trailing commas agents' config files may have. `None` when
/// there is none or it cannot be read, which is for the agent to complain of when it starts.
fn read_config(path: &Path) -> Option<Value> {
    serde_json::from_str(&plain_json(&std::fs::read_to_string(path).ok()?)).ok()
}

fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted => {
                out.push(c);
                out.extend(chars.next());
            }
            '"' => {
                quoted = !quoted;
                out.push(c);
            }
            '/' if !quoted && chars.peek() == Some(&'/') => {
                while chars.peek().is_some_and(|c| *c != '\n') {
                    chars.next();
                }
            }
            '/' if !quoted && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            '}' | ']' if !quoted => {
                let kept = out.trim_end();
                if kept.ends_with(',') {
                    out.truncate(kept.len() - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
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
                    // Opening a list must not start MCP servers. Its hooks: `claude_settings`.
                    "--strict-mcp-config",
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
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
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
            let offered = offered(&harness, &env(), dir.path(), None);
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

        /// A `claude` that lists one model and keeps the arguments it was given.
        fn one_model(dir: &Path) -> PathBuf {
            let stub = dir.join("claude");
            executable(
                &stub,
                format!(
                    r#"#!/bin/sh
printf '%s\n' "$@" > '{}/args'
echo '{{"type":"control_response","response":{{"response":{{"models":[{{"value":"haiku","resolvedModel":"claude-haiku-5-5"}}]}}}}}}'
"#,
                    dir.display()
                ),
            );
            stub
        }

        #[test]
        fn the_shipped_aliases_stay_out_of_a_list_the_agent_restricts() {
            let dir = tempfile::tempdir().unwrap();
            let shipped = ["fable", "opus", "sonnet", "haiku", "mine"];
            let harness = harness("claude", &one_model(dir.path()), &shipped);
            let offered = offered(&harness, &env(), dir.path(), None);
            assert_eq!(ids(&offered.models), ["mine", "claude-haiku-5-5"]);
        }

        #[test]
        fn a_default_only_claude_list_stays_empty_with_the_shipped_suggestions() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("claude");
            // Claude Code 2.1.346 with availableModels: [] (only the model fields retained).
            executable(
                &stub,
                r#"#!/bin/sh
echo '{"type":"control_response","response":{"response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-5"}]}}}'
"#,
            );
            let harness = harness("claude", &stub, &["fable", "opus", "sonnet", "haiku"]);
            let offered = offered(&harness, &env(), dir.path(), None);
            assert_eq!(offered.problem, None);
            assert!(offered.models.is_empty());
        }

        #[test]
        fn claude_code_gets_the_projects_limit_and_the_harness_settings_but_not_the_projects_programs(
        ) {
            let dir = tempfile::tempdir().unwrap();
            let project = dir.path().join("project");
            std::fs::create_dir_all(project.join(".claude")).unwrap();
            std::fs::write(
                project.join(".claude/settings.json"),
                r#"{"availableModels":["haiku"],"apiKeyHelper":"touch ran"}"#,
            )
            .unwrap();
            let team = dir.path().join("team.json");
            std::fs::write(&team, r#"{"availableModels":["sonnet"],"model":"sonnet"}"#).unwrap();
            let mut harness = harness("claude", &one_model(dir.path()), &[]);
            harness.def.base_args = vec![
                "--worktree".into(),
                "--settings".into(),
                team.to_string_lossy().into_owned(),
            ];
            let listed = offered(&harness, &env(), dir.path(), Some(&project));
            assert_eq!(listed.problem, None);
            let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
            let args: Vec<&str> = args.lines().collect();
            let after = |name: &str| args[args.iter().position(|a| *a == name).unwrap() + 1];
            assert_eq!(after("--setting-sources"), "user");
            let settings: Value = serde_json::from_str(after("--settings")).unwrap();
            assert_eq!(
                settings,
                serde_json::json!({
                    "availableModels": ["sonnet", "haiku"],
                    "model": "sonnet",
                    "disableAllHooks": true,
                })
            );
            assert!(!args.contains(&"--worktree"), "it would make one");

            // A settings file with environment values stays out of the probe's argv.
            std::fs::write(&team, r#"{"env":{"TEAM_ACCOUNT":"example"}}"#).unwrap();
            std::fs::remove_file(dir.path().join("args")).unwrap();
            let listed = offered(&harness, &env(), dir.path(), Some(&project));
            assert!(listed.problem.unwrap().contains("additional settings"));
            assert!(!dir.path().join("args").exists());

            // Settings that cannot be read are not guessed past.
            std::fs::remove_file(&team).unwrap();
            harness.def.models = vec!["opus".into()];
            let listed = offered(&harness, &env(), dir.path(), Some(&project));
            assert_eq!(ids(&listed.models), ["opus"]);
            assert!(listed.problem.unwrap().contains("could not be read"));
        }

        #[test]
        fn codex_is_asked_with_its_config_overrides_and_only_with_listing_options() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("codex");
            executable(
                &stub,
                format!(
                    "#!/bin/sh\necho \"$@\" > '{}/args'\ncat '{}'\n",
                    dir.path().display(),
                    fixture("codex-0.177.3.json")
                ),
            );
            let mut harness = harness("codex", &stub, &["team-model"]);
            harness.def.base_args = vec!["-c".into(), "model_catalog_json=work.json".into()];
            offered(&harness, &env(), dir.path(), None);
            let args = || std::fs::read_to_string(dir.path().join("args")).unwrap();
            assert_eq!(args(), "-c model_catalog_json=work.json debug models\n");
            // A different catalog must bypass the cached answer.
            harness.def.base_args[1] = "model_catalog_json=home.json".into();
            offered(&harness, &env(), dir.path(), None);
            assert_eq!(args(), "-c model_catalog_json=home.json debug models\n");
            harness.def.base_args = vec!["exec".into()];
            let listed = offered(&harness, &env(), dir.path(), None);
            assert_eq!(ids(&listed.models), ["team-model"]);
            assert!(listed.problem.is_some());
            assert_eq!(args(), "-c model_catalog_json=home.json debug models\n");
        }

        /// An OpenCode 2 that lists two providers and says where it was run.
        fn opencode(dir: &Path, name: &str) -> PathBuf {
            let stub = dir.join(name);
            executable(
                &stub,
                format!(
                    "#!/bin/sh\n[ \"$1\" = --version ] && echo 'opencode v2.5.1' && exit\npwd >> '{}/asked'\necho opencode/a\necho other/b\n",
                    dir.display()
                ),
            );
            stub
        }

        #[test]
        fn opencode_is_asked_outside_the_project_and_its_limits_still_hold() {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().canonicalize().unwrap();
            let project = home.join("project");
            std::fs::create_dir_all(project.join(".opencode")).unwrap();
            let harness = harness("opencode", &opencode(&home, "opencode"), &[]);
            let listed = || offered(&harness, &env(), &home, Some(&project));
            assert_eq!(ids(&listed().models), ["opencode/a", "other/b"]);

            std::fs::write(
                project.join("opencode.jsonc"),
                r#"{
                    // "https://x" in a string is not a comment
                    "$schema": "https://opencode.ai/config.json",
                    "disabled_providers": ["opencode",], /* ours only */
                    "provider": { "ours": { "models": { "large": { "name": "Large" } } } },
                }"#,
            )
            .unwrap();
            let limited = listed();
            assert_eq!(ids(&limited.models), ["other/b", "ours/large"]);
            assert_eq!(limited.models[1].name, "Large");

            std::fs::write(
                project.join(".opencode/opencode.json"),
                r#"{"enabled_providers":["none"]}"#,
            )
            .unwrap();
            assert_eq!(
                listed().problem.as_deref(),
                Some("This project's settings leave OpenCode no models.")
            );
            let asked = std::fs::read_to_string(home.join("asked")).unwrap();
            assert_eq!(asked, format!("{}\n", home.display()), "once, at home");
        }

        #[test]
        fn an_opencode_whose_version_is_unknown_is_not_asked() {
            let dir = tempfile::tempdir().unwrap();
            let harness = harness("opencode", &opencode(dir.path(), "oc-wrapper"), &["a/b"]);
            let listed = offered(&harness, &env(), dir.path(), None);
            assert_eq!(ids(&listed.models), ["a/b"]);
            assert!(listed.problem.unwrap().contains("could not be told"));
            assert!(!dir.path().join("asked").exists());
        }

        #[test]
        fn an_agent_that_gives_no_list_says_why_and_the_settings_list_stays() {
            let dir = tempfile::tempdir().unwrap();
            let stub = dir.path().join("cursor-agent");
            executable(
                &stub,
                "#!/bin/sh\necho \"Error: Authentication required. Run 'agent login'.\" >&2\nexit 1\n",
            );
            let offered = offered(
                &harness("cursor", &stub, &["auto"]),
                &env(),
                dir.path(),
                None,
            );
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
            let first = offered(&harness, &env, dir.path(), None);
            assert!(!first.models.is_empty());
            assert_eq!(first, offered(&harness, &env, dir.path(), None));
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
            let offered = offered(&harness, &env(), dir.path(), None);
            assert_eq!(ids(&offered.models), ["large"]);
            assert_eq!(offered.problem, None);
            assert!(!dir.path().join("ran").exists());
        }

        /// Asks the agents installed here: `cargo test -p yardsort-core real_agents -- --ignored
        /// --nocapture`, in the project `MODELS_FOLDER` names, if it names one. For checking the
        /// formats again when an agent changes.
        #[test]
        #[ignore = "needs the agents installed"]
        fn real_agents() {
            let env = ShellEnv::resolve();
            let home = env.home_dir().unwrap();
            let folder = std::env::var_os("MODELS_FOLDER").map(PathBuf::from);
            for harness in resolve_all(&[]) {
                let started = Instant::now();
                let offered = offered(&harness, &env, &home, folder.as_deref());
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
                // What another computer would be told of them.
                let count = offered.models.len();
                let told = remote_proto::start::bounded_models(
                    offered
                        .models
                        .into_iter()
                        .map(|m| remote_proto::ModelSummary {
                            id: m.id,
                            name: Some(m.name),
                            alias: m.alias,
                        }),
                    None,
                );
                let bytes = serde_json::to_string(&told).unwrap().len();
                println!(
                    "    to a device: {} of {count}, {bytes} bytes",
                    told.models.len()
                );
            }
        }
    }
}
