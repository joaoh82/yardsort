import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({ notify: vi.fn() }));
vi.mock("@/lib/native", () => ({ native }));
const core = vi.hoisted(() => ({
  onRemotePairingRequested: vi.fn(),
  onRemoteDeviceLetIn: vi.fn(),
  remoteLetInMeanwhile: vi.fn(),
}));
vi.mock("@/lib/ipc", () => ({ hasCore: () => true, ipc: core }));

import { listenForPairingRequests, useRemoteStore } from "./remote";

const phone = {
  grantId: "g-1",
  deviceName: "Ana's phone",
  wantsControl: true,
  wantsWorkflows: false,
  expiresInMs: 60_000,
};
const tablet = {
  grantId: "g-2",
  deviceName: "Tablet",
  wantsControl: false,
  wantsWorkflows: false,
  expiresInMs: 60_000,
};

beforeEach(() => {
  vi.useFakeTimers();
  native.notify.mockReset().mockResolvedValue(undefined);
  useRemoteStore.getState().settled([]);
});
afterEach(() => vi.useRealTimers());

it("says on the desktop that a device asks, once, when nobody is looking", () => {
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  useRemoteStore.getState().told(phone);
  useRemoteStore.getState().told(phone);
  expect(useRemoteStore.getState().asking).toEqual([phone]);
  expect(native.notify).toHaveBeenCalledTimes(1);
  expect(native.notify).toHaveBeenCalledWith(
    "Ana's phone asks to reach this computer",
    "Answer in Settings → Remote.",
  );

  // Looking at the window: the status bar says it, not the desktop.
  focus.mockReturnValue(true);
  useRemoteStore.getState().told(tablet);
  expect(useRemoteStore.getState().asking).toEqual([phone, tablet]);
  expect(native.notify).toHaveBeenCalledTimes(1);
  focus.mockRestore();
});

it("lets a request go when it lapses, or when the server no longer has it waiting", () => {
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  useRemoteStore.getState().told(phone);
  useRemoteStore.getState().told({ ...tablet, expiresInMs: 120_000 });
  vi.advanceTimersByTime(60_000);
  expect(useRemoteStore.getState().asking.map((r) => r.grantId)).toEqual(["g-2"]);

  useRemoteStore.getState().settled([]);
  expect(useRemoteStore.getState().asking).toEqual([]);
  // Its lapse is forgotten with it: telling of it again later shows it again.
  vi.advanceTimersByTime(120_000);
  useRemoteStore.getState().told(tablet);
  expect(useRemoteStore.getState().asking).toEqual([tablet]);
});

it("says a device was let in, once, until its person answers for it", () => {
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  const device = { grantId: "g-3", deviceId: "d-3", deviceName: "Ana's phone" };
  useRemoteStore.getState().letIn(device);
  useRemoteStore.getState().letIn(device);
  expect(useRemoteStore.getState().joined).toEqual([device]);
  expect(native.notify).toHaveBeenCalledTimes(1);
  expect(native.notify.mock.calls[0]?.[0]).toBe("Ana's phone signed in to your account");
  useRemoteStore.getState().known("d-other");
  expect(useRemoteStore.getState().joined).toEqual([device]);
  useRemoteStore.getState().known("d-3");
  expect(useRemoteStore.getState().joined).toEqual([]);
  focus.mockRestore();
});

it("says who was let in while the window was closed", async () => {
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  const device = { grantId: "g-4", deviceId: "d-4", deviceName: "Ana's tablet" };
  core.onRemotePairingRequested.mockResolvedValue(() => {});
  core.onRemoteDeviceLetIn.mockResolvedValue(() => {});
  core.remoteLetInMeanwhile.mockResolvedValue([device]);
  await listenForPairingRequests();
  await vi.waitFor(() => expect(useRemoteStore.getState().joined).toEqual([device]));
  useRemoteStore.getState().known("d-4");
});
