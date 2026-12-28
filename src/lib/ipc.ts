/**
 * The only module that talks to the Rust core. Everything else imports from here, never from
 * `bindings.ts` (generated) or `@tauri-apps/api` directly.
 */
import { Channel, isTauri } from "@tauri-apps/api/core";
import {
  commands,
  events,
  type MachineReport as RawMachineReport,
  type UsageReport as RawUsageReport,
  type ActivityCounter,
  type ActivityDiagnostics,
  type ActivityEvent,
  type ActivityPage,
  type ActivitySettingsDto,
  type ContextUsage,
  type QuitRequested,
  type CoordinatorStatus,
  type CoordinatorConfirmation,
  type FloorManagerLevel,
  type ConversationContext,
  type AgentOutcomes,
  type ApprovalDecision,
  type Attempt,
  type FileReports,
  type MemoryCheck,
  type MemoryDecision,
  type MemoryEntry,
  type MemoryEntryConflict,
  type MemorySettle,
  type MemoryWaiting,
  type ProjectMemory,
  type ProjectOutcomes,
  type HandoffPacket,
  type ForkPacket,
  type ObservedMatch,
  type ObservedWrite,
  type Provenance,
  type RunCoverage,
  type WriteReport,
  type AddedProject,
  type AppInfo,
  type AssistStatus,
  type AvailableUpdate,
  type BranchList,
  type ChangeSet,
  type Content,
  type CreatedWorkspace,
  type DaemonStatus,
  type DownloadProgress,
  type DraftedPullRequest,
  type DraftStatus,
  type NameInstructions,
  type SuggestedName,
  type EnvInfo,
  type ExitInfo,
  type FileChange,
  type FileDiff,
  type FileEntry,
  type FileReview,
  type HarnessDef,
  type HarnessInfo,
  type HarnessModels,
  type ModelChoice,
  type HarnessPreview,
  type HarnessRequest,
  type StandingInstruction,
  type StandingInstructionInfo,
  type HostEvent,
  type IpcError,
  type NewWorkspace,
  type Preflight,
  type Project,
  type ProjectSyncStatus,
  type SyncOffer,
  type SyncedWorkspace,
  type WorkspaceTask,
  type ProjectAutomation,
  type ProjectPullRequests,
  type ProjectTasks,
  type Task,
  type TaskComment,
  type TaskDetail,
  type TaskLabel,
  type TaskRef,
  type TaskChoices,
  type TaskEdit,
  type NewTask,
  type CreatedTask,
  type CloseReason,
  type Delegated,
  type PublishState,
  type PullRequest,
  type PullRequestOpened,
  type MergeMethod,
  type CheckCounts,
  type Checks,
  type PreparedBranch,
  type DiffSide,
  type Excerpt,
  type LineComment,
  type LinePlace,
  type PullRequestChanges,
  type PullRequestCheck,
  type PullRequestPost,
  type PullRequestReview,
  type PullRequestSummary,
  type TrackedPullRequest,
  type Repo,
  type ReviewRequest,
  type ReviewState,
  type ConflictHelper,
  type ConflictsAsked,
  type Relevance,
  type Review,
  type ReviewFlag,
  type Scope,
  type SessionId,
  type SessionInfo,
  type SessionRecord,
  type SettingsInfo,
  type TerminalMemoryDto,
  type SpawnRequest,
  type Suggestion,
  type TermSize,
  type ThresholdsDto,
  type UntrackedWorktree,
  type UpdateStatus,
  type Workspace,
  type WorkspaceSettingsDto,
  type YsStatus,
  type Described,
  type WorkflowItem,
  type WorkflowCheck,
  type WorkflowRun,
  type WorkflowStepRun,
  type WorkflowWait,
  type RunPreview,
  type Workflow,
  type Step,
  type Input,
  type InputKind,
  type Problem,
  type Source,
  type PrFacts,
  type OtherComputers,
  type OtherHost,
  type LocalRepository,
  type OtherBranches,
  type OtherChanges,
  type OtherFiles,
  type OtherCloned,
  type OtherHarness,
  type OtherModels,
  type OtherMergeMethod,
  type OtherNewWorkspace,
  type OtherPublishState,
  type OtherPullRequest,
  type ProjectsDir,
  type DashboardSignIn,
  type DashboardStatus,
  type OtherHostView,
  type OtherLink,
  type RemoteController,
  type RemoteTerminalSeen,
  type OtherPairing,
  type OtherProject,
  type OtherTask,
  type OtherSession,
  type OtherStarted,
  type OtherTerminal,
  type OtherWorkspace,
  type RemoteAnswer,
  type RemoteAccount,
  type RemoteAccountDevice,
  type RemoteDevice,
  type RemoteDeviceLetIn,
  type RemoteEarlierDaemon,
  type RemoteKeep,
  type RemoteTwo,
  type RemoteLink,
  type RemoteDeleted,
  type RemoteExported,
  type RemotePairing,
  type RemoteRequest,
  type RemoteRequests,
  type RemoteStatus,
  type RemoteRepository,
  type Repositories,
  type ResolvedLink,
  type LinkKind,
  type TestItem,
  type TestListing,
  type LastRun,
  type TestDescribed,
  type TestInput,
  type TestRun as RawTestRun,
  type TestStepRun as RawTestStepRun,
  type TestStarted,
  type TestEnvEntry,
  type TestSettings,
  type TestReview,
  type StepWords,
  type EnvUse,
  type OutputChunk as RawOutputChunk,
  type TestSent,
  type TestResultSent,
  type Schedule as RawSchedule,
  type ScheduleRun as RawScheduleRun,
  type ScheduleSpec as RawScheduleSpec,
  type ScheduleDraft as RawScheduleDraft,
  type SchedulePreview as RawSchedulePreview,
  type ScheduledRun,
  type ScheduleTarget,
  type ScheduleStanding,
  type ScheduleOutcome,
  type ScheduleNotify,
  type IfMissed,
  type TimeOfDay,
  type Weekday,
  type NotificationItem as RawNotificationItem,
  type NotificationKind,
  type NotificationPart,
  type TriggerItem as RawTriggerItem,
  type TriggerFire as RawTriggerFire,
  type TriggerDraft_Deserialize as RawTriggerDraft,
  type SavedTrigger as RawSavedTrigger,
  type TriggerPreset,
  type PresetQuestion,
  type PresetPick,
  type TriggeredRun,
  type TriggerEvent,
  type TriggerStanding,
  type Filters_Deserialize as TriggerFilters,
  type FromFilter,
  type ReviewStateFilter,
  type ExitFilter,
  type VerdictFilter,
  type OutcomeFilter,
  type UntoldAgent,
} from "./bindings";

export type {
  CoordinatorStatus,
  CoordinatorConfirmation,
  FloorManagerLevel,
  RemoteRepository,
  Repositories,
  ResolvedLink,
  LinkKind,
  TestItem,
  TestListing,
  LastRun,
  TestDescribed,
  TestInput,
  TestStarted,
  TestEnvEntry,
  TestSettings,
  TestReview,
  StepWords,
  EnvUse,
  TestSent,
  TestResultSent,
  ScheduledRun,
  ScheduleTarget,
  ScheduleStanding,
  ScheduleOutcome,
  ScheduleNotify,
  IfMissed,
  TimeOfDay,
  Weekday,
  NotificationKind,
  NotificationPart,
  TriggerPreset,
  PresetQuestion,
  PresetPick,
  TriggeredRun,
  TriggerEvent,
  TriggerStanding,
  TriggerFilters,
  FromFilter,
  ReviewStateFilter,
  ExitFilter,
  VerdictFilter,
  OutcomeFilter,
  UntoldAgent,
  Described,
  WorkflowItem,
  WorkflowCheck,
  WorkflowRun,
  WorkflowStepRun,
  WorkflowWait,
  RunPreview,
  Workflow,
  Step,
  Input,
  InputKind,
  Problem,
  Source,
  PrFacts,
  ActivityCounter,
  ActivityDiagnostics,
  ActivityEvent,
  ActivityPage,
  ActivitySettingsDto,
  ContextUsage,
  ConversationContext,
  AgentOutcomes,
  Attempt,
  FileReports,
  MemoryCheck,
  MemoryDecision,
  MemoryEntry,
  MemoryEntryConflict,
  MemorySettle,
  MemoryWaiting,
  ProjectMemory,
  ProjectOutcomes,
  HandoffPacket,
  ForkPacket,
  ObservedMatch,
  ObservedWrite,
  Provenance,
  RunCoverage,
  WriteReport,
  ProjectAutomation,
  AddedProject,
  AppInfo,
  AssistStatus,
  AvailableUpdate,
  BranchList,
  ChangeSet,
  Content,
  CreatedWorkspace,
  DaemonStatus,
  DownloadProgress,
  DraftedPullRequest,
  DraftStatus,
  NameInstructions,
  SuggestedName,
  EnvInfo,
  ExitInfo,
  FileChange,
  FileDiff,
  FileEntry,
  FileReview,
  HarnessDef,
  HarnessInfo,
  HarnessModels,
  ModelChoice,
  HarnessPreview,
  HarnessRequest,
  StandingInstruction,
  StandingInstructionInfo,
  HostEvent,
  IpcError,
  NewWorkspace,
  Preflight,
  Project,
  ProjectSyncStatus,
  SyncOffer,
  SyncedWorkspace,
  WorkspaceTask,
  ProjectPullRequests,
  ProjectTasks,
  OtherComputers,
  OtherHost,
  LocalRepository,
  OtherBranches,
  OtherChanges,
  OtherCloned,
  OtherFiles,
  OtherHarness,
  OtherModels,
  OtherMergeMethod,
  OtherNewWorkspace,
  OtherPublishState,
  OtherPullRequest,
  ProjectsDir,
  DashboardSignIn,
  DashboardStatus,
  OtherHostView,
  OtherLink,
  OtherPairing,
  OtherProject,
  OtherTask,
  RemoteController,
  RemoteTerminalSeen,
  OtherSession,
  OtherStarted,
  OtherTerminal,
  OtherWorkspace,
  RemoteAnswer,
  RemoteAccount,
  RemoteAccountDevice,
  RemoteDevice,
  RemoteDeviceLetIn,
  RemoteEarlierDaemon,
  RemoteKeep,
  RemoteTwo,
  RemoteLink,
  RemoteDeleted,
  RemoteExported,
  RemotePairing,
  RemoteRequest,
  RemoteRequests,
  QuitRequested,
  RemoteStatus,
  Task,
  TaskComment,
  TaskDetail,
  TaskLabel,
  TaskRef,
  TaskChoices,
  TaskEdit,
  NewTask,
  CreatedTask,
  CloseReason,
  Delegated,
  PublishState,
  PullRequest,
  PullRequestOpened,
  MergeMethod,
  CheckCounts,
  Checks,
  PreparedBranch,
  DiffSide,
  Excerpt,
  LineComment,
  LinePlace,
  PullRequestChanges,
  PullRequestCheck,
  PullRequestPost,
  PullRequestReview,
  PullRequestSummary,
  TrackedPullRequest,
  Repo,
  ReviewRequest,
  ReviewState,
  ConflictHelper,
  ConflictsAsked,
  Relevance,
  Review,
  ReviewFlag,
  Scope,
  SessionId,
  SessionInfo,
  SessionRecord,
  SettingsInfo,
  TerminalMemoryDto,
  SpawnRequest,
  Suggestion,
  TermSize,
  ThresholdsDto,
  UntrackedWorktree,
  UpdateStatus,
  Workspace,
  WorkspaceSettingsDto,
  YsStatus,
};

