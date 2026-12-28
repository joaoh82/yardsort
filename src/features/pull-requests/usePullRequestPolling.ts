import { useEffect } from "react";
import { hasCore, ipc } from "@/lib/ipc";
import { goRound, inTurns } from "@/lib/rounds";
import { useProjectsStore } from "@/stores/projects";
import { usePublishStore } from "@/stores/publish";

/**
 * How often the forge is asked again what became of each project's pull requests, while the
 * window is open. A check finishing is the thing worth noticing, and it takes minutes, not
 * seconds; the core also holds each answer briefly, so switching workspaces costs nothing.
 */
const POLL_MS = 60_000;

/**
 * Keep every project's pull requests loaded, so each workspace row can show its own and the
 * Pull requests view has its list.
 *
 * One request per project rather than one per workspace — see `crate::publish` — and a few
 * projects at a time, the one on screen first. Coming back to the window asks again, because that
 * is when something has usually moved, unless a round has only just ended: see `goRound`.
 *
 * *Every* open pull request is read once at the start, so the sidebar's count is right and the
 * view opens with rows in it, and after that only while the view is showing: on a busy
 * repository it is several questions to the forge, and with the view closed nobody is looking at
 * the answers. The newest fifty are what every other poll asks for, as before.
 */
export function usePullRequestPolling() {
  // A joined string, not an array: a selector that built an array would be a new value on every
  // render and would re-render for ever.
  const ids = useProjectsStore((s) =>
    s.projects
      .filter((project) => !project.missing)
      .map((project) => project.id)
      .join(" "),
  );
  const viewing = useProjectsStore((s) => s.pullRequestsOpen);

  useEffect(() => {
    if (!hasCore() || ids === "") return;
    const looking = () => useProjectsStore.getState().pullRequestsOpen;
    const stop = goRound({
      everyMs: POLL_MS,
      first: (stopped) =>
        inTurns(
          shownFirst(ids),
          (id) => usePublishStore.getState().loadProject(id, false, true),
          stopped,
        ),
      again: (stopped) =>
        inTurns(
          shownFirst(ids),
          (id) => usePublishStore.getState().loadProject(id, true, looking()),
          stopped,
        ),
    });
    // An agent opened a pull request elsewhere and its workspace follows it now: show it at
    // once. The core reads one it has not seen yet whatever `refresh` says.
    const unlisten = ipc.onTrackedPullRequestsChanged((projectIds) => {
      for (const id of projectIds) {
        void usePublishStore.getState().loadProject(id, false, looking());
      }
    });
    return () => {
      stop();
      void unlisten.then((unlistenNow) => unlistenNow());
    };
  }, [ids]);

  // Opening the view asks for the whole list, unless the core's copy is still fresh.
  useEffect(() => {
    if (!viewing || !hasCore() || ids === "") return;
    let closed = false;
    void inTurns(
      shownFirst(ids),
      (id) => usePublishStore.getState().loadProject(id, false, true),
      () => closed,
    );
    return () => {
      closed = true;
    };
  }, [viewing, ids]);
}

/** The projects, with the selected workspace's in front: its badge is the one being looked at. */
function shownFirst(ids: string): string[] {
  const { projects, selectedWorkspaceId } = useProjectsStore.getState();
  const shown = projects.find((project) =>
    project.workspaces.some((workspace) => workspace.id === selectedWorkspaceId),
  )?.id;
  const all = ids.split(" ");
  return shown && all.includes(shown) ? [shown, ...all.filter((id) => id !== shown)] : all;
}
