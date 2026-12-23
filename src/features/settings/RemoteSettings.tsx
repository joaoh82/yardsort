import { useEffect, useState, type ReactNode } from "react";
import { DEFAULT_SERVER } from "./defaultServer";
import {
  errorMessage,
  ipc,
  type RemoteAccount,
  type RemoteDeleted,
  type RemoteEarlierDaemon,
  type RemoteExported,
  type RemoteKeep,
  type RemoteLink,
  type RemotePairing,
  type RemoteRequest,
  type RemoteStatus,
  type RemoteTwo,
} from "@/lib/ipc";
import { native } from "@/lib/native";
import { agentPlaces } from "@/features/shell/agentPlaces";
import { useOtherComputersStore } from "@/stores/otherComputers";
import { useProjectsStore } from "@/stores/projects";
import { useRemoteStore } from "@/stores/remote";
import { useTerminalStore } from "@/stores/terminals";
import { AccountDevices } from "./AccountDevices";
import {
  buttonClass,
  Field,
  headingClass,
  inputClass,
  primaryButtonClass,
  rowClass,
  Switch,
} from "./fields";
import { ProjectsFolderSettings } from "./ProjectsFolderSettings";
import { HostDashboardSettings } from "./HostDashboardSettings";

/** How often the open section asks the server who is waiting. */
const POLL_MS = 3000;

/**
 * Remote, still under development: this computer on an account at a Yardsort server, with every
 * other device signed in to it (docs/design/51-one-sign-in.md).
 *
 * One sign-in is both ways round: this computer reaches the account's others, and they reach it
 * unless that is switched off here. Whether a new device is asked about, and answering one, happen
 * here and nowhere else — not in `ys`, not anywhere an agent could reach.
 */