/** Session labels: the workspace a session belongs to, and the harness it runs (if any). */
export const WORKSPACE_LABEL = "workspace";
export const HARNESS_LABEL = "harness";
/** The label naming the session record (conversation) a terminal belongs to, if any. */
export const RECORD_LABEL = "record";
/** On an agent told about the workspace's other conversations: which, e.g. "claude's conversation". */
export const TOLD_ABOUT_LABEL = "toldAbout";

/** False in a plain browser tab and in unit tests, where there is no core to call. */
export const hasCore = isTauri;

export function isIpcError(value: unknown): value is IpcError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as IpcError).code === "string" &&
    typeof (value as IpcError).message === "string"
  );
}

/** A message fit to show the user, whatever was thrown. */
export function errorMessage(error: unknown): string {
  if (isIpcError(error)) return error.message;
  return error instanceof Error ? error.message : String(error);
}

type Outcome<T> = { status: "ok"; data: T } | { status: "error"; error: IpcError };

/**
 * specta types every Rust `f64` as `number | null`, because JSON has no NaN. The usage reports'
 * figures are always finite, so they are narrowed to `number` here, once — except the fields that
 * really are optional, named in `Keep`.
 */
type Finite<T, Keep extends string> = [T] extends [number | null]
  ? number
  : T extends (infer U)[]
    ? Finite<U, Keep>[]
    : T extends object
      ? { [K in keyof T]: K extends Keep ? T[K] : Finite<T[K], Keep> }
      : T;
export type UsageReport = Finite<RawUsageReport, "knownCost" | "resetsAt">;
/** A smoke test run: asked for at `createdAt`, started and ended when it was. */
export type TestRun = Finite<RawTestRun, "startedAt" | "endedAt" | "port">;
export type TestStepRun = Finite<RawTestStepRun, "startedAt" | "endedAt" | "exit">;
export type OutputChunk = Finite<RawOutputChunk, never>;
/** When a schedule fires. A `monthly` with no `day` means the month's last day. */
export type ScheduleSpec = Finite<RawScheduleSpec, "day">;
/** A schedule; `nextAt` is null when it has no time to come. */
export type Schedule = Finite<RawSchedule, "nextAt" | "day">;
export type ScheduleRun = Finite<RawScheduleRun, never>;
export type SchedulePreview = Finite<RawSchedulePreview, never>;
export type ScheduleDraft = Omit<RawScheduleDraft, "spec"> & { spec: ScheduleSpec };
/** A trigger; `decidedAt` on its last line is null while it is gathering, and its watch's
 *  `number` until the branch has a pull request. */
export type TriggerItem = Finite<RawTriggerItem, "decidedAt" | "number">;
export type TriggerFire = Finite<RawTriggerFire, "decidedAt">;
export type TriggerDraft = RawTriggerDraft;
/** One row of the Notifications list. `settledAt` is null while it is still in its part of
 *  the list; `workedMs` and `exitCode` are null when they are not known. */
export type NotificationItem = Finite<RawNotificationItem, "settledAt" | "workedMs" | "exitCode">;
export type SavedTrigger = Finite<RawSavedTrigger, "decidedAt">;
export type MachineReport = Finite<RawMachineReport, "loadOne">;
export type AgentLimits = UsageReport["limits"][number];
export type ModelUsage = UsageReport["models"][number];
export type PlaceUsage = UsageReport["places"][number];
export type Load = MachineReport["yardsort"];
export type TerminalLoad = MachineReport["loose"][number];

/** Generated commands return a result object; the app prefers exceptions. Throws `IpcError`. */
async function unwrap<T>(outcome: Promise<Outcome<T>>): Promise<T> {
  const result = await outcome;
  if (result.status === "error") throw result.error;
  return result.data;
}

/** For commands that return nothing (Rust's `()` arrives as `null`). */
async function done(outcome: Promise<Outcome<null>>): Promise<void> {
  await unwrap(outcome);
}

