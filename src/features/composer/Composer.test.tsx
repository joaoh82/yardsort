import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AssistStatus } from "@/lib/ipc";
import { harness, project, triggerPresets, worktree } from "@/test/fixtures";

type DragHandler = (event: { payload: unknown }) => void;
const drag = vi.hoisted(() => ({
  handler: null as DragHandler | null,
  unlisten: vi.fn(),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: (handler: DragHandler) => {
      drag.handler = handler;
      return Promise.resolve(drag.unlisten);
    },
  }),
}));

const core = vi.hoisted(() => ({
  harnessesList: vi.fn(),
  harnessModels: vi.fn(),
  projectBranches: vi.fn(),
  workspaceCreate: vi.fn(),
  uiStateSave: vi.fn(),
  assistSuggest: vi.fn(),
  projectUntrackedWorktrees: vi.fn(),
  workspacesImport: vi.fn(),
  ptySpawn: vi.fn(),
  memoryGet: vi.fn(),
  conversationContext: vi.fn(),
  outcomesAgents: vi.fn(),
  triggerPresets: vi.fn(),
  testListInProject: vi.fn(),
  workspaceSuggestName: vi.fn(),
  draftStatus: vi.fn(),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  hasCore: () => true,
  ipc: core,
}));

import { useAssistStore } from "@/stores/assist";
import { useDraftStore } from "@/stores/draft";
import { useHarnessStore } from "@/stores/harnesses";
import { useOtherComputersStore } from "@/stores/otherComputers";
import { useProjectsStore } from "@/stores/projects";
import { useTerminalStore } from "@/stores/terminals";
import { useTriggersStore } from "@/stores/triggers";
import { Composer } from "./Composer";

const assistStatus = (extra: Partial<AssistStatus> = {}): AssistStatus => ({
  keySource: "keychain",
  keyHint: "…1234",
  problem: null,
  reviewChanges: true,
  suggestInComposer: true,
  sendProvenance: false,
  checkMemory: false,
  thresholds: {
    flagAtPercent: 70,
    offTaskAtPercent: 60,
    suggestAtPercent: 50,
    defaults: [70, 60, 50],
    range: [5, 95],
  },
  model: "jev-1.13.0",
  ...extra,
});

const session = (workspace: string) => ({
  id: "s1",
  program: "/usr/bin/claude",
  args: [],
  cwd: null,
  pid: 1,
  size: { cols: 80, rows: 24 },
  labels: { workspace, harness: "claude" },
  state: { status: "running" as const },
  hasOutput: true,
  idleMs: 0,
  busyMs: 0,
});

const app = project("app");

const wordsOf = (text: string) =>
  text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((word) => word && !["the", "a", "in"].includes(word))
    .slice(0, 4)
    .join("-") || null;

/** The message's own words, the way the core makes them; no model unless a test says so. */
function namingByWords() {
  core.workspaceSuggestName.mockImplementation((_project: string, text: string) =>
    Promise.resolve({ name: wordsOf(text), by: null, problem: null }),
  );
  core.draftStatus.mockResolvedValue(drafting(false));
  useDraftStore.setState({ status: null });
}

const drafting = (available: boolean) => ({
  enabled: true,
  available,
  harness: available ? "Claude Code" : null,
  key: false,
  model: "claude-opus-5",
  problem: null,
});

async function renderComposer() {
  render(<Composer project={app} />);
  await screen.findAllByRole("option", { name: "main" });
  return userEvent.setup();
}

