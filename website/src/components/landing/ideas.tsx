import type { ReactNode } from "react";
import { Shot } from "@/components/shot";

const code = "font-mono text-[13.5px] text-ink";
const strong = "font-medium text-ink";

type IdeaProps = {
  label: string;
  title: string;
  shot: ReactNode;
  // On wide screens the screenshot alternates sides; on narrow ones the text always comes first.
  shotFirst?: boolean;
  children: ReactNode;
};

export function Idea({ label, title, shot, shotFirst, children }: IdeaProps) {
  return (
    <div
      className={`grid items-center gap-12 ${
        shotFirst
          ? "md:grid-cols-[minmax(0,7fr)_minmax(0,5fr)]"
          : "md:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]"
      }`}
    >
      <div className={shotFirst ? "md:order-2" : undefined}>
        <p className="mb-2.5 font-mono text-[12.5px] text-accent">{label}</p>
        <h3 className="text-2xl leading-[1.2] font-medium tracking-[-0.015em]">{title}</h3>
        <div className="mt-3.5 space-y-3 text-muted">{children}</div>
      </div>
      {shot}
    </div>
  );
}

// What `ys workspace context` prints, in the shape crates/core/src/activity/digest.rs renders it.
// The words are made up.
function ContextExample() {
  return (
    <figure className="overflow-hidden rounded-[10px] border border-line bg-surface font-mono text-[13px]">
      <pre className="overflow-x-auto px-4 py-3.5 leading-relaxed whitespace-pre-wrap">
        <code>
          <span className="text-faint select-none">$ </span>ys workspace context
          {"\n\n"}
          <span className="text-muted">
            ## claude (opus) · conversation 3f2a1b9c · 12 turns · last turn 2026-11-02 11:40 UTC ·
            running
          </span>
          {"\n\n"}
          <span className="text-muted">### Turn 12 · 2026-11-02 11:40 UTC</span>
          {"\n\n"}User:{"\n"}
          <span className="text-muted">
            &gt; leave the retry out for now, it hides the real failure
          </span>
          {"\n\n"}Agent:{"\n"}
          <span className="text-muted">
            &gt; Removed it. The login test now fails on the expired fixture, which is the actual
            bug.
          </span>
        </code>
      </pre>
      <figcaption className="border-t border-line bg-raised px-4 py-2.5 text-[12px] text-faint">
        An example, shortened. The words are made up.
      </figcaption>
    </figure>
  );
}

