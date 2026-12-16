# Standing instructions

Standing instructions are rules you write once and Yardsort gives to every agent it starts. Use
them for steps an agent should always take but sometimes skips, such as fetching before new work
or running the checks before it says a task is done. You no longer have to repeat them in every
first message.

Open **Settings → Instructions**.

## The list

Each instruction is a card with:

- **Give to agents**: whether agents get it. The box saves as soon as you tick it, using the text
  and agents as last saved. While you edit, the card shows who the switch applies to.
  Toggling it keeps your draft until you press **Save** or **Cancel**.
- **The text**: what the agent is told, in your words. Up to 2000 characters, and 8000 for all
  the instructions one agent is given together, since they travel on its command line. A save that
  would take an agent past that is refused and says so; switching one off or shortening one is
  always allowed. Write rules, not documents: a project's longer guidance belongs in its own
  `AGENTS.md` or `CLAUDE.md`, which the agents read anyway.
- **For**: **Every agent**, or only the harnesses you pick, such as an instruction just for Codex.
  Picking a harness takes it off _Every agent_; un-picking the last one puts it back. A harness
  that has since been removed stays listed, crossed out, so you can take it off.

Press **Save** to keep a change to the text or the agents, or **Cancel** to go back to what was
saved. **Add instruction** starts a new one for every agent, and **Add** keeps it.

### The built-in ones

Yardsort comes with these, all **switched off**. Deciding which habits your agents should have is
up to you. The cards show each one's full text; in short:

| About                 | What the agent is told, in short                                                                          |
| --------------------- | --------------------------------------------------------------------------------------------------------- |
| Sync first            | Run `git fetch` before new work and bring the branch up to date, asking before rebasing work it has       |
| Check before done     | Run the project's tests, linters and type checks before saying it is finished, and fix what fails         |
| Tests with the change | Add or update tests for the change, and make sure they fail without it                                    |
| Docs with the change  | Update the documentation when a change alters what a user sees or does                                    |
| Stay in this worktree | Work only inside the workspace's folder, since other folders may hold other agents' work                  |
| Ask before destroying | Ask before `git reset --hard`, `git push --force`, deleting branches or unrelated files, or dropping data |
| No commits unasked    | Do not commit, push or open a pull request unless asked                                                   |

Each one can be edited like your own, and its scope can be changed. A changed built-in is marked
_built in · changed_. **Restore default** puts back the shipped text and scope and switches it
off. Built-ins cannot be deleted; untick one you do not want. When a newer Yardsort improves a
built-in's wording, you get the new wording unless you edited that text yourself.

### Deleting your own

**Delete…** on one of your own instructions asks first. **Delete** removes it and **Keep** leaves
it as it is.

## How an agent receives them

The instructions that are switched on, for every agent or for that harness, go to the agent as a
list under _Standing instructions_. The list says they are yours, set in Yardsort, and that the
agent should follow them unless your own message says otherwise.

- **Claude Code, Codex, Grok, OMP and Pi** get them in their system prompt, through the harness's
  [Context args](settings.md#fields), with or without a first message. Your message reaches the
  agent exactly as you typed it.
- **OpenCode and Cursor** have no system-prompt option Yardsort can use, so the list goes after
  your first message, before the [project memory](memory.md#giving-agents-the-memory). An agent
  started from the tab bar with no message gets nothing.
- **Resuming or forking** sends the current list again to harnesses that read background context
  then: Claude Code, OMP and Pi, through their **Resume context args**. Codex and Grok keep the
  system prompt the conversation started with, so they keep the instructions from that time. For
  Claude Code this always includes `--system-prompt-snapshot off`; a Claude Code too old to know
  that option will not resume while instructions are on. Update it, or clear its **Resume context
  args**. A conversation that began with instructions, resumed after you switched them all off, is
  told they were switched off, so it does not keep following the old list.
- **Every way of starting an agent** works the same way: the composer, the tab bar, handoffs,
  forks, [workflows](workflows.md), [`ys`](cli.md), and a [computer with no screen](headless-host.md),
  which uses its own `settings.toml`. The [Floor Manager](floor-manager.md) starts without a
  message, so it receives instructions only through **Context args**.
- **What the workspace was asked stays your own words.** The instructions go to the agent and are
  not saved in the conversation's record. Assist and the next handoff see your task, not the list.
- Agents that are already running keep what they were given. Changes apply to agents you start or
  resume afterwards.
- Writing a commit message or pull request with an agent (the ✦ button) runs a single prompt and
  does not include the instructions.

If a custom harness has an agent with a system-prompt option, give it **Context args** so the
instructions go there instead of after the message. See
[Adding your own harness](settings.md#adding-your-own-harness).

## Where they are kept

In `settings.toml`, as `[[instruction]]` entries. A built-in stores only what you changed:

```toml
[[instruction]]
id = "sync-first"
enabled = true

[[instruction]]
id = "own-6f1c…"
text = "Use pnpm, never npm."
enabled = true
harnesses = ["codex"]
```

Deleting a built-in's entry restores it. Your own instructions are stored in full.
