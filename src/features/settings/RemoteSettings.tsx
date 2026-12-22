import { useEffect, useState } from "react";
import {
  errorMessage,
  ipc,
  type RemoteDeleted,
  type RemoteDevice,
  type RemoteEarlierDaemon,
  type RemoteExported,
  type RemoteLink,
  type RemotePairing,
  type RemoteRequest,
  type RemoteStatus,
} from "@/lib/ipc";
import { native } from "@/lib/native";
import { agentPlaces } from "@/features/shell/agentPlaces";
import { useProjectsStore } from "@/stores/projects";
import { useRemoteStore } from "@/stores/remote";
import { useTerminalStore } from "@/stores/terminals";
import { buttonClass, Field, inputClass, primaryButtonClass } from "./fields";
import { ProjectsFolderSettings } from "./ProjectsFolderSettings";
import { OtherComputersSettings } from "./OtherComputersSettings";
import { HostDashboardSettings } from "./HostDashboardSettings";
import { AccountLine } from "./AccountLine";

/** How often the open section asks the server who is waiting. */
const POLL_MS = 3000;

/**
 * Remote, still under development: this computer as a host on a Yardsort server, and the devices
 * let in.
 *
 * Off until it is turned on here. While it is on, the app keeps a link to the server's relay, and
 * the devices let in reach this computer through it. Whether a new device of the account is asked
 * about, and answering one, happen here and nowhere else — not in `ys`, not anywhere an agent
 * could reach.
 */
