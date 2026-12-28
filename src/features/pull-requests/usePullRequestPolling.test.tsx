import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Project } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  projectPullRequests: vi.fn(),
  onTrackedPullRequestsChanged: vi.fn().mockResolvedValue(() => {}),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  hasCore: () => true,
  ipc: core,
}));

import { NO_PULL_REQUESTS } from "@/stores/publish";
import { useProjectsStore } from "@/stores/projects";
import { usePullRequestPolling } from "./usePullRequestPolling";

const project = (n: number) =>
  ({ id: `p${n}`, missing: false, workspaces: [{ id: `w${n}` }] }) as unknown as Project;

let answer: (() => void)[] = [];
/** Answer everything asked so far, and what is asked next because of it. */
const answerAll = async () => {
  while (answer.length > 0) {
    const now = answer;
    answer = [];
    await act(async () => {
      for (const reply of now) reply();
      await vi.advanceTimersByTimeAsync(0);
    });
  }
};

beforeEach(() => {
  vi.useFakeTimers();
  answer = [];
  core.projectPullRequests.mockReset();
  core.projectPullRequests.mockImplementation(
    () => new Promise((done) => answer.push(() => done(NO_PULL_REQUESTS))),
  );
  useProjectsStore.setState({
    projects: Array.from({ length: 21 }, (_, n) => project(n)),
    selectedWorkspaceId: "w7",
    pullRequestsOpen: false,
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("asks about a few projects at a time, the one on screen first, and not again on every return", async () => {
  renderHook(() => usePullRequestPolling());
  await act(() => vi.advanceTimersByTimeAsync(0));
  const asked = () => core.projectPullRequests.mock.calls.map(([id]) => id as string);
  expect(asked()).toEqual(["p7", "p0", "p1", "p2"]);

  await answerAll();
  expect(new Set(asked()).size).toBe(21);
  expect(asked()).toHaveLength(21);

  window.dispatchEvent(new Event("focus"));
  window.dispatchEvent(new Event("focus"));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(asked()).toHaveLength(21);

  await act(() => vi.advanceTimersByTimeAsync(29_000));
  await answerAll();
  expect(asked()).toHaveLength(42);
});
