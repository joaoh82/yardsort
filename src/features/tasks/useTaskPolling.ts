import { useEffect } from "react";
import { hasCore } from "@/lib/ipc";
import { goRound, inTurns } from "@/lib/rounds";
import { useProjectsStore } from "@/stores/projects";
import { useTasksStore } from "@/stores/tasks";

/** How often the source is asked again while the Tasks view is open. */
const POLL_MS = 60_000;

/**
 * Keep every project's tasks loaded for the Tasks view and the sidebar's count.
 *
 * They are read once at the start, so the count is there and the view opens with rows in it,
 * and after that only while the view is showing: when it opens, when the window comes back,
 * and every minute, a few projects at a time (see `goRound`). With the view closed nobody is
 * looking at the answers, so nothing is asked. Closed tasks are a second question, asked only while the view is showing them.
 */
export function useTaskPolling() {
  // A joined string, not an array: a selector that built an array would be a new value on every
  // render and would re-render for ever.
  const ids = useProjectsStore((s) =>
    s.projects
      .filter((project) => !project.missing)
      .map((project) => project.id)
      .join(" "),
  );
  const viewing = useProjectsStore((s) => s.tasksOpen);
  const closed = useTasksStore((s) => s.closedWanted);

  useEffect(() => {
    if (!hasCore() || ids === "") return;
    let stopped = false;
    void inTurns(
      ids.split(" "),
      (id) => useTasksStore.getState().loadProject(id),
      () => stopped,
    );
    return () => {
      stopped = true;
    };
  }, [ids]);

  useEffect(() => {
    if (!viewing || !hasCore() || ids === "") return;
    const round = (refresh: boolean) => (stopped: () => boolean) =>
      inTurns(
        ids.split(" "),
        (id) => {
          const { loadProject, closedWanted } = useTasksStore.getState();
          return loadProject(id, refresh, closedWanted);
        },
        stopped,
      );
    // Opening the view, or turning to its closed tasks, asks unless the core's copy is fresh.
    return goRound({ everyMs: POLL_MS, first: round(false), again: round(true) });
  }, [viewing, closed, ids]);
}
