import { Shot } from "@/components/shot";

const POINTS = [
  {
    title: "Keyboard navigation you can configure",
    body: "Search commands and workspaces, focus panels and switch terminal tabs from the keyboard. An in-app cheat sheet lets you change bindings and restore the defaults.",
  },
  {
    title: "A guided first look",
    body: "An optional welcome tour explains the main panels the first time you open Yardsort. Skip it or replay it any time from Help / Tour.",
  },
  {
    title: "Private by construction",
    body: "No account, no telemetry, no keys of ours. Agents use their own logins; Yardsort just starts them. It checks for new versions, which you can switch off. Nothing else leaves your machine unless you switch Assist on and bring your own TypeSafe key, or turn on Remote and sign in to a server you choose.",
  },
  {
    title: "A record of what ran",
    body: "A local note of when each agent started in a workspace and how it ended — even while the window was closed — without reading a word it printed. Opt in, and every built-in agent reports its own tool calls and turns to it as metadata, its own settings untouched, and each changed file says who wrote it — which is what Hand off is written from. An experimental timeline shows it; ys activity export writes it out.",
  },
  {
    title: "Project memory, approved by you",
    body: "Short lessons about a project for its agents — the tests need TZ=UTC. You write them; agents propose them with ys memory propose, and those wait for you. Only what you approve reaches an agent, after its first message and in handoffs — unless you turn that off for the project.",
  },
  {
    title: "Standing instructions for every agent",
    body: "Write the rules your agents should always follow — fetch before starting new work, run the checks before saying it is done — once, in Settings, for every agent or only some. They go into the agent's system prompt where it has one, and after the first message where it does not. A few come built in, switched off, and every one can be edited.",
  },
  {
    title: "Outcomes, in your words",
    body: "After you archive or delete a workspace, one optional click says how it went; a merged pull request counts as kept until you say otherwise. Each agent's history on your own work sits beside the composer's picker, and says too few to say until there is enough of it.",
  },
  {
    title: "Every pull request in one place",
    body: "One list of the pull requests of every project on GitHub — yours, a teammate's, an agent's — with their checks, reviewers and size, filtered by project, author and review status. Open one to read its description, its checks, the conversation and its diff, with every comment beside the lines it is about; reply, or select lines and send a note about them to the agent working on it. Start a workspace on one, merge it, close it or reopen it, each confirmed first. One an agent opens in another repository — a nested clone of a parent project — is listed too, with its workspace, and can be merged, replied to, read and given a second agent's review the same way. It reads GitHub through gh; Yardsort still holds no credential.",
  },
  {
    title: "One agent that sees everything",
    body: "The Floor Manager, in the bottom bar's corner or Mod+J, is an agent you pick with every project in view through ys. Ask what is running, which pull requests nobody has reviewed or which need attention, or to start a task. It suggests a workflow, opens workspaces on other people's pull requests and starts reviewers on them. How much it may do on its own is a setting: read only, ask first (the default) or trusted. ys enforces it. Deleting a workspace, closing a task and attaching stay refused. A shell command that is not ys is outside that gate.",
  },
  {
    title: "Your issues, where the agents are",
    body: "Tasks lists every project's open GitHub issues and counts the ones that need an answer — where the last person to speak was not a maintainer. Open one, then Delegate: the composer opens with the issue as the agent's first message, marked as text other people wrote, and nothing starts until you say so. The workspace remembers the task it came from. Open a new task, answer one, close, label and assign it from the same view; ys task does all of it from a terminal, so an agent can tell you what is open and file an issue when you ask. Everything goes through gh.",
  },
  {
    title: "Start from a repository or a link",
    body: "Clone a repository lists the repositories your gh account owns or collaborates on — type to narrow, pick one, clone — or takes a clone URL from GitHub, GitLab, Bitbucket, Gitea, Forgejo or a host of your own. Start from a link takes an issue's or a pull request's address and opens it, ready to delegate; a repository that is not a project yet is cloned on the way.",
  },
  {
    title: "Choose how agents start",
    body: "Always start in auto mode is a per-agent choice in Harness settings, off until you enable it. For Claude Code and Codex, with activity capture on, a hint at 80% of the context window offers Compact to send the agent's own /compact command.",
  },
  {
    title: "Closing the window doesn't stop them",
    body: "Terminals live in a small background process, so agents keep working while Yardsort is closed — or after it crashes. Open it again and every screen is repainted where it got to.",
  },
  {
    title: "Careful with your work",
    body: "Deleting or archiving a workspace always keeps the branch, and never discards uncommitted changes without a second, explicit confirmation.",
  },
  {
    title: "Keeps itself current",
    body: "Signed in-app updates on macOS, Windows and the Linux AppImage — one click. On Linux and macOS your agents keep working through it.",
  },
  {
    title: "Remote, still under development",
    body: "Reach this computer's workspaces and terminals from your phone, read each conversation as a chat at the phone's width, answer Claude Code's permission questions, let a waiting smoke test run, see a workspace's pull request with its checks and reviews and merge it, fold a project away, and start new ones there, through a Yardsort server you sign in to. Sign in once on each computer and phone, and each can use every computer on your account; a computer can also ask you before a new device gets in. It connects to nothing until you sign in. Whoever runs the server can see what passes through it, and the phone app is invite only until it reaches the app stores in a few weeks. Expect it to change until the whole plan is finished. A Linux computer with no screen, such as a server you reach over SSH, can be one your phone reaches too, with yardsort-host, installed with one line or run from a container image that comes with the tools agents use; its agents keep running when the host restarts, and when a reboot ends them, ys session resume brings their conversations back. It serves a dashboard for setting the server up from a browser, installing agents, signing GitHub in, cloning, running commands, a terminal, signing the server in and pairing your phone, on that computer alone and signed in to with a one-time link from a terminal there; an SSH forward or a rustunnel tunnel you turn on reaches it, and the app can serve the same page once you turn it on. The desktop app can reach another computer the same way: the sidebar lists your computers, this one first, each with its projects and workspaces, with its terminals to watch and to type into, and you can start work or resume a conversation there. A workspace there shows its changes and files, read-only, and you can commit, push, and open or merge its pull request, which that computer does as itself. Turn on Sync for a project and your computers share it: its approved notes reach the agents on each, and each lists the others' workspaces, with Check out here to bring one's branch over. A project's files, its path and its terminals never sync.",
  },
  {
    title: "Light",
    body: "Built with Tauri and Rust: a few megabytes, not a bundled browser.",
  },
];

export function Also() {
  return (
    <section aria-labelledby="h-also" className="mx-auto max-w-[1120px] px-5 pt-[120px] md:px-8">
      <div className="grid items-start gap-12 md:grid-cols-[minmax(0,7fr)_minmax(0,5fr)]">
        <div className="md:order-2">
          <p className="mb-2.5 font-mono text-[12.5px] text-accent">13 · Also</p>
          <h3 id="h-also" className="text-2xl leading-[1.2] font-medium tracking-[-0.015em]">
            Quiet about the rest
          </h3>
          <dl className="mt-6 grid gap-[18px] text-[15px]">
            {POINTS.map((point) => (
              <div key={point.title}>
                <dt className="font-medium">{point.title}</dt>
                <dd className="mt-0.5 text-muted">{point.body}</dd>
              </div>
            ))}
          </dl>
        </div>
        <Shot
          name="settings"
          alt="Harness settings: label, command and argument templates for Claude Code"
        />
      </div>
    </section>
  );
}