describe("Composer", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    drag.handler = null;
    core.uiStateSave.mockResolvedValue(undefined);
    core.conversationContext.mockResolvedValue(null);
    core.projectBranches.mockResolvedValue({
      branches: ["develop", "main", "ys/kept-earlier", "ys/in-use"],
      default: "main",
      checkedOut: ["main", "ys/in-use"],
    });
    core.harnessesList.mockResolvedValue([
      harness("claude", { efforts: ["low", "high"], models: ["opus", "sonnet"] }),
      harness("codex", { efforts: ["low", "medium"] }),
      harness("opencode"),
      harness("grok", { resolvedPath: null }),
    ]);
    core.harnessModels.mockResolvedValue({ models: [], problem: null });
    core.outcomesAgents.mockResolvedValue([]);
    core.triggerPresets.mockResolvedValue([]);
    core.testListInProject.mockResolvedValue([]);
    core.memoryGet.mockResolvedValue({
      projectId: "p-app",
      shared: false,
      preview: null,
      entries: [],
    });
    useHarnessStore.setState({ harnesses: [], loaded: false });
    useProjectsStore.setState({
      projects: [app],
      selectedWorkspaceId: "w-app",
      composingProjectId: "p-app",
      composingBranch: null,
      composingPrompt: null,
      composingTask: null,
      composingHarness: null,
      composingFork: null,
      ui: {},
    });
    useTerminalStore.setState({ tabs: [], active: {}, lastSize: { cols: 100, rows: 30 } });
    useTriggersStore.setState({ presets: [], presetsLoaded: false });
    useOtherComputersStore.setState({ status: null, views: {} });
    namingByWords();
  });

  /** This computer reaches three others: one to start work on, one away, one that lets it watch. */
  const reachingOthers = () => {
    const there = (hostId: string, name: string, mayType: boolean) => ({
      hostId,
      name,
      link: { kind: "online" as const },
      mayType,
      mayStart: mayType,
      mayResume: mayType,
      readAt: 1,
      platform: "Linux",
      appVersion: "0.35.0",
      projects: [
        { id: `${hostId}-app`, name: "app", workspaces: [] },
        { id: `${hostId}-site`, name: "site", workspaces: [] },
      ],
      activity: [],
    });
    const host = (hostId: string, name: string, link: object) => ({
      grantId: `g-${hostId}`,
      hostId,
      name,
      pairing: "paired" as const,
      link,
    });
    useOtherComputersStore.setState({
      status: {
        client: {
          serverUrl: "https://remote.example.com",
          name: "Workstation",
          since: 1,
          email: null,
        },
        signingIn: false,
        hosts: [
          host("h-1", "Build box", { kind: "online" }),
          host("h-2", "Mac mini", { kind: "offline", since: null, why: "It is not connected" }),
          host("h-3", "Studio", { kind: "online" }),
        ],
        problem: null,
        signedOut: false,
        suggestedServerUrl: "",
        suggestedName: "",
      } as never,
      views: {
        "h-1": there("h-1", "Build box", true),
        "h-3": there("h-3", "Studio", false),
      } as never,
    });
  };

  it("says nothing about where it runs on a computer that reaches no other", async () => {
    await renderComposer();
    expect(screen.getByRole("heading")).toHaveTextContent(/^New workspace in app$/);
    expect(screen.queryByRole("button", { name: /^Run on/ })).toBeNull();
  });

  it("runs on this computer unless another is chosen, and lists one that is away or only watched without offering it", async () => {
    reachingOthers();
    const user = await renderComposer();
    expect(screen.getByRole("form")).toHaveTextContent("New workspace in app on This computer");
    await user.click(screen.getByRole("button", { name: "Run on: This computer" }));
    const menu = screen.getByRole("menu", { name: "Run on" });
    expect(within(menu).getByRole("menuitemradio", { name: "This computer" })).toBeChecked();
    expect(within(menu).getByRole("menuitemradio", { name: "Build box, online" })).toBeEnabled();
    expect(within(menu).getByRole("menuitemradio", { name: "Mac mini, offline" })).toBeDisabled();
    expect(
      within(menu).getByRole("menuitemradio", { name: "Studio, lets this computer watch only" }),
    ).toBeDisabled();
    // Escape closes the menu, and the composer is still there.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(useProjectsStore.getState().composingProjectId).toBe("p-app");
  });

  it("goes to compose on the computer chosen, with what was typed and that computer's project of the same name", async () => {
    reachingOthers();
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the spacing");
    await user.click(screen.getByRole("button", { name: "Run on: This computer" }));
    await user.click(screen.getByRole("menuitemradio", { name: "Build box, online" }));
    expect(useProjectsStore.getState().composingThere).toEqual({
      hostId: "h-1",
      projectId: "h-1-app",
      from: "p-app",
      message: "Fix the spacing",
    });
    expect(useProjectsStore.getState().composingProjectId).toBeNull();
    expect(core.workspaceCreate).not.toHaveBeenCalled();
  });

  it("offers no other computer for what starts from something of this one's", async () => {
    reachingOthers();
    render(<Composer project={app} runIn={app.workspaces[0]!} />);
    await screen.findByRole("form", { name: "Run in local" });
    expect(screen.queryByRole("button", { name: /^Run on/ })).toBeNull();
    cleanup();
    useProjectsStore.setState({
      composingTask: { provider: "github", key: "#7", title: "Fix it", url: "https://x.test/7" },
    } as never);
    await renderComposer();
    expect(screen.queryByRole("button", { name: /^Run on/ })).toBeNull();
  });

  it("starts a workspace with the message on Enter and lands in its terminal", async () => {
    const created = worktree("app", "fix-login");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug{Enter}");

    expect(core.workspaceCreate).toHaveBeenCalledWith({
      projectId: "p-app",
      baseBranch: "main",
      existingBranch: null,
      harness: { id: "claude", model: null, effort: null, prompt: "Fix the login bug" },
      size: { cols: 100, rows: 30 },
      task: null,
      presets: [],
    });
    const projects = useProjectsStore.getState();
    expect(projects.projects[0]!.workspaces.map((w) => w.name)).toEqual(["local", "fix-login"]);
    expect(projects.selectedWorkspaceId).toBe(created.id);
    expect(projects.composingProjectId).toBeNull();
    expect(useTerminalStore.getState().active[created.id]).toBe("s1");
  });

  it("forks: a new branch from the workspace's, the message as the task, the packet after it", async () => {
    // Memory is shared, but the packet carries it already: nothing is offered beside it.
    core.memoryGet.mockResolvedValue({
      projectId: "p-app",
      shared: true,
      preview: "## Project memory",
      entries: [],
    });
    useProjectsStore.setState({
      composingFork: {
        workspaceId: "w-app-kept-earlier",
        name: "kept-earlier",
        branch: "ys/kept-earlier",
        packet: '# Forked from Yardsort: workspace "kept-earlier" in app',
        uncommitted: 2,
      },
    });
    const created = worktree("app", "add-export");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    expect(screen.getByRole("heading")).toHaveTextContent(
      "Fork kept-earlier into a new workspace in app",
    );
    expect(screen.getByRole("combobox", { name: "Branch" })).toHaveValue("new:ys/kept-earlier");
    expect(screen.getByText(/2 uncommitted files stay behind/)).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /work on/ })).toHaveValue("");
    expect(screen.queryByText(/project.s memory/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show what goes with it" }));
    expect(screen.getByLabelText("Sent after your message")).toHaveTextContent("# Forked from");

    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Add CSV export{Enter}");

    expect(core.workspaceCreate).toHaveBeenCalledWith({
      projectId: "p-app",
      baseBranch: "ys/kept-earlier",
      existingBranch: null,
      harness: {
        id: "claude",
        model: null,
        effort: null,
        prompt: "Add CSV export",
        forkPacket: '# Forked from Yardsort: workspace "kept-earlier" in app',
      },
      size: { cols: 100, rows: 30 },
      task: null,
      presets: [],
    });
  });

  it("leaves the fork's packet out when the new branch does not start from the forked one", async () => {
    core.memoryGet.mockResolvedValue({
      projectId: "p-app",
      shared: true,
      preview: "## Project memory",
      entries: [],
    });
    useProjectsStore.setState({
      composingFork: {
        workspaceId: "w-app-kept-earlier",
        name: "kept-earlier",
        branch: "ys/kept-earlier",
        packet: "# Forked from Yardsort",
        uncommitted: 0,
      },
    });
    const created = worktree("app", "add-export");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    await user.selectOptions(screen.getByRole("combobox", { name: "Branch" }), "new:main");
    expect(screen.getByRole("note")).toHaveTextContent(
      "Not starting from ys/kept-earlier, so its commits will not be in the new branch",
    );
    expect(screen.queryByRole("button", { name: "Show what goes with it" })).toBeNull();
    // An ordinary new workspace again: the project's memory is offered as for any other.
    expect(await screen.findByText(/project.s memory/)).toBeInTheDocument();

    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Add CSV export{Enter}");
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        baseBranch: "main",
        harness: { id: "claude", model: null, effort: null, prompt: "Add CSV export" },
      }),
    );
  });

  it("does not fork from a branch the list does not offer", async () => {
    useProjectsStore.setState({
      composingFork: {
        workspaceId: "w-app-gone",
        name: "gone",
        branch: "ys/gone",
        packet: "# Forked from Yardsort",
        uncommitted: 0,
      },
    });
    const created = worktree("app", "x");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    expect(screen.getByRole("combobox", { name: "Branch" })).toHaveValue("new:main");
    expect(screen.getByRole("note")).toHaveTextContent("Not starting from ys/gone");
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate.mock.calls[0]![0].harness).not.toHaveProperty("forkPacket");
  });

  it("passes the chosen harness, model, effort and base branch", async () => {
    const created = worktree("app", "x");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    await user.selectOptions(screen.getByRole("combobox", { name: "Harness" }), "codex");
    await user.click(screen.getByRole("button", { name: "Model: default" }));
    await user.type(screen.getByRole("combobox", { name: "Find a model" }), " gpt-next {Enter}");
    // Enter there takes the model; it does not start the form it is in.
    expect(core.workspaceCreate).not.toHaveBeenCalled();
    await user.selectOptions(screen.getByRole("combobox", { name: "Effort" }), "medium");
    await user.selectOptions(screen.getByRole("combobox", { name: "Branch" }), "new:develop");
    await user.click(screen.getByRole("button", { name: "Start" }));

    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        baseBranch: "develop",
        harness: { id: "codex", model: "gpt-next", effort: "medium", prompt: null },
      }),
    );
    expect(JSON.parse(core.uiStateSave.mock.calls.at(-1)![1])).toEqual({
      harness: "codex",
      model: "gpt-next",
      effort: "medium",
      presets: {},
    });
  });

  it("opens an existing branch instead of creating one, offering only branches nobody has checked out", async () => {
    const created = worktree("app", "kept-earlier");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();

    const group = screen.getByRole("group", { name: "Open existing branch" });
    expect(
      within(group)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["develop", "ys/kept-earlier"]);

    await user.selectOptions(
      screen.getByRole("combobox", { name: "Branch" }),
      "open:ys/kept-earlier",
    );
    expect(screen.getByText(/Enter to start/)).toHaveTextContent(
      'Opens the existing branch "ys/kept-earlier"',
    );
    await user.click(screen.getByRole("button", { name: "Start" }));

    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({ baseBranch: null, existingBranch: "ys/kept-earlier" }),
    );
  });

  it("opens on a pull request's branch when started from one, and says what it is", async () => {
    const created = worktree("app", "kept-earlier");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    useProjectsStore.setState({
      composingBranch: { branch: "ys/kept-earlier", behind: 2, fork: true },
    });
    const user = await renderComposer();

    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Branch" })).toHaveValue("open:ys/kept-earlier"),
    );
    const hint = screen.getByText(/Enter to start/);
    expect(hint).toHaveTextContent('Opens the existing branch "ys/kept-earlier"');
    expect(hint).toHaveTextContent("a pull request from a fork");
    expect(hint).toHaveTextContent("Yardsort will not push it");
    expect(hint).toHaveTextContent("is 2 commits behind the pull request. It is opened as it is.");

    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({ baseBranch: null, existingBranch: "ys/kept-earlier" }),
    );

    // Another branch chosen by hand is not the pull request's, and is not described as one.
    await user.selectOptions(screen.getByRole("combobox", { name: "Branch" }), "open:develop");
    expect(screen.getByText(/Enter to start/)).not.toHaveTextContent("pull request");
  });

  it("starts from a task with its message filled in, and tells the core which task it was", async () => {
    const created = worktree("app", "91-network-drive");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const task = {
      source: "github" as const,
      repo: "github.com/demo/app",
      key: "#91",
      url: "https://github.com/demo/app/issues/91",
      title: "Worktrees on a network drive",
    };
    useProjectsStore.setState({
      composingPrompt: "Work on this GitHub issue: #91",
      composingTask: task,
    });
    const user = await renderComposer();
    const box = screen.getByRole("textbox", { name: /work on/ });
    expect(box).toHaveValue("Work on this GitHub issue: #91");
    // Which task, and that the message quotes a stranger: said before anything starts.
    expect(screen.getByText(/For task/)).toHaveTextContent(
      "For task #91 Worktrees on a network drive. The message quotes the issue",
    );
    expect(core.workspaceCreate, "nothing starts by itself").not.toHaveBeenCalled();

    await user.type(box, " Start with the tests.");
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        baseBranch: "main",
        existingBranch: null,
        harness: expect.objectContaining({
          prompt: "Work on this GitHub issue: #91 Start with the tests.",
        }),
        task,
      }),
    );
  });

  it("says nothing about a task when there is none", async () => {
    await renderComposer();
    expect(screen.queryByText(/For task/)).not.toBeInTheDocument();
  });

  it("starts with a note about the pull request as its first message, when one came with the branch", async () => {
    const created = worktree("app", "kept-earlier");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    useProjectsStore.setState({
      composingBranch: { branch: "ys/kept-earlier", behind: 0, fork: false },
      composingPrompt: "Pull request #8: fold these lines.",
    });
    const user = await renderComposer();
    const box = screen.getByRole("textbox", { name: /work on/ });
    expect(box).toHaveValue("Pull request #8: fold these lines.");
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        existingBranch: "ys/kept-earlier",
        harness: expect.objectContaining({ prompt: "Pull request #8: fold these lines." }),
      }),
    );
  });

  it("starts from the default branch when the pull request's branch was checked out meanwhile", async () => {
    useProjectsStore.setState({ composingBranch: { branch: "ys/in-use", behind: 0, fork: false } });
    await renderComposer();
    // Git allows a branch one place: the list does not offer it, so it is not chosen either.
    expect(screen.getByRole("combobox", { name: "Branch" })).toHaveValue("new:main");
  });

  it("Shift+Enter breaks the line instead of sending", async () => {
    const user = await renderComposer();
    const box = screen.getByRole("textbox", { name: /work on/ });
    await user.type(box, "line one{Shift>}{Enter}{/Shift}line two");
    expect(box).toHaveValue("line one\nline two");
    expect(core.workspaceCreate).not.toHaveBeenCalled();
  });

  it("hides effort for harnesses without it and forgets a model when the harness changes", async () => {
    core.harnessModels.mockResolvedValue({
      models: [{ id: "opus", name: "opus", description: null, alias: null }],
      problem: null,
    });
    const user = await renderComposer();
    await user.click(screen.getByRole("button", { name: "Model: default" }));
    await user.click(screen.getByRole("option", { name: /^opus/ }));
    expect(screen.getByRole("button", { name: "Model: opus" })).toHaveFocus();
    expect(screen.getByRole("combobox", { name: "Effort" })).toBeInTheDocument();

    await user.selectOptions(screen.getByRole("combobox", { name: "Harness" }), "opencode");
    expect(screen.queryByRole("combobox", { name: "Effort" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Model: default" })).toBeInTheDocument();
  });

  it("offers harnesses that are not installed as disabled, and recalls the last picks", async () => {
    useProjectsStore.setState({
      ui: {
        "composer.last.p-app": JSON.stringify({ harness: "codex", model: "m", effort: "low" }),
      },
    });
    await renderComposer();
    expect(screen.getByRole("option", { name: /GROK — not installed/ })).toBeDisabled();
    expect(screen.getByRole("combobox", { name: "Harness" })).toHaveValue("codex");
    expect(screen.getByRole("button", { name: "Model: m" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Effort" })).toHaveValue("low");
  });

  it("offers only Default when the agent reports no selectable models", async () => {
    const user = await renderComposer();
    await user.click(screen.getByRole("button", { name: "Model: default" }));
    expect(within(screen.getByRole("listbox")).getAllByRole("option")).toHaveLength(1);
    expect(within(screen.getByRole("listbox")).getByRole("option")).toHaveTextContent("Default");
  });

  it("lists the models the agent says it has, by name, and passes the one picked", async () => {
    let answer = (_: unknown) => {};
    core.harnessModels.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    const created = worktree("app", "x");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const user = await renderComposer();
    await user.click(screen.getByRole("button", { name: "Model: default" }));
    // What the settings list, until the agent has answered.
    expect(screen.getByRole("status")).toHaveTextContent("Asking CLAUDE for its models…");
    expect(screen.getAllByRole("option", { name: /^(opus|sonnet)/ })).toHaveLength(2);
    expect(core.harnessModels).toHaveBeenCalledWith("claude", "p-app", null);

    await act(async () =>
      answer({
        models: [
          { id: "claude-opus-5-5", name: "Opus 5.5", description: null, alias: "opus" },
          { id: "claude-opus-5", name: "Opus 5", description: null, alias: null },
        ],
        problem: null,
      }),
    );
    expect(screen.queryByRole("status")).toBeNull();
    await user.click(screen.getByRole("option", { name: /^Opus 5 ?claude-opus-5$/ }));
    expect(screen.getByRole("button", { name: "Model: Opus 5" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate.mock.calls[0]![0].harness.model).toBe("claude-opus-5");
  });

  it("does not offer harnesses that are switched off", async () => {
    core.harnessesList.mockResolvedValue([harness("claude", { enabled: false }), harness("codex")]);
    await renderComposer();
    const picker = screen.getByRole("combobox", { name: "Harness" });
    expect(
      within(picker)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["CODEX"]);
  });

  it("keeps the message and explains when starting fails", async () => {
    core.workspaceCreate.mockRejectedValue({
      code: "no_commits",
      message: "This repository has no commits yet.",
    });
    const user = await renderComposer();
    const box = screen.getByRole("textbox", { name: /work on/ });
    await user.type(box, "important thoughts{Enter}");

    expect(await screen.findByRole("alert")).toHaveTextContent("no commits yet");
    expect(box).toHaveValue("important thoughts");
    expect(box).toBeEnabled();
    expect(useProjectsStore.getState().composingProjectId).toBe("p-app");
  });

  it("cannot start without an installed harness, and says why", async () => {
    core.harnessesList.mockResolvedValue([harness("claude", { resolvedPath: null })]);
    await renderComposer();
    expect(screen.getByRole("button", { name: "Start" })).toBeDisabled();
    expect(screen.getByRole("alert")).toHaveTextContent(/No enabled harness was found/);
  });

  it("Escape cancels composing", async () => {
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "{Escape}");
    expect(useProjectsStore.getState().composingProjectId).toBeNull();
  });

  it("drops a file into the message and starts the workspace with that path", async () => {
    const created = worktree("app", "notes");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    const { container } = render(<Composer project={app} />);
    await screen.findAllByRole("option", { name: "main" });
    await vi.waitFor(() => expect(drag.handler).not.toBeNull());
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 800,
      bottom: 600,
      width: 800,
      height: 600,
      x: 0,
      y: 0,
      toJSON() {},
    });
    const panel = container.firstElementChild as HTMLElement;
    const box = screen.getByRole("textbox", { name: /work on/ }) as HTMLTextAreaElement;

    act(() => drag.handler!({ payload: { type: "over", position: { x: 100, y: 100 } } }));
    expect(panel.dataset.drop).toBe("over");
    act(() =>
      drag.handler!({
        payload: {
          type: "drop",
          paths: ["/home/me/My Docs/plan.md"],
          position: { x: 100, y: 100 },
        },
      }),
    );
    expect(panel.dataset.drop).toBeUndefined();
    expect(box).toHaveValue('"/home/me/My Docs/plan.md" ');
    expect(box).toHaveFocus();
    expect(box.selectionStart).toBe(box.value.length);

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        harness: expect.objectContaining({ prompt: '"/home/me/My Docs/plan.md"' }),
      }),
    );
  });

  it("ignores a drop outside the composer and one that arrives while starting", async () => {
    core.workspaceCreate.mockReturnValue(new Promise(() => {}));
    render(<Composer project={app} />);
    await screen.findAllByRole("option", { name: "main" });
    await vi.waitFor(() => expect(drag.handler).not.toBeNull());
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 800,
      bottom: 600,
      width: 800,
      height: 600,
      x: 0,
      y: 0,
      toJSON() {},
    });
    const box = screen.getByRole("textbox", { name: /work on/ });

    act(() =>
      drag.handler!({
        payload: { type: "drop", paths: ["/tmp/elsewhere.md"], position: { x: 900, y: 100 } },
      }),
    );
    expect(box).toHaveValue("");

    const user = userEvent.setup();
    await user.type(box, "keep this{Enter}");
    await screen.findByRole("button", { name: "Starting…" });
    act(() =>
      drag.handler!({
        payload: { type: "drop", paths: ["/tmp/too-late.md"], position: { x: 100, y: 100 } },
      }),
    );
    expect(box).toHaveValue("keep this");
  });

  it("stops listening when unmounted", async () => {
    const { unmount } = render(<Composer project={app} />);
    await vi.waitFor(() => expect(drag.handler).not.toBeNull());
    unmount();
    expect(drag.unlisten).toHaveBeenCalled();
  });
});

