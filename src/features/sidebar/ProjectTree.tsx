import { treeNavigation } from "@/lib/treeNavigation";
import { useEffect, useState } from "react";
import {
  errorMessage,
  hasCore,
  ipc,
  type Project,
  type SyncedWorkspace,
  type Workspace,
} from "@/lib/ipc";
import { native } from "@/lib/native";
import { recall, useProjectsStore } from "@/stores/projects";
import { shownFor, usePublishStore } from "@/stores/publish";
import { useTerminalStore } from "@/stores/terminals";
import { archiveWorkspace, deleteWorkspace, enterWorkspace, restoreWorkspace } from "./actions";
import { busySinceOf, summarise } from "@/features/terminal/activity";
import { BusyClock } from "@/features/terminal/BusyClock";
import { HoverCard } from "@/lib/HoverCard";
import { PullRequestDetails } from "@/features/pull-requests/PullRequestDetails";
import { WorkspaceHarnesses } from "./WorkspaceHarnesses";
import { StatusDot } from "@/features/terminal/StatusDot";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { ForgetDialog } from "./ForgetDialog";
import { ImportWorktreesDialog } from "./ImportWorktreesDialog";
import { PullRequestBadge } from "./PullRequestBadge";
import { TaskBadge } from "@/features/tasks/TaskBadge";
import { RemoveProjectDialog } from "./RemoveProjectDialog";
import { ProjectSettingsDialog } from "./ProjectSettingsDialog";
import { RenameDialog } from "./RenameDialog";
import { TrackPullRequestDialog } from "./TrackPullRequestDialog";
import { RunWorkflowDialog } from "@/features/workflows/RunWorkflowDialog";
import { RunSmokeTestDialog } from "@/features/smoke/RunSmokeTestDialog";
import { ScheduleDialog } from "@/features/schedules/ScheduleDialog";
import { useSmokeTestsStore, waitingIn } from "@/stores/smokeTests";
import { useMatchingProjects } from "./matchingProjects";
import { MemoryDialog } from "./MemoryDialog";
import { OutcomesDialog } from "./OutcomesDialog";
import { useMemoryStore } from "@/stores/memory";
import { listedIn, useNotificationsStore } from "@/stores/notifications";

/** This computer's projects, for a screen where it is the only computer. */
export function ProjectTree({ query = "" }: { query?: string }) {
  const matching = useMatchingProjects(query);
  const noMatches = query.trim() !== "" && matching.length === 0;
  return (
    <>
      <p
        role="status"
        aria-label="Project search results"
        className={noMatches ? "p-3 text-ink-faint" : "sr-only"}
      >
        {noMatches ? "No projects match your search." : ""}
      </p>
      <ul
        onKeyDown={treeNavigation}
        role="tree"
        aria-label="Projects"
        className="min-h-0 flex-1 overflow-y-auto py-1"
      >
        <ProjectRows projects={matching} />
      </ul>
    </>
  );
}

/**
 * This computer's projects as rows of a tree. Under a computer's row, `--tree-indent` on what
 * holds them moves them in by that much, and the rows still reach across the panel.
 */
export function ProjectRows({ projects }: { projects: Project[] }) {
  const all = useProjectsStore((s) => s.projects);
  // Memory proposals arrive through `ys`, which the window does not hear: ask again on focus
  // and whenever activity lands, which is when an agent at work would propose.
  useEffect(() => {
    if (!hasCore()) return;
    const refresh = () => void useMemoryStore.getState().refreshWaiting();
    refresh();
    window.addEventListener("focus", refresh);
    const unlisten = ipc.onActivityChanged(refresh);
    return () => {
      window.removeEventListener("focus", refresh);
      void unlisten.then((stop) => stop());
    };
  }, []);
  return projects.map((project) => (
    <ProjectNode
      key={project.id}
      project={project}
      isFirst={project.id === all[0]?.id}
      isLast={project.id === all[all.length - 1]?.id}
    />
  ));
}

