import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { HarnessInfo } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  draftStatus: vi.fn(),
  workflowWriterStatus: vi.fn(),
  workflowSaveWriter: vi.fn(),
  draftNameInstructions: vi.fn(),
  draftSaveNameInstructions: vi.fn(),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));

import { useDraftStore } from "@/stores/draft";
import { useHarnessStore } from "@/stores/harnesses";
import { DraftSettings } from "./DraftSettings";

const status = {
  enabled: true,
  available: true,
  harness: "Claude Code",
  key: false,
  model: "claude-opus-5",
  problem: null,
};
const harness = (id: string, extra: Partial<HarnessInfo> = {}): HarnessInfo => ({
  id,
  label: id,
  command: id,
  baseArgs: [],
  promptArgs: [],
  resumeArgs: [],
  forkArgs: [],
  modelArgs: [],
  effortArgs: [],
  sessionArgs: [],
  writeArgs: ["{prompt}"],
  models: [],
  efforts: [],
  promptTransport: "argv",
  sessionIdMode: "assigned",
  stdinReadyMs: 0,
  enabled: true,
  resolvedPath: `/bin/${id}`,
  builtin: false,
  modified: false,
  ...extra,
});

const builtin = {
  text: "You name git branches.",
  builtin: "You name git branches.",
  custom: false,
};

beforeEach(() => {
  vi.clearAllMocks();
  useDraftStore.setState({ status: null, workflowWriter: null });
  core.draftStatus.mockResolvedValue(status);
  core.workflowWriterStatus.mockResolvedValue({ harnessId: "codex", status });
  core.workflowSaveWriter.mockImplementation(async (harnessId) => ({ harnessId, status }));
  core.draftNameInstructions.mockResolvedValue(builtin);
  core.draftSaveNameInstructions.mockImplementation(async (text: string | null) =>
    text === null || text.trim() === builtin.builtin
      ? builtin
      : { ...builtin, text: text.trim(), custom: true },
  );
  useHarnessStore.setState({
    loaded: true,
    harnesses: [
      harness("claude"),
      harness("codex"),
      harness("custom"),
      harness("missing", { resolvedPath: null }),
      harness("disabled", { enabled: false }),
      harness("interactive", { writeArgs: [] }),
    ],
  });
});

it("loads the saved workflow writer, saves a custom harness, and restores automatic selection", async () => {
  const user = userEvent.setup();
  const view = render(<DraftSettings />);
  const select = await screen.findByRole("combobox", { name: "Workflow writer" });
  expect(select).toHaveValue("codex");
  for (const name of [
    "missing (not installed)",
    "disabled (disabled)",
    "interactive (needs Write args)",
  ]) {
    expect(screen.getByRole("option", { name })).toBeDisabled();
  }
  await user.selectOptions(select, "custom");
  await waitFor(() => expect(select).toHaveValue("custom"));
  expect(core.workflowSaveWriter).toHaveBeenCalledWith("custom");
  view.unmount();
  core.workflowWriterStatus.mockResolvedValue({ harnessId: "custom", status });
  render(<DraftSettings />);
  const reopened = await screen.findByRole("combobox", { name: "Workflow writer" });
  await waitFor(() => expect(reopened).toHaveValue("custom"));
  await user.selectOptions(reopened, "");
  await waitFor(() => expect(reopened).toHaveValue(""));
  expect(core.workflowSaveWriter).toHaveBeenLastCalledWith(null);
});

it("keeps a removed writer visible and preserves the saved choice when a save fails", async () => {
  core.workflowWriterStatus.mockResolvedValue({
    harnessId: "removed",
    status: { ...status, problem: "Selected writer unavailable." },
  });
  core.workflowSaveWriter.mockRejectedValue({
    code: "failed",
    message: "Could not save settings.",
  });
  render(<DraftSettings />);
  const select = await screen.findByRole("combobox", { name: "Workflow writer" });
  expect(select).toHaveValue("removed");
  expect(screen.getByRole("option", { name: "removed (unavailable)" })).toBeDisabled();
  await userEvent.setup().selectOptions(select, "codex");
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not save settings.");
  expect(select).toHaveValue("removed");
});

it("saves naming instructions of your own and restores the built-in ones", async () => {
  const user = userEvent.setup();
  render(<DraftSettings />);
  const box = await screen.findByRole("textbox", { name: "Naming instructions" });
  const naming = within(screen.getByRole("group", { name: "Naming" }));
  expect(box).toHaveValue("You name git branches.");
  expect(naming.queryByRole("button", { name: "Restore built-in" })).not.toBeInTheDocument();

  await user.clear(box);
  await user.type(box, "Start every name with the ticket key.");
  await user.click(naming.getByRole("button", { name: "Save" }));
  expect(core.draftSaveNameInstructions).toHaveBeenCalledWith(
    "Start every name with the ticket key.",
  );
  await waitFor(() => expect(box).toHaveValue("Start every name with the ticket key."));
  expect(screen.getByText(/Yours, in place of Yardsort/)).toBeInTheDocument();

  // Restoring fills the box and saves nothing: Cancel gets yours back.
  await user.click(naming.getByRole("button", { name: "Restore built-in" }));
  expect(box).toHaveValue("You name git branches.");
  expect(core.draftSaveNameInstructions).toHaveBeenCalledTimes(1);
  await user.click(naming.getByRole("button", { name: "Cancel" }));
  expect(box).toHaveValue("Start every name with the ticket key.");

  await user.click(naming.getByRole("button", { name: "Restore built-in" }));
  await user.click(naming.getByRole("button", { name: "Save" }));
  expect(core.draftSaveNameInstructions).toHaveBeenLastCalledWith("You name git branches.");
  await waitFor(() => expect(box).toHaveValue("You name git branches."));
  expect(naming.queryByRole("button", { name: "Restore built-in" })).not.toBeInTheDocument();
  expect(screen.queryByText(/Yours, in place of Yardsort/)).not.toBeInTheDocument();
});

it("keeps what you wrote when naming instructions cannot be saved", async () => {
  core.draftSaveNameInstructions.mockRejectedValue({
    code: "draft_name_instructions",
    message: "Keep the instructions to 4000 characters; these are 4001.",
  });
  const user = userEvent.setup();
  render(<DraftSettings />);
  const box = await screen.findByRole("textbox", { name: "Naming instructions" });
  const naming = within(screen.getByRole("group", { name: "Naming" }));
  await user.type(box, " Longer.");
  await user.click(naming.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("4000 characters");
  expect(box).toHaveValue("You name git branches. Longer.");
});
