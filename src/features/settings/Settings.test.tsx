import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AssistStatus, HarnessDef, HarnessInfo, SettingsInfo } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  workflowWriterStatus: vi.fn().mockResolvedValue({ harnessId: null, status: { problem: null } }),
  harnessesList: vi.fn(),
  harnessSave: vi.fn(),
  harnessReset: vi.fn(),
  harnessPreview: vi.fn(),
  harnessTest: vi.fn(),
  settingsGet: vi.fn(),
  settingsSaveWorkspaces: vi.fn(),
  settingsSaveGeneral: vi.fn(),
  settingsSaveRunsWhenClosed: vi.fn(),
  settingsSaveFloorManager: vi.fn(),
  settingsSaveTerminalMemory: vi.fn(),
  settingsSaveActivity: vi.fn(),
  activityDiagnostics: vi.fn(),
  activityClear: vi.fn(),
  assistStatus: vi.fn(),
  assistSaveKey: vi.fn(),
  assistForgetKey: vi.fn(),
  assistTestKey: vi.fn(),
  assistSaveSettings: vi.fn(),
  assistReview: vi.fn(),
  ptyClose: vi.fn(),
  ysInstall: vi.fn(),
  remoteStatus: vi.fn().mockResolvedValue({ host: null, devices: [] }),
}));
const native = vi.hoisted(() => ({ pickFolder: vi.fn() }));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));
vi.mock("@/lib/native", () => ({ native }));
vi.mock("@/features/terminal/TerminalView", () => ({
  TerminalView: ({ sessionId }: { sessionId: string }) => <div>terminal for {sessionId}</div>,
}));

import { useAssistStore } from "@/stores/assist";
import { useHarnessStore } from "@/stores/harnesses";
import { SettingsDialog } from "./SettingsDialog";
import { useAppStore } from "@/stores/app";
import { usePreflightStore } from "@/stores/preflight";

const claude: HarnessInfo = {
  id: "claude",
  label: "Claude Code",
  command: "claude",
  baseArgs: [],
  autoArgs: ["--permission-mode", "auto"],
  autoMode: false,
  modelArgs: ["--model", "{model}"],
  effortArgs: ["--effort", "{effort}"],
  sessionArgs: ["--session-id", "{session_id}"],
  promptArgs: ["{prompt}"],
  resumeArgs: ["--resume", "{session_id}"],
  forkArgs: ["--resume", "{session_id}", "--fork-session"],
  writeArgs: ["--print", "{prompt}"],
  contextArgs: ["--append-system-prompt", "{context}"],
  resumeContextArgs: [],
  efforts: ["low", "high"],
  models: ["opus"],
  promptTransport: "argv",
  sessionIdMode: "assigned",
  stdinReadyMs: 1500,
  enabled: true,
  resolvedPath: "/usr/bin/claude",
  builtin: true,
  modified: false,
};
const codex: HarnessInfo = {
  ...claude,
  id: "codex",
  label: "Codex",
  command: "codex",
  autoArgs: [],
  effortArgs: ["-c", 'model_reasoning_effort="{effort}"'],
  sessionArgs: [],
  sessionIdMode: "latestInCwd",
  resolvedPath: null,
};

const settings: SettingsInfo = {
  editorCommand: null,
  notifyWhenQuiet: true,
  checkForUpdates: true,
  approvalCodeInNotification: true,
  runsWhenClosed: true,
  runsWhenClosedUntold: false,
  terminalMemory: null,
  workspaces: { worktreeRoot: null, branchPrefix: "ys" },
  defaultWorktreeRoot: "/home/me/yardsort",
  worktreeRootOverride: null,
  filePath: "/home/me/.config/yardsort/settings.toml",
  problem: null,
  activity: {
    recordLifecycle: true,
    showTimeline: false,
    captureClaude: false,
    captureCodex: false,
    captureOpencode: false,
    captureGrok: false,
    captureOmp: false,
    capturePi: false,
    captureCursor: false,
  },
  showUsageInSidebar: true,
  updateModelPrices: true,
  floorManager: "ask",
};