export function RemoteSettings() {
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [pairing, setPairing] = useState<RemotePairing | null>(null);
  const [requests, setRequests] = useState<RemoteRequest[]>([]);
  const [busy, setBusy] = useState(false);
  const [signingIn, setSigningIn] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deleted, setDeleted] = useState<RemoteDeleted | null>(null);
  const others = useOtherComputersStore((s) => s.status);

  useEffect(() => {
    void ipc
      .remoteStatus()
      .then(setStatus)
      .catch((reason) => setError(errorMessage(reason)));
    void useOtherComputersStore.getState().load();
  }, []);

  const on = Boolean(status?.host);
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
          if (here) setStatus(here);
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
  const { account, host, two } = status;
  // Signed out at the server: nothing reaches this computer, and it reaches nothing, until it
  // signs in again, which it does as the same computer.
  const signedOut = host ? host.link.kind === "stopped" : Boolean(account && others?.signedOut);
  const working = Boolean(account) && !signedOut;

  const run = async (action: () => Promise<RemoteStatus>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await action());
      return true;
    } catch (reason) {
      setError(errorMessage(reason));
      setStatus(await ipc.remoteStatus().catch(() => status));
      return false;
    } finally {
      setBusy(false);
      void useOtherComputersStore.getState().load();
    }
  };

  const signIn = async (server: string, name: string) => {
    setDeleted(null);
    setSigningIn(true);
    await run(() => ipc.remoteSignIn(server, name));
    setSigningIn(false);
  };

  const share = async (to: boolean) => {
    if (!to) {
      const sure = await native.confirm(
        "Your other devices stop reaching this computer, and its projects stop syncing until you link them again. Agents here carry on.",
        { title: "Stop sharing this computer?", okLabel: "Stop sharing" },
      );
      if (!sure) return;
      setPairing(null);
    }
    await run(() => ipc.remoteShare(to));
    if (!to) setRequests([]);
  };

  const showCode = async () => {
    setBusy(true);
    setError(null);
    try {
      setPairing(await ipc.remotePair());
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const waiting = (status.signingIn || signingIn) && (
    <>
      <span className="text-ink-faint">Waiting for the browser…</span>
      <button type="button" onClick={() => void ipc.remoteCancel()} className={buttonClass}>
        Cancel
      </button>
    </>
  );

  return (
    <div className="grid gap-5 p-5">
      <section className="grid gap-2">
        <h3 className={headingClass}>Remote</h3>
        <p role="note" className="rounded border border-accent/40 bg-accent/10 px-3 py-2 text-ink">
          Remote is still under development. Expect it to change. It connects to nothing until you
          sign in below.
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
          Every device was signed out. Everything on this computer is still here.
        </p>
      )}

      {status.earlierDaemon && (
        <EarlierDaemon
          daemon={status.earlierDaemon}
          onFailed={(reason) => setError(errorMessage(reason))}
        />
      )}

      {account && two?.kind === "accounts" ? (
        <TwoAccounts
          two={two}
          busy={busy}
          onKeep={(keep) => void run(() => ipc.remoteKeep(keep))}
          onSignOut={() => void run(ipc.remoteSignOut)}
        />
      ) : account ? (
        <>
          <section aria-label="Your sign-in" className="grid gap-2">
            <div className="flex items-start gap-4">
              <div className="grid min-w-0 flex-1 gap-1">
                <p>
                  {signedOut ? "Signed out" : "Signed in"}
                  {account.email && (
                    <>
                      {signedOut ? ", was " : " as "}
                      <span className="select-text">{account.email}</span>
                    </>
                  )}
                </p>
                <p className="text-ink-faint">
                  This computer is {account.name}.{" "}
                  {signedOut
                    ? "It reaches none of your devices, and none of them reaches it."
                    : !host
                      ? "It uses your other computers, and none of your devices can use it."
                      : status.askFirst
                        ? "A new device can use it once you say yes here."
                        : "Every device signed in to this account can use it."}
                </p>
                <p className="text-ink-faint">
                  Server:{" "}
                  <span className="font-mono text-detail select-text">{account.serverUrl}</span>.
                  The sign-in is kept {status.credentials}.
                </p>
              </div>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setPairing(null);
                  void run(ipc.remoteSignOut);
                }}
                className={buttonClass}
              >
                Sign out
              </button>
            </div>
            {host && <LinkLine link={host.link} />}
            {!host && signedOut && (
              <p role="alert" className="text-red-400 select-text">
                This computer was signed out at the server.
              </p>
            )}
            {signedOut && (
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void signIn(account.serverUrl, account.name)}
                  className={primaryButtonClass}
                >
                  Sign in again
                </button>
                {waiting}
              </div>
            )}
          </section>

          {two?.kind === "oldServer" && (
            <p role="note" className="rounded border border-amber-400/40 bg-amber-400/10 px-3 py-2">
              Your server has to be updated before one sign-in can do everything. Until then this
              computer keeps the two it had, and you pair devices with a code. Its operator updates
              it; nothing is needed here.
            </p>
          )}

          {status.opened && !status.askFirst && (
            <section
              aria-label="Your devices can use this computer"
              className="grid gap-2 rounded border border-accent/60 bg-accent/10 px-3 py-2"
            >
              <p className="font-medium text-ink">
                Every device signed in to your account can now use this computer.
              </p>
              <p className="text-ink-muted">
                Before this version you let each one in here. Now signing in is enough, to watch and
                to type. If you share this account, ask first instead.
              </p>
              <div className="flex gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void run(ipc.remoteToldOpened)}
                  className={primaryButtonClass}
                >
                  That is fine
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void run(() => ipc.remoteSetAskFirst(true)).then((asks) => {
                      if (asks) void run(ipc.remoteToldOpened);
                    })
                  }
                  className={buttonClass}
                >
                  Ask me first
                </button>
              </div>
            </section>
          )}

          {status.staysUntold && status.staysReachable && working && (
            <section
              aria-label="This computer stays reachable"
              className="grid gap-2 rounded border border-accent/60 bg-accent/10 px-3 py-2"
            >
              <p className="font-medium text-ink">
                This computer now stays reachable when Yardsort is closed.
              </p>
              <p className="text-ink-muted">
                Your other devices can use it after you close the window, and from when you log in,
                without opening Yardsort. It is still offline while it is asleep.
              </p>
              <div className="flex gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void run(() => ipc.remoteSetStayReachable(true))}
                  className={primaryButtonClass}
                >
                  That is fine
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void run(() => ipc.remoteSetStayReachable(false))}
                  className={buttonClass}
                >
                  Turn it off
                </button>
              </div>
            </section>
          )}

          {requests.length > 0 && working && (
            <section aria-label="Waiting for you" className="grid gap-2">
              <h4 className={headingClass}>Waiting for you</h4>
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

          {working && (
            <AccountDevices
              status={status}
              busy={busy}
              onRevoke={(grantId) => void run(() => ipc.remoteRevoke(grantId))}
            />
          )}

          {working && (
            <PairByCode
              pairing={
                pairing && (
                  <Pairing
                    pairing={pairing}
                    askFirst={status.askFirst}
                    onDone={() => setPairing(null)}
                  />
                )
              }
              shares={Boolean(host)}
              busy={busy}
              onShow={() => void showCode()}
            />
          )}

          <section aria-label="This computer" className="grid gap-3">
            <h4 className={headingClass}>This computer</h4>
            {working && (
              <Switch
                label="Let my other devices use this computer"
                hint="Off, it still reaches your others, and none of them reaches it."
                on={Boolean(host)}
                disabled={busy || two !== null}
                onChange={(to) => void share(to)}
              />
            )}
            {working && host && (
              <Switch
                label="Stay reachable when Yardsort is closed"
                hint="From when you log in. Off, it is offline whenever Yardsort's window is closed."
                on={status.staysReachable}
                disabled={busy}
                onChange={(to) => void run(() => ipc.remoteSetStayReachable(to))}
              />
            )}
            <AskFirst
              ask={status.askFirst}
              busy={busy}
              onChange={(ask) => void run(() => ipc.remoteSetAskFirst(ask))}
            />
          </section>

          {working && (
            <AccountExport
              onDeleted={(gone) => {
                setPairing(null);
                setRequests([]);
                setDeleted(gone);
                void ipc
                  .remoteStatus()
                  .then(setStatus)
                  .catch(() => {});
                void useOtherComputersStore.getState().load();
              }}
            />
          )}

          {host && <ProjectsFolderSettings />}
        </>
      ) : (
        <SignInForm
          lastServer={status.lastServerUrl}
          lastName={status.lastName}
          busy={busy}
          waiting={waiting}
          onSignIn={(server, name) => void signIn(server, name)}
        >
          <AskFirst
            ask={status.askFirst}
            busy={busy}
            onChange={(ask) => void run(() => ipc.remoteSetAskFirst(ask))}
          />
        </SignInForm>
      )}

      <HostDashboardSettings />
    </div>
  );
}