function ProjectNode(props: { project: Project; isFirst: boolean; isLast: boolean }) {
  const { project } = props;
  const expanded = useProjectsStore((s) => !s.collapsed.includes(project.id));
  const toggleCollapsed = useProjectsStore((s) => s.toggleCollapsed);
  const move = useProjectsStore((s) => s.move);
  const compose = useProjectsStore((s) => s.compose);
  const composing = useProjectsStore((s) => s.composingProjectId === project.id);
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [importing, setImporting] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [outcomesOpen, setOutcomesOpen] = useState(false);
  const [runWorkflow, setRunWorkflow] = useState(false);
  const waiting = useMemoryStore((s) => s.waiting[project.id] ?? 0);
  // The whole list, counted outside the selector, which must hand back a stable value.
  const notifications = useNotificationsStore((s) => s.items);
  const listed = listedIn(notifications, project.id);

  const items: MenuItem[] = [
    { label: "Project settings…", onSelect: () => setSettingsOpen(true) },
    {
      label: waiting > 0 ? `Memory… (${waiting} waiting)` : "Memory…",
      onSelect: () => setMemoryOpen(true),
    },
    { label: "Outcomes…", onSelect: () => setOutcomesOpen(true) },
    { label: "New workspace", disabled: project.missing, onSelect: () => compose(project.id) },
    { label: "Run workflow…", disabled: project.missing, onSelect: () => setRunWorkflow(true) },
    {
      label: "Import worktrees…",
      disabled: project.missing,
      onSelect: () => setImporting(true),
    },
    {
      label: "Reveal in file manager",
      disabled: project.missing,
      onSelect: () => void native.revealInFileManager(project.rootPath).catch(console.error),
    },
    { label: "Move up", disabled: props.isFirst, onSelect: () => void move(project.id, -1) },
    { label: "Move down", disabled: props.isLast, onSelect: () => void move(project.id, 1) },
    { label: "Remove from Yardsort…", danger: true, onSelect: () => setRemoving(true) },
  ];

  return (
    <li role="treeitem" aria-expanded={expanded} aria-label={project.name}>
      <div
        className="group flex h-8 items-center pr-1 hover:bg-raised"
        onContextMenu={(event) => {
          event.preventDefault();
          setMenuAt({ x: event.clientX, y: event.clientY });
        }}
      >
        <button
          type="button"
          onClick={() => toggleCollapsed(project.id)}
          title={project.rootPath}
          className="flex h-full min-w-0 flex-1 items-center gap-1 pl-[calc(--spacing(2)+var(--tree-indent,0px))] text-left"
        >
          <span
            aria-hidden
            className={`w-3 text-micro text-ink-faint ${expanded ? "rotate-90" : ""}`}
          >
            ▶
          </span>
          <span
            className={`truncate font-medium ${project.missing ? "text-ink-faint line-through" : ""}`}
          >
            {project.name}
          </span>
          {project.missing && <span className="text-small text-red-400">missing</span>}
        </button>
        {listed > 0 && (
          <button
            type="button"
            onClick={() => useProjectsStore.getState().openNotifications(true)}
            title={`${listed} in Notifications: ${listed === 1 ? "it needs" : "they need"} you, or finished and ${listed === 1 ? "was" : "were"} not seen`}
            aria-label={`${listed} ${listed === 1 ? "notification" : "notifications"} in ${project.name}`}
            className="mr-1 shrink-0 rounded-full bg-accent/15 px-1.5 text-micro leading-4.5 text-accent tabular-nums hover:bg-accent/25"
          >
            {listed}
          </button>
        )}
        {waiting > 0 && (
          <button
            type="button"
            onClick={() => setMemoryOpen(true)}
            title={`${waiting} memory ${waiting === 1 ? "proposal waits" : "proposals wait"} for you`}
            aria-label={`${waiting} memory ${waiting === 1 ? "proposal" : "proposals"} waiting in ${project.name}`}
            className="mr-1 shrink-0 rounded-full border border-accent/50 px-1.5 text-micro leading-4.5 text-accent hover:bg-raised"
          >
            {waiting}
          </button>
        )}
        <RowButton
          label={`More actions for ${project.name}`}
          onClick={(event) => {
            const box = event.currentTarget.getBoundingClientRect();
            setMenuAt({ x: box.left, y: box.bottom + 2 });
          }}
        >
          ⋯
        </RowButton>
        <RowButton
          label={`New workspace in ${project.name}`}
          disabled={project.missing}
          onClick={() => compose(project.id)}
        >
          +
        </RowButton>
      </div>

      {expanded && (
        <ul role="group">
          {project.workspaces
            .filter((workspace) => !workspace.archived)
            .map((workspace) => (
              <WorkspaceNode
                key={workspace.id}
                workspace={workspace}
                projectId={project.id}
                disabled={project.missing}
              />
            ))}
          {composing && (
            <li className="flex h-8 items-center gap-2 bg-raised pr-2 pl-[calc(--spacing(8)+var(--tree-indent,0px))] text-ink-muted italic">
              <span aria-hidden className="size-2 shrink-0 rounded-full border border-accent" />
              new workspace…
            </li>
          )}
          <ArchivedGroup project={project} />
          <ElsewhereGroup project={project} />
        </ul>
      )}
      {menuAt && <ContextMenu at={menuAt} items={items} onClose={() => setMenuAt(null)} />}
      {settingsOpen && (
        <ProjectSettingsDialog project={project} onClose={() => setSettingsOpen(false)} />
      )}
      {importing && <ImportWorktreesDialog project={project} onClose={() => setImporting(false)} />}
      {removing && <RemoveProjectDialog project={project} onClose={() => setRemoving(false)} />}
      {runWorkflow && <RunWorkflowDialog project={project} onClose={() => setRunWorkflow(false)} />}
      {memoryOpen && <MemoryDialog project={project} onClose={() => setMemoryOpen(false)} />}
      {outcomesOpen && <OutcomesDialog project={project} onClose={() => setOutcomesOpen(false)} />}
    </li>
  );
}