export function RemoteSettings() {
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [server, setServer] = useState("");
  const [name, setName] = useState("");
  const [pairing, setPairing] = useState<RemotePairing | null>(null);
  const [requests, setRequests] = useState<RemoteRequest[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deleted, setDeleted] = useState<RemoteDeleted | null>(null);

  // Off, the form offers what Remote was last turned on with, unless something is typed already.
  const show = (next: RemoteStatus) => {
    setStatus(next);
    if (next.host) return;
    setServer((typed) => typed || (next.lastServerUrl ?? ""));
    setName((typed) => typed || (next.lastName ?? ""));
  };

  useEffect(() => {
    void ipc
      .remoteStatus()
      .then(show)
      .catch((reason) => setError(errorMessage(reason)));
  }, []);

  const on = Boolean(status?.host);
  // The devices let in are listed here: one the status bar told of has been seen.
  const joined = useRemoteStore((s) => s.joined);
  useEffect(() => {
    if (on && joined.length > 0) useRemoteStore.getState().seen();
  }, [on, joined]);
  useEffect(() => {
    if (!on) return;
    let live = true;
    const poll = () =>
      ipc
        .remoteRequests()
        .then((answer) => {
          if (!live) return;
          setError(null);
          setRequests(answer.requests);
          setStatus(answer.status);
          useRemoteStore.getState().settled(answer.requests);
        })
        .catch(async (reason) => {
          // The server did not answer, but where this computer stands is known here: shown, so
          // nothing from before is left up as if it were still so.
          const here = await ipc.remoteStatus().catch(() => null);
          if (!live) return;
          if (here) show(here);
          // A link that gave up says why itself.
          setError(here?.host?.link.kind === "stopped" ? null : errorMessage(reason));
        });
    void poll();
    const timer = window.setInterval(() => void poll(), POLL_MS);
    // A device asking is shown at once, not at the next look.
    const told = ipc.onRemotePairingRequested(() => void poll());
    return () => {
      live = false;
      window.clearInterval(timer);
      void told.then((stop) => stop());
    };
  }, [on]);

  if (!status) {
    return error ? <p role="alert">{error}</p> : null;
  }
  // Signed out at the server, or no longer a host there: nothing here can reach it until this
  // computer signs in again, which it does as the same host, with the same devices.
  const stopped = status.host?.link.kind === "stopped";

  const run = async (action: () => Promise<RemoteStatus>) => {
    setBusy(true);
    setError(null);
    try {
      show(await action());
    } catch (reason) {
      setError(errorMessage(reason));
      show(await ipc.remoteStatus().catch(() => status));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-5 p-5">
      <section className="grid gap-2">
        <h3 className="text-small font-semibold tracking-wider text-ink-muted uppercase">Remote</h3>
        <p role="note" className="rounded border border-accent/40 bg-accent/10 px-3 py-2 text-ink">
          Remote is still under development, and will be until the whole plan for it is finished.
          Expect it to change. It stays off, and connects to nothing, unless you turn it on below.
        </p>
        <p className="text-ink-faint">
          Use this computer from your phone or another computer, through a Yardsort server you sign
          in to. Every device signed in to the same account can then watch this computer's terminals
          and type into them, unless you choose below to be asked first. Agents keep running on this
          computer whatever happens to the connection.
        </p>
        <p className="text-ink-faint">
          The phone app is not in the app stores yet. Whoever runs the server can see what passes
          through it; it is not end-to-end encrypted.
        </p>
      </section>

      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}

      {deleted && (
        <p role="status" className="rounded border border-line px-3 py-2">
          Your account was deleted at the server, with {counted(deleted.devices, "device")},{" "}
          {counted(deleted.hosts, "computer")} and {counted(deleted.records, "synced record")}.
          Every device was signed out. Remote is off on this computer, and everything on it is still
          here.
        </p>
      )}

      {status.earlierDaemon && (
        <EarlierDaemon
          daemon={status.earlierDaemon}
          onFailed={(reason) => setError(errorMessage(reason))}
        />
      )}

      {status.host ? (
        <>
          <section aria-label="This computer" className="grid gap-2">
            <p>
              On, as <span className="text-ink">{status.host.name}</span> at{" "}
              <span className="font-mono text-detail select-text">{status.host.serverUrl}</span>.
            </p>
            <AccountLine email={status.host.email} />
            <p className="text-ink-faint">Its sign-in is kept {status.credentials}.</p>
            <LinkLine link={status.host.link} />
            <div className="flex items-center gap-2">
              {stopped && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    if (!status.host) return;
                    const { serverUrl, name: named } = status.host;
                    void run(() => ipc.remoteEnable(serverUrl, named));
                  }}
                  className={primaryButtonClass}
                >
                  Sign in again
                </button>
              )}
              {!stopped && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={async () => {
                    setBusy(true);
                    setError(null);
                    try {
                      setPairing(await ipc.remotePair());
                    } catch (reason) {
                      setError(errorMessage(reason));
                    } finally {
                      setBusy(false);
                    }
                  }}
                  className={primaryButtonClass}
                >
                  Pair a device
                </button>
              )}
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setPairing(null);
                  void run(ipc.remoteDisable);
                }}
                className={buttonClass}
              >
                Turn off
              </button>
              {stopped && (status.signingIn || busy) && (
                <>
                  <span className="text-ink-faint">Waiting for the browser…</span>
                  <button
                    type="button"
                    onClick={() => void ipc.remoteCancel()}
                    className={buttonClass}
                  >
                    Cancel
                  </button>
                </>
              )}
            </div>
          </section>

          <AskFirst
            ask={status.askFirst}
            busy={busy}
            onChange={(ask) => void run(() => ipc.remoteSetAskFirst(ask))}
          />

          {pairing && !stopped && (
            <Pairing pairing={pairing} askFirst={status.askFirst} onDone={() => setPairing(null)} />
          )}

          {requests.length > 0 && !stopped && (
            <section aria-label="Waiting for you" className="grid gap-2">
              <h4 className="text-ink-muted">Waiting for you</h4>
              {requests.map((request) => (
                <Request
                  key={request.grantId}
                  request={request}
                  busy={busy}
                  onAnswer={(answer) =>
                    void run(async () => {
                      const next = await ipc.remoteAnswer(request.grantId, answer);
                      setRequests((all) => all.filter((r) => r.grantId !== request.grantId));
                      setPairing(null);
                      return next;
                    })
                  }
                />
              ))}
            </section>
          )}

          <section aria-label="Devices let in" className="grid gap-2">
            <h4 className="text-ink-muted">Devices let in</h4>
            {stopped ? (
              <p className="text-ink-faint">None can reach this computer now.</p>
            ) : status.devices.length === 0 ? (
              <p className="text-ink-faint">None yet.</p>
            ) : (
              <ul className="grid gap-1">
                {status.devices.map((device) => (
                  <Device
                    key={device.grantId}
                    device={device}
                    busy={busy}
                    onRevoke={() => void run(() => ipc.remoteRevoke(device.grantId))}
                  />
                ))}
              </ul>
            )}
          </section>

          {!stopped && (
            <AccountExport
              onDeleted={(gone) => {
                setPairing(null);
                setRequests([]);
                setDeleted(gone);
                void ipc
                  .remoteStatus()
                  .then(show)
                  .catch(() => {});
              }}
            />
          )}

          <ProjectsFolderSettings />
        </>
      ) : (
        <form
          className="grid max-w-xl gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void run(() => ipc.remoteEnable(server, name));
          }}
        >
          <Field label="Server" hint="Its address, as its operator gave it.">
            <input
              value={server}
              onChange={(event) => setServer(event.target.value)}
              placeholder="https://remote.example.com"
              disabled={busy}
              spellCheck={false}
              className={inputClass}
            />
          </Field>
          <Field label="Name this computer" hint="What your devices will call it.">
            <input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="Workstation"
              disabled={busy}
              className={inputClass}
            />
          </Field>
          <AskFirst
            ask={status.askFirst}
            busy={busy}
            onChange={(ask) => void run(() => ipc.remoteSetAskFirst(ask))}
          />
          <div className="flex items-center gap-2">
            <button
              type="submit"
              disabled={busy || !server.trim() || !name.trim()}
              className={primaryButtonClass}
            >
              Turn on and sign in
            </button>
            {status.signingIn || busy ? (
              <>
                <span className="text-ink-faint">Waiting for the browser…</span>
                <button
                  type="button"
                  onClick={() => void ipc.remoteCancel()}
                  className={buttonClass}
                >
                  Cancel
                </button>
              </>
            ) : null}
          </div>
        </form>
      )}

      <OtherComputersSettings />
      <HostDashboardSettings />
    </div>
  );
}

