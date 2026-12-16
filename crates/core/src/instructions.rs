//! Standing instructions: the user's own rules, given to every agent Yardsort starts.
//!
//! A step an agent should always take — fetch before starting, run the checks before saying it
//! is done — is easy to leave out of a first message and easy for an agent to skip. These are
//! written once, in Settings, and handed to every agent, or to the harnesses an instruction
//! names. Yardsort ships a few, switched off: which habits an agent should have is the user's
//! call, and every one of them can be edited.
//!
//! They are stored like harness overrides: a built-in keeps only what the user changed, so a
//! newer Yardsort's wording still reaches what they left alone, and restoring one is deleting
//! its entry. One the user wrote is stored whole, under an id of its own that no built-in will
//! ever take.
//!
//! Where an agent takes background context (its system-prompt option, see
//! [`crate::harness::HarnessDef::context_args`]) they go there, and again on every resume or fork
//! that reads it; elsewhere they follow the first message. See `docs/guide/instructions.md`.

use serde::{Deserialize, Serialize};
use specta::Type;

/// The longest one instruction may be: a rule, not a document. The project's own `AGENTS.md`
/// is the place for pages of guidance.
pub const MAX_CHARS: usize = 2000;

/// The most that all the instructions one agent is given may add up to. They travel on its
/// command line, where Windows allows some 32,000 characters in all, and they share it with the
/// first message and the note about the other conversations.
pub const MAX_TOTAL_CHARS: usize = 8000;

/// The heading the agent sees them under.
pub const HEADING: &str = "## Standing instructions";

/// What a resumed conversation that began with standing instructions is told once none applies.
pub const SWITCHED_OFF: &str = "## Standing instructions\n\nThe user has switched off the \
     standing instructions this conversation began with. None applies now.\n";

/// One instruction as it is in force.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StandingInstruction {
    /// Stable key. Empty for one the user is adding: it gets an id when saved.
    pub id: String,
    /// What the agent is told, in the user's words.
    pub text: String,
    /// Given to agents. A built-in starts off.
    pub enabled: bool,
    /// The harness ids it is given to. Empty: every agent.
    pub harnesses: Vec<String>,
}

/// An instruction as Settings shows it: where it came from, and whether it was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StandingInstructionInfo {
    #[serde(flatten)]
    pub instruction: StandingInstruction,
    /// Ships with Yardsort. It can be changed and restored, not deleted.
    pub builtin: bool,
    /// A built-in the user has changed.
    pub modified: bool,
}

/// What the settings file says about one instruction: for a built-in only the fields the user
/// changed, for one of their own the whole of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstructionOverride {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harnesses: Option<Vec<String>>,
}

impl InstructionOverride {
    fn apply(&self, mut base: StandingInstruction) -> StandingInstruction {
        if let Some(text) = &self.text {
            base.text.clone_from(text);
        }
        if let Some(enabled) = self.enabled {
            base.enabled = enabled;
        }
        if let Some(harnesses) = &self.harnesses {
            base.harnesses.clone_from(harnesses);
        }
        base
    }

    fn between(base: &StandingInstruction, wanted: &StandingInstruction) -> Self {
        Self {
            id: base.id.clone(),
            text: (base.text != wanted.text).then(|| wanted.text.clone()),
            enabled: (base.enabled != wanted.enabled).then_some(wanted.enabled),
            harnesses: (base.harnesses != wanted.harnesses).then(|| wanted.harnesses.clone()),
        }
    }

    fn is_empty(&self) -> bool {
        self.text.is_none() && self.enabled.is_none() && self.harnesses.is_none()
    }
}

fn shipped(id: &str, text: &str) -> StandingInstruction {
    StandingInstruction {
        id: id.to_owned(),
        text: text.to_owned(),
        enabled: false,
        harnesses: vec![],
    }
}

