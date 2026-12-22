import { type ReactNode, useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  OtherHost,
  OtherHostView,
  OtherProject,
  OtherTask,
  OtherWorkspace,
  Project,
} from "@/lib/ipc";
import { treeNavigation } from "@/lib/treeNavigation";
import { HarnessIcon } from "@/features/harness/HarnessIcon";
import {
  activityThere,
  removeThere,
  renameThere,
  startAgentThere,
  startShellThere,
} from "@/features/remote/there";
import { elapsedWords } from "@/features/terminal/BusyClock";
import { StatusDot } from "@/features/terminal/StatusDot";
import { useLayoutStore } from "@/stores/layout";
import { tabsThere, thereKey, useOtherComputersStore } from "@/stores/otherComputers";
import { recall, useProjectsStore } from "@/stores/projects";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { pairingText } from "./otherComputersText";
import { useMatchingProjects } from "./matchingProjects";
import { ProjectRows } from "./ProjectTree";
import { RenameDialog } from "./RenameDialog";

/** Which computers the person opened or folded themselves, by host id. */
const COMPUTERS = "sidebar.computers";
/** This computer's key in it: no host's id, which are the server's. */
const HERE = "this-computer";
/** The projects folded under a computer, each as `host/project`. */
const FOLDED_PROJECTS = "sidebar.computerProjects";
/** How far a computer's projects sit in from where they are with one computer. */
const UNDER_A_COMPUTER = "[--tree-indent:--spacing(4)]";

/**
 * Every computer of the account as one tree: this one first, then the others by name, each with
 * its projects under it and their workspaces under those, drawn the same. A computer folds, so
 * many of them stay manageable. One that has not let this one in is listed too, and says so.
 */
export function ComputersTree({ query = "" }: { query?: string }) {
  const status = useOtherComputersStore((s) => s.status);
  const views = useOtherComputersStore((s) => s.views);
  const open = useProjectsStore((s) => s.remote);
  const all = useProjectsStore((s) => s.projects);
  const matching = useMatchingProjects(query);
  const filter = query.trim().toLowerCase();
  const named = (name: string) => name.toLowerCase().includes(filter);

  // A search shows the computers that have something to show for it; one it names, whole.
  const name = status?.name ?? "This computer";
  const here = named(name) ? all : matching;
  const hosts = (status?.hosts ?? [])
    .map((host) => ({
      host,
      projects: (views[host.hostId]?.projects ?? []).filter(
        (project) =>
          named(host.name) ||
          named(project.name) ||
          (open?.hostId === host.hostId &&
            project.workspaces.some((workspace) => workspace.id === open.workspaceId)),
      ),
    }))
    .filter(({ host, projects }) => named(host.name) || projects.length > 0);
  const showsHere = named(name) || here.length > 0;
  const nothing = !showsHere && hosts.length === 0;
  return (
    <>
      <p
        role="status"
        aria-label="Project search results"
        className={nothing ? "p-3 text-ink-faint" : "sr-only"}
      >
        {nothing ? "No projects match your search." : ""}
      </p>
      <ul
        role="tree"
        aria-label="Computers"
        onKeyDown={treeNavigation}
        className="min-h-0 flex-1 overflow-y-auto py-1"
      >
        {showsHere && <ThisComputerNode name={name} projects={here} />}
        {hosts.map(({ host, projects }) => (
          <ComputerNode key={host.hostId} host={host} projects={projects} />
        ))}
      </ul>
    </>
  );
}

/** Whether the person folded or opened a computer, or `undefined` while they have done neither. */
function useChosen(id: string): boolean | undefined {
  return useProjectsStore((s) => recall<Record<string, boolean>>(s.ui, COMPUTERS, {})[id]);
}

function choose(id: string, open: boolean) {
  const { ui, remember } = useProjectsStore.getState();
  remember(COMPUTERS, { ...recall<Record<string, boolean>>(ui, COMPUTERS, {}), [id]: open });
}