const assistStatus = (extra: Partial<AssistStatus> = {}): AssistStatus => ({
  keySource: "none",
  keyHint: null,
  problem: null,
  reviewChanges: false,
  suggestInComposer: false,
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

/** A key already saved in the credential store. */
const withKey = (extra: Partial<AssistStatus> = {}): AssistStatus =>
  assistStatus({ keySource: "keychain", keyHint: "…1234", ...extra });

const savedDef = () => core.harnessSave.mock.calls.at(-1)![0] as HarnessDef;

async function openSettings() {
  const onClose = vi.fn();
  render(<SettingsDialog onClose={onClose} />);
  await screen.findByRole("button", { name: /Codex/ });
  return { user: userEvent.setup(), onClose };
}

describe("Settings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    core.activityDiagnostics.mockResolvedValue({
      events: 0,
      runs: 0,
      spoolDir: "/tmp/ys/activity/spool",
      spoolPending: 0,
      counters: [],
      inboxDir: "/tmp/ys/activity/inbox",
      inboxPending: 0,
      claudeHooksFile: "/tmp/ys/activity/hooks/claude.json",
    });
    core.harnessesList.mockResolvedValue([claude, codex]);
    core.harnessPreview.mockImplementation(async (def: HarnessDef) => ({
      resolvedPath: def.command === "claude" ? "/usr/bin/claude" : null,
      start: [
        def.command,
        ...(def.autoMode ? (def.autoArgs ?? []) : []),
        ...def.modelArgs,
        ...def.promptArgs,
      ],
      resume: [def.command, ...def.resumeArgs],
      fork: [def.command, ...def.forkArgs],
      problem: null,
    }));
    core.settingsGet.mockResolvedValue(settings);
    core.assistStatus.mockResolvedValue(assistStatus());
    useAssistStore.setState({ status: null });
    core.ptyClose.mockResolvedValue(undefined);
    useHarnessStore.setState({ harnesses: [], loaded: false });
  });

  describe("harnesses", () => {
    it("lists every harness with its status and shows the first one's definition", async () => {
      await openSettings();
      const list = screen.getByRole("navigation", { name: "Harnesses" });
      expect(
        within(list)
          .getAllByRole("button")
          .map((b) => b.textContent),
      ).toEqual(["Claude Code", "Codex", "Add custom harness"]);
      expect(screen.getByLabelText("Command")).toHaveValue("claude");
      expect(screen.getByLabelText("Fork args")).toHaveValue(
        "--resume {session_id} --fork-session",
      );
      expect(screen.getByLabelText("Id")).toBeDisabled();
      expect(await screen.findByText("Found at /usr/bin/claude")).toBeInTheDocument();
    });

    it("shows arguments with quotes the way they must be typed, and says when a command is missing", async () => {
      const { user } = await openSettings();
      await user.click(screen.getByRole("button", { name: /Codex/ }));
      expect(screen.getByLabelText("Effort args")).toHaveValue(
        `-c 'model_reasoning_effort="{effort}"'`,
      );
      expect(await screen.findByText("Not found on your PATH.")).toBeInTheDocument();
    });

    it("previews the exact command line as the definition is edited", async () => {
      const { user } = await openSettings();
      const preview = screen.getByRole("region", { name: "Command preview" });
      await within(preview).findByText("claude --model {model} {prompt}");

      const always = screen.getByLabelText("Always args");
      await user.type(always, "--verbose");
      await waitFor(() =>
        expect(core.harnessPreview).toHaveBeenLastCalledWith(
          expect.objectContaining({ baseArgs: ["--verbose"] }),
        ),
      );
    });

    it("turns auto mode on with the harness's own flag, and offers it only when there is one", async () => {
      core.harnessSave.mockResolvedValue([{ ...claude, autoMode: true, modified: true }, codex]);
      const { user } = await openSettings();
      const preview = screen.getByRole("region", { name: "Command preview" });
      await within(preview).findByText("claude --model {model} {prompt}");
      expect(screen.getByLabelText("Auto args")).toHaveValue("--permission-mode auto");

      const auto = screen.getByRole("checkbox", { name: /Always start in auto mode/ });
      expect(auto).not.toBeChecked();
      await user.click(auto);
      await within(preview).findByText("claude --permission-mode auto --model {model} {prompt}");
      await user.click(screen.getByRole("button", { name: "Save" }));
      expect(core.harnessSave.mock.calls[0]![0]).toMatchObject({
        autoMode: true,
        autoArgs: ["--permission-mode", "auto"],
      });

      // Codex here has no auto args: nothing to turn on until some are given.
      await user.click(screen.getByRole("button", { name: /Codex/ }));
      const none = screen.getByRole("checkbox", { name: /Always start in auto mode/ });
      expect(none).toBeDisabled();
      await user.type(screen.getByLabelText("Auto args"), "--approve-for-me");
      expect(none).toBeEnabled();
    });

    it("saves the resume context args as words, after the resume and fork args", async () => {
      core.harnessSave.mockResolvedValue([{ ...claude, modified: true }, codex]);
      const { user } = await openSettings();
      const resumed = screen.getByLabelText("Resume context args");
      expect(resumed).toHaveValue("");
      await user.type(resumed, "--system-prompt-snapshot off --append-system-prompt {{context}");
      await user.click(screen.getByRole("button", { name: "Save" }));
      expect(core.harnessSave.mock.calls[0]![0]).toMatchObject({
        resumeContextArgs: [
          "--system-prompt-snapshot",
          "off",
          "--append-system-prompt",
          "{context}",
        ],
      });
    });

    it("warns on the switch when an agent's auto mode approves everything not denied", async () => {
      const opencode = { ...codex, id: "opencode", label: "OpenCode", autoArgs: ["--auto"] };
      core.harnessesList.mockResolvedValue([claude, codex, opencode]);
      const { user } = await openSettings();
      expect(screen.queryByText(/broader than the other agents/)).toBeNull();
      await user.click(screen.getByRole("button", { name: /OpenCode/ }));
      expect(await screen.findByText(/broader than the other agents/)).toBeInTheDocument();
    });

    it("saves edits as parsed arguments and lists", async () => {
      core.harnessSave.mockResolvedValue([{ ...claude, modified: true }, codex]);
      const { user } = await openSettings();
      const save = screen.getByRole("button", { name: "Save" });
      expect(save).toBeDisabled();

      const always = screen.getByLabelText("Always args");
      await user.type(always, `--append-system-prompt "be brief"`);
      const efforts = screen.getByLabelText("Effort levels");
      await user.clear(efforts);
      await user.type(efforts, "low, medium , max");
      await user.click(screen.getByLabelText(/Offer this harness/));
      await user.click(save);

      expect(savedDef()).toMatchObject({
        id: "claude",
        baseArgs: ["--append-system-prompt", "be brief"],
        efforts: ["low", "medium", "max"],
        enabled: false,
      });
      expect(savedDef()).not.toHaveProperty("resolvedPath");
      expect(
        await within(screen.getByRole("navigation")).findByText("modified"),
      ).toBeInTheDocument();
    });

    it("refuses to save while a quote is open, pointing at the field", async () => {
      const { user } = await openSettings();
      await user.type(screen.getByLabelText("Prompt args"), ` --msg "oops`);
      expect(await screen.findByText("A quote is left open.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
      expect(screen.getByText(/Fix the arguments above/)).toBeInTheDocument();
    });

    it("shows why the core rejected a definition and keeps the edits", async () => {
      core.harnessSave.mockRejectedValue({
        code: "invalid_harness",
        message: "The command cannot be empty.",
      });
      const { user } = await openSettings();
      await user.clear(screen.getByLabelText("Command"));
      await user.click(screen.getByRole("button", { name: "Save" }));
      expect(await screen.findByText("The command cannot be empty.")).toBeInTheDocument();
      expect(screen.getByLabelText("Command")).toHaveValue("");
    });

    it("restores a modified built-in, and only a modified one", async () => {
      core.harnessesList.mockResolvedValue([
        { ...claude, command: "/opt/claude", modified: true },
        codex,
      ]);
      core.harnessReset.mockResolvedValue([claude, codex]);
      const { user } = await openSettings();
      expect(screen.getByLabelText("Command")).toHaveValue("/opt/claude");

      await user.click(screen.getByRole("button", { name: "Restore defaults" }));

      expect(core.harnessReset).toHaveBeenCalledWith("claude");
      await waitFor(() => expect(screen.getByLabelText("Command")).toHaveValue("claude"));
      expect(screen.getByRole("button", { name: "Restore defaults" })).toBeDisabled();
    });

    it("adds a custom harness, which can later be deleted", async () => {
      const aider: HarnessInfo = {
        ...codex,
        id: "aider",
        label: "Aider",
        command: "aider",
        modelArgs: [],
        effortArgs: [],
        promptArgs: ["--message", "{prompt}"],
        resumeArgs: [],
        forkArgs: [],
        writeArgs: [],
        efforts: [],
        models: [],
        builtin: false,
      };
      core.harnessSave.mockResolvedValue([claude, codex, aider]);
      core.harnessReset.mockResolvedValue([claude, codex]);
      const { user } = await openSettings();

      await user.click(screen.getByRole("button", { name: "Add custom harness" }));
      await user.type(screen.getByLabelText("Label"), "Aider");
      await user.type(screen.getByLabelText("Id"), "aider");
      await user.type(screen.getByLabelText("Command"), "aider");
      const prompt = screen.getByLabelText("Prompt args");
      await user.clear(prompt);
      await user.type(prompt, "--message {{prompt}");
      await user.click(screen.getByRole("button", { name: "Add harness" }));

      expect(savedDef()).toMatchObject({
        id: "aider",
        command: "aider",
        promptArgs: ["--message", "{prompt}"],
      });
      expect(await within(screen.getByRole("navigation")).findByText("custom")).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "Delete harness" }));
      expect(core.harnessReset).toHaveBeenCalledWith("aider");
      await waitFor(() =>
        expect(screen.queryByRole("button", { name: /Aider/ })).not.toBeInTheDocument(),
      );
    });

    it("test-launches the definition as edited, and closes the session with the dialog", async () => {
      core.harnessTest.mockResolvedValue({ id: "test-session" });
      const { user } = await openSettings();
      await user.type(screen.getByLabelText("Always args"), "--debug");
      await user.click(screen.getByRole("button", { name: "Test launch" }));

      expect(await screen.findByText("terminal for test-session")).toBeInTheDocument();
      expect(core.harnessTest.mock.calls[0]![0]).toMatchObject({ baseArgs: ["--debug"] });
      expect(core.harnessSave).not.toHaveBeenCalled();

      await user.click(screen.getByRole("button", { name: "Close" }));
      expect(core.ptyClose).toHaveBeenCalledWith("test-session");
    });
  });

  describe("workspaces", () => {
    async function openWorkspaces() {
      const opened = await openSettings();
      await opened.user.click(screen.getByRole("tab", { name: "Workspaces" }));
      await screen.findByLabelText("Branch prefix");
      return opened;
    }

    it("shows the defaults and an example branch that follows the prefix", async () => {
      const { user } = await openWorkspaces();
      expect(screen.getByLabelText("Worktree folder")).toHaveAttribute(
        "placeholder",
        "/home/me/yardsort",
      );
      expect(screen.getByText("ys/fix-login-bug")).toBeInTheDocument();
      await user.clear(screen.getByLabelText("Branch prefix"));
      expect(screen.getByText("fix-login-bug")).toBeInTheDocument();
    });

    it("saves the folder and prefix", async () => {
      core.settingsSaveWorkspaces.mockImplementation(async (workspaces) => ({
        ...settings,
        workspaces,
      }));
      native.pickFolder.mockResolvedValue("/data/worktrees");
      const { user } = await openWorkspaces();

      await user.click(screen.getByRole("button", { name: "Browse…" }));
      const prefix = screen.getByLabelText("Branch prefix");
      await user.clear(prefix);
      await user.type(prefix, "joao");
      await user.click(screen.getByRole("button", { name: "Save" }));

      expect(core.settingsSaveWorkspaces).toHaveBeenCalledWith({
        worktreeRoot: "/data/worktrees",
        branchPrefix: "joao",
      });
      expect(await screen.findByText("Saved.")).toBeInTheDocument();
    });

    it("shows a rejected value's reason", async () => {
      core.settingsSaveWorkspaces.mockRejectedValue({
        code: "invalid_settings",
        message: '"has space" cannot be part of a git branch name.',
      });
      const { user } = await openWorkspaces();
      await user.type(screen.getByLabelText("Branch prefix"), " space");
      await user.click(screen.getByRole("button", { name: "Save" }));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "cannot be part of a git branch name",
      );
    });

    it("warns about an unreadable settings file and an environment override", async () => {
      core.settingsGet.mockResolvedValue({
        ...settings,
        problem: "settings.toml could not be read: expected `]`",
        worktreeRootOverride: "/tmp/ys-wt",
      });
      await openWorkspaces();
      expect(screen.getByRole("alert")).toHaveTextContent(
        /could not be read[\s\S]*settings\.toml\.unreadable/,
      );
      expect(
        screen.getByText(/Overridden by YARDSORT_WORKTREE_ROOT.*\/tmp\/ys-wt/),
      ).toBeInTheDocument();
    });
  });

  it("saves the editor command, and clearing it goes back to auto-detect", async () => {
    core.settingsSaveGeneral.mockImplementation(async (general) => ({ ...settings, ...general }));
    const { user } = await openSettings();
    await user.click(screen.getByRole("tab", { name: "General" }));
    const editor = await screen.findByLabelText("Editor command");
    expect(editor).toHaveAttribute("placeholder", "auto-detect");

    await user.type(editor, " zed ");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(core.settingsSaveGeneral).toHaveBeenLastCalledWith({
      editorCommand: "zed",
      notifyWhenQuiet: true,
      checkForUpdates: true,
      approvalCodeInNotification: true,
    });

    await user.clear(editor);
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(core.settingsSaveGeneral).toHaveBeenLastCalledWith(
      expect.objectContaining({ editorCommand: null }),
    );
  });

  it("turns finish notifications off, and tells the rest of the app", async () => {
    core.settingsSaveGeneral.mockImplementation(async (general) => ({ ...settings, ...general }));
    const { user } = await openSettings();
    await user.click(screen.getByRole("tab", { name: "General" }));
    const save = await screen.findByRole("button", { name: "Save" });
    expect(save).toBeDisabled();

    await user.click(screen.getByRole("checkbox", { name: /Notify me when an agent finishes/ }));
    await user.click(save);
    expect(core.settingsSaveGeneral).toHaveBeenLastCalledWith(
      expect.objectContaining({ notifyWhenQuiet: false, checkForUpdates: true }),
    );
    expect(useAppStore.getState().notifyWhenQuiet).toBe(false);
  });

  it("turns runs with the window closed off, on its own and at once", async () => {
    core.settingsSaveRunsWhenClosed.mockImplementation(async (on: boolean) => ({
      ...settings,
      runsWhenClosed: on,
    }));
    const { user } = await openSettings();
    await user.click(screen.getByRole("tab", { name: "General" }));
    const runs = await screen.findByRole("switch", { name: /when Yardsort is closed/ });
    expect(runs).toBeChecked();
    await user.click(runs);
    expect(core.settingsSaveRunsWhenClosed).toHaveBeenLastCalledWith(false);
    expect(runs).not.toBeChecked();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });

  describe("the memory limit", () => {
    const memory = {
      limit: true,
      percent: 75,
      minPercent: 10,
      maxPercent: 95,
      totalMb: 64 * 1024,
    };
    const openGeneral = async (terminalMemory: SettingsInfo["terminalMemory"]) => {
      core.settingsGet.mockResolvedValue({ ...settings, terminalMemory });
      core.settingsSaveTerminalMemory.mockImplementation(
        async (limit: boolean, percent: number) => ({
          ...settings,
          terminalMemory: { ...memory, limit, percent },
        }),
      );
      const { user } = await openSettings();
      await user.click(screen.getByRole("tab", { name: "General" }));
      await screen.findByLabelText("Editor command");
      return user;
    };
    const theSwitch = () => screen.queryByRole("switch", { name: /Limit the memory/ });

    it("is not offered where nothing can limit it", async () => {
      await openGeneral(null);
      expect(theSwitch()).toBeNull();
    });

    it("is set at once, and says how much memory that is", async () => {
      const user = await openGeneral(memory);
      expect(screen.getByText("48 GB of 64 GB.")).toBeInTheDocument();
      const percent = screen.getByLabelText(/in percent of this computer/);
      const set = screen.getByRole("button", { name: "Set limit" });
      expect(set).toBeDisabled();

      await user.clear(percent);
      await user.type(percent, "5");
      expect(screen.getByRole("alert")).toHaveTextContent("between 10 and 95");
      expect(set).toBeDisabled();

      await user.type(percent, "0{Enter}");
      expect(core.settingsSaveTerminalMemory).toHaveBeenCalledExactlyOnceWith(true, 50);
      expect(core.settingsSaveGeneral).not.toHaveBeenCalled();
      expect(await screen.findByText("32 GB of 64 GB.")).toBeInTheDocument();
    });

    it("is turned off on its own", async () => {
      const user = await openGeneral(memory);
      await user.click(theSwitch()!);
      expect(core.settingsSaveTerminalMemory).toHaveBeenCalledExactlyOnceWith(false, 75);
      expect(theSwitch()).not.toBeChecked();
      expect(screen.queryByLabelText(/in percent of this computer/)).toBeNull();
    });

    it("says when it waits because the agents use more now, and shows what was saved", async () => {
      const user = await openGeneral(memory);
      core.settingsSaveTerminalMemory.mockRejectedValue({
        code: "x",
        message: "Not in effect yet",
      });
      core.settingsGet.mockResolvedValue({
        ...settings,
        terminalMemory: { ...memory, percent: 20 },
      });
      const percent = screen.getByLabelText(/in percent of this computer/);
      await user.clear(percent);
      await user.type(percent, "20");
      await user.click(screen.getByRole("button", { name: "Set limit" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Not in effect yet");
      expect(screen.getByRole("button", { name: "Set limit" })).toBeDisabled();
    });
  });

  it("saves the Floor Manager permission as soon as it is chosen", async () => {
    core.settingsSaveFloorManager.mockImplementation(
      async (level: SettingsInfo["floorManager"]) => ({
        ...settings,
        floorManager: level,
      }),
    );
    const { user } = await openSettings();
    await user.click(screen.getByRole("tab", { name: "General" }));
    expect(await screen.findByRole("radio", { name: /Ask first/ })).toBeChecked();
    expect(screen.getByText(/The next ys command follows this/)).toBeInTheDocument();

    const trusted = screen.getByRole("radio", { name: /Trusted/ });
    await user.click(trusted);
    expect(core.settingsSaveFloorManager).toHaveBeenCalledWith("trusted");
    await waitFor(() => expect(trusted).toBeChecked());
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });

  it("installs the ys command from General", async () => {
    const ys = {
      version: "0.10.0",
      method: "link" as const,
      bundled: "/Applications/Yardsort.app/Contents/MacOS/ys",
      target: "/usr/local/bin/ys",
      installed: false,
      targetOnPath: true,
      found: null,
      foundVersion: null,
      foundIsOurs: false,
    };
    usePreflightStore.setState({
      report: {
        git: { path: "/usr/bin/git", version: "git version 2.55.0" },
        harnesses: [],
        env: { source: "loginShell", shell: "/bin/zsh", pathEntries: 3, warning: null },
        os: "macos",
        ready: true,
        ys,
      },
    });
    core.ysInstall.mockResolvedValue({
      ...ys,
      installed: true,
      found: ys.target,
      foundVersion: ys.version,
      foundIsOurs: true,
    });
    const { user } = await openSettings();
    await user.click(screen.getByRole("tab", { name: "General" }));
    const section = await screen.findByRole("region", { name: "Command line" });
    expect(section).toHaveTextContent("macOS will ask for your password");

    await user.click(within(section).getByRole("button", { name: "Install ys" }));
    expect(core.ysInstall).toHaveBeenCalledWith(false);
    expect(
      await within(section).findByText(/It points into the app, so it is updated/),
    ).toBeInTheDocument();
  });

  it("takes the keyboard when it opens and hands it back when it closes", async () => {
    // Opened by shortcut, focus is still in the terminal, which swallows every key.
    const terminal = document.createElement("textarea");
    document.body.append(terminal);
    terminal.focus();

    const { user } = await openSettings();
    expect(screen.getByRole("dialog", { name: "Settings" })).toHaveFocus();

    expect(user).toBeDefined();
    cleanup(); // closing unmounts the dialog
    expect(terminal).toHaveFocus();
    terminal.remove();
  });

  describe("assist", () => {
    const openAssist = async () => {
      const opened = await openSettings();
      await opened.user.click(screen.getByRole("tab", { name: "Assist" }));
      await screen.findByLabelText("TypeSafe API key");
      return opened;
    };

    it("takes a key, checks it with TypeSafe, and never shows it again", async () => {
      core.assistSaveKey.mockResolvedValue(withKey());
      const { user } = await openAssist();
      expect(screen.getByRole("checkbox", { name: /Check changed files/ })).toBeDisabled();

      const field = screen.getByLabelText("TypeSafe API key");
      await user.type(field, "ts-live-abcd1234");
      await user.click(screen.getByRole("button", { name: "Save" }));

      expect(core.assistSaveKey).toHaveBeenCalledWith("ts-live-abcd1234");
      expect(field).toHaveValue("");
      expect(await screen.findByText(/Saved in your system credential store/)).toHaveTextContent(
        "…1234",
      );
      expect(screen.getByRole("checkbox", { name: /Check changed files/ })).toBeEnabled();
    });

    it("explains a key TypeSafe will not take, and keeps the features off", async () => {
      core.assistSaveKey.mockRejectedValue({
        code: "assist_bad_key",
        message: "TypeSafe did not accept the API key.",
      });
      const { user } = await openAssist();
      await user.type(screen.getByLabelText("TypeSafe API key"), "nope");
      await user.click(screen.getByRole("button", { name: "Save" }));

      expect(await screen.findByRole("alert")).toHaveTextContent("did not accept the API key");
      expect(screen.getByRole("checkbox", { name: /Check changed files/ })).toBeDisabled();
    });

    it("switches each feature on by itself, and says what each one sends", async () => {
      core.assistStatus.mockResolvedValue(withKey());
      core.assistSaveSettings.mockResolvedValue(withKey({ reviewChanges: true }));
      const { user } = await openAssist();

      await user.click(screen.getByRole("checkbox", { name: /Check changed files/ }));
      expect(core.assistSaveSettings).toHaveBeenCalledWith(
        true,
        false,
        false,
        false,
        withKey().thresholds,
      );
      expect(screen.getByText(/Sends the diff of each changed file/)).toBeInTheDocument();
      expect(screen.getByText(/Sends the message you are typing/)).toBeInTheDocument();
    });

    it("offers to tell Assist who wrote each file only once the review is on, and says what that sends", async () => {
      core.assistStatus.mockResolvedValue(withKey());
      core.assistSaveSettings.mockResolvedValue(withKey({ reviewChanges: true }));
      const { user } = await openAssist();
      const tell = screen.getByRole("checkbox", { name: /Tell Assist what the agents reported/ });
      expect(tell).toBeDisabled();
      expect(screen.getByText(/sends one sentence in the Changes list/)).toBeInTheDocument();
      expect(screen.getByText(/Never a tool, a time or a command/)).toBeInTheDocument();

      await user.click(screen.getByRole("checkbox", { name: /Check changed files/ }));
      await waitFor(() => expect(tell).toBeEnabled());
      core.assistSaveSettings.mockResolvedValue(
        withKey({ reviewChanges: true, sendProvenance: true }),
      );
      await user.click(tell);
      expect(core.assistSaveSettings).toHaveBeenLastCalledWith(
        true,
        false,
        true,
        false,
        withKey().thresholds,
      );
    });

    it("offers checking memory proposals as its own switch, and says what it sends", async () => {
      core.assistStatus.mockResolvedValue(withKey());
      core.assistSaveSettings.mockResolvedValue(withKey({ checkMemory: true }));
      const { user } = await openAssist();
      expect(
        screen.getByText(/Sends the proposals and the project.s approved entries/),
      ).toBeInTheDocument();
      await user.click(screen.getByRole("checkbox", { name: /Check memory proposals/ }));
      expect(core.assistSaveSettings).toHaveBeenLastCalledWith(
        false,
        false,
        false,
        true,
        withKey().thresholds,
      );
    });

    it("saves the thresholds and re-reads what Jev already answered", async () => {
      core.assistStatus.mockResolvedValue(withKey({ reviewChanges: true }));
      core.assistSaveSettings.mockResolvedValue(withKey({ reviewChanges: true }));
      core.assistReview.mockResolvedValue({
        files: [],
        task: null,
        model: "jev-1.13.0",
        problem: null,
      });
      useAssistStore.setState({ workspaceId: "w1", reviewing: false });
      const { user } = await openAssist();

      const field = screen.getByLabelText("Flag a risky change at (%)");
      expect(field).toHaveValue(70);
      await user.clear(field);
      await user.type(field, "40");
      await user.click(screen.getByRole("button", { name: "Save thresholds" }));

      expect(core.assistSaveSettings).toHaveBeenCalledWith(
        true,
        false,
        false,
        false,
        expect.objectContaining({ flagAtPercent: 40, offTaskAtPercent: 60 }),
      );
      // Re-reading is free: the badges are recomputed from answers already given.
      await waitFor(() => expect(core.assistReview).toHaveBeenCalledWith("w1"));
    });

    it("refuses a threshold the core will not take, and can go back to the defaults", async () => {
      core.assistStatus.mockResolvedValue(withKey({}));
      core.assistSaveSettings.mockRejectedValue({
        code: "invalid_thresholds",
        message: "Thresholds must be between 5% and 95%.",
      });
      const { user } = await openAssist();
      expect(screen.getByRole("button", { name: "Restore defaults" })).toBeDisabled();

      const field = screen.getByLabelText("Call a file off-task at (%)");
      await user.clear(field);
      await user.type(field, "99");
      await user.click(screen.getByRole("button", { name: "Save thresholds" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("between 5% and 95%");
      expect(screen.getByRole("button", { name: "Restore defaults" })).toBeEnabled();
    });

    it("says when the credential store cannot be used", async () => {
      const problem = "The system credential store is not available. Set TYPESAFE_API_KEY.";
      core.assistStatus.mockResolvedValue(assistStatus({ keySource: "none", problem }));
      await openAssist();
      expect(await screen.findByRole("alert")).toHaveTextContent(problem);
    });
  });

  it("closes on Escape and on Done", async () => {
    const { user, onClose } = await openSettings();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });
  it("offers Remote to everyone", async () => {
    await openSettings();
    expect(await screen.findByRole("tab", { name: "Remote" })).toBeInTheDocument();
  });
});