/**
 * Exporting the account: what the file holds, said before it is made, then a save dialog. The
 * server makes nothing until the person has chosen where it goes.
 */
function AccountExport({ onDeleted }: { onDeleted: (deleted: RemoteDeleted) => void }) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<RemoteExported | null>(null);
  const [error, setError] = useState<string | null>(null);

  const choose = async () => {
    setError(null);
    const path = await native.pickSaveFile("Export your account", exportName(new Date()));
    if (!path) return;
    setBusy(true);
    try {
      setSaved(await ipc.remoteExport(path));
      setOpen(false);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-label="Your account" className="grid gap-2">
      <h4 className="text-ink-muted">Your account</h4>
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
      {saved && (
        <p role="status" className="flex flex-wrap items-center gap-2">
          <span>
            Saved <span className="font-mono text-detail select-text">{saved.path}</span>:{" "}
            {counted(saved.devices, "device")}, {counted(saved.hosts, "computer")},{" "}
            {counted(saved.records, "synced record")}.
          </span>
          <button
            type="button"
            onClick={() => void native.revealInFileManager(saved.path)}
            className={buttonClass}
          >
            Show in folder
          </button>
        </p>
      )}
      {open ? (
        <div className="grid gap-2 rounded border border-line px-3 py-2">
          <p>An export is a file of everything the server keeps of your account:</p>
          <ul className="list-disc pl-5 text-ink-faint">
            <li>your account: the identity provider, your id there, and when it was made</li>
            <li>your devices and computers, and which devices each lets in</li>
            <li>which phones get notifications, never their tokens, and your settings for them</li>
            <li>every synced project, note and workspace name, in plain text</li>
            <li>how much you used each day: devices, connections and bytes, never their content</li>
          </ul>
          <p className="text-ink-faint">
            Never a credential. Keep the file somewhere only you can read.
          </p>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() => void choose()}
              className={primaryButtonClass}
            >
              Choose where to save…
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => setOpen(false)}
              className={buttonClass}
            >
              Cancel
            </button>
            {busy && <span className="text-ink-faint">Exporting…</span>}
          </div>
        </div>
      ) : (
        <div>
          <button
            type="button"
            onClick={() => {
              setSaved(null);
              setOpen(true);
            }}
            className={buttonClass}
          >
            Export my account's data…
          </button>
        </div>
      )}
      <AccountDeletion onDeleted={onDeleted} />
    </section>
  );
}

/**
 * Deleting the account, for every device: what goes and what stays, said first; then the person
 * types the confirmation, and signs in again in the browser, which is what deletes. Nothing is
 * deleted until that sign-in comes back.
 */