/// The instructions Yardsort ships, every one off until the user turns it on.
pub fn builtin() -> Vec<StandingInstruction> {
    vec![
        shipped(
            "sync-first",
            "Before you start new work, run `git fetch` and check whether this branch is behind \
             the remote's default branch. If it is, bring it up to date first: rebase onto it \
             when the branch has no commits of its own yet, and ask me before rebasing or \
             merging when it has.",
        ),
        shipped(
            "check-before-done",
            "Before you say a task is finished, run the project's own checks (its tests, linters \
             and type checks, as its README, AGENTS.md or build files describe them) and fix what \
             fails. If you could not run them, say so and why.",
        ),
        shipped(
            "tests-with-change",
            "Add or update tests for what you change, and make sure they fail without the change.",
        ),
        shipped(
            "docs-with-change",
            "When a change alters what a user sees or does, update the documentation that \
             describes it in the same change.",
        ),
        shipped(
            "stay-in-worktree",
            "Work only inside this workspace's folder. It is a git worktree of its own, and other \
             folders, the project's main checkout among them, may hold other agents' work in \
             progress.",
        ),
        shipped(
            "ask-before-destructive",
            "Ask me before anything that destroys work or is hard to undo: `git reset --hard`, \
             `git push --force`, deleting branches, deleting files that are not part of this \
             change, or dropping data.",
        ),
        shipped(
            "no-commit-unasked",
            "Do not commit, push or open a pull request unless I ask you to.",
        ),
    ]
}

/// Built-ins with the user's changes, then the user's own, in the order they were added.
pub fn resolve_all(overrides: &[InstructionOverride]) -> Vec<StandingInstructionInfo> {
    let builtins = builtin();
    let mut all: Vec<StandingInstructionInfo> = builtins
        .iter()
        .map(|base| {
            let change = overrides.iter().find(|o| o.id == base.id);
            StandingInstructionInfo {
                instruction: change.map_or_else(|| base.clone(), |o| o.apply(base.clone())),
                builtin: true,
                modified: change.is_some_and(|o| !o.is_empty()),
            }
        })
        .collect();
    all.extend(
        overrides
            .iter()
            .filter(|o| !builtins.iter().any(|base| base.id == o.id))
            .map(|o| StandingInstructionInfo {
                instruction: o.apply(StandingInstruction {
                    id: o.id.clone(),
                    text: String::new(),
                    enabled: true,
                    harnesses: vec![],
                }),
                builtin: false,
                modified: false,
            }),
    );
    all
}

/// Check an instruction the user wants to save. Returns the message to show them.
pub fn validate(instruction: &StandingInstruction) -> Result<(), String> {
    let text = instruction.text.trim();
    if text.is_empty() {
        return Err("Write the instruction, or delete it.".into());
    }
    if text.chars().count() > MAX_CHARS {
        return Err(format!(
            "Keep an instruction under {MAX_CHARS} characters. Longer guidance belongs in the \
             project's AGENTS.md."
        ));
    }
    if instruction.harnesses.iter().any(|id| id.trim().is_empty()) {
        return Err("Choose the agents it is for by name.".into());
    }
    Ok(())
}

/// [`validate`] an instruction, and check that with it saved no agent would be given more than
/// [`MAX_TOTAL_CHARS`]. Returns the message to show the user.
pub fn check(
    overrides: &[InstructionOverride],
    wanted: &StandingInstruction,
) -> Result<(), String> {
    validate(wanted)?;
    let mut after = overrides.to_vec();
    save(&mut after, wanted);
    let (before, longest) = (longest_section(overrides), longest_section(&after));
    // Only a save that adds is refused: switching one off or shortening it is always allowed,
    // even while the total is over, as it may be after a hand edit of the settings file.
    if longest > MAX_TOTAL_CHARS && longest > before {
        return Err(format!(
            "With this, an agent would be given {longest} characters of instructions, and the \
             most is {MAX_TOTAL_CHARS}. Shorten some, or switch some off."
        ));
    }
    Ok(())
}

/// The most characters of instructions any one agent is given.
fn longest_section(overrides: &[InstructionOverride]) -> usize {
    // Every harness an instruction names, and one that none names.
    let mut harnesses: Vec<String> = resolve_all(overrides)
        .into_iter()
        .flat_map(|info| info.instruction.harnesses)
        .collect();
    harnesses.push(String::new());
    harnesses
        .iter()
        .filter_map(|id| section_for(overrides, id))
        .map(|section| section.chars().count())
        .max()
        .unwrap_or(0)
}

/// Save an instruction: a built-in as its differences from what ships, saving none when it is
/// back to that; one of the user's whole, a new one (empty id) under a fresh id. Returns the id.
pub fn save(overrides: &mut Vec<InstructionOverride>, wanted: &StandingInstruction) -> String {
    let mut wanted = wanted.clone();
    wanted.text = wanted.text.trim().to_owned();
    let builtin = builtin().into_iter().find(|b| b.id == wanted.id);
    if wanted.id.is_empty() {
        wanted.id = format!("own-{}", uuid::Uuid::new_v4());
    }
    let entry = match &builtin {
        Some(base) => InstructionOverride::between(base, &wanted),
        None => InstructionOverride {
            id: wanted.id.clone(),
            text: Some(wanted.text.clone()),
            enabled: Some(wanted.enabled),
            harnesses: Some(wanted.harnesses.clone()),
        },
    };
    let as_shipped = builtin.is_some() && entry.is_empty();
    match overrides.iter().position(|o| o.id == wanted.id) {
        Some(at) if as_shipped => {
            overrides.remove(at);
        }
        // In place, so the user's own keep the order they were added in.
        Some(at) => overrides[at] = entry,
        None if as_shipped => {}
        None => overrides.push(entry),
    }
    wanted.id
}

