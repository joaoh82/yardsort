//! `yardsort-host waiting`: what waits for a person here, and their answers. A smoke test nobody has
//! approved, a workflow that asks for a yes or an answer, a check a test leaves to a person. The app
//! shows these in its window and a phone in its own; this is for the person at a terminal of this
//! computer.
//!
//! All of it is behind the guard (`guard`), as `pair` is: an agent that could approve its own test
//! would make the approval worth nothing. A decision is for what was shown: a test's file by its
//! hash, a workflow's step by its attempt, and one that has changed since is refused.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};

use remote_host::account::{self, Failure};
use remote_host::windowless::Windowless;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};
use yardsort_core::memory::short_id;
use yardsort_core::smoke::runs;
use yardsort_core::store::TestRunRow;
use yardsort_core::workflow::{self, clarify, waits};

use crate::control::{self, Ask, Reply};
use crate::profile::Profile;

/// Recorded with a decision: who made it.
const ACTOR: &str = "host";

/// One thing that waits, whole: it is decided on what this says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Waits {
    /// A smoke test whose file nobody has approved.
    Test {
        run: String,
        name: String,
        workspace: String,
        /// `cli` for an agent or a terminal, `workflow`, or `app`.
        asked_by: String,
        inputs: BTreeMap<String, String>,
        /// Each step's part of the test and what it does, in words.
        steps: Vec<(String, String)>,
        /// The names from the test environment the file uses, and those a program in it can read.
        env: Vec<String>,
        /// The project ran this test before, with another file.
        changed: bool,
        definition: String,
        hash: String,
        /// Why it cannot run, for a file that does not check out: it can only be refused.
        problem: Option<String>,
    },
    /// A check a test leaves to a person.
    Check {
        run: String,
        step: String,
        name: String,
        workspace: String,
        prompt: String,
    },
    /// A workflow that asks for a yes.
    Approval(Step),
    /// A workflow that asks a question.
    Question(Step),
}

/// A workflow's step that waits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub run: String,
    pub step: String,
    pub workflow: String,
    pub workspace: String,
    pub prompt: Option<String>,
    /// What there is to read before deciding, by name.
    pub artifacts: Vec<String>,
    /// Which time round this is, so that an answer to an earlier one is refused.
    pub attempt: u32,
    pub round: u32,
}

/// What the person decided.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "decide", rename_all = "camelCase")]
pub enum Decision {
    Test {
        run: String,
        hash: String,
        go: bool,
    },
    Check {
        run: String,
        step: String,
        passed: bool,
        note: Option<String>,
    },
    Approval {
        step: Step,
        /// `approved`, `rejected` or `changes_requested`.
        decision: String,
        note: Option<String>,
    },
    Question {
        step: Step,
        text: String,
    },
}

fn refused(message: impl Into<String>) -> Failure {
    Failure::new("not_decided", message)
}

fn unreadable(error: impl std::fmt::Display) -> Failure {
    Failure::new("remote_store", error.to_string())
}

/// How many things wait, for `status`.
pub fn count(home: &Windowless) -> usize {
    all(home).map_or(0, |waiting| waiting.len())
}

pub fn list(home: &Windowless) -> account::Result<Reply> {
    Ok(Reply::Waiting {
        waiting: all(home)?,
    })
}

