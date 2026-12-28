/**
 * Asking the forge about every project, without asking about all of them at once. Each question is
 * a `gh` process: some 30 MB of memory, and a moment of a processor for its handshake.
 */
const AT_ONCE = 4;

/** How long one question may hold its place. `gh` has no limit of its own on a lost connection. */
const PATIENCE_MS = 60_000;

/** `work`, or a minute, whichever is over first. The work itself goes on. */
function patiently(work: Promise<void>): Promise<void> {
  return new Promise((done) => {
    const timer = window.setTimeout(done, PATIENCE_MS);
    void work
      .catch(() => undefined)
      .then(() => {
        window.clearTimeout(timer);
        done();
      });
  });
}

/** Do `work` for each of `ids`, a few at a time and in order. Ends early once `stopped`. */
export async function inTurns(
  ids: readonly string[],
  work: (id: string) => Promise<void>,
  stopped: () => boolean = () => false,
): Promise<void> {
  const waiting = [...ids];
  const worker = async () => {
    while (waiting.length > 0 && !stopped()) await patiently(work(waiting.shift()!));
  };
  await Promise.all(Array.from({ length: Math.min(AT_ONCE, waiting.length) }, worker));
}

/** The least time between the end of one round and the start of the next. */
export const REST_MS = 30_000;

/**
 * Go round `first`, then `again` every `everyMs` and whenever the window comes back. Rounds never
 * overlap, and never start within {@link REST_MS} of the last: one asked for sooner, by going back
 * and forth between windows, waits until then. Returns what stops it.
 */
export function goRound(options: {
  everyMs: number;
  first: (stopped: () => boolean) => Promise<void>;
  again: (stopped: () => boolean) => Promise<void>;
}): () => void {
  let stopped = false;
  let running = false;
  let ended = 0;
  let waiting: number | undefined;

  const run = async (round: typeof options.first) => {
    running = true;
    try {
      await round(() => stopped);
    } finally {
      running = false;
      ended = Date.now();
    }
  };
  const ask = () => {
    if (stopped || running) return;
    // Worked out again each time: a timer stands still while the computer sleeps.
    window.clearTimeout(waiting);
    // Never longer than the rest itself, should the clock have been set back.
    const rest = Math.min(ended + REST_MS - Date.now(), REST_MS);
    if (rest <= 0) return void run(options.again);
    waiting = window.setTimeout(ask, rest);
  };

  void run(options.first);
  const timer = window.setInterval(ask, options.everyMs);
  window.addEventListener("focus", ask);
  return () => {
    stopped = true;
    window.clearInterval(timer);
    window.clearTimeout(waiting);
    window.removeEventListener("focus", ask);
  };
}
