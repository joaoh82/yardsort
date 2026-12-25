import { useEffect } from "react";
import { Group, Panel, Separator, useDefaultLayout, usePanelRef } from "react-resizable-panels";
import { ChangesPanel } from "@/features/changes/ChangesPanel";
import { JoinedDevices } from "@/features/remote/JoinedDevices";
import { RunsWhenClosed } from "./RunsWhenClosed";
import { RemoteChangesPanel } from "@/features/remote/RemoteChangesPanel";
import { FloorManagerConfirmations } from "@/features/coordinator/Confirmations";
import { FloorManagerPanel } from "@/features/coordinator/FloorManager";
import { CommandPalette } from "@/features/keyboard/CommandPalette";
import { StartFromLinkDialog } from "@/features/sidebar/StartFromLinkDialog";
import { useAppShortcuts } from "@/features/keyboard/useAppShortcuts";
import { WelcomeTour } from "@/features/onboarding/WelcomeTour";
import { usePreferencesStore } from "@/stores/preferences";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { UpdateDialog } from "@/features/updates/UpdateDialog";
import { useUpdateChecks } from "@/features/updates/useUpdateChecks";
import { Sidebar } from "@/features/sidebar/Sidebar";
import { QuitDialog } from "@/features/shell/QuitDialog";
import { WorkspacePanel } from "@/features/workspace/WorkspacePanel";
import { hasCore } from "@/lib/ipc";
import { useAppStore } from "@/stores/app";
import { useCoordinatorStore } from "@/stores/coordinator";
import { useHarnessStore } from "@/stores/harnesses";
import { useLayoutStore, type SidePanel } from "@/stores/layout";
import { useProjectsStore } from "@/stores/projects";
import { listenForQuitRequests } from "@/stores/quit";
import { listenForPairingRequests } from "@/stores/remote";
import { listenForOtherComputers, useOtherComputersStore } from "@/stores/otherComputers";
import { listenForTestRuns } from "@/stores/smokeTests";
import { listenForSchedules } from "@/stores/schedules";
import { listenForNotifications } from "@/stores/notifications";
import { listenForTriggers } from "@/stores/triggers";
import { listenForWorkflowRuns } from "@/stores/workflows";
import { useUpdatesStore } from "@/stores/updates";
import { StatusBar } from "./StatusBar";

const separatorClass =
  "w-px bg-line outline-none transition-colors hover:bg-accent focus-visible:bg-accent data-[separator=active]:bg-accent";