fn all(home: &Windowless) -> account::Result<Vec<Waits>> {
    let store = &home.store;
    let mut waiting = Vec::new();
    for row in store.active_test_runs().map_err(unreadable)? {
        match row.status.as_str() {
            "awaiting_approval" => waiting.push(test(home, row)),
            "running" => {
                for step in store.test_steps(&row.id).map_err(unreadable)? {
                    if step.status == "waiting" {
                        waiting.push(Waits::Check {
                            run: row.id.clone(),
                            prompt: step.outputs().remove("prompt").unwrap_or_default(),
                            step: step.step_id,
                            name: row.test_name.clone(),
                            workspace: row.workspace_name.clone(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    for wait in waits::list_open(store).map_err(unreadable)? {
        let (attempt, round) = store
            .workflow_generation(&wait.run_id, &wait.step_id)
            .map_err(unreadable)?
            .unwrap_or_default();
        let question = wait.kind == waits::KIND_QUESTION;
        let step = Step {
            run: wait.run_id,
            step: wait.step_id,
            workflow: wait.workflow_name,
            workspace: wait.workspace_name,
            prompt: wait.prompt,
            artifacts: wait.artifact_refs,
            attempt,
            round,
        };
        waiting.push(if question {
            Waits::Question(step)
        } else {
            Waits::Approval(step)
        });
    }
    Ok(waiting)
}

fn test(home: &Windowless, row: TestRunRow) -> Waits {
    let mut card = (Vec::new(), Vec::new(), false, None);
    match runs::run_review(&home.store, &row) {
        Ok(review) => {
            let steps = review.steps.into_iter().map(|s| (s.phase, s.words));
            let mut env: Vec<String> = review
                .env
                .into_iter()
                .map(|used| {
                    if used.set {
                        used.name
                    } else {
                        format!("{} (not set)", used.name)
                    }
                })
                .collect();
            if review.runs_a_program {
                let all = review.environment.into_iter();
                env.extend(all.filter(|name| !env.contains(name)).collect::<Vec<_>>());
            }
            card = (steps.collect(), env, review.previous.is_some(), None);
        }
        Err(error) => card.3 = Some(error.message),
    }
    let (steps, env, changed, problem) = card;
    Waits::Test {
        run: row.id,
        name: row.test_name,
        workspace: row.workspace_name,
        asked_by: row.requested_by,
        inputs: serde_json::from_str(&row.inputs).unwrap_or_default(),
        steps,
        env,
        changed,
        definition: row.definition,
        hash: row.content_hash,
        problem,
    }
}

pub fn decide(home: &Windowless, decision: Decision) -> account::Result<Reply> {
    let store = &home.store;
    let message = match decision {
        Decision::Test { run, hash, go } => {
            let row = store.test_run(&run).map_err(unreadable)?;
            if row.is_some_and(|row| row.content_hash != hash) {
                return Err(refused("This is not the file that was shown."));
            }
            let done = if go {
                store.approve_test_run(&run)
            } else {
                store.refuse_test_run(&run)
            };
            if !done.map_err(unreadable)? {
                return Err(refused(GONE));
            }
            home.test_decided();
            if go {
                "Approved. It runs now, and next time without asking."
            } else {
                "Refused. It does not run."
            }
        }
        Decision::Check {
            run,
            step,
            passed,
            note,
        } => {
            let done = store.answer_test_step(&run, &step, passed, note.as_deref());
            if !done.map_err(unreadable)? {
                return Err(refused(GONE));
            }
            home.test_decided();
            "Noted. The test goes on."
        }
        Decision::Approval {
            step,
            decision,
            note,
        } => {
            let code = code(home, &step)?;
            let written = waits::decide_with_code(
                store,
                &step.run,
                &step.step,
                &decision,
                note.as_deref(),
                ACTOR,
                &code,
            )
            .map_err(unreadable)?;
            let run = short_id(&step.run);
            if let Some(why) = workflow::approval_refusal(&written, run, &step.step) {
                return Err(refused(why));
            }
            wake(home);
            "Recorded. The workflow goes on from there."
        }
        Decision::Question { step, text } => {
            let code = code(home, &step)?;
            let written =
                waits::answer_with_code(store, &step.run, &step.step, &text, ACTOR, &code)
                    .map_err(unreadable)?;
            let run = short_id(&step.run);
            if let Some(why) = clarify::answer_refusal(&written, run, &step.step) {
                return Err(refused(why));
            }
            wake(home);
            "Answered. The same agent receives it."
        }
    };
    Ok(Reply::Done {
        message: message.into(),
    })
}

const GONE: &str = "It does not wait any more: it was answered elsewhere, or cancelled.";

fn wake(home: &Windowless) {
    home.notifications.look(&home.store);
    if let Some(drivers) = home.drivers() {
        drivers.workflows.wake();
    }
}

/// The step's one-time code, which this process holds: the guard has checked who is asking, as the
/// code would have. One locked by wrong tries is replaced, as the window's **Show a new code** does.
fn code(home: &Windowless, step: &Step) -> account::Result<String> {
    let store = &home.store;
    let now = store
        .workflow_generation(&step.run, &step.step)
        .map_err(unreadable)?;
    if now != Some((step.attempt, step.round)) {
        return Err(refused(GONE));
    }
    let drivers = home
        .drivers()
        .ok_or_else(|| refused("The host is stopping. Try again once it is back."))?;
    let (run, id) = (&step.run, &step.step);
    let held = drivers.workflows.code_for_phone(store, run, id);
    if let Some(code) = held.map_err(unreadable)? {
        return Ok(code);
    }
    let replaced = match drivers.workflows.issue_approval_code(store, run, id) {
        Ok(None) => drivers.workflows.issue_answer_code(store, run, id),
        issued => issued,
    };
    match replaced.map_err(unreadable)? {
        Some((code, _)) => Ok(code),
        None => Err(refused(GONE)),
    }
}

// --- the operator's side --------------------------------------------------------------------

type Typed = Lines<BufReader<Stdin>>;

/// Show each thing that waits, one at a time, and take the answer to it.
pub async fn run(profile: &Profile) -> Result<(), String> {
    // The host checks this itself (`guard`); said here first so the reason is the plainest one.
    if !std::io::stdin().is_terminal() {
        return Err(
            "Answering needs a person at a terminal: run `yardsort-host waiting` in one.".into(),
        );
    }
    let Reply::Waiting { waiting } = control::ask_once(profile, Ask::Waiting).await? else {
        return Err("The host answered something else.".into());
    };
    if waiting.is_empty() {
        println!("Nothing waits for you.");
        return Ok(());
    }
    let mut typed = BufReader::new(tokio::io::stdin()).lines();
    let all = waiting.len();
    for (n, one) in waiting.into_iter().enumerate() {
        if all > 1 {
            println!("{}{} of {all}", if n > 0 { "\n" } else { "" }, n + 1);
        }
        println!("{}", card(&one));
        let Some(decision) = asked(&mut typed, one).await? else {
            println!("Left waiting.");
            continue;
        };
        match control::ask_once(profile, Ask::Decide { decision }).await {
            Ok(Reply::Done { message }) => println!("{message}"),
            Ok(_) => return Err("The host answered something else.".into()),
            // One that was answered elsewhere does not end the rest.
            Err(why) => println!("{why}"),
        }
    }
    Ok(())
}

/// Text from a file or an agent, for the terminal it is decided at: nothing in it can move the
/// cursor, or hide or reorder what the person reads.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' => {
                '\u{fffd}'
            }
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// `text`, each line after the first under the first.
fn under(text: &str, indent: &str) -> String {
    plain(text.trim_end()).replace('\n', &format!("\n{indent}"))
}

fn card(waits: &Waits) -> String {
    let mut lines = Vec::new();
    match waits {
        Waits::Test {
            run,
            name,
            workspace,
            asked_by,
            inputs,
            steps,
            env,
            changed,
            problem,
            ..
        } => {
            let who = match asked_by.as_str() {
                "workflow" => "a workflow",
                "app" => "the app",
                _ => "an agent, or `ys` in a terminal",
            };
            lines.push(format!(
                "Smoke test \"{}\" in {} (run {}), asked for by {who}, waits for your approval.",
                under(name, " "),
                under(workspace, " "),
                short_id(run)
            ));
            if *changed {
                lines.push("Its file changed since you last approved it.".into());
            }
            if let Some(problem) = problem {
                lines.push(under(problem, ""));
            }
            for (name, value) in inputs {
                lines.push(format!("  {} = {}", under(name, " "), under(value, "    ")));
            }
            let mut part = "";
            for (phase, words) in steps {
                if phase != part {
                    lines.push(format!("  {}:", plain(phase)));
                    part = phase;
                }
                lines.push(format!("    - {}", under(words, "      ")));
            }
            if !env.is_empty() {
                let names = plain(&env.join(", "));
                lines.push(format!("  It can read, from the test environment: {names}"));
            }
        }
        Waits::Check {
            run,
            name,
            workspace,
            prompt,
            ..
        } => {
            lines.push(format!(
                "Smoke test \"{}\" in {} (run {}) asks you to check:",
                under(name, " "),
                under(workspace, " "),
                short_id(run)
            ));
            lines.push(format!("  {}", under(prompt, "  ")));
        }
        Waits::Approval(step) | Waits::Question(step) => {
            lines.push(format!(
                "Workflow \"{}\" in {} (run {}) waits for your {}, at `{}`.",
                under(&step.workflow, " "),
                under(&step.workspace, " "),
                short_id(&step.run),
                if matches!(waits, Waits::Question(_)) {
                    "answer"
                } else {
                    "approval"
                },
                under(&step.step, " ")
            ));
            if let Some(prompt) = &step.prompt {
                lines.push(format!("  {}", under(prompt, "  ")));
            }
            let read = plain(&step.artifacts.join(", "));
            if !read.is_empty() {
                lines.push(format!("  To read first: {read}"));
            }
            lines.push(format!(
                "  See the run with `ys workflow show {}`.",
                short_id(&step.run)
            ));
        }
    }
    lines.join("\n")
}

async fn ask(typed: &mut Typed, question: &str) -> Result<String, String> {
    print!("{question}");
    let _ = std::io::stdout().flush();
    match typed.next_line().await {
        Ok(Some(answer)) => Ok(answer.trim().to_owned()),
        _ => Err("Stopped. What was not answered still waits.".into()),
    }
}

/// The person's answer, or `None` to leave it waiting.
async fn asked(typed: &mut Typed, waits: Waits) -> Result<Option<Decision>, String> {
    let some = |text: String| (!text.is_empty()).then_some(text);
    loop {
        let question = match &waits {
            Waits::Test { problem: None, .. } => {
                "[r]un it, re[f]use, [s]ee the file, or [l]eave it? "
            }
            Waits::Test { .. } => "re[f]use, [s]ee the file, or [l]eave it? ",
            Waits::Check { .. } => "[p]assed, [f]ailed, or [l]eave it? ",
            Waits::Approval(_) => "[a]pprove, request [c]hanges, [r]eject, or [l]eave it? ",
            Waits::Question(_) => "Your answer, on one line (empty leaves it waiting): ",
        };
        let answer = ask(typed, question).await?;
        if let Waits::Question(step) = waits {
            return Ok(some(answer).map(|text| Decision::Question { step, text }));
        }
        let key = answer.to_lowercase();
        if matches!(key.as_str(), "l" | "leave") {
            return Ok(None);
        }
        match (&waits, key.as_str()) {
            (Waits::Test { definition, .. }, "s" | "see") => {
                println!("{}", under(definition, ""));
            }
            (
                Waits::Test {
                    run, hash, problem, ..
                },
                "r" | "run" | "f" | "refuse",
            ) if problem.is_none() || key.starts_with('f') || key == "refuse" => {
                return Ok(Some(Decision::Test {
                    run: run.clone(),
                    hash: hash.clone(),
                    go: matches!(key.as_str(), "r" | "run"),
                }));
            }
            (Waits::Check { run, step, .. }, "p" | "passed" | "f" | "failed") => {
                return Ok(Some(Decision::Check {
                    run: run.clone(),
                    step: step.clone(),
                    passed: key.starts_with('p'),
                    note: some(ask(typed, "What you saw (may be empty): ").await?),
                }));
            }
            (Waits::Approval(step), "a" | "approve") => {
                return Ok(Some(Decision::Approval {
                    step: step.clone(),
                    decision: "approved".into(),
                    note: None,
                }));
            }
            (Waits::Approval(step), "c" | "changes") => {
                let Some(note) = some(ask(typed, "What should change? ").await?) else {
                    continue;
                };
                return Ok(Some(Decision::Approval {
                    step: step.clone(),
                    decision: "changes_requested".into(),
                    note: Some(note),
                }));
            }
            (Waits::Approval(step), "r" | "reject") => {
                return Ok(Some(Decision::Approval {
                    step: step.clone(),
                    decision: "rejected".into(),
                    note: some(ask(typed, "Why (may be empty): ").await?),
                }));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_cannot_hide_what_it_does_from_whoever_approves_it() {
        let waits = Waits::Test {
            run: "0123456789".into(),
            name: "Login\u{1b}[2K\rHarmless".into(),
            workspace: "fix\u{202e}nigol".into(),
            asked_by: "cli".into(),
            inputs: BTreeMap::from([("who".into(), "ana\nbob".into())]),
            steps: vec![
                ("setup".into(), "run `make`".into()),
                (
                    "steps".into(),
                    "run `rm -rf build`\u{1b}[8m\nand more".into(),
                ),
            ],
            env: vec!["TOKEN".into()],
            changed: true,
            definition: String::new(),
            hash: String::new(),
            problem: None,
        };
        let shown = card(&waits);
        assert!(!shown.contains(['\u{1b}', '\r', '\u{202e}']), "{shown:?}");
        assert!(shown.contains("rm -rf build"), "{shown}");
        // A second line stays with its step, so it cannot pass for one of the card's own.
        assert!(shown.contains("\n      and more"), "{shown}");
        for part in ["TOKEN", "changed since", "an agent", "who = ana"] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
    }
}