/** The row of one computer: its name, and how it stands at the end. */
function ComputerRow({
  name,
  title,
  open,
  bright,
  onClick,
  children,
}: {
  name: string;
  title: string;
  /** Whether what is under it shows; `undefined` when nothing can be. */
  open: boolean | undefined;
  bright: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <div className="group flex h-8 items-center pr-2 hover:bg-raised">
      <button
        type="button"
        onClick={onClick}
        title={title}
        className="flex h-full min-w-0 flex-1 items-center gap-1.5 pl-2 text-left"
      >
        <span
          aria-hidden
          className={`w-3 text-micro text-ink-faint ${open ? "rotate-90" : ""} ${open === undefined ? "invisible" : ""}`}
        >
          ▶
        </span>
        <ComputerIcon />
        <span className={`truncate font-medium ${bright ? "" : "text-ink-muted"}`}>{name}</span>
        <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-2 text-small text-ink-faint">
          {children}
        </span>
      </button>
    </div>
  );
}

function ThisComputerNode({ name, projects }: { name: string; projects: Project[] }) {
  const loaded = useProjectsStore((s) => s.loaded);
  const none = useProjectsStore((s) => s.projects.length === 0);
  const open = useChosen(HERE) ?? true;
  return (
    <li role="treeitem" aria-expanded={open} aria-label={name}>
      <ComputerRow
        name={name}
        title={`${name}, this computer`}
        open={open}
        bright
        onClick={() => choose(HERE, !open)}
      >
        this computer
      </ComputerRow>
      {open && (
        <ul role="group" className={UNDER_A_COMPUTER}>
          {loaded && none ? (
            <li className="flex items-center gap-2 py-1 pr-2 pl-9 text-small text-ink-faint">
              No projects yet.
              <button
                type="button"
                onClick={() => useProjectsStore.getState().openAddProject()}
                className="rounded border border-line px-2 py-0.5 text-ink-muted hover:border-accent hover:text-ink"
              >
                Add a project
              </button>
            </li>
          ) : (
            <ProjectRows projects={projects} />
          )}
        </ul>
      )}
    </li>
  );
}

function ComputerNode({ host, projects }: { host: OtherHost; projects: OtherProject[] }) {
  const view = useOtherComputersStore((s) => s.views[host.hostId]);
  const known = useOtherComputersStore((s) => host.hostId in s.harnesses);
  const chosen = useChosen(host.hostId);
  const selectedHere = useProjectsStore(
    (s) => (s.remote ?? s.composingThere)?.hostId === host.hostId,
  );
  const paired = host.pairing === "paired";
  const online = paired && host.link?.kind === "online";
  const offline = paired && host.link?.kind === "offline";
  // An offline computer folds by itself, until the person opens it; the one in view stays open.
  const open = paired && (selectedHere || (chosen ?? !offline));
  const mayStart = online && !!view?.mayStart;
  const mayManage = online && !!view?.mayManage;

  // Its agents, for what its rows offer to start. Asked once, when it can first be asked.
  useEffect(() => {
    if (mayStart && !known) void useOtherComputersStore.getState().loadHarnesses(host.hostId);
  }, [mayStart, known, host.hostId]);

  return (
    <li role="treeitem" aria-expanded={paired ? open : undefined} aria-label={host.name}>
      <ComputerRow
        name={host.name}
        title={paired ? host.name : `${host.name}: ${pairingText(host)}. Opens Settings → Remote.`}
        open={paired ? open : undefined}
        bright={online}
        // Not let in, there is nothing to show here: what can be done about it is in Settings.
        onClick={() =>
          paired ? choose(host.hostId, !open) : useLayoutStore.getState().openSettings("remote")
        }
      >
        {online && <span aria-hidden className="size-2 rounded-full bg-green-400" />}
        {standing(host, view)}
      </ComputerRow>
      {open && (
        <ul role="group" className={online ? undefined : "opacity-60"}>
          {view === undefined ? null : view === null || view.readAt === null ? (
            <li className="py-1 pr-2 pl-9 text-small text-ink-faint">
              {offline ? "Not reached yet." : "Reading it…"}
            </li>
          ) : projects.length === 0 ? (
            <li className="py-1 pr-2 pl-9 text-small text-ink-faint">No projects yet.</li>
          ) : (
            projects.map((project) => (
              <ProjectNode
                key={project.id}
                hostId={host.hostId}
                hostName={host.name}
                project={project}
                mayStart={mayStart}
                mayManage={mayManage}
              />
            ))
          )}
        </ul>
      )}
    </li>
  );
}