/** Archived workspaces, tucked away under their project until someone goes looking. */
function ArchivedGroup({ project }: { project: Project }) {
  const archived = project.workspaces.filter((workspace) => workspace.archived);
  const key = `sidebar.showArchived.${project.id}`;
  const open = useProjectsStore((s) => recall(s.ui, key, false));
  if (archived.length === 0) return null;

  return (
    <li role="treeitem" aria-expanded={open} aria-label="Archived workspaces">
      <button
        type="button"
        onClick={() => useProjectsStore.getState().remember(key, !open)}
        className="flex h-7 w-full items-center gap-1 pl-[calc(--spacing(8)+var(--tree-indent,0px))] text-left text-small text-ink-faint hover:text-ink-muted"
      >
        <span aria-hidden className={`w-3 text-micro ${open ? "rotate-90" : ""}`}>
          ▶
        </span>
        archived ({archived.length})
      </button>
      {open && (
        <ul role="group">
          {archived.map((workspace) => (
            <WorkspaceNode
              key={workspace.id}
              workspace={workspace}
              projectId={project.id}
              disabled={project.missing}
            />
          ))}
        </ul>
      )}
    </li>
  );
}

/**
 * The project's workspaces on the person's other computers, when it syncs: named with the
 * computer, the branch and the task. They are records only: nothing of them is on this disk, so
 * there is nothing here to open, run or delete. **Check out here** is the one thing to do with
 * one: fetch its branch and make a workspace of this computer's own on it, only when asked.
 */
