import { useEffect, useState } from "react";
import { errorMessage, ipc, type FloorManagerLevel, type SettingsInfo } from "@/lib/ipc";
import { YsCommand } from "@/features/ys/YsCommand";
import { useAppStore } from "@/stores/app";
import { usePreflightStore } from "@/stores/preflight";
import { useRunsWhenClosedStore } from "@/stores/runsWhenClosed";
import { useUpdatesStore } from "@/stores/updates";
import { ActivitySettings } from "./ActivitySettings";
import { TerminalMemory } from "./TerminalMemory";
import { buttonClass, Field, inputClass, primaryButtonClass, Switch } from "./fields";

/** The running version, and a way to look for a newer one right now. */
function UpdateNow() {
  const version = useAppStore((s) => s.info?.version);
  const status = useUpdatesStore((s) => s.status);
  const checking = useUpdatesStore((s) => s.checking);
  const error = useUpdatesStore((s) => s.error);
  const { check, show } = useUpdatesStore.getState();

  return (
    <div className="flex flex-wrap items-center gap-3 rounded border border-line px-3 py-2">
      <span className="font-mono text-detail text-ink-muted">Yardsort {version ?? "…"}</span>
      <button
        type="button"
        disabled={checking}
        onClick={() => void check({ manual: true })}
        className={buttonClass}
      >
        {checking ? "Checking…" : "Check now"}
      </button>
      {error ? (
        <span role="alert" className="text-red-400 select-text">
          {error}
        </span>
      ) : status?.available ? (
        <button type="button" onClick={() => show(true)} className="text-accent hover:underline">
          Version {status.available.version} is available →
        </button>
      ) : (
        status && <span className="text-ink-faint">You have the latest version.</span>
      )}
    </div>
  );
}

const PERMISSIONS: { level: FloorManagerLevel; label: string; hint: string }[] = [
  {
    level: "read-only",
    label: "Read only",
    hint: "It can look. ys refuses every command that starts something or writes.",
  },
  {
    level: "ask",
    label: "Ask first",
    hint: "Starts and writes wait until you press Allow in this window.",
  },
  {
    level: "trusted",
    label: "Trusted",
    hint: "It may start agents, workspaces, workflows, tests and checkouts without asking.",
  },
];

/**
 * How much the Floor Manager may do on its own. Saved on its own, the moment it changes:
 * the next `ys` command follows it, and the instructions file is rewritten now.
 */
function FloorManagerPermission({
  level,
  disabled,
  onChange,
}: {
  level: FloorManagerLevel;
  disabled: boolean;
  onChange: (level: FloorManagerLevel) => void;
}) {
  return (
    <fieldset disabled={disabled} className="grid gap-2 rounded border border-line px-3 py-2">
      <legend className="px-1 text-ink-muted">Floor Manager permission</legend>
      {PERMISSIONS.map((choice) => (
        <label key={choice.level} className="flex items-start gap-2">
          <input
            type="radio"
            name="floor-manager-level"
            value={choice.level}
            checked={level === choice.level}
            onChange={() => onChange(choice.level)}
            className="mt-0.5 accent-(--color-accent)"
          />
          <span>
            {choice.label}
            <span className="block text-ink-faint">{choice.hint}</span>
          </span>
        </label>
      ))}
      <p className="text-ink-faint">
        The next ys command follows this. The instructions file is updated now; a Floor Manager that
        is already running reads the new wording the next time it starts. Deleting a workspace,
        closing a task and attaching stay refused at every level. This is not a sandbox: a shell
        command that is not ys is outside this.
      </p>
    </fieldset>
  );
}

/** The `ys` command: where it is, and a button to install or update it. */
function CommandLine() {
  const ys = usePreflightStore((s) => s.report?.ys);
  useEffect(() => void usePreflightStore.getState().check(), []);
  return (
    <section aria-label="Command line" className="grid gap-1 rounded border border-line px-3 py-2">
      <h3 className="text-ink-muted">Command line</h3>
      {ys ? <YsCommand ys={ys} /> : <p className="text-ink-faint">Looking for ys…</p>}
    </section>
  );
}