/**
 * Signing in: what this computer is called, at the server it was last signed in to or else
 * Yardsort's own. Another one is behind a link.
 */
function SignInForm(props: {
  lastServer: string | null;
  lastName: string | null;
  busy: boolean;
  waiting: ReactNode;
  onSignIn: (server: string, name: string) => void;
  children: ReactNode;
}) {
  const [server, setServer] = useState(props.lastServer || DEFAULT_SERVER);
  const [name, setName] = useState(props.lastName ?? "");
  const [other, setOther] = useState(false);
  return (
    <form
      className="grid max-w-xl gap-3"
      onSubmit={(event) => {
        event.preventDefault();
        props.onSignIn(server, name);
      }}
    >
      <p>
        Sign in once on each computer and phone. Each can then use every computer on your account.
      </p>
      {other ? (
        <Field label="Server" hint="Its address, as its operator gave it.">
          <input
            value={server}
            onChange={(event) => setServer(event.target.value)}
            placeholder="https://remote.example.com"
            disabled={props.busy}
            spellCheck={false}
            className={inputClass}
          />
        </Field>
      ) : (
        <p className="text-ink-faint">
          At <span className="font-mono text-detail select-text">{server}</span>.{" "}
          <button
            type="button"
            onClick={() => setOther(true)}
            className="text-ink-muted underline hover:text-ink"
          >
            Use another server…
          </button>
        </p>
      )}
      <Field label="Name this computer" hint="What your other devices will call it.">
        <input
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder="Workstation"
          disabled={props.busy}
          className={inputClass}
        />
      </Field>
      {props.children}
      <div className="flex items-center gap-2">
        <button
          type="submit"
          disabled={props.busy || !server.trim() || !name.trim()}
          className={primaryButtonClass}
        >
          Sign in
        </button>
        {props.waiting}
      </div>
      <p className="text-ink-faint">
        Whoever runs the server can see what passes through it. Anyone who can sign in to your
        account can type on your computers, unless a computer asks first. The phone app is not in
        the app stores yet.
      </p>
    </form>
  );
}