/** How a computer stands, in a word or two, for the end of its row. */
function standing(host: OtherHost, view: OtherHostView | null | undefined): string {
  if (host.pairing === "waiting") return "waiting";
  if (host.pairing !== "paired") return pairingText(host);
  const link = host.link;
  if (!link) return "";
  if (link.kind === "connecting") return "connecting…";
  if (link.kind === "offline") {
    return link.since === null ? "offline" : `offline · ${elapsedWords(Date.now() - link.since)}`;
  }
  // Let in to watch, and told so once it was read.
  return view && !view.mayType ? "watch only" : "online";
}

function ProjectNode({
  hostId,
  hostName,
  project,
  mayStart,
  mayManage,
}: {
  hostId: string;
  hostName: string;
  project: OtherProject;
  mayStart: boolean;
  mayManage: boolean;
}) {
  const key = thereKey(hostId, project.id);
  const composing = useProjectsStore(
    (s) => s.composingThere?.hostId === hostId && s.composingThere.projectId === project.id,
  );
  const selectedIn = useProjectsStore(
    (s) =>
      s.remote?.hostId === hostId &&
      project.workspaces.some((workspace) => workspace.id === s.remote?.workspaceId),
  );
  const folded = useProjectsStore((s) => recall<string[]>(s.ui, FOLDED_PROJECTS, []).includes(key));
  // Where the selection is, and where a new workspace will appear, is never hidden.
  const expanded = !folded || composing || selectedIn;
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const compose = () => useProjectsStore.getState().composeThere({ hostId, projectId: project.id });
  const toggle = () => {
    const projects = useProjectsStore.getState();
    const all = recall<string[]>(projects.ui, FOLDED_PROJECTS, []);
    projects.remember(
      FOLDED_PROJECTS,
      expanded ? [...all.filter((k) => k !== key), key] : all.filter((k) => k !== key),
    );
  };
  const items: MenuItem[] = [{ label: "New workspace", disabled: !mayStart, onSelect: compose }];
  const live = project.workspaces.filter((workspace) => !workspace.archived);
  const archived = project.workspaces.filter((workspace) => workspace.archived);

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
          onClick={toggle}
          className="flex h-full min-w-0 flex-1 items-center gap-1 pl-6 text-left"
        >
          <span
            aria-hidden
            className={`w-3 text-micro text-ink-faint ${expanded ? "rotate-90" : ""}`}
          >
            ▶
          </span>
          <span className="truncate font-medium">{project.name}</span>
        </button>
        {mayStart && (
          <button
            type="button"
            aria-label={`New workspace in ${project.name} on ${hostName}`}
            title={`New workspace in ${project.name} on ${hostName}`}
            onClick={compose}
            className="size-7 shrink-0 rounded text-ink-faint opacity-0 group-hover:opacity-100 hover:bg-line hover:text-ink focus-visible:opacity-100"
          >
            +
          </button>
        )}
      </div>
      {expanded && (
        <ul role="group">
          {live.map((workspace) => (
            <WorkspaceNode
              key={workspace.id}
              hostId={hostId}
              hostName={hostName}
              workspace={workspace}
              mayStart={mayStart}
              mayManage={mayManage}
            />
          ))}
          {composing && (
            <li className="flex h-8 items-center gap-2 bg-raised pr-2 pl-12 text-ink-muted italic">
              <span aria-hidden className="size-2 shrink-0 rounded-full border border-accent" />
              new workspace…
            </li>
          )}
          {archived.length > 0 && (
            <li className="flex h-7 items-center pl-12 text-small text-ink-faint">
              archived ({archived.length})
            </li>
          )}
        </ul>
      )}
      {menuAt && <ContextMenu at={menuAt} items={items} onClose={() => setMenuAt(null)} />}
    </li>
  );
}

