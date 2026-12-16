import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HarnessInfo, StandingInstruction, StandingInstructionInfo } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  harnessesList: vi.fn(),
  instructionsList: vi.fn(),
  instructionSave: vi.fn(),
  instructionReset: vi.fn(),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));

import { useHarnessStore } from "@/stores/harnesses";
import { InstructionSettings } from "./InstructionSettings";

const harness = (id: string, label: string) => ({ id, label }) as HarnessInfo;

const sync: StandingInstructionInfo = {
  id: "sync-first",
  text: "Before you start new work, run `git fetch`.",
  enabled: false,
  harnesses: [],
  builtin: true,
  modified: false,
};
const mine: StandingInstructionInfo = {
  id: "own-1",
  text: "Use pnpm, never npm.",
  enabled: true,
  harnesses: ["codex"],
  builtin: false,
  modified: false,
};

const saved = () => core.instructionSave.mock.calls.at(-1)![0] as StandingInstruction;

describe("Standing instructions", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useHarnessStore.setState({ harnesses: [], loaded: false });
    core.harnessesList.mockResolvedValue([
      harness("claude", "Claude Code"),
      harness("codex", "Codex"),
    ]);
    core.instructionsList.mockResolvedValue([sync, mine]);
  });
  afterEach(cleanup);

  async function open() {
    render(<InstructionSettings />);
    await screen.findByRole("group", { name: /git fetch/ });
    return userEvent.setup();
  }

  it("lists the built-ins and the user's own, and says how many are on", async () => {
    await open();
    expect(screen.getByText(/1 switched on/)).toBeInTheDocument();
    const builtIn = screen.getByRole("group", { name: /git fetch/ });
    expect(within(builtIn).getByText("built in")).toBeInTheDocument();
    expect(within(builtIn).getByRole("checkbox", { name: "Give to agents" })).not.toBeChecked();
    // A built-in can be restored, never deleted.
    expect(within(builtIn).queryByRole("button", { name: /Delete/ })).toBeNull();

    const own = screen.getByRole("group", { name: "Use pnpm, never npm." });
    expect(within(own).getByRole("checkbox", { name: "Give to agents" })).toBeChecked();
    const given = within(own).getByRole("group", { name: "Given to" });
    expect(within(given).getByRole("button", { name: "Codex" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(within(given).getByRole("button", { name: "Every agent" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("switches a built-in on at once, with the text as it is saved", async () => {
    core.instructionSave.mockResolvedValue([{ ...sync, enabled: true, modified: true }, mine]);
    const user = await open();
    const builtIn = screen.getByRole("group", { name: /git fetch/ });
    await user.type(within(builtIn).getByRole("textbox", { name: "Instruction" }), " Draft");
    await user.click(within(builtIn).getByRole("button", { name: "Codex" }));
    await user.click(within(builtIn).getByRole("checkbox", { name: "Give to agents" }));
    expect(saved()).toEqual({
      id: "sync-first",
      text: sync.text,
      enabled: true,
      harnesses: [],
    });
    const after = await screen.findByText("built in · changed");
    const card = after.closest<HTMLElement>('[role="group"]')!;
    expect(within(card).getByRole("button", { name: "Restore default" })).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Codex" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(within(card).getByText(/uses the saved text for every agent/)).toBeInTheDocument();
    // The edit still being made is kept, still unsaved.
    expect(within(card).getByRole("textbox", { name: "Instruction" })).toHaveValue(
      `${sync.text} Draft`,
    );
    expect(within(card).getByRole("button", { name: "Save" })).toBeInTheDocument();
  });

  it("puts the shipped text back in the box on Restore default", async () => {
    const changed = { ...sync, text: "Fetch first.", modified: true };
    core.instructionsList.mockResolvedValue([changed, mine]);
    core.instructionReset.mockResolvedValue([sync, mine]);
    render(<InstructionSettings />);
    const card = await screen.findByRole("group", { name: "Fetch first." });
    const user = userEvent.setup();
    await user.click(within(card).getByRole("button", { name: "Restore default" }));
    expect(core.instructionReset).toHaveBeenCalledWith("sync-first");
    await vi.waitFor(() =>
      expect(within(card).getByRole("textbox", { name: "Instruction" })).toHaveValue(sync.text),
    );
    expect(within(card).queryByRole("button", { name: "Save" })).toBeNull();
  });

  it("saves an edit to the text and the agents only when Save is pressed", async () => {
    core.instructionSave.mockResolvedValue([sync, mine]);
    const user = await open();
    const own = screen.getByRole("group", { name: "Use pnpm, never npm." });
    const box = within(own).getByRole("textbox", { name: "Instruction" });
    await user.clear(box);
    await user.type(box, "Use pnpm.");
    await user.click(within(own).getByRole("button", { name: "Claude Code" }));
    expect(core.instructionSave).not.toHaveBeenCalled();
    await user.click(within(own).getByRole("button", { name: "Save" }));
    expect(saved()).toEqual({
      id: "own-1",
      text: "Use pnpm.",
      enabled: true,
      harnesses: ["codex", "claude"],
    });
  });

  it("puts back what was saved on Cancel", async () => {
    const user = await open();
    const own = screen.getByRole("group", { name: "Use pnpm, never npm." });
    const box = within(own).getByRole("textbox", { name: "Instruction" });
    await user.type(box, " Always.");
    await user.click(within(own).getByRole("button", { name: "Every agent" }));
    await user.click(within(own).getByRole("button", { name: "Cancel" }));
    expect(box).toHaveValue("Use pnpm, never npm.");
    expect(within(own).getByRole("button", { name: "Codex" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(core.instructionSave).not.toHaveBeenCalled();
  });

  it("adds one of the user's own, for every agent unless told otherwise", async () => {
    core.instructionSave.mockResolvedValue([
      sync,
      mine,
      { ...mine, id: "own-2", text: "Say which files you changed.", harnesses: [] },
    ]);
    const user = await open();
    await user.click(screen.getByRole("button", { name: "Add instruction" }));
    const added = screen.getByRole("group", { name: "New instruction" });
    expect(within(added).getByRole("button", { name: "Add" })).toBeDisabled();
    await user.type(
      within(added).getByRole("textbox", { name: "Instruction" }),
      "Say which files you changed.",
    );
    await user.click(within(added).getByRole("button", { name: "Add" }));
    expect(saved()).toEqual({
      id: "",
      text: "Say which files you changed.",
      enabled: true,
      harnesses: [],
    });
    expect(
      await screen.findByRole("group", { name: "Say which files you changed." }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "New instruction" })).toBeNull();
  });

  it("deletes one of the user's own only after a second, explicit yes", async () => {
    core.instructionReset.mockResolvedValue([sync]);
    const user = await open();
    const own = screen.getByRole("group", { name: "Use pnpm, never npm." });
    await user.click(within(own).getByRole("button", { name: "Delete…" }));
    // A "no" is respected.
    await user.click(within(own).getByRole("button", { name: "Keep" }));
    expect(core.instructionReset).not.toHaveBeenCalled();

    await user.click(within(own).getByRole("button", { name: "Delete…" }));
    await user.click(within(own).getByRole("button", { name: "Delete" }));
    expect(core.instructionReset).toHaveBeenCalledWith("own-1");
    await vi.waitFor(() =>
      expect(screen.queryByRole("group", { name: "Use pnpm, never npm." })).toBeNull(),
    );
  });

  it("shows why a save was refused, and keeps the edit", async () => {
    core.instructionSave.mockRejectedValue({
      code: "invalid_instruction",
      message: "Keep an instruction under 2000 characters.",
    });
    const user = await open();
    const own = screen.getByRole("group", { name: "Use pnpm, never npm." });
    const box = within(own).getByRole("textbox", { name: "Instruction" });
    await user.type(box, " More.");
    await user.click(within(own).getByRole("button", { name: "Save" }));
    expect(await within(own).findByRole("alert")).toHaveTextContent("under 2000 characters");
    expect(box).toHaveValue("Use pnpm, never npm. More.");
  });
});