function AccountDeletion({ onDeleted }: { onDeleted: (deleted: RemoteDeleted) => void }) {
  const [open, setOpen] = useState(false);
  const [typed, setTyped] = useState("");
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const confirmed = typed.trim().toLowerCase() === "delete";

  const remove = async () => {
    setError(null);
    setWaiting(true);
    try {
      const deleted = await ipc.remoteDeleteAccount();
      setOpen(false);
      onDeleted(deleted);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setWaiting(false);
    }
  };

  if (!open) {
    return (
      <div>
        <button
          type="button"
          onClick={() => {
            setTyped("");
            setError(null);
            setOpen(true);
          }}
          className={buttonClass}
        >
          Delete my account…
        </button>
      </div>
    );
  }
  return (
    <div
      role="group"
      aria-label="Delete your account"
      className="grid gap-2 rounded border border-red-400/50 px-3 py-2"
    >
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
      <p>Deleting your account removes everything the server keeps of it, for every device:</p>
      <ul className="list-disc pl-5 text-ink-faint">
        <li>every phone and computer signed in to it, each of them signed out</li>
        <li>the devices each computer lets in, and which phones get notifications</li>
        <li>every synced project, note and workspace name</li>
      </ul>
      <p>
        What stays: everything on this computer and on your other devices. Projects, workspaces and
        agents carry on. Remote turns off here.
      </p>
      <p className="text-ink-faint">
        It cannot be undone. Export your account first to keep a copy. To confirm it is you, you
        sign in again in the browser.
      </p>
      <Field label="Type delete to confirm">
        <input
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          disabled={waiting}
          autoComplete="off"
          spellCheck={false}
          className={inputClass}
        />
      </Field>
      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={!confirmed || waiting}
          onClick={() => void remove()}
          className={primaryButtonClass}
        >
          Sign in again and delete
        </button>
        {waiting ? (
          <>
            <span className="text-ink-faint">Waiting for the browser…</span>
            <button type="button" onClick={() => void ipc.remoteCancel()} className={buttonClass}>
              Cancel
            </button>
          </>
        ) : (
          <button type="button" onClick={() => setOpen(false)} className={buttonClass}>
            Keep my account
          </button>
        )}
      </div>
    </div>
  );
}

/** `yardsort-account-2026-11-17.json`, by the local date. */
function exportName(now: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `yardsort-account-${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}.json`;
}

/** Whether a new device of the account waits for an answer here. */
function AskFirst(props: { ask: boolean; busy: boolean; onChange: (ask: boolean) => void }) {
  return (
    <label className="flex items-start gap-2">
      <input
        type="checkbox"
        checked={props.ask}
        disabled={props.busy}
        onChange={(event) => props.onChange(event.target.checked)}
        className="mt-0.5 accent-(--color-accent)"
      />
      <span>
        Ask here before a new device gets in
        <span className="block text-ink-faint">
          {props.ask
            ? "A new device waits for your answer, and you choose what it may do. Turn this off and every device signed in to your account gets in, one waiting now included."
            : "Every device signed in to your account can use this computer, to watch and to type. You are told when one gets in."}
        </span>
      </span>
    </label>
  );
}