export function Ideas() {
  return (
    <section aria-labelledby="h-how" className="mx-auto max-w-[1120px] px-5 pt-[120px] md:px-8">
      <h2
        id="h-how"
        className="max-w-[720px] text-[26px] leading-[1.15] font-medium tracking-[-0.02em] md:text-[32px]"
      >
        Orchestrate agents, share a worktree, hand the story on.
      </h2>
      <p className="mt-4 max-w-[640px] text-[17px] text-muted">
        Like a sorting yard: fan tasks onto parallel tracks, or keep several agents on one. Hand
        work from Claude to Codex without re-briefing the branch, let agents read what the others
        said, and have them write the smoke test that checks the result. Review each one before
        bringing the changes together.
      </p>

      <div className="mt-[72px] space-y-[88px]">
        <Idea
          label="01 · Workspaces"
          title="Every task gets its own worktree"
          shot={
            <Shot
              name="composer"
              alt="The composer: describe a task, pick an agent, model, effort and branch, and tick the triggers the new workspace gets"
            />
          }
        >
          <p>
            You describe a task, pick an agent, and press Enter. Yardsort creates a branch and a git
            worktree for it — a separate folder — and starts the agent there. Fan another task onto
            its own track, or start a second agent in the same worktree as a tab. Isolated when you
            need isolation; shared when you want Claude and Codex on the same files.
          </p>
          <p>
            Workspaces are ordinary worktrees and branches. Inspect or undo anything with{" "}
            <code className={code}>git</code>. Worktrees made elsewhere can be imported, and never
            appear uninvited.
          </p>
        </Idea>

        <Idea
          shotFirst
          label="02 · Terminal"
          title="The terminal is the truth"
          shot={
            <Shot
              name="overview"
              crop="45% 60%"
              alt="An agent's own terminal interface running inside Yardsort"
            />
          }
        >
          <p>
            Agents run in a real PTY with their own interface. Whatever they can do in your
            terminal, they can do here — and Yardsort never parses their output.
          </p>
          <p>
            Status dots show which agents are working and which are waiting; a desktop notification
            tells you when one finishes while you are elsewhere. A shell tab next to the agent is
            one <code className={code}>Ctrl+Shift+T</code> away.
          </p>
        </Idea>

        <Idea
          label="03 · Changes"
          title="See what happened before anything merges"
          shot={
            <Shot
              name="overview"
              crop="100% 50%"
              alt="The changes panel: modified files with line counts, and a diff of render.js"
            />
          }
        >
          <p>
            A live list of changed files, character-level diffs, a file tree and image previews.
            Edit text files here with retained drafts and a check before overwriting changes on
            disk, or open them in your editor.
          </p>
          <p>
            When it looks right, the foot of the same panel commits it, pushes it and opens the pull
            request — whose number and check results then sit on the workspace row, with any other
            pull requests the workspace opened beside it, including those opened in other
            repositories, like a parent project&apos;s nested clones, once they are tracked. If it
            later conflicts with its base, the agent that opened it can be asked to resolve that. It
            stays an ordinary git branch throughout, and Yardsort holds no forge credentials: the{" "}
            <code className={code}>gh</code> you already use opens the pull request, or your browser
            does.
          </p>
        </Idea>

        <Idea
          shotFirst
          label="04 · Sessions"
          title="Pick up where you left off"
          shot={<Shot name="sessions" alt="Previous sessions with Resume and Fork" />}
        >
          <p>
            Close Yardsort and your agents carry on: the terminals belong to a small background
            process, not to the window. Open it again and every screen is repainted where it got to.
            Closing with work in flight asks first.
          </p>
          <p>
            For a conversation that really did end, press <strong className={strong}>Resume</strong>{" "}
            — it is intact. <strong className={strong}>Fork</strong> one to try a different approach
            without losing the first.
          </p>
        </Idea>

        <Idea
          label="05 · Handoff"
          title="Hand the work to another agent"
          shot={
            <Shot
              name="handoff"
              alt="Hand off: the composer holding the next agent's first message, written from what Yardsort recorded"
            />
          }
        >
          <p>
            One agent has worked in a workspace and you want another there — Codex after Claude, or
            the same agent from a clean start. The files and the diff carry over by themselves. What
            was asked, tried and found does not — unless you hand it on. That is the usual pain of
            switching agents; Yardsort is built to close it.
          </p>
          <p>
            <strong className={strong}>Hand off…</strong> writes the next agent&apos;s first message
            from what Yardsort recorded: your task, word for word; the branch and its commits; each
            changed file and who wrote it; what every agent run did — its tools, what failed, what
            it wrote; and what is not known. It opens in the composer, where you read it, edit it,
            pick the agent and press Enter.
          </p>
          <p>
            No model writes it, and Yardsort never keeps a conversation. In a project where you let
            the agents read each other&apos;s, it adds what was said — your messages and each
            turn&apos;s final reply, read from the agents&apos; own transcripts when you press it.
            It says where it is blind, and tells the next agent to ask you. From a terminal,{" "}
            <code className={code}>ys workspace handoff</code> prints the same message.
          </p>
          <p>
            A handoff shares the workspace. To build the next feature on this one in a worktree of
            its own, <strong className={strong}>Fork into new workspace…</strong> makes a new branch
            from its branch and sends the same record after your message.
          </p>
        </Idea>

        <Idea
          shotFirst
          label="06 · Conversations"
          title="Agents that know what the others said"
          shot={<ContextExample />}
        >
          <p>
            A handoff is one message, at one moment. An agent working beside another can also just
            ask: <code className={code}>ys workspace context</code> prints every message you typed
            and each turn&apos;s reply from the workspace&apos;s other conversations, newest first.
            Claude Code, Codex, Grok, Cursor, OpenCode, OMP and pi can all be read.
          </p>
          <p>
            A new agent is told the others are there, and its tab says so. Tool output and reasoning
            are left out, and Yardsort keeps no copy: the words are read from the agents&apos; own
            transcripts when the command runs.
          </p>
          <p>
            What an agent reads goes to its provider, so each project has a switch:{" "}
            <strong className={strong}>
              Share conversations between this project&apos;s agents
            </strong>
            , on unless you untick it.
          </p>
        </Idea>

        <Idea
          label="07 · Workflows"
          title="Named agent work, in steps"
          shot={
            <Shot
              name="workflows"
              alt="Workflows: the built-in code review as a chart, with its file and its runs beside it"
            />
          }
        >
          <p>
            A workflow is a short YAML file: the inputs to ask for, and steps that start an agent,
            wait for it to settle, type to it once it is quiet, wait for a review on the pull
            request, and notify you. A step names the steps it needs, so the ones that need nothing
            of each other run side by side. Every name and every{" "}
            <code className={code}>{"{{ variable }}"}</code> is checked before anything runs, with
            the line and column of each mistake. A <code className={code}>run_test</code> step
            marked <code className={code}>gate: true</code> stops the run when the smoke test fails,
            skips the steps still going, cancels a smoke test they were waiting on, and says why. A
            step can also hand a named document, such as a spec or a test report, to the step after
            it. The next agent receives that text, and the run keeps it so you can read what was
            passed on.
          </p>
          <p>
            <strong className={strong}>Workflows</strong>, in the sidebar, lists the built-in ones
            and yours, each marked built in or custom: the steps as a chart, the file in an editor
            with every problem marked where it is, and the runs. Rather not write the file? Say what
            it should do and press <strong className={strong}>Write it</strong> — the agent you
            already have, or your Anthropic key, writes it, checked like any other and never saved
            until you say so.
          </p>
          <p>
            The built-in <strong className={strong}>Request code review</strong> is in every
            workspace&apos;s menu: a second agent reviews the pull request in the same worktree and
            posts on GitHub, then you are told, and the agent that wrote it is told to address the
            review. The built-in <strong className={strong}>Software factory</strong> takes a task
            from a brief you clarify, through a plan you approve, implementation, a smoke test it
            writes itself and a second agent&apos;s code review, and stops when you say it is ready
            to release. It does not merge or deploy. <code className={code}>ys workflow run</code>{" "}
            does the same from a terminal, and the open app carries it out in the background.
          </p>
        </Idea>

        <Idea
          shotFirst
          label="08 · Smoke tests"
          title="Automated smoke tests, written by the agent"
          shot={
            <Shot
              name="tests"
              alt="Tests: every project's smoke tests in one list, each with the verdict of its last run and the workspace it ran in"
            />
          }
        >
          <p>
            The ten-minute check you do before saying done — start the server, open a page, click,
            look for a word — written as a YAML file in your repository, so it travels with the
            branch. An agent writes it, Yardsort runs it step by step, and every output, screenshot
            and reason for a failure is kept. Browser steps drive a Chromium already on your
            machine; nothing is installed.
          </p>
          <p>
            A file from a repository says what to run, so it never runs until you have seen it:
            Yardsort shows a new or changed file&apos;s steps and asks you first.
          </p>
          <p>
            <strong className={strong}>Tests</strong>, in the sidebar, lists every project&apos;s
            tests with the verdict of each one&apos;s last run, and every run. Press{" "}
            <strong className={strong}>Send result to agent</strong> to tell the agent how it went,
            or let a workflow do it. <code className={code}>ys test</code> does it all from a
            terminal.
          </p>
        </Idea>

        <Idea
          label="09 · Schedules"
          title="At a set time, or on a routine"
          shot={
            <Shot
              name="schedules"
              alt="Schedules: every project's schedules in one list, each with what it runs, when, and how its last time went, and one open that makes a new workspace for each run, with how many it keeps and its history"
            />
          }
        >
          <p>
            A schedule starts a workflow or a smoke test without you pressing Run: once at a time
            you pick, or again and again — every weekday at nine, every two hours, a cron
            expression. It runs in a workspace you already have, or for a workflow in a new one made
            for each run, and what it starts is an ordinary run, marked as scheduled.
          </p>
          <p>
            Schedules fire whether Yardsort is open or closed, while the computer is awake and you
            are logged in. A time that comes while it is asleep or off is missed, and each schedule
            says what to do about that: run once when the computer is back, or skip it.
          </p>
          <p>
            <strong className={strong}>Schedules</strong>, in the sidebar, lists every
            project&apos;s schedules with the next time each fires and how its last time went. A
            notification tells you when a run fails, and a schedule approves nothing: a smoke test
            file nobody has approved still waits for you. <code className={code}>ys schedule</code>{" "}
            does it all from a terminal.
          </p>
        </Idea>

        <Idea
          shotFirst
          label="10 · Triggers"
          title="When something happens"
          shot={
            <Shot
              name="triggers"
              alt="Triggers: every trigger with its event, what it runs and how its last run went, and one open with its history"
            />
          }
        >
          <p>
            A trigger starts a workflow or a smoke test when something happens in a workspace: the
            agent says its work is done, someone reviews the pull request, its checks fail, a run
            ends, or an agent, a test or a script raises an event you named with{" "}
            <code className={code}>ys event emit</code>.
          </p>
          <p>
            Five come ready made — <strong className={strong}>Address reviews</strong>,{" "}
            <strong className={strong}>Fix failing checks</strong>, a review when the pull request
            opens, and a review or a smoke test when the work is done — and the composer offers them
            as boxes to tick for each new workspace. By default only posts from other accounts
            count, since the agents answer as yours.
          </p>
          <p>
            <strong className={strong}>Triggers</strong>, in the sidebar, lists every project&apos;s
            triggers with their history. A trigger stops after three runs for one pull request until
            you reset it, unless you give it more; it starts at most ten an hour; and a chain of
            runs that set each other off stops three deep. <code className={code}>ys trigger</code>{" "}
            does it all from a terminal.
          </p>
        </Idea>
      </div>
    </section>
  );
}
