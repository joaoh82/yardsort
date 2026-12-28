import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { goRound, inTurns, REST_MS } from "./rounds";

const flush = () => vi.advanceTimersByTimeAsync(0);
const comeBack = () => window.dispatchEvent(new Event("focus"));

describe("inTurns", () => {
  it("asks about a few at a time, in order, and about every one", async () => {
    const ids = Array.from({ length: 11 }, (_, n) => `p${n}`);
    const begun: string[] = [];
    let now = 0;
    let most = 0;
    await inTurns(ids, async (id) => {
      begun.push(id);
      most = Math.max(most, ++now);
      await new Promise((done) => setTimeout(done, 1));
      now -= 1;
    });
    expect(begun).toEqual(ids);
    expect(most).toBe(4);
  });

  it("goes on past one that never answers, and past one that fails", async () => {
    vi.useFakeTimers();
    try {
      const begun: string[] = [];
      const round = inTurns(["a", "b", "c", "d", "e", "f"], (id) => {
        begun.push(id);
        return id === "e" ? Promise.reject(new Error("no")) : new Promise<void>(() => {});
      });
      expect(begun).toEqual(["a", "b", "c", "d"]);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(begun).toHaveLength(6);
      await vi.advanceTimersByTimeAsync(60_000);
      await round;
    } finally {
      vi.useRealTimers();
    }
  });

  it("starts nothing more once stopped", async () => {
    const work = vi.fn(async () => undefined);
    await inTurns(["a", "b"], work, () => true);
    expect(work).not.toHaveBeenCalled();
  });
});

describe("goRound", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  const start = (again = vi.fn(async () => undefined)) => {
    const first = vi.fn(async () => undefined);
    const stop = goRound({ everyMs: 60_000, first, again });
    return { first, again, stop };
  };

  it("goes round at the start, every so often, and when the window comes back after a rest", async () => {
    const { first, again, stop } = start();
    await flush();
    expect(first).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(again).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(REST_MS);
    comeBack();
    expect(again).toHaveBeenCalledTimes(2);
    stop();
  });

  it("answers any number of returns to the window with one round, once it has rested", async () => {
    const { again, stop } = start();
    await flush();
    for (let n = 0; n < 5; n++) {
      comeBack();
      await vi.advanceTimersByTimeAsync(1000);
    }
    expect(again).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(REST_MS - 5000);
    expect(again).toHaveBeenCalledTimes(1);
    stop();
  });

  it("does not start a round while a slow one is under way", async () => {
    let finish = () => {};
    const again = vi.fn(() => new Promise<undefined>((done) => (finish = () => done(undefined))));
    const { stop } = start(again);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(again).toHaveBeenCalledTimes(1);
    comeBack();
    await vi.advanceTimersByTimeAsync(180_000);
    expect(again).toHaveBeenCalledTimes(1);
    finish();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(again).toHaveBeenCalledTimes(2);
    stop();
  });

  it("asks nothing after it is stopped", async () => {
    const { again, stop } = start();
    await flush();
    comeBack();
    stop();
    comeBack();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(again).not.toHaveBeenCalled();
  });
});