/** The code to type and the QR code, with how long they are good for. */
function Pairing({
  pairing,
  askFirst,
  onDone,
}: {
  pairing: RemotePairing;
  askFirst: boolean;
  onDone: () => void;
}) {
  const [left, setLeft] = useState(pairing.expiresInMs);
  useEffect(() => {
    const started = Date.now();
    const timer = window.setInterval(() => {
      setLeft(Math.max(0, pairing.expiresInMs - (Date.now() - started)));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [pairing]);
  const seconds = Math.ceil(left / 1000);
  return (
    <section aria-label="Pair a device" className="grid gap-3 rounded border border-line p-4">
      <div className="flex flex-wrap items-center gap-6">
        <img
          alt="QR code for pairing"
          src={`data:image/svg+xml;utf8,${encodeURIComponent(pairing.qrSvg)}`}
          className="h-40 w-40 rounded bg-white"
        />
        <div className="grid gap-2">
          <p className="text-ink-faint">On the device, scan the code, or type:</p>
          <p
            aria-label="Pairing code"
            className="font-mono text-2xl tracking-widest text-ink select-text"
          >
            {pairing.code}
          </p>
          <p className="text-ink-faint">
            {seconds > 0
              ? `Good once, for ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")} more. ${askFirst ? "The device then waits here for your answer." : "The device then gets in."}`
              : "Expired. Show a new code."}
          </p>
        </div>
      </div>
      <div>
        <button type="button" onClick={onDone} className={buttonClass}>
          Done
        </button>
      </div>
    </section>
  );
}

/** A device asking to be let in, and the answers. */
function Request(props: {
  request: RemoteRequest;
  busy: boolean;
  onAnswer: (answer: Parameters<typeof ipc.remoteAnswer>[1]) => void;
}) {
  const { request, busy, onAnswer } = props;
  const projects = useProjectsStore((s) => s.projects);
  const [chosen, setChosen] = useState<string[] | null>(null);
  const [workflows, setWorkflows] = useState(false);
  return (
    <div
      role="group"
      aria-label={`${request.deviceName} asks to be let in`}
      className="grid gap-2 rounded border border-accent/60 p-3"
    >
      <p>
        <span className="text-ink">{request.deviceName}</span> asks to{" "}
        {request.wantsControl ? "watch and type into" : "watch"} this computer&rsquo;s terminals,
        and to see its{" "}
        {request.wantsWorkflows
          ? "workspaces, activity, and workflow runs"
          : "workspaces and activity"}
        .
      </p>
      {request.wantsControl && (
        <p className="text-ink-faint">
          Typing into a terminal is anything you could do at this computer yourself.
        </p>
      )}
      <fieldset className="grid gap-1">
        <legend className="text-ink-muted">Projects</legend>
        <label className="flex items-center gap-2">
          <input
            type="radio"
            checked={chosen === null}
            onChange={() => setChosen(null)}
            className="accent-(--color-accent)"
          />
          All of them, and ones added later
        </label>
        <label className="flex items-center gap-2">
          <input
            type="radio"
            checked={chosen !== null}
            onChange={() => setChosen([])}
            className="accent-(--color-accent)"
          />
          Only these:
        </label>
        {chosen !== null && (
          <div className="grid gap-1 pl-6">
            {projects.map((project) => (
              <label key={project.id} className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={chosen.includes(project.id)}
                  onChange={(event) =>
                    setChosen((all) =>
                      event.target.checked
                        ? [...(all ?? []), project.id]
                        : (all ?? []).filter((id) => id !== project.id),
                    )
                  }
                  className="accent-(--color-accent)"
                />
                {project.name}
              </label>
            ))}
          </div>
        )}
      </fieldset>
      {request.wantsWorkflows && (
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            checked={workflows}
            onChange={(event) => setWorkflows(event.target.checked)}
            className="accent-(--color-accent)"
          />
          and approve or answer workflows
        </label>
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          disabled={busy || (chosen !== null && chosen.length === 0)}
          onClick={() => onAnswer({ kind: "allow", control: false, workflows, projects: chosen })}
          className={buttonClass}
        >
          Let it watch
        </button>
        {request.wantsControl && (
          <button
            type="button"
            disabled={busy || (chosen !== null && chosen.length === 0)}
            onClick={() => onAnswer({ kind: "allow", control: true, workflows, projects: chosen })}
            className={buttonClass}
          >
            Let it watch and type
          </button>
        )}
        <button
          type="button"
          disabled={busy}
          onClick={() => onAnswer({ kind: "deny" })}
          className={buttonClass}
        >
          Refuse
        </button>
      </div>
    </div>
  );
}

function Device(props: { device: RemoteDevice; busy: boolean; onRevoke: () => void }) {
  const { device, busy, onRevoke } = props;
  const count = device.projects?.length;
  return (
    <li className="flex items-center gap-3 rounded border border-line px-3 py-2">
      <span className="text-ink">{device.name}</span>
      <span className="text-ink-faint">
        {device.control ? "watches and types" : "watches"},{" "}
        {count === undefined ? "all projects" : count === 1 ? "1 project" : `${count} projects`}
      </span>
      <span className="flex-1" />
      <button
        type="button"
        disabled={busy}
        onClick={onRevoke}
        aria-label={`Revoke ${device.name}`}
        className={buttonClass}
      >
        Revoke
      </button>
    </li>
  );
}

/**
 * Why a phone cannot open any terminal here, and the one way to change that. Updating does not do
 * it: the daemon is kept for what runs in it, and new terminals join them. Replacing it stops all
 * of those, so nothing happens until the person has read which, and said yes a second time.
 */
function EarlierDaemon(props: {
  daemon: RemoteEarlierDaemon;
  onFailed: (reason: unknown) => void;
}) {
  const { daemon } = props;
  const tabs = useTerminalStore((s) => s.tabs);
  const projects = useProjectsStore((s) => s.projects);
  const [asking, setAsking] = useState(false);
  const [going, setGoing] = useState(false);
  const running = daemon.agents.length + daemon.shells;
  const stopped = [
    ...(daemon.agents.length > 0 ? [counted(daemon.agents.length, "agent")] : []),
    ...(daemon.shells > 0 ? [counted(daemon.shells, "shell")] : []),
  ].join(" and ");

  const replace = async () => {
    setGoing(true);
    try {
      await ipc.remoteReplaceDaemon();
    } catch (reason) {
      setGoing(false);
      setAsking(false);
      props.onFailed(reason);
    }
  };

  return (
    <section
      aria-label="Terminals cannot be shared yet"
      className="grid gap-2 rounded border border-amber-400/40 bg-amber-400/10 px-3 py-2"
    >
      <p className="font-medium text-ink">A phone cannot open this computer's terminals yet.</p>
      <p className="text-ink-muted">
        Every terminal here, new ones too, runs in a background process
        {daemon.version ? ` from Yardsort ${daemon.version}` : " from an earlier Yardsort"}, which
        cannot share them. Updating left it running so as not to stop your agents. A current one
        takes over when Yardsort starts with nothing running in it, and sharing then keeps working
        through later updates.
      </p>
      {asking ? (
        <>
          <p className="text-ink">
            This stops {stopped}, then restarts Yardsort. Files stay on disk, and conversations can
            be resumed afterwards.
          </p>
          {daemon.agents.length > 0 && (
            <ul className="max-h-40 overflow-y-auto rounded bg-canvas p-2 text-detail">
              {agentPlaces(daemon.agents, tabs, projects).map((agent) => (
                <li key={agent.id} className="flex gap-2 py-0.5">
                  <span className="font-medium text-ink">{agent.title}</span>
                  {agent.place && <span className="text-ink-faint">{agent.place}</span>}
                </li>
              ))}
            </ul>
          )}
          <div className="flex gap-2">
            <button
              type="button"
              autoFocus
              disabled={going}
              onClick={() => setAsking(false)}
              className={buttonClass}
            >
              Keep them running
            </button>
            <button
              type="button"
              disabled={going}
              onClick={() => void replace()}
              className={buttonClass}
            >
              Stop them and restart
            </button>
          </div>
        </>
      ) : running > 0 ? (
        <div>
          <button type="button" onClick={() => setAsking(true)} className={buttonClass}>
            Stop everything and restart…
          </button>
        </div>
      ) : (
        <div>
          <button
            type="button"
            disabled={going}
            onClick={() => void replace()}
            className={buttonClass}
          >
            Restart Yardsort
          </button>
        </div>
      )}
    </section>
  );
}

function counted(count: number, what: string): string {
  return `${count} ${what}${count === 1 ? "" : "s"}`;
}

/** Where the link to the relay stands, in a sentence. Nothing while the app keeps none. */
function LinkLine({ link }: { link: RemoteLink }) {
  switch (link.kind) {
    case "off":
      return null;
    case "connecting":
      return <p className="text-ink-faint">Connecting to the relay…</p>;
    case "connected":
      return (
        <p>
          Connected to the relay.{" "}
          {link.devices === 0
            ? "No device is connected now."
            : link.devices === 1
              ? "1 device is connected now."
              : `${link.devices} devices are connected now.`}
        </p>
      );
    case "waiting":
      return (
        <p role="status" className="text-amber-300 select-text">
          Not connected to the relay: {link.why} Trying again in{" "}
          {Math.max(1, Math.round(link.retryInMs / 1000))} s.
        </p>
      );
    case "stopped":
      return (
        <p role="alert" className="text-red-400 select-text">
          Not connected to the relay: {link.why}
        </p>
      );
  }
}
