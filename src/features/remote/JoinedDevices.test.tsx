import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ remoteRemoveDevice: vi.fn(), otherComputers: vi.fn() }));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));
const native = vi.hoisted(() => ({ confirm: vi.fn() }));
vi.mock("@/lib/native", () => ({ native }));

import { useRemoteStore } from "@/stores/remote";
import { JoinedDevices } from "./JoinedDevices";

const tablet = { grantId: "g-1", deviceId: "d-1", deviceName: "Ana's tablet" };
const other = { grantId: "g-2", deviceId: "d-2", deviceName: "Somebody's phone" };

beforeEach(() => {
  vi.clearAllMocks();
  core.otherComputers.mockResolvedValue({
    signedIn: true,
    hosts: [],
    problem: null,
    signedOut: false,
  });
  useRemoteStore.setState({ joined: [] });
});

it("says a device joined until its person answers, one after another", async () => {
  render(<JoinedDevices />);
  expect(screen.queryByRole("status")).toBeNull();
  act(() => useRemoteStore.setState({ joined: [tablet, other] }));
  expect(screen.getByRole("status")).toHaveTextContent("Ana's tablet signed in to your account");
  expect(screen.getByRole("status")).toHaveTextContent("1 more");
  await userEvent.click(screen.getByRole("button", { name: "It was me" }));
  expect(core.remoteRemoveDevice).not.toHaveBeenCalled();
  expect(screen.getByRole("status")).toHaveTextContent("Somebody's phone signed in");
});

it("removes one that was not them, on a yes, and says why when it could not", async () => {
  useRemoteStore.setState({ joined: [other] });
  render(<JoinedDevices />);
  native.confirm.mockResolvedValueOnce(false).mockResolvedValue(true);
  await userEvent.click(screen.getByRole("button", { name: "Remove it" }));
  expect(core.remoteRemoveDevice).not.toHaveBeenCalled();

  core.remoteRemoveDevice.mockRejectedValueOnce({ code: "remote_unreachable", message: "No net." });
  await userEvent.click(screen.getByRole("button", { name: "Remove it" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("No net.");

  core.remoteRemoveDevice.mockResolvedValueOnce([]);
  await userEvent.click(screen.getByRole("button", { name: "Remove it" }));
  expect(core.remoteRemoveDevice).toHaveBeenLastCalledWith("d-2");
  expect(screen.queryByRole("status")).toBeNull();
});