export const ipc = {
  appInfo: (): Promise<AppInfo> => commands.appInfo(),
  benchReport: async (report: string): Promise<void> => void (await commands.benchReport(report)),
  envInfo: (reload = false) => unwrap(commands.envInfo(reload)),
  /** Is git here? Which agents? With `reload`, the login shell is asked again first. */
  preflight: (reload = false) => unwrap(commands.preflight(reload)),
  /** Where `ys` is on `PATH`, and whether it is this version. */
  ysStatus: () => unwrap(commands.ysStatus()),
  /** Put `ys` on `PATH`. Rejects with `ys_exists` when a file that is not a `ys` is in the way,
   *  unless `replace` is set — ask the user first. */
  ysInstall: (replace = false) => unwrap(commands.ysInstall(replace)),

  projectsList: () => unwrap(commands.projectsList()),
  /** Rejects with code `not_a_git_repo` unless `initGit` is set. */
  projectOpen: (path: string, initGit = false) => unwrap(commands.projectOpen(path, initGit)),
  /** `upstream` is a fork's parent, which becomes the clone's `upstream` remote. */
  projectClone: (repository: string, name: string, parent: string, upstream: string | null) =>
    unwrap(commands.projectClone(repository, name, parent, upstream)),
  /** The repositories the `gh` account owns or collaborates on, with the ones that are already
   *  projects marked. Fails only without `gh`; a page that fails is said in `problem`. */
  forgeRepositories: () => unwrap(commands.forgeRepositories()),
  /** Repositories anywhere on the forge whose name contains `text`, the twenty it ranks first. */
  forgeSearchRepositories: (text: string) => unwrap(commands.forgeSearchRepositories(text)),
  /** A pasted link to an issue or a pull request, settled: its repository's project if any,
   *  and which of the two it is. Fails with `invalid_link` for anything else. */
  forgeResolveLink: (text: string) => unwrap(commands.forgeResolveLink(text)),
  projectCreate: (name: string, parent: string) => unwrap(commands.projectCreate(name, parent)),
  /** Take a project off the list. With `keepHistory` it comes back whole when opened again. */
  projectRemove: (id: string, keepHistory: boolean) =>
    done(commands.projectRemove(id, keepHistory)),
  projectsReorder: (orderedIds: string[]) => done(commands.projectsReorder(orderedIds)),
  uiStateLoad: () => unwrap(commands.uiStateLoad()),
  uiStateSave: (key: string, value: string) => done(commands.uiStateSave(key, value)),

  harnessesList: () => unwrap(commands.harnessesList()),
  /** The models a harness offers, asked of the agent itself: can take a few seconds. */
  harnessModels: (id: string, projectId: string, workspaceId: string | null) =>
    unwrap(commands.harnessModels(id, projectId, workspaceId)),
  /** Save a definition; built-ins keep only their differences. Resolves to the new list. */
  harnessSave: (def: HarnessDef) => unwrap(commands.harnessSave(def)),
  /** Restore a built-in, or delete a custom harness. Resolves to the new list. */
  harnessReset: (id: string) => unwrap(commands.harnessReset(id)),
  harnessPreview: (def: HarnessDef) => unwrap(commands.harnessPreview(def)),
  /** The standing instructions agents are given: the built-ins, then the user's own. */
  instructionsList: () => unwrap(commands.instructionsList()),
  /** Save one instruction (a new one when its id is empty). Resolves to the new list. */
  instructionSave: (instruction: StandingInstruction) =>
    unwrap(commands.instructionSave(instruction)),
  /** Restore a built-in instruction, or delete one of the user's. Resolves to the new list. */
  instructionReset: (id: string) => unwrap(commands.instructionReset(id)),
  /** Start a (possibly unsaved) definition with no prompt, to see whether it comes up. */
  harnessTest: (def: HarnessDef, size: TermSize) => unwrap(commands.harnessTest(def, size)),
  settingsGet: () => unwrap(commands.settingsGet()),
  settingsSaveWorkspaces: (workspaces: WorkspaceSettingsDto) =>
    unwrap(commands.settingsSaveWorkspaces(workspaces)),
  projectBranches: (projectId: string) => unwrap(commands.projectBranches(projectId)),
  /** Worktree + branch + harness in one step; leaves nothing behind if any part fails. */
  workspaceCreate: (request: NewWorkspace) => unwrap(commands.workspaceCreate(request)),
  /** Rejects with code `worktree_dirty` unless `force` is set. The branch is always kept. */
  workspaceDelete: (id: string, force = false) => done(commands.workspaceDelete(id, force)),

  /** How much the Floor Manager may do on its own. The next `ys` command follows it. */
  settingsSaveFloorManager: (level: FloorManagerLevel) =>
    unwrap(commands.settingsSaveFloorManager(level)),

  /** Whether schedules, triggers and runs go on with the window closed. Saved on its own. */
  settingsSaveRunsWhenClosed: (on: boolean) => unwrap(commands.settingsSaveRunsWhenClosed(on)),
  /** The memory the terminals' programs may use together. Saved on its own, and set at once. */
  settingsSaveTerminalMemory: (limit: boolean, percent: number) =>
    unwrap(commands.settingsSaveTerminalMemory(limit, percent)),
  settingsSaveGeneral: (general: {
    editorCommand: string | null;
    notifyWhenQuiet: boolean;
    checkForUpdates: boolean;
    approvalCodeInNotification: boolean;
  }) =>
    unwrap(
      commands.settingsSaveGeneral(
        general.editorCommand,
        general.notifyWhenQuiet,
        general.checkForUpdates,
        general.approvalCodeInNotification,
      ),
    ),

  settingsSaveActivity: (activity: ActivitySettingsDto) =>
    unwrap(commands.settingsSaveActivity(activity)),
  /** Whether Usage is offered at the foot of the sidebar. */
  settingsSaveUsage: (showInSidebar: boolean) => unwrap(commands.settingsSaveUsage(showInSidebar)),
  settingsSaveUpdatePrices: (updatePrices: boolean) =>
    unwrap(commands.settingsSaveUpdatePrices(updatePrices)),

  /** What Yardsort and its agents use of this machine now, with the last five minutes. */
  usageMachine: () => unwrap(commands.usageMachine()) as Promise<MachineReport>,
  /**
   * Tokens the agents spent over the last `days` days, read from their own logs on this
   * machine and priced at API rates. Days are the viewer's own.
   */
  usageTokens: (days: number) =>
    unwrap(commands.usageTokens(days, -new Date().getTimezoneOffset())) as Promise<UsageReport>,

  /**
   * A page of a workspace's recorded activity, newest first: events before `beforeSeq`, or the
   * newest when it is null. What Yardsort itself saw — starts and exits — and, when capture is
   * on, what Claude Code reported through its hooks. Every event says which.
   */
  activityTimeline: (workspaceId: string, beforeSeq: number | null = null, limit = 50) =>
    unwrap(commands.activityTimeline(workspaceId, beforeSeq, limit)),
  /** New events were recorded for these workspaces: a timeline showing one should reload. */
  onActivityChanged: (handler: (workspaceIds: string[]) => void) =>
    events.activityChanged.listen((event) => handler(event.payload.workspaceIds)),
  /** An agent was seen opening a pull request in another repository, and a workspace in each
   *  of these projects now follows it: their pull requests are worth asking about again. */
  onTrackedPullRequestsChanged: (handler: (projectIds: string[]) => void) =>
    events.trackedPullRequestsChanged.listen((event) => handler(event.payload.projectIds)),
  /** How much is recorded, where the spool and the inbox are, and what went wrong recording. */
  activityDiagnostics: () => unwrap(commands.activityDiagnostics()),
  /** Forget recorded activity: one workspace's, or all of it for `null`. */
  activityClear: (workspaceId: string | null) => done(commands.activityClear(workspaceId)),
  /** The handoff packet for a workspace: what Yardsort recorded, as the next agent's prompt. */
  workspaceHandoff: (workspaceId: string) => unwrap(commands.workspaceHandoff(workspaceId)),
  /** The fork packet for a workspace: the same record, for an agent in a new workspace on a
   *  new branch made from its branch. */
  workspaceFork: (workspaceId: string) => unwrap(commands.workspaceFork(workspaceId)),
  /**
   * Which of a workspace's files its agents reported writing, which runs could have, and for
   * each of `paths` (the change list's files) whether its last write fell inside a tool call.
   */
  workspaceProvenance: (workspaceId: string, paths: string[]) =>
    unwrap(commands.workspaceProvenance(workspaceId, paths)),

  /** Is there a newer release? Looks only; nothing is downloaded. */
  updateCheck: () => unwrap(commands.updateCheck()),
  /** Download, verify and install the update found by the last check, then restart. */
  updateInstall(onProgress: (progress: DownloadProgress) => void): Promise<void> {
    const channel = new Channel<DownloadProgress>();
    channel.onmessage = onProgress;
    return done(commands.updateInstall(channel));
  },

  /** A workspace's harness conversations, newest first. */
  sessionsList: (workspaceId: string) => unwrap(commands.sessionsList(workspaceId)),
  /**
   * How full a conversation's context is, as its agent last reported, and the command that
   * compacts it; `null` when nothing was reported since it started or last compacted.
   */
  sessionContext: (id: string): Promise<ContextUsage | null> => unwrap(commands.sessionContext(id)),
  /** Continue an ended conversation in a new terminal. */
  sessionResume: (id: string, size: TermSize) => unwrap(commands.sessionResume(id, size)),
  /** Start a copy of a conversation that goes its own way. */
  sessionFork: (id: string, size: TermSize) => unwrap(commands.sessionFork(id, size)),
  sessionForget: (id: string) => done(commands.sessionForget(id)),
  /** Name a conversation, so its tab says what it is doing. Empty clears it; returns it as kept. */
  sessionSetLabel: (id: string, label: string) => unwrap(commands.sessionSetLabel(id, label)),

  /** Remove the worktree but keep branch and history. Rejects with `worktree_dirty` unless forced. */
  workspaceArchive: (id: string, force = false) => done(commands.workspaceArchive(id, force)),
  /** Bring back an archived or vanished workspace at its old path. */
  workspaceRestore: (id: string) => unwrap(commands.workspaceRestore(id)),
  workspaceRename: (id: string, name: string) => unwrap(commands.workspaceRename(id, name)),
  /** Worktrees git knows about in a project that are not workspaces: what Import offers. */
  projectAutomationGet: (projectId: string) => unwrap(commands.projectAutomationGet(projectId)),
  projectAutomationSave: (projectId: string, config: ProjectAutomation) =>
    done(commands.projectAutomationSave(projectId, config)),
  workspaceRun: (workspaceId: string, size: TermSize) =>
    unwrap(commands.workspaceRun(workspaceId, size)),
  projectUntrackedWorktrees: (projectId: string) =>
    unwrap(commands.projectUntrackedWorktrees(projectId)),
  /** Make workspaces of those worktrees, by path. Nothing on disk is touched. */
  workspacesImport: (projectId: string, paths: string[]) =>
    unwrap(commands.workspacesImport(projectId, paths)),
  /** Stop showing a workspace; folder and branch stay, and so does its history when asked. */
  workspaceForget: (id: string, keepHistory: boolean) =>
    done(commands.workspaceForget(id, keepHistory)),

  workspaceChanges: (workspaceId: string) => unwrap(commands.workspaceChanges(workspaceId)),
  /** Both versions of a file; the viewer computes the diff. */
  workspaceDiff: (
    workspaceId: string,
    change: Pick<FileChange, "path" | "oldPath">,
    scope: Scope,
  ) => unwrap(commands.workspaceDiff(workspaceId, change.path, change.oldPath, scope)),
  /** One folder of the file tree; `dir` is relative, empty for the root. */
  workspaceFiles: (workspaceId: string, dir: string, showIgnored = false) =>
    unwrap(commands.workspaceFiles(workspaceId, dir, showIgnored)),
  workspaceSaveFile: (workspaceId: string, path: string, expected: string, text: string) =>
    unwrap(commands.workspaceSaveFile(workspaceId, path, expected, text)),
  workspaceRevealFile: (workspaceId: string, path: string) =>
    done(commands.workspaceRevealFile(workspaceId, path)),
  workspaceFile: (workspaceId: string, path: string) =>
    unwrap(commands.workspaceFile(workspaceId, path)),
  /** Watch one workspace's files (replacing any earlier watch); `null` stops. */
  workspaceWatch: (workspaceId: string | null) => done(commands.workspaceWatch(workspaceId)),
  onWorkspaceFilesChanged: (handler: (workspaceId: string) => void) =>
    events.workspaceFilesChanged.listen((event) => handler(event.payload.workspaceId)),
  /** Open a file — or the workspace folder, for `null` — in the user's editor. */
  openInEditor: (workspaceId: string, path: string | null) =>
    done(commands.openInEditor(workspaceId, path)),

  /**
   * Where a workspace stands with its remote: branch, base, what is unpushed, and the pull
   * request if there is one. `refresh` goes back to `gh` instead of reusing its last answer.
   */
  workspacePublishState: (workspaceId: string, refresh = false) =>
    unwrap(commands.workspacePublishState(workspaceId, refresh)),
  /** Commit everything the workspace has changed. Resolves to where it stands afterwards. */
  workspaceCommit: (workspaceId: string, message: string) =>
    unwrap(commands.workspaceCommit(workspaceId, message)),
  /** Push the branch, setting its upstream the first time. */
  workspacePush: (workspaceId: string) => unwrap(commands.workspacePush(workspaceId)),
  /**
   * Open a pull request, pushing first if it needs it. Without `gh` — or logged out of it — the
   * URL that comes back is the forge's own form rather than a pull request that now exists.
   */
  workspaceOpenPullRequest: (
    workspaceId: string,
    pr: { title: string; body: string; draft: boolean },
  ) => unwrap(commands.workspaceOpenPullRequest(workspaceId, pr.title, pr.body, pr.draft)),
  /** Merge a confirmed PR only if it is still the open PR for this workspace and head. */
  workspaceMergePullRequest: (
    workspaceId: string,
    number: number,
    headOid: string,
    method: MergeMethod,
  ) => unwrap(commands.workspaceMergePullRequest(workspaceId, number, headOid, method)),
  workspaceConflictHelper: (workspaceId: string, number: number) =>
    unwrap(commands.workspaceConflictHelper(workspaceId, number)),
  workspaceResolveConflicts: (
    workspaceId: string,
    number: number,
    sessionId: string,
    size: TermSize,
  ) => unwrap(commands.workspaceResolveConflicts(workspaceId, number, sessionId, size)),

  /** Every pull request `gh` knows for a project, so each workspace row can show its own. */
  /** `full` also reads every open pull request, not only the newest fifty: the Pull requests
   *  view's question, and several round trips on a busy repository. */
  /** `asked`: someone pressed Refresh, so pull requests elsewhere that are merged or closed are
   *  read again too, which the window's own poll leaves for a while. */
  projectPullRequests: (projectId: string, refresh = false, full = false, asked = false) =>
    unwrap(commands.projectPullRequests(projectId, refresh, full, asked)),
  /** Follow a pull request in another repository with a workspace. Resolves to whether it is
   *  new: tracking one twice changes nothing. Refused for a link that is not a GitHub pull
   *  request, and for one of the project's own repository. */
  workspaceTrackPullRequest: (workspaceId: string, url: string) =>
    unwrap(commands.workspaceTrackPullRequest(workspaceId, url)),
  /** Stop following one. Only Yardsort's note of it goes; the pull request is left as it is. */
  workspaceUntrackPullRequest: (workspaceId: string, id: string) =>
    unwrap(commands.workspaceUntrackPullRequest(workspaceId, id)),
  /** A tracked pull request in full, read by its link. */
  trackedPullRequestSummary: (workspaceId: string, id: string, refresh = false) =>
    unwrap(commands.trackedPullRequestSummary(workspaceId, id, refresh)),
  /** Merge a tracked pull request, by its link, if it is still at the head confirmed. */
  trackedPullRequestMerge: (
    workspaceId: string,
    id: string,
    headOid: string,
    method: MergeMethod,
  ) => done(commands.trackedPullRequestMerge(workspaceId, id, headOid, method)),
  /** Close a tracked pull request without merging it. */
  trackedPullRequestClose: (workspaceId: string, id: string) =>
    done(commands.trackedPullRequestClose(workspaceId, id)),
  /** Open a closed tracked pull request again. */
  trackedPullRequestReopen: (workspaceId: string, id: string) =>
    done(commands.trackedPullRequestReopen(workspaceId, id)),
  /** Post a comment on a tracked pull request's conversation. */
  trackedPullRequestComment: (workspaceId: string, id: string, body: string) =>
    done(commands.trackedPullRequestComment(workspaceId, id, body)),
  /** The files a tracked pull request changes, read in the project's nested clone of it. */
  trackedPullRequestChanges: (workspaceId: string, id: string) =>
    unwrap(commands.trackedPullRequestChanges(workspaceId, id)),
  /** Both sides of one of those files, in the same clone. */
  trackedPullRequestDiff: (
    workspaceId: string,
    id: string,
    commits: Pick<PullRequestChanges, "baseOid" | "headOid">,
    change: Pick<FileChange, "path" | "oldPath">,
  ) =>
    unwrap(
      commands.trackedPullRequestDiff(
        workspaceId,
        id,
        commits.baseOid,
        commits.headOid,
        change.path,
        change.oldPath,
      ),
    ),
  /** The comments on lines of a tracked pull request's diff. */
  trackedPullRequestLineComments: (workspaceId: string, id: string) =>
    unwrap(commands.trackedPullRequestLineComments(workspaceId, id)),
  /** One pull request in full: description, checks with links, reviewers, conversation. */
  pullRequestSummary: (projectId: string, number: number, refresh = false) =>
    unwrap(commands.pullRequestSummary(projectId, number, refresh)),
  /** The files a pull request changes. Fetches its commits first if they are not here. */
  pullRequestChanges: (projectId: string, number: number) =>
    unwrap(commands.pullRequestChanges(projectId, number)),
  /** Both sides of one of those files, between the two commits `pullRequestChanges` named. */
  pullRequestDiff: (
    projectId: string,
    commits: Pick<PullRequestChanges, "baseOid" | "headOid">,
    change: Pick<FileChange, "path" | "oldPath">,
  ) =>
    unwrap(
      commands.pullRequestDiff(
        projectId,
        commits.baseOid,
        commits.headOid,
        change.path,
        change.oldPath,
      ),
    ),
  /** Post a comment on a pull request's conversation. */
  pullRequestComment: (projectId: string, number: number, body: string) =>
    done(commands.pullRequestComment(projectId, number, body)),
  /** Every comment made on lines of a pull request's diff. */
  pullRequestLineComments: (projectId: string, number: number) =>
    unwrap(commands.pullRequestLineComments(projectId, number)),
  /** Post a comment on particular lines of a pull request's diff. */
  pullRequestLineComment: (projectId: string, number: number, place: LinePlace, body: string) =>
    done(commands.pullRequestLineComment(projectId, number, place, body)),
  /** Who in a workspace would be given a note about its pull request's lines, and how. */
  pullRequestNoteHelper: (workspaceId: string, number: number) =>
    unwrap(commands.pullRequestNoteHelper(workspaceId, number)),
  /** Give that agent the note: typed in, resumed with it, or as a new conversation's first message. */
  pullRequestSendNote: (
    workspaceId: string,
    number: number,
    sessionId: string,
    excerpt: Excerpt,
    note: string,
    size: TermSize,
  ) => unwrap(commands.pullRequestSendNote(workspaceId, number, sessionId, excerpt, note, size)),
  /** The note as a composer's first message, for a pull request with no workspace yet. */
  pullRequestNoteText: (projectId: string, number: number, excerpt: Excerpt, note: string) =>
    unwrap(commands.pullRequestNoteText(projectId, number, excerpt, note)),
  /** Merge any pull request of a project, at the head commit the user confirmed. */
  pullRequestMerge: (projectId: string, number: number, headOid: string, method: MergeMethod) =>
    done(commands.pullRequestMerge(projectId, number, headOid, method)),
  /** Close without merging. The branch stays. */
  pullRequestClose: (projectId: string, number: number) =>
    done(commands.pullRequestClose(projectId, number)),
  pullRequestReopen: (projectId: string, number: number) =>
    done(commands.pullRequestReopen(projectId, number)),
  /** Fetch a pull request's branch so the composer can open a workspace on it. */
  pullRequestPrepareBranch: (projectId: string, number: number) =>
    unwrap(commands.pullRequestPrepareBranch(projectId, number)),

  /** A project's tasks: every open one, and with `closed` the most recently closed too. */
  projectTasks: (projectId: string, refresh = false, closed = false) =>
    unwrap(commands.projectTasks(projectId, refresh, closed)),
  /** One task in full: its description and its conversation. */
  taskDetail: (projectId: string, key: string, refresh = false) =>
    unwrap(commands.taskDetail(projectId, key, refresh)),
  /** A task made ready to hand to an agent: the first message, and what to record. */
  taskPrompt: (projectId: string, key: string) => unwrap(commands.taskPrompt(projectId, key)),
  /** Open a new task on the project's source. Public at once. */
  taskCreate: (projectId: string, task: NewTask) => unwrap(commands.taskCreate(projectId, task)),
  /** Post a comment on a task. */
  taskComment: (projectId: string, key: string, body: string) =>
    done(commands.taskComment(projectId, key, body)),
  taskClose: (projectId: string, key: string, reason: CloseReason) =>
    done(commands.taskClose(projectId, key, reason)),
  taskReopen: (projectId: string, key: string) => done(commands.taskReopen(projectId, key)),
  /** Change a task's labels, assignees or title. */
  taskEdit: (projectId: string, key: string, change: TaskEdit) =>
    done(commands.taskEdit(projectId, key, change)),
  /** The labels and people a project's tasks can be given. */
  projectTaskChoices: (projectId: string) => unwrap(commands.projectTaskChoices(projectId)),

  /**
   * Whether a model can write a commit message or a pull request here, and which one would.
   * `harnessId` is the agent the workspace is using, which gets first refusal.
   */
  workflowWriterStatus: () => unwrap(commands.workflowWriterStatus()),
  workflowSaveWriter: (harnessId: string | null) => unwrap(commands.workflowSaveWriter(harnessId)),
  draftStatus: (harnessId: string | null = null) => unwrap(commands.draftStatus(harnessId)),
  /** Have a model write a commit message for what is uncommitted. Sends that diff. */
  draftCommitMessage: (workspaceId: string, harnessId: string | null = null) =>
    unwrap(commands.draftCommitMessage(workspaceId, harnessId)),
  /** Have a model write the pull request. Sends the branch's diff against its base. */
  draftPullRequest: (workspaceId: string, harnessId: string | null = null) =>
    unwrap(commands.draftPullRequest(workspaceId, harnessId)),
  /** Keep an Anthropic API key in the OS credential store. Never read back. */
  draftSaveKey: (key: string) => unwrap(commands.draftSaveKey(key)),
  draftForgetKey: () => unwrap(commands.draftForgetKey()),
  draftSaveSettings: (enabled: boolean, model: string) =>
    unwrap(commands.draftSaveSettings(enabled, model)),
  /** What a model is told when it names a new workspace, and Yardsort's own instructions. */
  draftNameInstructions: () => unwrap(commands.draftNameInstructions()),
  /** Keep your own naming instructions; `null` restores the built-in ones. */
  draftSaveNameInstructions: (text: string | null) =>
    unwrap(commands.draftSaveNameInstructions(text)),
  /**
   * A name for a new workspace. Without `askModel` it is the message's own words and nothing is
   * sent; with it, the drafting model is told the project and the message and names the subject.
   */
  workspaceSuggestName: (
    projectId: string,
    message: string,
    askModel: boolean,
    harnessId: string | null = null,
  ): Promise<SuggestedName> =>
    unwrap(commands.workspaceSuggestName(projectId, message, askModel, harnessId)),

  /**
   * Remote, still under development: this computer on an account at a Yardsort server, with the
   * account's other devices. The webview never sees a credential. See `src-tauri/src/remote.rs`.
   */
  remoteStatus: () => unwrap(commands.remoteStatus()),
  remoteReplaceDaemon: () => unwrap(commands.remoteReplaceDaemon()),
  /** Sign in through the browser: this computer reaches and is reached. Waits for the browser. */
  remoteSignIn: (serverUrl: string, name: string) => unwrap(commands.remoteSignIn(serverUrl, name)),
  remoteCancel: () => unwrap(commands.remoteCancel()),
  remoteSignOut: () => unwrap(commands.remoteSignOut()),
  /** Whether the account's other devices may use this computer. It reaches them either way. */
  remoteShare: (share: boolean) => unwrap(commands.remoteShare(share)),
  /** Of two sign-ins in different accounts, from an earlier version, the one that stays. */
  remoteKeep: (keep: RemoteKeep) => unwrap(commands.remoteKeep(keep)),
  /** The person read that this computer now lets its account's devices in. */
  remoteToldOpened: () => unwrap(commands.remoteToldOpened()),
  /** The devices signed in to the account: this one, then computers, then phones. */
  remoteDevices: () => unwrap(commands.remoteDevices()),
  /** Sign another device out of the account. What runs on it goes on. */
  remoteRemoveDevice: (deviceId: string) => unwrap(commands.remoteRemoveDevice(deviceId)),
  /** Whether a new device waits for an answer here. Turned off, those waiting now are let in. */
  remoteSetAskFirst: (ask: boolean) => unwrap(commands.remoteSetAskFirst(ask)),
  /** Whether it stays reachable with the window closed. Also how the person says they were told. */
  remoteSetStayReachable: (stay: boolean) => unwrap(commands.remoteSetStayReachable(stay)),
  /** The devices let in without asking while the window was closed, each given once. */
  remoteLetInMeanwhile: () => unwrap(commands.remoteLetInMeanwhile()),
  /** A code to type and a QR code, good once for five minutes. */
  remotePair: () => unwrap(commands.remotePair()),
  /**
   * Save everything the server keeps of this computer's account at `path`, as JSON. The path is
   * the one the person chose in the save dialog.
   */
  remoteExport: (path: string) => unwrap(commands.remoteExport(path)),
  /**
   * Delete this computer's account at its server, for every device, once the person signs in
   * again in the browser. Waits for the browser until {@link ipc.remoteCancel}. It is signed out
   * afterwards; nothing on this computer is touched.
   */
  remoteDeleteAccount: () => unwrap(commands.remoteDeleteAccount()),
  /** Devices waiting for an answer, and the ones let in. */
  remoteRequests: () => unwrap(commands.remoteRequests()),
  remoteAnswer: (grantId: string, answer: RemoteAnswer) =>
    unwrap(commands.remoteAnswer(grantId, answer)),
  remoteRevoke: (grantId: string) => unwrap(commands.remoteRevoke(grantId)),
  /** The relay told this host a device asks to be let in, and the server has it waiting. */
  onRemotePairingRequested: (handler: (request: RemoteRequest) => void) =>
    events.remotePairingRequested.listen((event) => handler(event.payload.request)),
  /** A device of this computer's account was let in without asking. */
  onRemoteDeviceLetIn: (handler: (device: RemoteDeviceLetIn) => void) =>
    events.remoteDeviceLetIn.listen((event) => handler(event.payload)),

  /**
   * Sync between this computer and the account's others, a project at a time, while Remote is
   * on. Only the person turns it on, links, stops or removes, here. See
   * `src-tauri/src/remote/sync.rs`.
   */
  projectSyncGet: (projectId: string) => unwrap(commands.projectSyncGet(projectId)),
  /** Its name and remote hint go to the server: what `projectSyncGet`'s preview showed. */
  projectSyncOn: (projectId: string) => unwrap(commands.projectSyncOn(projectId)),
  /** The account's synced projects this one could be linked to; matching remotes first. */
  projectSyncOffers: (projectId: string) => unwrap(commands.projectSyncOffers(projectId)),
  projectSyncLink: (projectId: string, synced: string) =>
    unwrap(commands.projectSyncLink(projectId, synced)),
  projectSyncStop: (projectId: string) => unwrap(commands.projectSyncStop(projectId)),
  /** Remove its records from the server, for every computer. Each keeps its own copy. */
  projectSyncRemove: (projectId: string) => unwrap(commands.projectSyncRemove(projectId)),
  /** The other computers' workspaces of a project that syncs here: shown, never made here. */
  projectSyncWorkspaces: (projectId: string): Promise<SyncedWorkspace[]> =>
    unwrap(commands.projectSyncWorkspaces(projectId)),
  /** Check another computer's workspace out here: its branch, fetched, and a workspace on it. */
  projectSyncCheckOut: (projectId: string, synced: string): Promise<string> =>
    unwrap(commands.projectSyncCheckOut(projectId, synced)),
  /** Sync changed something it shows: a project stopped syncing, or a pass failed or recovered. */
  onSyncChanged: (handler: () => void) => events.syncChanged.listen(() => handler()),

  /**
   * The account's other computers, which this one reaches once it is signed in. What one shows
   * carries no paths. See `src-tauri/src/computers.rs`.
   */
  otherComputers: () => unwrap(commands.otherComputers()),
  otherComputersPair: (code: string) => unwrap(commands.otherComputersPair(code)),
  /** Ask a computer for access once more, when nobody there answered in time. */
  otherComputersAsk: (hostId: string) => unwrap(commands.otherComputersAsk(hostId)),
  otherHost: (hostId: string) => unwrap(commands.otherHost(hostId)),
  /**
   * Starting work on another computer, by that computer's ids: it starts its own agents with its
   * own settings. A start whose answer is lost is not tried again.
   */
  otherHostHarnesses: (hostId: string) => unwrap(commands.otherHostHarnesses(hostId)),
  otherHostStartWorkspace: (hostId: string, request: OtherNewWorkspace) =>
    unwrap(commands.otherHostStartWorkspace(hostId, request)),
  /** The models one of its agents has, asked of the agent there: can take a few seconds. */
  otherHostModels: (hostId: string, harness: string, projectId: string | null) =>
    unwrap(commands.otherHostModels(hostId, harness, projectId)),
  /** The branches a new workspace in one of that computer's projects can start from or open. */
  otherHostBranches: (hostId: string, projectId: string) =>
    unwrap(commands.otherHostBranches(hostId, projectId)),
  /**
   * Have that computer clone the repository of one of this computer's projects into its own
   * projects folder, with its own Git sign-in, and add it there. Only the address goes over.
   */
  otherHostClone: (hostId: string, projectId: string) =>
    unwrap(commands.otherHostClone(hostId, projectId)),
  /** That computer's shell in one of its workspaces. */
  otherHostStartShell: (hostId: string, workspaceId: string) =>
    unwrap(commands.otherHostStartShell(hostId, workspaceId)),
  otherHostRenameWorkspace: (hostId: string, workspaceId: string, name: string) =>
    done(commands.otherHostRenameWorkspace(hostId, workspaceId, name)),
  /**
   * Archive a workspace there, or with `remove` delete it; both keep its branch. Rejects with
   * `remote_uncommitted` unless `force` when it has uncommitted work there.
   */
  otherHostRemoveWorkspace: (
    hostId: string,
    workspaceId: string,
    remove: boolean,
    force: boolean,
  ) => done(commands.otherHostRemoveWorkspace(hostId, workspaceId, remove, force)),
  /**
   * Reading a workspace on another computer: what changed in it, a folder of its file tree, both
   * sides of a change, and a file as it is on its disk. Each is read from that computer when
   * asked, by a path inside the workspace, and nothing is kept here.
   */
  otherHostChanges: (hostId: string, workspaceId: string) =>
    unwrap(commands.otherHostChanges(hostId, workspaceId)),
  otherHostFiles: (hostId: string, workspaceId: string, dir: string) =>
    unwrap(commands.otherHostFiles(hostId, workspaceId, dir)),
  otherHostDiff: (
    hostId: string,
    workspaceId: string,
    path: string,
    oldPath: string | null,
    scope: Scope,
  ) => unwrap(commands.otherHostDiff(hostId, workspaceId, path, oldPath, scope)),
  otherHostFile: (hostId: string, workspaceId: string, path: string) =>
    unwrap(commands.otherHostFile(hostId, workspaceId, path)),
  /**
   * Sending on from a workspace on another computer. That computer commits with its own Git
   * identity, pushes with its own credentials and asks the forge with its own sign-in. Each is
   * for one press by the person, and is never tried again by itself.
   */
  otherHostPublishState: (hostId: string, workspaceId: string, forge: boolean) =>
    unwrap(commands.otherHostPublishState(hostId, workspaceId, forge)),
  otherHostCommit: (hostId: string, workspaceId: string, message: string) =>
    unwrap(commands.otherHostCommit(hostId, workspaceId, message)),
  otherHostPush: (hostId: string, workspaceId: string) =>
    unwrap(commands.otherHostPush(hostId, workspaceId)),
  otherHostOpenPullRequest: (
    hostId: string,
    workspaceId: string,
    title: string,
    body: string,
    draft: boolean,
  ) => unwrap(commands.otherHostOpenPullRequest(hostId, workspaceId, title, body, draft)),
  otherHostMergePullRequest: (
    hostId: string,
    workspaceId: string,
    number: number,
    headOid: string,
    method: OtherMergeMethod,
  ) => done(commands.otherHostMergePullRequest(hostId, workspaceId, number, headOid, method)),
  /** Which repository one of this computer's projects is, to offer the same one elsewhere. */
  projectRepository: (projectId: string) => unwrap(commands.projectRepository(projectId)),
  /** Where a repository another device has this computer clone goes. */
  remoteProjectsDir: () => unwrap(commands.remoteProjectsDir()),
  remoteSetProjectsDir: (dir: string | null) => unwrap(commands.remoteSetProjectsDir(dir)),
  /**
   * The host dashboard: a web page this computer serves to itself, on 127.0.0.1, for looking
   * after it from a browser. Off until turned on. See `src-tauri/src/dashboard.rs`.
   */
  dashboardStatus: () => unwrap(commands.dashboardStatus()),
  dashboardSetEnabled: (enabled: boolean) => unwrap(commands.dashboardSetEnabled(enabled)),
  /** Open it in this computer's browser, signed in. */
  dashboardOpen: () => done(commands.dashboardOpen()),
  /** A link that signs one browser in, once, for a short while. */
  dashboardSignInLink: () => unwrap(commands.dashboardSignInLink()),
  dashboardSignEveryoneOut: () => unwrap(commands.dashboardSignEveryoneOut()),
  /** A device through Remote renamed, archived or deleted a workspace here, or cloned a project. */
  onRemoteChangedProjects: (handler: () => void) =>
    events.remoteChangedProjects.listen(() => handler()),
  otherHostStartSession: (
    hostId: string,
    workspaceId: string,
    harness: string | null,
    prompt: string | null,
  ) => unwrap(commands.otherHostStartSession(hostId, workspaceId, harness, prompt)),
  otherHostResume: (hostId: string, sessionId: string, prompt: string | null) =>
    unwrap(commands.otherHostResume(hostId, sessionId, prompt)),
  /**
   * Watch a terminal on another computer. Its bytes and what else it shows come in order on one
   * channel, told apart by their first byte (`src-tauri/src/remote_terminal.rs`). Resolves to the
   * number the other calls take, until `remoteTerminalClose`.
   */
  remoteTerminalOpen(
    hostId: string,
    terminalId: string,
    onOutput: (bytes: Uint8Array) => void,
    onSeen: (seen: RemoteTerminalSeen) => void,
  ): Promise<number> {
    const channel = new Channel<ArrayBuffer>();
    const text = new TextDecoder();
    channel.onmessage = (buffer) => {
      const message = new Uint8Array(buffer);
      if (message[0] === 0) onOutput(message.subarray(1));
      else onSeen(JSON.parse(text.decode(message.subarray(1))) as RemoteTerminalSeen);
    };
    return unwrap(
      commands.remoteTerminalOpen(hostId, terminalId, channel as unknown as Channel<number[]>),
    );
  },
  /** Stop watching; control, if held, goes back to that computer. */
  remoteTerminalClose: (id: number) => done(commands.remoteTerminalClose(id)),
  /** Ask for control; the answer comes as `held` or `notHeld` on its channel. */
  remoteTerminalTakeControl: (id: number) => done(commands.remoteTerminalTakeControl(id)),
  /** Type: takes control there when this computer has not got it. */
  remoteTerminalWrite: (id: number, data: string) => done(commands.remoteTerminalWrite(id, data)),
  /** Fit it to the view, while control is held. */
  remoteTerminalResize: (id: number, size: TermSize) =>
    done(commands.remoteTerminalResize(id, size)),
  /** The list, a host's link or what one shows changed. */
  onOtherComputersChanged: (handler: () => void) =>
    events.otherComputersChanged.listen(() => handler()),

  /** Assist: whether a TypeSafe key is in force and which features are on. */
  assistStatus: () => unwrap(commands.assistStatus()),
  /** Check a key with TypeSafe, then keep it in the OS credential store. Never read back. */
  assistSaveKey: (key: string) => unwrap(commands.assistSaveKey(key)),
  assistForgetKey: () => unwrap(commands.assistForgetKey()),
  /** Ask TypeSafe whether the key in force still works. */
  assistTestKey: () => done(commands.assistTestKey()),
  assistSaveSettings: (
    reviewChanges: boolean,
    suggestInComposer: boolean,
    sendProvenance: boolean,
    checkMemory: boolean,
    thresholds: ThresholdsDto,
  ) =>
    unwrap(
      commands.assistSaveSettings(
        reviewChanges,
        suggestInComposer,
        sendProvenance,
        checkMemory,
        thresholds,
      ),
    ),
  /** A project's memory: its entries with their history, and whether its agents are given it. */
  memoryGet: (projectId: string) => unwrap(commands.memoryGet(projectId)),
  /** The user writes an entry; it is approved as written. */
  memoryWrite: (projectId: string, text: string) => unwrap(commands.memoryWrite(projectId, text)),
  memoryEdit: (id: string, text: string) => unwrap(commands.memoryEdit(id, text)),
  memoryDecide: (id: string, decision: MemoryDecision) =>
    unwrap(commands.memoryDecide(id, decision)),
  /** Settle a synced note two hosts changed at once: keep one of the texts, or write a third. */
  memorySettle: (id: string, how: MemorySettle) => unwrap(commands.memorySettle(id, how)),
  /** Whether a project's approved entries go into its agents' first messages. */
  memoryShare: (projectId: string, shared: boolean) =>
    unwrap(commands.memoryShare(projectId, shared)),
  /** Let a project's agents read each other's conversations with `ys workspace context`, or not. */
  conversationsShare: (projectId: string, shared: boolean) =>
    unwrap(commands.conversationsShare(projectId, shared)),
  /**
   * The note an agent started in this workspace now would be given about its other
   * conversations, and the digest it would read — `except` the conversation it is, for one
   * already running. `null` when the project does not share them or none has said anything.
   */
  conversationContext: (workspaceId: string, except: string | null) =>
    unwrap(commands.conversationContext(workspaceId, except)),
  /** How many proposals wait, per project that has any. */
  memoryWaiting: () => unwrap(commands.memoryWaiting()),
  /** Jev's word on each waiting proposal: repeats or contradicts an approved entry. */
  memoryCheck: (projectId: string) => unwrap(commands.memoryCheck(projectId)),
  /** A project's attempts with their outcome and its evidence, brought up to date first. */
  outcomesGet: (projectId: string) => unwrap(commands.outcomesGet(projectId)),
  /** The user's word on an attempt — kept, partly, discarded — or null to take it back. */
  outcomeLabel: (id: string, label: string | null) => unwrap(commands.outcomeLabel(id, label)),
  /** Per-agent history across every project, from outcomes only. */
  outcomesAgents: () => unwrap(commands.outcomesAgents()),
  /** Judge a workspace.s changed files against its task. Sends those diffs to TypeSafe. */
  assistReview: (workspaceId: string) => unwrap(commands.assistReview(workspaceId)),
  /** A harness and an effort for a message being typed; empty fields mean "nothing to offer". */
  assistSuggest: (message: string) => unwrap(commands.assistSuggest(message)),

  // --- the Floor Manager -------------------------------------------------------------------

  /** The Floor Manager the daemon holds, running or the last to end, and where it lives. */
  coordinatorStatus: () => unwrap(commands.coordinatorStatus()),
  /** Start it with this harness, or get the one already running. */
  coordinatorStart: (harness: string, size: TermSize) =>
    unwrap(commands.coordinatorStart(harness, size)),
  /** End the running one. Its last screen stays until it is started again. */
  coordinatorStop: () => unwrap(commands.coordinatorStop()),
  /** Commands a Floor Manager's `ys` is waiting for this window to allow. */
  coordinatorConfirmations: () => unwrap(commands.coordinatorConfirmations()),
  /** Record the user's yes or no. Resolves to whether a request was waiting. */
  coordinatorAnswer: (id: string, allow: boolean) => unwrap(commands.coordinatorAnswer(id, allow)),

  ptySpawn: (request: SpawnRequest) => unwrap(commands.ptySpawn(request)),
  ptyList: () => unwrap(commands.ptyList()),
  ptyWrite: (id: SessionId, data: string) => done(commands.ptyWrite(id, data)),
  ptyResize: (id: SessionId, size: TermSize) => done(commands.ptyResize(id, size)),
  ptyKill: (id: SessionId) => done(commands.ptyKill(id)),
  ptyClose: (id: SessionId) => done(commands.ptyClose(id)),
  ptyDetach: (id: SessionId, attachment: number) => done(commands.ptyDetach(id, attachment)),

  /**
   * Stream a session's output: one snapshot that repaints the terminal, then live bytes.
   * Resolves to the attachment id to pass to `ptyDetach`.
   *
   * The core sends raw bytes, which arrive as an `ArrayBuffer`; the generated binding believes
   * they are `number[]` (see `RawBytes` in `terminal.rs`), hence the one cast below.
   */
  ptyAttach(id: SessionId, onOutput: (bytes: Uint8Array) => void): Promise<number> {
    const channel = new Channel<ArrayBuffer>();
    channel.onmessage = (buffer) => onOutput(new Uint8Array(buffer));
    return unwrap(commands.ptyAttach(id, channel as unknown as Channel<number[]>));
  },

  // --- workflows ----------------------------------------------------------------------------

  /** Every workflow, built in and the user's, with how many runs of each are going now. */
  workflowList: () => unwrap(commands.workflowList()),
  /** Check a file's text as it is written: problems for the editor, the workflow for the chart. */
  workflowCheck: (text: string): Promise<WorkflowCheck> => commands.workflowCheck(text),
  /** Save a file: `path` is the user's file being edited, `null` for a new one. Its id back. */
  workflowSave: (path: string | null, text: string) => unwrap(commands.workflowSave(path, text)),
  /** Copy into the user's folder; with no `asId`, a built-in's copy replaces it. The copy's id. */
  workflowCopy: (id: string, asId: string | null = null) => unwrap(commands.workflowCopy(id, asId)),
  /** Delete one of the user's files. Ask first. */
  workflowRemove: (path: string) => done(commands.workflowRemove(path)),
  workflowRuns: (workflowId: string | null, limit = 50) =>
    unwrap(commands.workflowRuns(workflowId, limit)),
  workflowRunSteps: (runId: string) => unwrap(commands.workflowRunSteps(runId)),
  /** What a run would find: the pull request, and whether it needs one. */
  workflowPreview: (workflowId: string, workspaceId: string, trackedId: string | null = null) =>
    unwrap(commands.workflowPreview(workflowId, workspaceId, trackedId)),
  /** What a run would find in a workspace made for it, in a project: no forge is asked. */
  workflowPreviewNew: (workflowId: string, projectId: string) =>
    unwrap(commands.workflowPreviewNew(workflowId, projectId)),
  /**
   * Start a run from a project: a workspace is made for it — a new branch from `baseBranch`, or
   * the default branch, called `name`, or after the workflow — once everything else has been
   * checked. The run's id and the workspace back.
   */
  workflowStartNew: (
    workflowId: string,
    projectId: string,
    inputs: Record<string, string>,
    baseBranch: string | null = null,
    name: string | null = null,
  ) => unwrap(commands.workflowStartNew(workflowId, projectId, baseBranch, name, inputs)),
  /** Start a run; its id back. Rejects with what is wrong, as `ys workflow run` does. */
  /** `trackedId`: run it on a pull request the workspace tracks in another repository. */
  workflowStart: (
    workflowId: string,
    workspaceId: string,
    inputs: Record<string, string>,
    trackedId: string | null = null,
  ) => unwrap(commands.workflowStart(workflowId, workspaceId, inputs, trackedId)),
  workflowCancel: (runId: string) => unwrap(commands.workflowCancel(runId)),
  /** Take a failed run up again from the step that failed. Finished steps are kept. */
  workflowContinue: (runId: string) => unwrap(commands.workflowContinue(runId)),
  workflowDecide: (
    runId: string,
    stepId: string,
    decision: ApprovalDecision,
    feedback: string | null,
  ) => unwrap(commands.workflowDecide(runId, stepId, decision, feedback)),
  /** Answer a clarifying step. The same session receives it on the next tick. */
  workflowAnswer: (runId: string, stepId: string, text: string) =>
    unwrap(commands.workflowAnswer(runId, stepId, text)),
  /** Runs waiting on the person, across every workflow. */
  workflowWaits: () => unwrap(commands.workflowOpenWaits()),
  /** Issue a new approval code and tell the person. Listing a run does not do this. */
  workflowShowApprovalCode: (runId: string, stepId: string) =>
    unwrap(commands.workflowShowApprovalCode(runId, stepId)),
  /** A model writes a workflow from a description, through Drafting; checked, never saved.
   *  With `current`, the description is a change to that text, and the id is kept. */
  workflowDescribe: (description: string, current: string | null = null): Promise<Described> =>
    unwrap(commands.workflowDescribe(description, current)),
  /** A run was queued, moved on, finished or cancelled. */
  onWorkflowRunsChanged: (handler: () => void) =>
    events.workflowRunsChanged.listen(() => handler()),

  // --- smoke tests ---------------------------------------------------------------------
  /** A workspace's smoke tests: every file in its worktree's `.yardsort/tests`. */
  testList: (workspaceId: string) => unwrap(commands.testList(workspaceId)),
  /** A project's smoke tests as its own checkout has them, for a workspace not made yet. */
  testListInProject: (projectId: string) => unwrap(commands.testListInProject(projectId)),
  /** Every test in every workspace on show, with where it lives and how it last ran. */
  testCatalog: (): Promise<TestListing[]> =>
    unwrap(commands.testCatalog()) as Promise<TestListing[]>,
  /** A model writes a smoke test from a description, through Drafting; checked, never saved. */
  testDescribe: (description: string): Promise<TestDescribed> =>
    unwrap(commands.testDescribe(description)) as Promise<TestDescribed>,
  /** Save a described test into a workspace's `.yardsort/tests`; returns the file's path. */
  testSave: (workspaceId: string, text: string): Promise<string> =>
    unwrap(commands.testSave(workspaceId, text)) as Promise<string>,
  /** Runs, newest first: of one workspace, or of all. */
  testRuns: (workspaceId: string | null, limit = 100): Promise<TestRun[]> =>
    unwrap(commands.testRuns(workspaceId, limit)) as Promise<TestRun[]>,
  /** Every run not ended yet, so a waiting or running one is never crowded out of the list. */
  testActiveRuns: (): Promise<TestRun[]> => unwrap(commands.testActiveRuns()) as Promise<TestRun[]>,
  /** Particular runs by id, skipping any that are gone: for the window's open run tabs. */
  testRunsById: (ids: string[]): Promise<TestRun[]> =>
    unwrap(commands.testRunsById(ids)) as Promise<TestRun[]>,
  testRunSteps: (runId: string): Promise<TestStepRun[]> =>
    unwrap(commands.testRunSteps(runId)) as Promise<TestStepRun[]>,
  /**
   * Start a run from the Run dialog, which showed the steps: pressing Run approves the file the
   * dialog showed. `contentHash` is that file's hash (from `testReview`); if the file changed
   * since, the run waits for the approval card instead of running unseen.
   */
  testRunStart: (
    testId: string,
    workspaceId: string,
    inputs: Record<string, string>,
    contentHash: string,
  ) => unwrap(commands.testRunStart(testId, workspaceId, inputs, contentHash)),
  /** A test as the Run dialog shows it: steps in words, environment names, what changed. */
  testReview: (workspaceId: string, testId: string) =>
    unwrap(commands.testReview(workspaceId, testId)),
  /** A waiting run's file the same way, as it was when the run was asked for. */
  testRunReview: (runId: string) => unwrap(commands.testRunReview(runId)),
  /** The user saw the file and lets it run. False when the run was not waiting. */
  testRunApprove: (runId: string) => unwrap(commands.testRunApprove(runId)),
  /** The user chose not to run the file. */
  testRunRefuse: (runId: string) => unwrap(commands.testRunRefuse(runId)),
  /** Stop a run: at once when it has not started, after its teardown when it is running. */
  testRunCancel: (runId: string) => unwrap(commands.testRunCancel(runId)),
  /** Pass or fail a `manual` step the run waits on. */
  testStepAnswer: (runId: string, stepId: string, passed: boolean, note: string | null) =>
    unwrap(commands.testStepAnswer(runId, stepId, passed, note)),
  /** A piece of a step's `stdout` or `stderr` from `from`; the tab tails with this. */
  testStepOutput: (
    runId: string,
    stepId: string,
    stream: "stdout" | "stderr",
    from: number,
  ): Promise<OutputChunk> =>
    unwrap(commands.testStepOutput(runId, stepId, stream, from)) as Promise<OutputChunk>,
  /** Type the run's result into an agent's terminal, now or once it is quiet. */
  testRunSend: (runId: string, sessionId: string) => unwrap(commands.testRunSend(runId, sessionId)),
  testEnvGet: (projectId: string) => unwrap(commands.testEnvGet(projectId)),
  testEnvSave: (projectId: string, entries: TestEnvEntry[]) =>
    done(commands.testEnvSave(projectId, entries)),
  testSettingsGet: (projectId: string) => unwrap(commands.testSettingsGet(projectId)),
  testSettingsSave: (projectId: string, settings: TestSettings) =>
    done(commands.testSettingsSave(projectId, settings)),
  /** A run was queued, approved, moved on, finished or cancelled, or a step changed. */
  onTestRunsChanged: (handler: () => void) => events.testRunsChanged.listen(() => handler()),
  /** A step's output file grew. */
  onTestRunOutput: (handler: (runId: string, stepId: string) => void) =>
    events.testRunOutput.listen((event) => handler(event.payload.runId, event.payload.stepId)),
  /** A result sent to an agent went in, or never will. */
  onTestResultSent: (handler: (sent: TestResultSent) => void) =>
    events.testResultSent.listen((event) => handler(event.payload)),

  // --- schedules -----------------------------------------------------------------------
  /** Every schedule of every project, by name, each with the newest line of its history. */
  scheduleList: (): Promise<Schedule[]> => unwrap(commands.scheduleList()) as Promise<Schedule[]>,
  /** A schedule's history, newest first: every time it came due and what became of it. */
  scheduleRuns: (scheduleId: string, limit = 50): Promise<ScheduleRun[]> =>
    unwrap(commands.scheduleRuns(scheduleId, limit)) as Promise<ScheduleRun[]>,
  /** The runs schedules started, for a run list to mark. */
  scheduleStartedRuns: () => unwrap(commands.scheduleStartedRuns()),
  /** What a spec comes to as it is filled in: what is wrong, how it reads, its next times. */
  schedulePreview: (spec: ScheduleSpec): Promise<SchedulePreview> =>
    unwrap(commands.schedulePreview(spec)) as Promise<SchedulePreview>,
  /** Add a schedule, or change the one `draft.id` names. Rejects with what is wrong with it. */
  scheduleSave: (draft: ScheduleDraft): Promise<Schedule> =>
    unwrap(commands.scheduleSave(draft)) as Promise<Schedule>,
  /** Switch a schedule on, from now, or off. */
  scheduleSetEnabled: (scheduleId: string, enabled: boolean): Promise<Schedule> =>
    unwrap(commands.scheduleSetEnabled(scheduleId, enabled)) as Promise<Schedule>,
  /** Remove a schedule and its history. The runs it started stay. */
  scheduleRemove: (scheduleId: string) => done(commands.scheduleRemove(scheduleId)),
  /** Start a schedule's run now, leaving its next time where it is. */
  scheduleRunNow: (scheduleId: string): Promise<ScheduleRun> =>
    unwrap(commands.scheduleRunNow(scheduleId)) as Promise<ScheduleRun>,
  /** A schedule was added, changed, switched, removed or fired, or a run it started ended. */
  onSchedulesChanged: (handler: () => void) => events.schedulesChanged.listen(() => handler()),

  // --- triggers ------------------------------------------------------------------------
  /** Every trigger of every project, by name, each with the newest decided line of its history. */
  triggerList: (): Promise<TriggerItem[]> =>
    unwrap(commands.triggerList()) as Promise<TriggerItem[]>,
  /** A trigger's history, newest first: every fire and what became of it. */
  triggerFires: (triggerId: string, limit = 50): Promise<TriggerFire[]> =>
    unwrap(commands.triggerFires(triggerId, limit)) as Promise<TriggerFire[]>,
  /** The runs triggers started, for a run list to mark. */
  triggerStartedRuns: () => unwrap(commands.triggerStartedRuns()),
  /** The ready-made triggers, with the one question each asks. */
  triggerPresets: (): Promise<TriggerPreset[]> => commands.triggerPresets(),
  /** Add a trigger, or change the one `draft.id` names. Rejects with what is wrong with it. */
  triggerSave: (draft: TriggerDraft): Promise<SavedTrigger> =>
    unwrap(commands.triggerSave(draft)) as Promise<SavedTrigger>,
  /** Tell these running agents about `ys workspace done`, each once it is quiet. */
  triggerTellAgents: (sessionIds: string[]) => unwrap(commands.triggerTellAgents(sessionIds)),
  /** Switch a trigger on, from now, or off. */
  triggerSetEnabled: (triggerId: string, enabled: boolean): Promise<TriggerItem> =>
    unwrap(commands.triggerSetEnabled(triggerId, enabled)) as Promise<TriggerItem>,
  /** Lift a trigger's cap, so it starts runs again. */
  triggerReset: (triggerId: string): Promise<TriggerItem> =>
    unwrap(commands.triggerReset(triggerId)) as Promise<TriggerItem>,
  /** Remove a trigger and its history. The runs it started stay. */
  triggerRemove: (triggerId: string) => done(commands.triggerRemove(triggerId)),
  /** Remove several triggers and their histories, all or none; how many were there. */
  triggerRemoveMany: (triggerIds: string[]) => unwrap(commands.triggerRemoveMany(triggerIds)),
  /** A trigger was added, changed, switched or removed, gathered an event or fired, or a run it
   *  started ended. */
  onTriggersChanged: (handler: () => void) => events.triggersChanged.listen(() => handler()),

  // --- notifications -------------------------------------------------------------------
  /** What needs an answer, what finished and was not seen, and the newest of what left. */
  notificationList: (): Promise<NotificationItem[]> =>
    unwrap(commands.notificationList()) as Promise<NotificationItem[]>,
  /** These finished rows of this computer's list were looked at. */
  notificationSeen: (ids: string[]) => unwrap(commands.notificationSeen(ids)),
  /** These finished rows of another computer's list were looked at here: it is said there. */
  notificationSeenThere: (hostId: string, ids: string[]) =>
    unwrap(commands.notificationSeenThere(hostId, ids)),
  /** This terminal is in front of its person: what its agent finished is seen. */
  notificationSeenTerminal: (terminalId: string) =>
    unwrap(commands.notificationSeenTerminal(terminalId)),
  /** Everything finished is seen, here and on each other computer that can be told so now. */
  notificationSeenAll: () => unwrap(commands.notificationSeenAll()),
  /** The list changed: a row was added, answered or seen. */
  onNotificationsChanged: (handler: () => void) =>
    events.notificationsChanged.listen(() => handler()),

  onHostEvent: (handler: (event: HostEvent) => void) =>
    events.ptyHostEvent.listen((event) => handler(event.payload)),
  /** A workflow, a device or `ys` started a session the window did not ask for: give it a tab. */
  onSessionStarted: (handler: (workspaceId: string) => void) =>
    events.sessionStarted.listen((event) => handler(event.payload.workspaceId)),

  /** Where this app's terminals actually live: the daemon, or this process. */
  daemonStatus: () => unwrap(commands.daemonStatus()),
  /**
   * Closing the window asks the core first, which answers with this when agents are still
   * working. The ids are PTY sessions, matching the terminal tabs. `staysReachable` when the
   * account's other devices go on reaching this computer.
   */
  onQuitRequested: (handler: (asked: QuitRequested) => void) =>
    events.quitRequested.listen(({ payload }) => handler(payload)),
  /**
   * Quit for real. `stopAgents` cancels the runs under way and stops everything the daemon runs;
   * otherwise it all carries on.
   */
  appQuit: (stopAgents: boolean) => done(commands.appQuit(stopAgents)),
  /** The user changed their mind, so the next close should ask again. */
  quitCancelled: () => done(commands.quitCancelled()),
};