/** Two sign-ins from an earlier version, in different accounts: one stays, and the person says. */
function TwoAccounts(props: {
  two: Extract<RemoteTwo, { kind: "accounts" }>;
  busy: boolean;
  onKeep: (keep: RemoteKeep) => void;
  onSignOut: () => void;
}) {
  const { two, busy } = props;
  const rows: { keep: RemoteKeep; account: RemoteAccount; was: string }[] = [
    { keep: "host", account: two.host, was: "Your devices reach this computer with it." },
    { keep: "computer", account: two.computer, was: "This computer reaches others with it." },
  ];
  return (
    <section aria-label="Which account to keep" className="grid gap-3">
      <p className="font-medium text-ink">This computer is signed in to two accounts.</p>
      <p className="text-ink-faint">
        One sign-in now does both, so choose the account to keep. This computer signs out of the
        other, and nothing changes until you choose. Everything on this computer stays.
      </p>
      <ul className="grid gap-2">
        {rows.map(({ keep, account, was }) => {
          const called = account.email ?? "An account whose email is not known here";
          return (
            <li key={keep} className={rowClass}>
              <span className="grid min-w-0 flex-1">
                <span className="text-ink select-text">{called}</span>
                <span className="text-ink-faint">
                  {was} At <span className="font-mono text-detail">{account.serverUrl}</span>, as{" "}
                  {account.name}.
                </span>
              </span>
              <button
                type="button"
                disabled={busy}
                onClick={() => props.onKeep(keep)}
                aria-label={`Keep ${called}`}
                className={buttonClass}
              >
                Keep this one
              </button>
            </li>
          );
        })}
      </ul>
      <div>
        <button type="button" disabled={busy} onClick={props.onSignOut} className={buttonClass}>
          Sign out of both
        </button>
      </div>
    </section>
  );
}

/**
 * Pairing by code, out of the way: for a computer that asks its person first or said no, and for a
 * device that still asks for a code.
 */
function PairByCode(props: {
  pairing: ReactNode;
  shares: boolean;
  busy: boolean;
  onShow: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [code, setCode] = useState("");
  const [pairing, setPairing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!open) {
    return (
      <div>
        <button
          type="button"
          onClick={() => setOpen(true)}
          className="text-ink-muted underline hover:text-ink"
        >
          Pair with a code…
        </button>
      </div>
    );
  }
  const pair = async () => {
    setPairing(true);
    setError(null);
    try {
      useOtherComputersStore.setState({ status: await ipc.otherComputersPair(code) });
      setCode("");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPairing(false);
    }
  };
  return (
    <section aria-label="Pair with a code" className="grid gap-3 rounded border border-line p-3">
      <p className="text-ink-faint">
        Signing in is enough for most devices. A code is for a phone that asks for one, and for a
        computer that said no to this one before.
      </p>
      {props.shares &&
        (props.pairing || (
          <div>
            <button
              type="button"
              disabled={props.busy}
              onClick={props.onShow}
              className={buttonClass}
            >
              Show a code for another device
            </button>
          </div>
        ))}
      <form
        className="grid max-w-xl gap-1"
        onSubmit={(event) => {
          event.preventDefault();
          void pair();
        }}
      >
        <Field
          label="A code another computer shows"
          hint="It shows one here too, under Settings → Remote. One with no screen: yardsort-host pair."
          error={error}
          trailing={
            <button type="submit" disabled={pairing || !code.trim()} className={buttonClass}>
              Pair
            </button>
          }
        >
          <input
            value={code}
            onChange={(event) => setCode(event.target.value)}
            placeholder="ABCD-EFGH"
            disabled={pairing}
            spellCheck={false}
            autoCapitalize="characters"
            className={inputClass}
          />
        </Field>
      </form>
    </section>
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
      <h4 className={headingClass}>Your account</h4>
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
        agents carry on. This computer is signed out.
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
    <Switch
      label="Ask here before a new device gets in"
      hint={
        props.ask
          ? "A new device waits for your answer, and you choose what it may do. Turn this off and every device signed in to your account gets in, one waiting now included."
          : "For an account you share, such as one for app review."
      }
      on={props.ask}
      disabled={props.busy}
      onChange={props.onChange}
    />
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