/** The three-panel frame: projects · work · files & changes. */
export function AppShell() {
  const leftRef = usePanelRef();
  const rightRef = usePanelRef();
  const collapsed = useLayoutStore((s) => s.collapsed);
  useAppShortcuts();
  const paletteOpen = useLayoutStore((s) => s.paletteOpen);
  const linkOpen = useProjectsStore((s) => s.linkOpen);
  const setCollapsed = useLayoutStore((s) => s.setCollapsed);
  const settingsOpen = useLayoutStore((s) => s.settingsOpen);
  const updateOpen = useUpdatesStore((s) => s.open);
  const floorOpen = useCoordinatorStore((s) => s.open);
  useUpdateChecks();
  const setSettingsOpen = useLayoutStore((s) => s.setSettingsOpen);
  const remote = useProjectsStore((s) => s.remote);
  const composingOn = useProjectsStore((s) => s.composingThere?.hostId ?? null);

  const { defaultLayout, onLayoutChanged } = useDefaultLayout({
    id: "yardsort.shell",
    storage: localStorage,
  });

  // Drive the panels from the store…
  useEffect(() => {
    for (const [side, ref] of [
      ["left", leftRef],
      ["right", rightRef],
    ] as const) {
      const panel = ref.current;
      if (!panel || panel.isCollapsed() === collapsed[side]) continue;
      if (collapsed[side]) panel.collapse();
      else panel.expand();
    }
  }, [collapsed, leftRef, rightRef]);

  // …and keep the store honest when the user collapses one by dragging.
  const syncFromPanel = (side: SidePanel) => () => {
    const panel = (side === "left" ? leftRef : rightRef).current;
    if (panel) setCollapsed(side, panel.isCollapsed());
  };

  useEffect(() => {
    void useAppStore.getState().load().catch(console.error);
    void usePreferencesStore.getState().load();
    if (hasCore()) void useHarnessStore.getState().load();
    // Whether a Floor Manager is running already, for the status bar to say.
    void useCoordinatorStore.getState().refresh();
    const listening = listenForQuitRequests();
    const runs = listenForWorkflowRuns();
    const testRuns = listenForTestRuns();
    const schedules = listenForSchedules();
    const triggers = listenForTriggers();
    const notifications = listenForNotifications();
    const pairing = listenForPairingRequests();
    const others = listenForOtherComputers();
    return () => {
      void listening.then((stop) => stop());
      void runs.then((stop) => stop());
      void testRuns.then((stop) => stop());
      void schedules.then((stop) => stop());
      void triggers.then((stop) => stop());
      void notifications.then((stop) => stop());
      void pairing.then((stop) => stop());
      void others.then((stop) => stop());
    };
  }, []);

  return (
    <div className="flex h-full flex-col">
      <Group
        orientation="horizontal"
        className="min-h-0 flex-1"
        defaultLayout={defaultLayout}
        onLayoutChanged={onLayoutChanged}
      >
        <Panel
          id="left"
          panelRef={leftRef}
          defaultSize={280}
          minSize={200}
          maxSize={480}
          collapsible
          collapsedSize={0}
          onResize={syncFromPanel("left")}
        >
          <div data-navigation="Projects" tabIndex={-1} className="h-full">
            <Sidebar />
          </div>
        </Panel>
        <Separator className={separatorClass} />
        <Panel id="center" minSize={360}>
          <div data-navigation="Workspace" tabIndex={-1} className="h-full">
            <WorkspacePanel />
          </div>
        </Panel>
        <Separator className={separatorClass} />
        <Panel
          id="right"
          panelRef={rightRef}
          defaultSize={368}
          minSize={240}
          maxSize={720}
          collapsible
          collapsedSize={0}
          onResize={syncFromPanel("right")}
        >
          <div data-navigation="Changes" tabIndex={-1} className="h-full">
            {remote ? (
              <RemoteChangesPanel
                key={`${remote.hostId}/${remote.workspaceId}`}
                hostId={remote.hostId}
                workspaceId={remote.workspaceId}
              />
            ) : composingOn ? (
              <ComposingThere hostId={composingOn} />
            ) : (
              <ChangesPanel />
            )}
          </div>
        </Panel>
      </Group>
      <StatusBar />
      {settingsOpen && <SettingsDialog onClose={() => setSettingsOpen(false)} />}
      {updateOpen && <UpdateDialog />}
      {paletteOpen && <CommandPalette />}
      {linkOpen && (
        <StartFromLinkDialog onClose={() => useProjectsStore.getState().openLink(false)} />
      )}
      {floorOpen && <FloorManagerPanel />}
      <FloorManagerConfirmations />
      <JoinedDevices />
      <RunsWhenClosed />
      <WelcomeTour />
      <QuitDialog />
    </div>
  );
}

/**
 * In place of Changes while a workspace is being composed on another computer: there is nothing
 * to show of it yet, and this computer's own selection is not what is in view.
 */
function ComposingThere({ hostId }: { hostId: string }) {
  const name = useOtherComputersStore(
    (s) => s.views[hostId]?.name || s.status?.hosts.find((h) => h.hostId === hostId)?.name,
  );
  return (
    <aside aria-label="Changes" className="h-full bg-surface p-4">
      <p className="text-ink-muted">
        The new workspace&rsquo;s changes and files will be on {name ?? "that computer"}.
      </p>
      <p className="mt-2 text-detail text-ink-faint">They are read from it once it is open.</p>
    </aside>
  );
}
