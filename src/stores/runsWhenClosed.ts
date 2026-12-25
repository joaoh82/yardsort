import { create } from "zustand";
import { ipc, type SettingsInfo } from "@/lib/ipc";

interface RunsWhenClosedState {
  /** The person is still to be told that schedules and triggers fire with Yardsort closed. */
  untold: boolean;
  look: () => Promise<void>;
  /** Saved the same way from the notice and from Settings, so that neither goes on saying otherwise. */
  save: (on: boolean) => Promise<SettingsInfo>;
}

export const useRunsWhenClosedStore = create<RunsWhenClosedState>((set) => ({
  untold: false,

  async look() {
    set({ untold: (await ipc.settingsGet()).runsWhenClosedUntold });
  },

  async save(on) {
    const settings = await ipc.settingsSaveRunsWhenClosed(on);
    set({ untold: settings.runsWhenClosedUntold });
    return settings;
  },
}));
