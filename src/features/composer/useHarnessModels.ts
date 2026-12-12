import { useEffect, useMemo, useState } from "react";
import { hasCore, ipc, type HarnessInfo, type ModelChoice } from "@/lib/ipc";

/** A model known only by its name, as the settings list them. */
export const namedModel = (id: string): ModelChoice => ({
  id,
  name: id,
  description: null,
  alias: null,
});

/**
 * The models to offer for `harness` in a workspace, or in a new one of the project. The core asks the agent itself, which takes a moment, so
 * what the settings list is offered until it answers.
 */
export function useHarnessModels(
  harness: HarnessInfo | undefined,
  projectId: string,
  workspaceId: string | null,
) {
  // Kept with the harness it is about, so an answer for the one picked before is ignored.
  const [answer, setAnswer] = useState<{
    id: string;
    models: ModelChoice[] | null;
    problem: string | null;
  } | null>(null);
  const id = harness?.resolvedPath ? harness.id : undefined;
  useEffect(() => {
    if (!id || !hasCore()) return;
    let stale = false;
    ipc.harnessModels(id, projectId, workspaceId).then(
      (read) => !stale && setAnswer({ ...read, id }),
      (reason) =>
        !stale && setAnswer({ id, models: null, problem: reason?.message ?? String(reason) }),
    );
    return () => {
      stale = true;
    };
  }, [id, projectId, workspaceId]);

  const suggested = harness?.models;
  return useMemo(() => {
    const own = answer && answer.id === id ? answer : null;
    return {
      models: own?.models ?? (suggested ?? []).map(namedModel),
      problem: own?.problem ?? null,
      asking: !!id && !own,
    };
  }, [answer, id, suggested]);
}