function ElsewhereGroup({ project }: { project: Project }) {
  const [elsewhere, setElsewhere] = useState<SyncedWorkspace[]>([]);
  const [checking, setChecking] = useState<string | null>(null);
  const [refused, setRefused] = useState<{ id: string; message: string } | null>(null);
  const checkOut = async (workspace: SyncedWorkspace) => {
    setChecking(workspace.id);
    setRefused(null);
    try {
      const id = await ipc.projectSyncCheckOut(project.id, workspace.id);
      await useProjectsStore.getState().refresh();
      enterWorkspace(id);
    } catch (reason) {
      setRefused({ id: workspace.id, message: errorMessage(reason) });
    } finally {
      setChecking(null);
    }
  };
  const key = `sidebar.showElsewhere.${project.id}`;
  const open = useProjectsStore((s) => recall(s.ui, key, false));
  useEffect(() => {
    if (!hasCore()) return;
    let gone = false;
    const load = () =>
      ipc.projectSyncWorkspaces(project.id).then(
        (list) => !gone && setElsewhere(list),
        () => {},
      );
    void load();
    const unlisten = ipc.onSyncChanged(() => void load());
    return () => {
      gone = true;
      void unlisten.then((stop) => stop());
    };
  }, [project.id]);
  if (elsewhere.length === 0) return null;

  return (
    <li role="treeitem" aria-expanded={open} aria-label="On other computers">
      <button
        type="button"
        onClick={() => useProjectsStore.getState().remember(key, !open)}
        className="flex h-7 w-full items-center gap-1 pl-[calc(--spacing(8)+var(--tree-indent,0px))] text-left text-small text-ink-faint hover:text-ink-muted"
      >
        <span aria-hidden className={`w-3 text-micro ${open ? "rotate-90" : ""}`}>
          ▶
        </span>
        on other computers ({elsewhere.length})
      </button>
      {open && (
        <ul role="group">
          {elsewhere.map((workspace) => (
            <li
              key={workspace.id}
              role="treeitem"
              aria-label={`${workspace.name} on ${workspace.host}`}
              title={`On ${workspace.host}. Nothing of it is on this computer.`}
              className="group flex min-h-7 flex-col justify-center py-0.5 pr-2 pl-[calc(--spacing(12)+var(--tree-indent,0px))]"
            >
              <span className="flex items-center gap-2">
                <span className="min-w-0 flex-1 truncate text-ink-muted">
                  {workspace.name}
                  {workspace.archived && <span className="text-ink-faint"> · archived</span>}
                </span>
                {workspace.branch && (
                  <button
                    type="button"
                    disabled={checking !== null}
                    onClick={() => void checkOut(workspace)}
                    title={`Fetch ${workspace.branch} from the project's remote and make a workspace on it here. ${workspace.host}'s is left as it is.`}
                    className="shrink-0 rounded px-1 text-micro text-ink-faint opacity-0 group-hover:opacity-100 focus:opacity-100 hover:text-ink disabled:opacity-40"
                  >
                    {checking === workspace.id ? "Checking out…" : "Check out here"}
                  </button>
                )}
              </span>
              <span className="truncate text-micro text-ink-faint">
                {[
                  workspace.host,
                  workspace.branch,
                  ...workspace.tasks.map((task) => `${task.key} ${task.title}`),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
              {refused?.id === workspace.id && (
                <span role="alert" className="text-micro text-red-400 select-text">
                  {refused.message}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}

function WorkspaceNode({
  workspace,
  projectId,
  disabled,
}: {
  workspace: Workspace;
  projectId: string;
  disabled: boolean;
}) {
  const selected = useProjectsStore(
    (s) =>
      s.selectedWorkspaceId === workspace.id &&
      s.composingProjectId === null &&
      s.workflowId === null &&
      !s.usageOpen &&
      !s.pullRequestsOpen &&
      !s.tasksOpen &&
      s.remote === null &&
      s.composingThere === null,
  );
  // Select the project's own entry, never a derived object: a selector that built one would
  // hand back a new value on every render and re-render for ever.
  const found = usePublishStore((s) => s.byProject[projectId]);
  const head = workspace.head;
  // The branch's own first; any others it opened are counted beside it and listed on hover —
  // those it follows in other repositories last, each named by its repository.
  const [shown, ...otherPrs] = shownFor(found, workspace);
  const pr = shown?.pr;
  const allTabs = useTerminalStore((s) => s.tabs);
  const tabs = allTabs.filter((tab) => tab.workspaceId === workspace.id);
  const busySince = busySinceOf(tabs);
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [tracking, setTracking] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  // The Run dialog: `undefined` closed, `null` to choose a workflow, or the one to run.
  const [runWorkflow, setRunWorkflow] = useState<string | null | undefined>(undefined);
  const [runSmokeTest, setRunSmokeTest] = useState(false);
  const [scheduling, setScheduling] = useState(false);
  // Smoke test runs waiting for approval here: a count on the row, and the card in the panel.
  const testRuns = useSmokeTestsStore((s) => s.runs);
  const waitingRuns = waitingIn(testRuns, workspace.id).length;
  const isWorktree = workspace.kind === "worktree";
  const gone = workspace.missing || workspace.archived;
  const unusable = disabled || gone;
  // Its folder went and its branch with it: restoring is off the table, deleting is all there is.
  const unrestorable = gone && workspace.branchGone;

  const items: MenuItem[] = [
    ...(unrestorable
      ? []
      : [
          gone
            ? {
                label: workspace.archived ? "Restore workspace" : "Restore from its branch",
                disabled: disabled || !isWorktree,
                onSelect: () => void restoreWorkspace(workspace),
              }
            : {
                label: "Reveal in file manager",
                disabled,
                onSelect: () =>
                  void native.revealInFileManager(workspace.path).catch(console.error),
              },
        ]),
    ...(gone
      ? []
      : [
          {
            label: "Request code review…",
            disabled,
            onSelect: () => setRunWorkflow("code-review"),
          },
          { label: "Run workflow…", disabled, onSelect: () => setRunWorkflow(null) },
          { label: "Track pull request…", disabled, onSelect: () => setTracking(true) },
          { label: "Run smoke test…", disabled, onSelect: () => setRunSmokeTest(true) },
          { label: "Schedule…", disabled, onSelect: () => setScheduling(true) },
          {
            label: "Triggers…",
            disabled,
            onSelect: () =>
              useProjectsStore.getState().openTriggers(true, { workspaceId: workspace.id }),
          },
          {
            // A new workspace on a new branch from this one's, its record going along: a handoff
            // that does not share the worktree.
            label: "Fork into new workspace…",
            disabled: disabled || !head || head.detached || head.unborn,
            onSelect: () => void useProjectsStore.getState().fork(workspace),
          },
        ]),
    ...(isWorktree
      ? [
          { label: "Rename…", onSelect: () => setRenaming(true) },
          ...(gone
            ? []
            : [{ label: "Archive…", onSelect: () => void archiveWorkspace(workspace) }]),
          { label: "Forget…", onSelect: () => setForgetting(true) },
          {
            label: workspace.archived ? "Delete for good…" : "Delete workspace…",
            danger: true,
            onSelect: () => void deleteWorkspace(workspace),
          },
        ]
      : []),
  ];

  return (
    <li role="treeitem" aria-selected={selected} aria-label={workspace.name}>
      <HoverCard
        label={`${workspace.name} details`}
        side="right"
        content={
          <div className="space-y-3">
            <p className="text-[15px] font-medium break-words">{workspace.name}</p>
            {!pr && (
              <p className="font-mono break-all text-ink-muted">{head?.label ?? "No branch"}</p>
            )}
            {workspace.archived && <p className="text-ink-faint">Archived workspace</p>}
            {workspace.tasks.length > 0 && (
              <div>
                <p className="mb-1.5 text-ink-faint">Started from</p>
                <ul className="space-y-1">
                  {workspace.tasks.map((task) => (
                    <li key={task.url} className="flex min-w-0 items-center gap-2">
                      <TaskBadge projectId={projectId} task={task} />
                      <span className="truncate text-ink-muted">{task.title}</span>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {shown ? (
              <>
                {shown.tracked && (
                  <p className="text-ink-faint">
                    In {shown.tracked.repo.owner}/{shown.tracked.repo.name}
                  </p>
                )}
                <PullRequestDetails pr={shown.pr} />
                {otherPrs.length > 0 && (
                  <div className="border-t border-line pt-3">
                    <p className="mb-1.5 text-ink-faint">Also opened from this workspace</p>
                    <ul className="space-y-1">
                      {otherPrs.map((other) => (
                        <li key={other.key} className="flex min-w-0 items-center gap-2">
                          <PullRequestBadge pr={other.pr} repo={other.tracked?.repo} />
                          <span className="truncate text-ink-muted">{other.pr.title}</span>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
              </>
            ) : found?.gh && !found.loggedOut && !found.problem ? (
              <p className="text-ink-faint">No pull request found</p>
            ) : null}
          </div>
        }
        className={`group flex h-8 items-center pr-1 ${
          selected ? "bg-raised text-ink" : "text-ink-muted hover:bg-raised"
        }`}
        onContextMenu={(event) => {
          event.preventDefault();
          setMenuAt({ x: event.clientX, y: event.clientY });
        }}
      >
        <button
          type="button"
          disabled={unusable}
          // A worktree with nothing running opens a shell, because that is what you came for.
          // `local` is the project's own checkout and a shell is only one of the things you
          // might want there, so it lands on the panel's own list of them instead.
          onClick={() => enterWorkspace(workspace.id, isWorktree)}
          // No tooltip for a row you can open. It said the path, which the bottom bar already
          // shows for the workspace in view, and a native tooltip appears wherever the pointer
          // is — including straight over the menu the click just opened. A row that *cannot* be
          // opened keeps it: it cannot be selected either, so this is the only place its path
          // and its state are written down.
          title={
            !unusable
              ? undefined
              : workspace.archived
                ? `Archived — was at ${workspace.path}`
                : workspace.missing
                  ? `Missing — was at ${workspace.path}`
                  : workspace.path
          }
          className={`flex h-full min-w-0 flex-1 items-center gap-2 pr-1 text-left disabled:opacity-40 ${
            workspace.archived
              ? "pl-[calc(--spacing(12)+var(--tree-indent,0px))]"
              : "pl-[calc(--spacing(8)+var(--tree-indent,0px))]"
          }`}
        >
          <StatusDot activity={summarise(tabs)} attention={tabs.some((tab) => tab.attention)} />
          <span className={`truncate ${workspace.missing ? "line-through" : ""}`}>
            {workspace.name}
          </span>
          {busySince !== null && <BusyClock since={busySince} />}
          {(workspace.missing || unrestorable) && !disabled && (
            <span
              className="text-small text-red-400"
              title={
                unrestorable
                  ? "Its folder and its branch were both removed. There is nothing left to restore it from."
                  : "Its folder was removed. Restore it from its branch, or delete it."
              }
            >
              {unrestorable ? "gone" : "missing"}
            </span>
          )}
          <span className="ml-auto flex min-w-0 items-center gap-1.5 pl-1">
            {/* A worktree's branch is its name with a prefix; only `local` has news to tell. */}
            {head && !isWorktree && (
              <span
                className="max-w-32 truncate font-mono text-small text-ink-faint"
                title={head.detached ? "Detached HEAD" : head.unborn ? "No commits yet" : "Branch"}
              >
                {head.detached ? `@${head.label}` : head.label}
              </span>
            )}
          </span>
        </button>
        <WorkspaceHarnesses tabs={tabs} workspaceId={workspace.id} />
        {waitingRuns > 0 && (
          <button
            type="button"
            onClick={() => enterWorkspace(workspace.id, isWorktree)}
            title={`${waitingRuns} smoke test ${waitingRuns === 1 ? "run waits" : "runs wait"} for your approval`}
            aria-label={`${waitingRuns} smoke test ${waitingRuns === 1 ? "run" : "runs"} waiting for approval in ${workspace.name}`}
            className="mr-0.5 shrink-0 rounded-full border border-accent/50 px-1.5 text-micro leading-4.5 text-accent hover:bg-raised"
          >
            {waitingRuns}
          </button>
        )}
        {/* The task gives way to the pull request once there is one: a row has room for one
            number, and the pull request is the later word. The task stays in the hover. */}
        {!pr && workspace.tasks[0] && (
          <span className="flex h-full shrink-0 items-center pr-0.5 pl-1">
            <TaskBadge projectId={projectId} task={workspace.tasks[0]} />
          </span>
        )}
        {shown && (
          <span className="flex h-full shrink-0 items-center gap-0.5 pr-0.5 pl-1">
            <PullRequestBadge pr={shown.pr} repo={shown.tracked?.repo} />
            {otherPrs.length > 0 && (
              <span
                aria-label={`${otherPrs.length} more pull request${otherPrs.length === 1 ? "" : "s"} from this workspace`}
                className="text-micro text-ink-faint tabular-nums"
              >
                +{otherPrs.length}
              </span>
            )}
          </span>
        )}
        {isWorktree && (
          <RowButton
            label={`More actions for ${workspace.name}`}
            onClick={(event) => {
              const box = event.currentTarget.getBoundingClientRect();
              setMenuAt({ x: box.left, y: box.bottom + 2 });
            }}
          >
            ⋯
          </RowButton>
        )}
      </HoverCard>
      {menuAt && <ContextMenu at={menuAt} items={items} onClose={() => setMenuAt(null)} />}
      {renaming && <RenameDialog workspace={workspace} onClose={() => setRenaming(false)} />}
      {tracking && (
        <TrackPullRequestDialog
          workspace={workspace}
          projectId={projectId}
          onClose={() => setTracking(false)}
        />
      )}
      {forgetting && <ForgetDialog workspace={workspace} onClose={() => setForgetting(false)} />}
      {runWorkflow !== undefined && (
        <RunWorkflowDialog
          workspace={workspace}
          workflowId={runWorkflow ?? undefined}
          onClose={() => setRunWorkflow(undefined)}
        />
      )}
      {runSmokeTest && (
        <RunSmokeTestDialog workspaceId={workspace.id} onClose={() => setRunSmokeTest(false)} />
      )}
      {scheduling && (
        <ScheduleDialog workspaceId={workspace.id} onClose={() => setScheduling(false)} />
      )}
    </li>
  );
}

function RowButton(props: {
  label: string;
  disabled?: boolean;
  onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      disabled={props.disabled}
      onClick={props.onClick}
      className="size-7 shrink-0 rounded text-ink-faint opacity-0 group-hover:opacity-100 hover:bg-line hover:text-ink focus-visible:opacity-100 disabled:hover:bg-transparent disabled:hover:text-ink-faint"
    >
      {props.children}
    </button>
  );
}
