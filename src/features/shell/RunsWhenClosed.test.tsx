import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({
  settingsGet: vi.fn(),
  settingsSaveRunsWhenClosed: vi.fn(),
  onSchedulesChanged: vi.fn(),
  onTriggersChanged: vi.fn(),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  hasCore: () => true,
  ipc: core,
}));

import { useRemoteStore } from "@/stores/remote";
import { useRunsWhenClosedStore } from "@/stores/runsWhenClosed";
import { RunsWhenClosed } from "./RunsWhenClosed";

const notice = () =>
  screen.queryByRole("status", { name: "Schedules and triggers run when Yardsort is closed" });

beforeEach(() => {
  vi.clearAllMocks();
  useRemoteStore.setState({ joined: [] });
  useRunsWhenClosedStore.setState({ untold: false });
  core.settingsGet.mockResolvedValue({ runsWhenClosedUntold: true });
  core.settingsSaveRunsWhenClosed.mockResolvedValue({ runsWhenClosedUntold: false });
  core.onSchedulesChanged.mockResolvedValue(() => {});
  core.onTriggersChanged.mockResolvedValue(() => {});
});

describe("telling a person once that their schedules fire with the window closed", () => {
  it("says nothing to somebody with none, until the first is there", async () => {
    core.settingsGet.mockResolvedValue({ runsWhenClosedUntold: false });
    render(<RunsWhenClosed />);
    await waitFor(() => expect(core.settingsGet).toHaveBeenCalled());
    expect(notice()).not.toBeInTheDocument();

    core.settingsGet.mockResolvedValue({ runsWhenClosedUntold: true });
    core.onSchedulesChanged.mock.calls[0]![0]();
    await waitFor(() => expect(notice()).toBeInTheDocument());
  });

  it.each([
    ["That is fine", true],
    ["Turn it off", false],
  ])("goes for good on “%s”", async (name, on) => {
    render(<RunsWhenClosed />);
    await userEvent.click(await screen.findByRole("button", { name }));
    expect(core.settingsSaveRunsWhenClosed).toHaveBeenCalledExactlyOnceWith(on);
    expect(notice()).not.toBeInTheDocument();
  });

  it("goes when it is turned off in Settings, rather than stay to turn it on again", async () => {
    render(<RunsWhenClosed />);
    await waitFor(() => expect(notice()).toBeInTheDocument());
    await act(() => useRunsWhenClosedStore.getState().save(false));
    expect(core.settingsSaveRunsWhenClosed).toHaveBeenCalledExactlyOnceWith(false);
    expect(notice()).not.toBeInTheDocument();
  });

  it("stays, and says why, when the answer could not be saved", async () => {
    core.settingsSaveRunsWhenClosed.mockRejectedValue({ code: "x", message: "The disk is full." });
    render(<RunsWhenClosed />);
    await userEvent.click(await screen.findByRole("button", { name: "Turn it off" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The disk is full.");
    expect(notice()).toBeInTheDocument();
  });
});