describe("Composer naming the workspace", () => {
  const created = worktree("app", "x");
  const startable = () =>
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });

  it("shows the name the message's words make, and sends a name typed over it", async () => {
    startable();
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug");
    const name = screen.getByRole("textbox", { name: "Name" });
    await waitFor(() => expect(name).toHaveValue("fix-login-bug"));
    expect(screen.getByText("from your words")).toBeInTheDocument();
    expect(core.workspaceSuggestName).not.toHaveBeenCalledWith(
      "p-app",
      expect.anything(),
      true,
      expect.anything(),
    );

    await user.clear(name);
    await user.type(name, "auth-redirect");
    expect(name).toHaveValue("auth-redirect");
    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({ name: "auth-redirect" }),
    );
  });

  it("leaves naming to the core when the name is the message's words", async () => {
    startable();
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug{Enter}");
    expect(core.workspaceCreate.mock.calls[0]![0]).not.toHaveProperty("name");
  });

  it("asks the model once typing pauses, shows who named it, and starts with that name", async () => {
    startable();
    core.draftStatus.mockResolvedValue(drafting(true));
    core.workspaceSuggestName.mockImplementation((_p: string, text: string, ask: boolean) =>
      Promise.resolve(
        ask
          ? { name: "smarter-workspace-names", by: "Claude Code", problem: null }
          : { name: wordsOf(text), by: null, problem: null },
      ),
    );
    const user = await renderComposer();
    await user.type(
      screen.getByRole("textbox", { name: /work on/ }),
      "Improve automatic generation of workspace names",
    );
    const name = screen.getByRole("textbox", { name: "Name" });
    await waitFor(() => expect(name).toHaveValue("smarter-workspace-names"), { timeout: 3_000 });
    expect(screen.getByText("named by Claude Code")).toBeInTheDocument();
    expect(core.workspaceSuggestName).toHaveBeenCalledWith(
      "p-app",
      "Improve automatic generation of workspace names",
      true,
      "claude",
    );

    await user.click(screen.getByRole("button", { name: "Start" }));
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({ name: "smarter-workspace-names" }),
    );
    // Answered already: Start asked nothing more.
    expect(core.workspaceSuggestName.mock.calls.filter((call) => call[2])).toHaveLength(1);
  });

  it("waits for the model on Start, and goes ahead with the words when told not to wait", async () => {
    startable();
    core.draftStatus.mockResolvedValue(drafting(true));
    core.workspaceSuggestName.mockImplementation((_p: string, text: string, ask: boolean) =>
      ask
        ? new Promise(() => {})
        : Promise.resolve({ name: wordsOf(text), by: null, problem: null }),
    );
    const user = await renderComposer();
    await waitFor(() => expect(useDraftStore.getState().status?.available).toBe(true));
    await user.type(
      screen.getByRole("textbox", { name: /work on/ }),
      "Improve automatic generation of names{Enter}",
    );
    expect(await screen.findByRole("button", { name: "Naming…" })).toBeDisabled();
    expect(core.workspaceCreate).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Start without waiting" }));
    await waitFor(() => expect(core.workspaceCreate).toHaveBeenCalledTimes(1));
    expect(core.workspaceCreate.mock.calls[0]![0]).not.toHaveProperty("name");
  });

  it("still offers to start without waiting after the name was cleared", async () => {
    startable();
    core.draftStatus.mockResolvedValue(drafting(true));
    core.workspaceSuggestName.mockImplementation((_p: string, text: string, ask: boolean) =>
      ask
        ? new Promise(() => {})
        : Promise.resolve({ name: wordsOf(text), by: null, problem: null }),
    );
    const user = await renderComposer();
    await waitFor(() => expect(useDraftStore.getState().status?.available).toBe(true));
    await user.type(
      screen.getByRole("textbox", { name: /work on/ }),
      "Improve automatic generation of names",
    );
    const name = screen.getByRole("textbox", { name: "Name" });
    await waitFor(() => expect(name).toHaveValue("improve-automatic-generation-of"));
    await user.clear(name);
    await user.click(screen.getByRole("button", { name: "Start" }));

    expect(await screen.findByRole("button", { name: "Naming…" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Start without waiting" }));
    await waitFor(() => expect(core.workspaceCreate).toHaveBeenCalledTimes(1));
  });

  it("names nothing for a task or an existing branch", async () => {
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug");
    expect(screen.getByRole("textbox", { name: "Name" })).toBeInTheDocument();
    await user.selectOptions(
      screen.getByRole("combobox", { name: "Branch" }),
      "open:ys/kept-earlier",
    );
    expect(screen.queryByRole("textbox", { name: "Name" })).not.toBeInTheDocument();
  });
});

describe("Composer with Assist", () => {
  const suggestion = (harnessId: string | null, efforts: Record<string, string> = {}) => ({
    harnessId,
    effortByHarness: efforts,
  });

  beforeEach(() => {
    vi.clearAllMocks();
    core.uiStateSave.mockResolvedValue(undefined);
    core.conversationContext.mockResolvedValue(null);
    core.projectBranches.mockResolvedValue({ branches: ["main"], default: "main", checkedOut: [] });
    core.harnessesList.mockResolvedValue([
      harness("claude", { efforts: ["low", "medium", "high"] }),
      harness("codex", { efforts: ["low", "medium", "high"] }),
    ]);
    core.assistSuggest.mockResolvedValue(suggestion("codex", { codex: "high", claude: "high" }));
    useHarnessStore.setState({ harnesses: [], loaded: false });
    useAssistStore.setState({ status: assistStatus(), review: null, workspaceId: null });
    useProjectsStore.setState({
      projects: [app],
      selectedWorkspaceId: "w-app",
      composingProjectId: "p-app",
      composingBranch: null,
      composingPrompt: null,
      ui: {},
    });
    useTerminalStore.setState({ tabs: [], active: {}, lastSize: { cols: 100, rows: 30 } });
    namingByWords();
  });

  it("offers a harness and an effort for the message, and applies them only when asked", async () => {
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Track down the flaky test");

    const offer = await screen.findByText(/Assist suggests/);
    expect(offer).toHaveTextContent("CODEX");
    expect(offer).toHaveTextContent("effort high");
    expect(core.assistSuggest).toHaveBeenLastCalledWith("Track down the flaky test");
    // Nothing is picked until the offer is taken.
    expect(screen.getByRole("combobox", { name: "Harness" })).toHaveValue("claude");

    await user.click(screen.getByRole("button", { name: "Use" }));
    expect(screen.getByRole("combobox", { name: "Harness" })).toHaveValue("codex");
    expect(screen.getByRole("combobox", { name: "Effort" })).toHaveValue("high");
    expect(screen.queryByText(/Assist suggests/)).not.toBeInTheDocument();
  });

  it("says nothing when Assist is off, has no key, has nothing to offer, or the message is short", async () => {
    const cases = [
      { status: assistStatus({ suggestInComposer: false }), message: "Track down the flaky test" },
      {
        status: assistStatus({ keySource: "none" as const }),
        message: "Track down the flaky test",
      },
      { status: assistStatus(), message: "fix tests" },
    ];
    for (const { status, message } of cases) {
      useAssistStore.setState({ status });
      const user = await renderComposer();
      await user.type(screen.getByRole("textbox", { name: /work on/ }), message);
      expect(core.assistSuggest).not.toHaveBeenCalled();
      expect(screen.queryByText(/Assist suggests/)).not.toBeInTheDocument();
      cleanup();
    }

    core.assistSuggest.mockResolvedValue(suggestion(null));
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Track down the flaky test");
    await waitFor(() => expect(core.assistSuggest).toHaveBeenCalled());
    expect(screen.queryByText(/Assist suggests/)).not.toBeInTheDocument();
  });

  it("does not offer what is already chosen", async () => {
    core.assistSuggest.mockResolvedValue(suggestion("claude", { claude: "low" }));
    const user = await renderComposer();
    await user.selectOptions(screen.getByRole("combobox", { name: "Effort" }), "low");
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Rename the status field");

    await waitFor(() => expect(core.assistSuggest).toHaveBeenCalled());
    expect(screen.queryByText(/Assist suggests/)).not.toBeInTheDocument();
  });

  it("offers to import worktrees that already exist, and adds what was imported", async () => {
    core.projectUntrackedWorktrees.mockResolvedValue([
      { path: "/elsewhere/app/old", branch: "old" },
    ]);
    const imported = worktree("app", "old", { path: "/elsewhere/app/old" });
    core.workspacesImport.mockResolvedValue([imported]);
    const user = await renderComposer();

    await user.click(screen.getByRole("button", { name: "Import worktrees…" }));
    const dialog = await screen.findByRole("dialog", { name: "Import worktrees into app" });
    await within(dialog).findByRole("checkbox", { name: "old" });
    await user.click(within(dialog).getByRole("button", { name: "Import 1 worktree" }));

    expect(core.workspacesImport).toHaveBeenCalledWith("p-app", ["/elsewhere/app/old"]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(useProjectsStore.getState().projects[0]!.workspaces.map((w) => w.name)).toEqual([
      "local",
      "old",
    ]);
  });

  it("starts from the handoff packet, says so, and sends it as a handoff rather than a task", async () => {
    const packet = '# Handoff from Yardsort: workspace "local" in app\n\nYou are taking over.';
    useProjectsStore.setState({
      composingProjectId: null,
      composingWorkspaceId: "w-app",
      composingPrompt: packet,
    });
    core.ptySpawn.mockResolvedValue(session("w-app"));
    const user = userEvent.setup();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    await screen.findByRole("form", { name: "Run in local" });
    expect(screen.getByRole("heading")).toHaveTextContent("Hand off in app");
    expect(screen.getByText(/what was said in them/)).toBeInTheDocument();
    const box = screen.getByRole("textbox", { name: /work on/ });
    expect(box).toHaveValue(packet);

    await user.click(box);
    await user.keyboard("{End} Start with src/login.rs.{Enter}");
    await waitFor(() => expect(core.ptySpawn).toHaveBeenCalled());
    expect(core.ptySpawn).toHaveBeenCalledWith(
      expect.objectContaining({
        workspaceId: "w-app",
        harness: {
          id: "claude",
          model: null,
          effort: null,
          prompt: `${packet} Start with src/login.rs.`,
          handoff: true,
        },
      }),
    );
    expect(core.workspaceCreate).not.toHaveBeenCalled();
  });

  it("says a run in a worktree runs in that workspace, and a run in local in the checkout", async () => {
    const tree = worktree("app", "fix-login");
    const { unmount } = render(<Composer project={app} runIn={tree} />);
    expect(
      await screen.findByText(/Runs in this workspace, on the branch it has out/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/project's own checkout/)).not.toBeInTheDocument();
    unmount();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    expect(await screen.findByText(/Runs in the project's own checkout/)).toBeInTheDocument();
  });

  it("adds the project's memory after the message unless told not to, and can show it", async () => {
    const preview =
      "## Project memory\n\n- The tests need TZ=UTC. (memory ab12cd34, from the user)\n";
    core.memoryGet.mockResolvedValue({
      projectId: "p-app",
      shared: true,
      preview,
      entries: [
        {
          id: "ab12cd34-0000",
          shortId: "ab12cd34",
          text: "The tests need TZ=UTC.",
          state: "approved",
          author: "user",
          from: "the user",
          createdAt: 0,
          updatedAt: 0,
          history: [],
        },
      ],
    });
    core.ptySpawn.mockResolvedValue(session("w-app"));
    useProjectsStore.setState({ composingProjectId: null, composingWorkspaceId: "w-app" });
    const user = userEvent.setup();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    const add = await screen.findByRole("checkbox", { name: /Add this project.s memory/ });
    expect(add).toBeChecked();
    expect(screen.getByText(/1 approved entry/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show" }));
    expect(screen.getByLabelText("Project memory to be added")).toHaveTextContent("TZ=UTC");

    await user.click(add);
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix it{Enter}");
    await waitFor(() => expect(core.ptySpawn).toHaveBeenCalled());
    expect(core.ptySpawn.mock.calls[0]![0].harness).toMatchObject({
      prompt: "Fix it",
      skipMemory: true,
    });
  });

  it("tells the agent about the workspace's other conversations unless told not to", async () => {
    core.conversationContext.mockResolvedValue({
      about: "codex's conversation",
      note: "Other agents have worked in this workspace: codex (2 turns, last …).",
      digest: "## codex · conversation 3f2a · 2 turns",
    });
    core.ptySpawn.mockResolvedValue(session("w-app"));
    useProjectsStore.setState({ composingProjectId: null, composingWorkspaceId: "w-app" });
    const user = userEvent.setup();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    const tell = await screen.findByRole("checkbox", {
      name: /Tell the agent it can read codex.s conversation here/,
    });
    expect(tell).toBeChecked();
    expect(core.conversationContext).toHaveBeenCalledWith("w-app", null);
    expect(screen.getByText(/with none it is not told/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Show the other conversations" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText(/codex \(2 turns/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Close" }));

    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix it");
    expect(tell.closest("label")).toHaveTextContent(/here, after the message\. Your message stays/);
    await user.click(tell);
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "{Enter}");
    await waitFor(() => expect(core.ptySpawn).toHaveBeenCalled());
    expect(core.ptySpawn.mock.calls[0]![0].harness).toMatchObject({
      prompt: "Fix it",
      skipContext: true,
    });
  });

  it("starts once however often Start is pressed while it is still starting", async () => {
    let spawned: (info: ReturnType<typeof session>) => void = () => {};
    core.ptySpawn.mockReturnValue(new Promise((resolve) => (spawned = resolve)));
    useProjectsStore.setState({ composingProjectId: null, composingWorkspaceId: "w-app" });
    const user = userEvent.setup();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    await user.type(await screen.findByRole("textbox", { name: /work on/ }), "Fix it{Enter}");
    await user.keyboard("{Enter}");
    fireEvent.submit(screen.getByRole("form", { name: "Run in local" }));
    spawned(session("w-app"));
    await waitFor(() => expect(useTerminalStore.getState().tabs).toHaveLength(1));
    expect(core.ptySpawn).toHaveBeenCalledTimes(1);
  });

  it("opens on the agent whose button asked for it, without the last picks for another", async () => {
    useProjectsStore.setState({
      composingProjectId: null,
      composingWorkspaceId: "w-app",
      composingPrompt: "# Handoff from Yardsort\n",
      composingHarness: "codex",
      ui: {
        "composer.last.p-app": JSON.stringify({ harness: "claude", model: "opus", effort: "low" }),
      },
    });
    core.ptySpawn.mockResolvedValue(session("w-app"));
    const user = userEvent.setup();
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    const picker = await screen.findByRole("combobox", { name: "Harness" });
    await waitFor(() => expect(picker).toHaveValue("codex"));
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Go{Enter}");
    await waitFor(() => expect(core.ptySpawn).toHaveBeenCalled());
    expect(core.ptySpawn).toHaveBeenCalledWith(
      expect.objectContaining({
        harness: expect.objectContaining({ id: "codex", model: null, effort: null }),
      }),
    );
  });

  it("says an empty shared memory only asks the agent to propose", async () => {
    core.memoryGet.mockResolvedValue({
      projectId: "p-app",
      shared: true,
      preview: "## Project memory\n\nNothing is in it yet.\n",
      entries: [],
    });
    useProjectsStore.setState({ composingProjectId: null, composingWorkspaceId: "w-app" });
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    const ask = await screen.findByRole("checkbox", {
      name: /propose entries for this project.s memory/,
    });
    expect(ask).toBeChecked();
    expect(screen.getByText(/nothing is approved yet/)).toBeInTheDocument();
    expect(screen.queryByText(/approved entries/)).not.toBeInTheDocument();
  });

  it("shows your history with the chosen agent, and says when it is too little to go on", async () => {
    core.outcomesAgents.mockResolvedValue([
      {
        harness: "claude",
        attempts: 6,
        kept: 3,
        keptByMerge: 1,
        partly: 1,
        discarded: 1,
        known: 5,
        enough: true,
      },
      {
        harness: "codex",
        attempts: 2,
        kept: 1,
        keptByMerge: 0,
        partly: 0,
        discarded: 0,
        known: 1,
        enough: false,
      },
    ]);
    const user = await renderComposer();
    const line = await screen.findByLabelText("Your history with this agent");
    expect(line).toHaveTextContent("kept 3 of 5 (1 by merge)");
    expect(line).toHaveTextContent("never used to choose for you");
    await user.selectOptions(screen.getByRole("combobox", { name: "Harness" }), "codex");
    expect(screen.getByLabelText("Your history with this agent")).toHaveTextContent(
      "too few to say yet — 1 outcome so far",
    );
  });

  it("does not offer importing when running in an existing workspace", async () => {
    render(<Composer project={app} runIn={app.workspaces[0]} />);
    await screen.findByRole("form", { name: "Run in local" });
    expect(screen.queryByRole("button", { name: "Import worktrees…" })).not.toBeInTheDocument();
  });

  it("puts the ticked presets on the new workspace, each with its answer, and ticks them again next time", async () => {
    const created = worktree("app", "fix-login");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    core.triggerPresets.mockResolvedValue(triggerPresets);
    const user = await renderComposer();

    const presets = await screen.findByRole("group", {
      name: "When something happens in the new workspace",
    });
    // No smoke test in the project: nothing to answer that preset's question with.
    expect(
      within(presets).getByRole("checkbox", { name: "Smoke test when the work is done" }),
    ).toBeDisabled();
    expect(within(presets).getByText("— no smoke tests here")).toBeInTheDocument();
    await user.click(
      within(presets).getByRole("checkbox", { name: "Review when the work is done" }),
    );
    await user.selectOptions(
      within(presets).getByRole("combobox", { name: "Review when the work is done: Who reviews" }),
      "codex",
    );
    await user.click(within(presets).getByRole("checkbox", { name: "Address reviews" }));
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug{Enter}");

    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        presets: [
          { id: "review-when-done", answer: "codex" },
          { id: "address-reviews", answer: null },
        ],
      }),
    );
    const remembered = JSON.parse(core.uiStateSave.mock.calls.at(-1)![1]);
    expect(remembered.presets).toEqual({ "review-when-done": "codex", "address-reviews": "" });

    // The next workspace in the project starts ticked the same way.
    cleanup();
    useProjectsStore.setState({ ui: { "composer.last.p-app": JSON.stringify(remembered) } });
    await renderComposer();
    const again = await screen.findByRole("group", {
      name: "When something happens in the new workspace",
    });
    expect(
      within(again).getByRole("checkbox", { name: "Review when the work is done" }),
    ).toBeChecked();
    expect(within(again).getByRole("checkbox", { name: "Address reviews" })).toBeChecked();
    expect(
      within(again).getByRole("combobox", { name: "Review when the work is done: Who reviews" }),
    ).toHaveValue("codex");
  });

  it("holds Start while a ticked preset's smoke tests are still being read", async () => {
    const created = worktree("app", "fix-login");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: [],
    });
    core.triggerPresets.mockResolvedValue(triggerPresets);
    let tests: (found: unknown[]) => void = () => {};
    core.testListInProject.mockReturnValue(new Promise((resolve) => (tests = resolve)));
    // Ticked last time in the project.
    useProjectsStore.setState({
      ui: { "composer.last.p-app": JSON.stringify({ presets: { "smoke-when-done": "login" } }) },
    });
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix the login bug");
    const presets = await screen.findByRole("group", {
      name: "When something happens in the new workspace",
    });
    expect(
      within(presets).getByRole("checkbox", { name: "Smoke test when the work is done" }),
    ).toBeChecked();
    expect(within(presets).getByText("— reading the smoke tests…")).toBeInTheDocument();
    const start = screen.getByRole("button", { name: "Start" });
    expect(start).toBeDisabled();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "{Enter}");
    expect(core.workspaceCreate).not.toHaveBeenCalled();

    const login = { id: "login", name: "login", runnable: true, browserMissing: false };
    tests([login]);
    await waitFor(() => expect(start).toBeEnabled());
    await user.click(start);
    expect(core.workspaceCreate).toHaveBeenCalledWith(
      expect.objectContaining({ presets: [{ id: "smoke-when-done", answer: "login" }] }),
    );
  });

  it("says which ticked presets were refused once the workspace has started", async () => {
    const created = worktree("app", "fix-login");
    core.workspaceCreate.mockResolvedValue({
      workspace: created,
      session: session(created.id),
      refusedPresets: ["“Address reviews” was not added: the forge could not be asked."],
    });
    const user = await renderComposer();
    await user.type(screen.getByRole("textbox", { name: /work on/ }), "Fix it{Enter}");
    await waitFor(() =>
      expect(useProjectsStore.getState().error).toBe(
        "“Address reviews” was not added: the forge could not be asked.",
      ),
    );
    expect(useTerminalStore.getState().active[created.id]).toBe("s1");
  });
});