export function GeneralSettings() {
  const [info, setInfo] = useState<SettingsInfo | null>(null);
  const [editor, setEditor] = useState("");
  const [notify, setNotify] = useState(true);
  const [autoCheck, setAutoCheck] = useState(true);
  const [codeInNotice, setCodeInNotice] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [levelError, setLevelError] = useState<string | null>(null);
  const [savingLevel, setSavingLevel] = useState(false);
  const [savingRuns, setSavingRuns] = useState(false);
  const [runsError, setRunsError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  const adopt = (next: SettingsInfo) => {
    setInfo(next);
    setEditor(next.editorCommand ?? "");
    setNotify(next.notifyWhenQuiet);
    setAutoCheck(next.checkForUpdates);
    setCodeInNotice(next.approvalCodeInNotification);
    useAppStore.setState({
      notifyWhenQuiet: next.notifyWhenQuiet,
      checkForUpdates: next.checkForUpdates,
    });
  };
  useEffect(() => {
    ipc.settingsGet().then(adopt, (reason) => setError(errorMessage(reason)));
  }, []);

  if (!info) return <p className="p-5 text-ink-faint">{error ?? "Loading…"}</p>;
  const dirty =
    editor.trim() !== (info.editorCommand ?? "") ||
    notify !== info.notifyWhenQuiet ||
    autoCheck !== info.checkForUpdates ||
    codeInNotice !== info.approvalCodeInNotification;

  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);
    try {
      adopt(
        await ipc.settingsSaveGeneral({
          editorCommand: editor.trim() || null,
          notifyWhenQuiet: notify,
          checkForUpdates: autoCheck,
          approvalCodeInNotification: codeInNotice,
        }),
      );
      setSaved(true);
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const setLevel = async (level: FloorManagerLevel) => {
    if (savingLevel) return;
    setSavingLevel(true);
    setLevelError(null);
    try {
      // The saved settings, not the copy this render closed over: two clicks otherwise
      // put the first one's editor and notify fields back.
      setInfo(await ipc.settingsSaveFloorManager(level));
    } catch (reason) {
      setLevelError(errorMessage(reason));
    } finally {
      setSavingLevel(false);
    }
  };

  const setRunsWhenClosed = async (on: boolean) => {
    setSavingRuns(true);
    setRunsError(null);
    try {
      setInfo(await useRunsWhenClosedStore.getState().save(on));
    } catch (reason) {
      setRunsError(errorMessage(reason));
    } finally {
      setSavingRuns(false);
    }
  };

  return (
    <form aria-label="General settings" onSubmit={save} className="grid max-w-2xl gap-4 p-5">
      <Field
        label="Editor command"
        hint={
          <>
            Used by “Open in editor”. It is given the workspace folder, then the file — for example{" "}
            <code>code</code>, <code>cursor</code> or <code>zed</code>. Leave empty to try the
            common editors in turn.
          </>
        }
      >
        <input
          value={editor}
          placeholder="auto-detect"
          spellCheck={false}
          onChange={(e) => {
            setEditor(e.target.value);
            setSaved(false);
          }}
          className={`${inputClass} w-72 font-mono text-detail`}
        />
      </Field>
      <label className="flex items-start gap-2">
        <input
          type="checkbox"
          checked={notify}
          onChange={(e) => {
            setNotify(e.target.checked);
            setSaved(false);
          }}
          className="mt-0.5 accent-(--color-accent)"
        />
        <span>
          Notify me when an agent finishes
          <span className="block text-ink-faint">
            A desktop notification when an agent that worked for a while goes quiet and Yardsort is
            not the window you are looking at.
          </span>
        </span>
      </label>
      <label className="flex items-start gap-2">
        <input
          type="checkbox"
          checked={codeInNotice}
          onChange={(e) => {
            setCodeInNotice(e.target.checked);
            setSaved(false);
          }}
          className="mt-0.5 accent-(--color-accent)"
        />
        <span>
          Include the approval code in notifications
          <span className="block text-ink-faint">
            On by default on macOS and Windows. Off by default on Linux, because other programs can
            read a notification. When this is off, the notification says to open Yardsort for the
            code.
          </span>
        </span>
      </label>
      <label className="flex items-start gap-2">
        <input
          type="checkbox"
          checked={autoCheck}
          onChange={(e) => {
            setAutoCheck(e.target.checked);
            setSaved(false);
          }}
          className="mt-0.5 accent-(--color-accent)"
        />
        <span>
          Check for updates automatically
          <span className="block text-ink-faint">
            Looks at the GitHub release page shortly after starting and once a day. Nothing is
            downloaded or installed until you say so.
          </span>
        </span>
      </label>
      <UpdateNow />
      <Switch
        label="Run schedules, triggers and workflows when Yardsort is closed"
        hint="Smoke tests too, and from when you log in once a schedule or trigger is on. The computer has to be awake. Off, they wait until you open Yardsort."
        on={info.runsWhenClosed}
        disabled={savingRuns}
        onChange={(on) => void setRunsWhenClosed(on)}
      />
      {runsError && (
        <p role="alert" className="text-red-400 select-text">
          {runsError}
        </p>
      )}
      {info.terminalMemory && <TerminalMemory memory={info.terminalMemory} onSaved={setInfo} />}
      <FloorManagerPermission
        level={info.floorManager}
        disabled={savingLevel}
        onChange={(level) => void setLevel(level)}
      />
      {levelError && (
        <p role="alert" className="text-red-400 select-text">
          {levelError}
        </p>
      )}
      <CommandLine />
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
      <div className="flex items-center gap-3">
        <button type="submit" disabled={!dirty} className={primaryButtonClass}>
          Save
        </button>
        {saved && !dirty && <span className="text-ink-faint">Saved.</span>}
      </div>
      <ActivitySettings initial={info.activity} />
    </form>
  );
}