/// Restore a built-in to what ships, or delete one of the user's.
pub fn reset(overrides: &mut Vec<InstructionOverride>, id: &str) {
    overrides.retain(|o| o.id != id);
}

/// What an agent of `harness_id` is told: the instructions switched on for every agent or for
/// that one, under [`HEADING`]. `None` when none applies.
pub fn section_for(overrides: &[InstructionOverride], harness_id: &str) -> Option<String> {
    let given: Vec<String> = resolve_all(overrides)
        .into_iter()
        .map(|info| info.instruction)
        .filter(|i| i.enabled && !i.text.trim().is_empty())
        .filter(|i| i.harnesses.is_empty() || i.harnesses.iter().any(|h| h == harness_id))
        .map(|i| bullet(i.text.trim()))
        .collect();
    (!given.is_empty()).then(|| {
        format!(
            "{HEADING}\n\nThe user set these in Yardsort for the agents it starts. Follow them in \
             every task here, unless the user's own message says otherwise.\n\n{}\n",
            given.join("\n")
        )
    })
}

/// The background context for a launch: the instructions first, then the note about the
/// workspace's other conversations. `None` when there is neither.
pub fn background(instructions: Option<&str>, note: Option<&str>) -> Option<String> {
    match (instructions, note) {
        (Some(instructions), Some(note)) => Some(format!("{instructions}\n{note}")),
        (one, other) => one.or(other).map(str::to_owned),
    }
}