function WorkspaceNode({
  hostId,
  hostName,
  workspace,
  mayStart,
  mayManage,
}: {
  hostId: string;
  hostName: string;
  workspace: OtherWorkspace;
  mayStart: boolean;
  /** That computer takes a shell, a new name, and archiving and deleting from here. */
  mayManage: boolean;
}) {
  const selected = useProjectsStore(
    (s) => s.remote?.hostId === hostId && s.remote.workspaceId === workspace.id,
  );
  const harnesses = useOtherComputersStore((s) => s.harnesses[hostId]);
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const tabs = tabsThere(workspace);
  const agents = tabs.filter((tab) => tab.harness !== null && tab.state !== "exited");
  const firstAgent = agents[0];
  const waiting = agents.some((tab) => tab.state !== "busy");
  const task = workspace.tasks[0];
  const [renaming, setRenaming] = useState(false);
  const remove = (gone: boolean) => void removeThere(hostId, hostName, workspace, gone);
  const items: MenuItem[] = [
    ...(harnesses ?? []).map((harness) => ({
      label: `Start ${harness.name}`,
      disabled: !mayStart || workspace.missing,
      onSelect: () => void startAgentThere(hostId, workspace.id, harness.id),
    })),
    // What an older Yardsort there cannot do from here is left out, not shown and failing.
    ...(mayManage
      ? [
          {
            label: "New shell",
            disabled: workspace.missing,
            onSelect: () => void startShellThere(hostId, workspace.id),
          },
        ]
      : []),
    // The project's own checkout is not renamed, archived or deleted, there as here.
    ...(mayManage && workspace.kind === "worktree"
      ? [
          { label: "Rename…", divider: true, onSelect: () => setRenaming(true) },
          { label: "Archive…", onSelect: () => remove(false) },
          { label: "Delete workspace…", danger: true, onSelect: () => remove(true) },
        ]
      : []),
  ];

  return (
    <li role="treeitem" aria-selected={selected} aria-label={workspace.name}>
      <div
        className={`group flex h-8 items-center pr-2 ${
          selected ? "bg-raised text-ink" : "text-ink-muted hover:bg-raised"
        }`}
        onContextMenu={(event) => {
          if (items.length === 0) return;
          event.preventDefault();
          setMenuAt({ x: event.clientX, y: event.clientY });
        }}
      >
        <button
          type="button"
          disabled={workspace.missing}
          onClick={() => useProjectsStore.getState().selectRemote(hostId, workspace.id)}
          title={workspace.missing ? "Its folder is missing on that computer." : undefined}
          className="flex h-full min-w-0 flex-1 items-center gap-2 pr-1 pl-12 text-left disabled:opacity-40"
        >
          <StatusDot activity={activityThere(tabs)} />
          <span className={`truncate ${workspace.missing ? "line-through" : ""}`}>
            {workspace.name}
          </span>
          {workspace.missing && <span className="text-small text-red-400">missing</span>}
          {/* A worktree's branch is its name with a prefix; only `local` has news to tell. */}
          {workspace.kind === "local" && workspace.branch && (
            <span
              className="ml-auto max-w-32 truncate pl-1 font-mono text-small text-ink-faint"
              title="Branch"
            >
              {workspace.branch}
            </span>
          )}
        </button>
        {firstAgent && (
          <span
            aria-label={`${agents.length} open ${agents.length === 1 ? "harness" : "harnesses"}`}
            className={`flex shrink-0 items-center gap-1 rounded-full px-1.5 py-0.5 text-micro ${
              waiting ? "bg-accent/15 text-accent" : "bg-canvas text-ink-muted"
            }`}
          >
            <HarnessIcon id={firstAgent.title} label={firstAgent.title} size={14} />
            {agents.length}
          </span>
        )}
        {task && <TaskLink task={task} />}
      </div>
      {menuAt && <ContextMenu at={menuAt} items={items} onClose={() => setMenuAt(null)} />}
      {renaming && (
        <RenameDialog
          workspace={workspace}
          rename={(name) => renameThere(hostId, workspace.id, name)}
          onClose={() => setRenaming(false)}
        />
      )}
    </li>
  );
}

/** The task a workspace there was started from: its key, which opens the task's own page. */
function TaskLink({ task }: { task: OtherTask }) {
  return (
    <button
      type="button"
      aria-label={`Open task ${task.key} — ${task.title}`}
      title={`Started from task ${task.key}: ${task.title}`}
      // Its address came from that computer: only a web page is opened.
      onClick={() => {
        if (task.url.startsWith("https://")) void openUrl(task.url).catch(console.error);
      }}
      className="ml-1 shrink-0 rounded border border-line px-1 text-micro leading-4.5 font-medium text-ink-muted tabular-nums hover:bg-raised hover:text-ink"
    >
      {task.key}
    </button>
  );
}

export function ComputerIcon({ className = "size-4 shrink-0" }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <rect x="2" y="2.5" width="12" height="8.5" rx="1" />
      <path d="M6 13.5h4M8 11v2.5" />
    </svg>
  );
}
