import { useCallback, useEffect, useMemo, useState } from "react";
import { hasCore, ipc, type HarnessInfo, type ModelChoice, type OtherHarness } from "@/lib/ipc";

/** A model known only by its name, as the settings list them. */
const namedModel = (id: string): ModelChoice => ({
  id,
  name: id,
  description: null,
  alias: null,
});

type Answer = { models: ModelChoice[]; problem: string | null; more?: boolean };

/**
 * What an agent answers when `ask`ed for its models, which takes a moment: what the settings
 * suggest is offered until it does. `ask` is `null` when there is nobody to ask, and is another
 * function only when the question is another one.
 */
function useAnswer(ask: (() => Promise<Answer>) | null, suggested: string[] | undefined) {
  // Kept with the question it answers, so an answer for the agent picked before is ignored.
  const [answer, setAnswer] = useState<{
    to: typeof ask;
    models: ModelChoice[] | null;
    problem: string | null;
    more?: boolean;
  } | null>(null);
  useEffect(() => {
    if (!ask) return;
    let stale = false;
    ask().then(
      (read) => !stale && setAnswer({ ...read, to: ask }),
      (reason) =>
        !stale && setAnswer({ to: ask, models: null, problem: reason?.message ?? String(reason) }),
    );
    return () => {
      stale = true;
    };
  }, [ask]);

  return useMemo(() => {
    const own = ask && answer?.to === ask ? answer : null;
    return {
      models: own?.models ?? (suggested ?? []).map(namedModel),
      problem: own?.problem ?? null,
      more: own?.more ?? false,
      asking: !!ask && !own,
    };
  }, [answer, ask, suggested]);
}

/**
 * The models to offer for `harness` in a workspace, or in a new one of the project: the core asks
 * the agent itself.
 */
export function useHarnessModels(
  harness: HarnessInfo | undefined,
  projectId: string,
  workspaceId: string | null,
) {
  const id = harness?.resolvedPath && hasCore() ? harness.id : null;
  const ask = useCallback(
    () => ipc.harnessModels(id ?? "", projectId, workspaceId),
    [id, projectId, workspaceId],
  );
  return useAnswer(id ? ask : null, harness?.models);
}

/**
 * The models to offer for an agent on another computer, for one of its projects when one is
 * chosen: that computer asks its agent, when it can (`asks`).
 */
export function useModelsThere(
  hostId: string,
  harness: OtherHarness | undefined,
  projectId: string | null,
  asks: boolean,
) {
  const id = harness && asks ? harness.id : null;
  const ask = useCallback(
    () => ipc.otherHostModels(hostId, id ?? "", projectId),
    [hostId, id, projectId],
  );
  return useAnswer(id ? ask : null, harness?.models);
}