/// One instruction as a list item, its later lines indented under the first.
fn bullet(text: &str) -> String {
    let mut lines = text.lines();
    let mut out = format!("- {}", lines.next().unwrap_or_default());
    for line in lines {
        out.push('\n');
        if !line.trim().is_empty() {
            out.push_str("  ");
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(id: &str) -> StandingInstruction {
        let mut found = builtin().into_iter().find(|b| b.id == id).unwrap();
        found.enabled = true;
        found
    }

    #[test]
    fn nothing_is_given_until_the_user_turns_something_on() {
        assert!(builtin().iter().all(|b| !b.enabled));
        assert_eq!(section_for(&[], "claude"), None);
        assert!(resolve_all(&[]).iter().all(|i| i.builtin && !i.modified));
    }

    #[test]
    fn a_built_in_keeps_only_what_changed_and_is_restored_by_deleting_that() {
        let mut overrides = vec![];
        save(&mut overrides, &on("sync-first"));
        assert_eq!(
            overrides,
            [InstructionOverride {
                id: "sync-first".into(),
                enabled: Some(true),
                ..Default::default()
            }]
        );
        let info = resolve_all(&overrides);
        let sync = info
            .iter()
            .find(|i| i.instruction.id == "sync-first")
            .unwrap();
        assert!(sync.instruction.enabled && sync.modified);
        // The shipped text is not copied: a newer wording still reaches it.
        assert_eq!(sync.instruction.text, builtin()[0].text);

        // Saved back as it ships, it leaves no entry.
        let mut off = on("sync-first");
        off.enabled = false;
        save(&mut overrides, &off);
        assert!(overrides.is_empty());

        save(&mut overrides, &on("sync-first"));
        reset(&mut overrides, "sync-first");
        assert!(overrides.is_empty());
    }

    #[test]
    fn the_users_own_get_an_id_of_their_own_and_keep_their_order() {
        let mut overrides = vec![];
        let first = save(
            &mut overrides,
            &StandingInstruction {
                id: String::new(),
                text: "  Use pnpm, never npm.  ".into(),
                enabled: true,
                harnesses: vec![],
            },
        );
        let second = save(
            &mut overrides,
            &StandingInstruction {
                id: String::new(),
                text: "Say which files you changed.".into(),
                enabled: true,
                harnesses: vec!["codex".into()],
            },
        );
        assert!(first.starts_with("own-") && first != second);
        assert!(builtin().iter().all(|b| b.id != first));
        // Editing the first keeps it first.
        save(
            &mut overrides,
            &StandingInstruction {
                id: first.clone(),
                text: "Use pnpm.".into(),
                enabled: true,
                harnesses: vec![],
            },
        );
        let own: Vec<_> = resolve_all(&overrides)
            .into_iter()
            .filter(|i| !i.builtin)
            .map(|i| i.instruction.text)
            .collect();
        assert_eq!(own, ["Use pnpm.", "Say which files you changed."]);
        reset(&mut overrides, &first);
        assert_eq!(overrides.len(), 1);
    }

    #[test]
    fn an_agent_is_given_what_is_on_for_every_agent_and_for_it() {
        let mut overrides = vec![];
        save(&mut overrides, &on("check-before-done"));
        save(
            &mut overrides,
            &StandingInstruction {
                id: String::new(),
                text: "Use rg, not grep.\nIt is installed.".into(),
                enabled: true,
                harnesses: vec!["codex".into()],
            },
        );
        save(
            &mut overrides,
            &StandingInstruction {
                id: String::new(),
                text: "Switched off.".into(),
                enabled: false,
                harnesses: vec![],
            },
        );
        let claude = section_for(&overrides, "claude").unwrap();
        assert!(claude.starts_with(HEADING));
        assert!(claude.contains("- Before you say a task is finished"));
        assert!(!claude.contains("rg") && !claude.contains("Switched off"));

        let codex = section_for(&overrides, "codex").unwrap();
        assert!(codex.contains("- Before you say a task is finished"));
        assert!(codex.contains("- Use rg, not grep.\n  It is installed."));
    }

    #[test]
    fn an_empty_or_overlong_instruction_is_refused() {
        let mut instruction = on("sync-first");
        instruction.text = "   ".into();
        assert!(validate(&instruction).is_err());
        instruction.text = "x".repeat(MAX_CHARS + 1);
        assert!(validate(&instruction).is_err());
        instruction.text = "Fetch first.".into();
        instruction.harnesses = vec![" ".into()];
        assert!(validate(&instruction).is_err());
        instruction.harnesses = vec!["claude".into()];
        assert!(validate(&instruction).is_ok());
    }

    #[test]
    fn what_one_agent_is_given_altogether_is_capped() {
        let long = |harnesses: Vec<String>| StandingInstruction {
            id: String::new(),
            text: "x".repeat(MAX_CHARS - 10),
            enabled: true,
            harnesses,
        };
        let mut overrides = vec![];
        for _ in 0..3 {
            check(&overrides, &long(vec![])).unwrap();
            save(&mut overrides, &long(vec![]));
        }
        // A fourth for every agent is too much; one for an agent the others are not is not …
        assert!(check(&overrides, &long(vec![]))
            .unwrap_err()
            .contains("8000"));
        let mut only_codex = overrides.clone();
        for _ in 0..3 {
            save(&mut only_codex, &long(vec!["codex".into()]));
        }
        assert!(section_for(&only_codex, "claude").unwrap().len() < MAX_TOTAL_CHARS);
        // … unless that agent gets the others too.
        assert!(check(&only_codex, &long(vec!["codex".into()])).is_err());
        // Switched off, it adds nothing.
        let mut off = long(vec![]);
        off.enabled = false;
        assert!(check(&overrides, &off).is_ok());

        // Over the cap already (a hand-edited file): switching one off or shortening one is
        // allowed, though what is left is still over; adding is not.
        let mut over = overrides.clone();
        save(&mut over, &long(vec![]));
        save(&mut over, &long(vec![]));
        let first = resolve_all(&over)
            .into_iter()
            .find(|i| !i.builtin)
            .unwrap()
            .instruction;
        let mut switched_off = first.clone();
        switched_off.enabled = false;
        assert!(check(&over, &switched_off).is_ok());
        let mut shorter = first.clone();
        shorter.text = "Short.".into();
        assert!(check(&over, &shorter).is_ok());
        assert!(check(&over, &long(vec![])).is_err());
    }

    #[test]
    fn they_round_trip_through_the_settings_file() {
        let mut settings = crate::settings::Settings::default();
        save(&mut settings.instructions, &on("stay-in-worktree"));
        save(
            &mut settings.instructions,
            &StandingInstruction {
                id: String::new(),
                text: "Mine.".into(),
                enabled: true,
                harnesses: vec!["pi".into()],
            },
        );
        let text = toml::to_string(&settings).unwrap();
        assert!(text.contains("[[instruction]]"));
        let back: crate::settings::Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.instructions, settings.instructions);
    }
}
