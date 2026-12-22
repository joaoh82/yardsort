import { useCallback, useEffect, useState } from "react";
import {
  errorMessage,
  ipc,
  type OtherHost,
  type RemoteAccountDevice,
  type RemoteDevice,
  type RemoteStatus,
} from "@/lib/ipc";
import { removeDevice } from "@/features/remote/removeDevice";
import { ComputerIcon } from "@/features/sidebar/OtherComputersTree";
import { useOtherComputersStore } from "@/stores/otherComputers";
import { useRemoteStore } from "@/stores/remote";
import { buttonClass, headingClass, rowClass } from "./fields";

interface Read {
  devices: RemoteAccountDevice[] | null;
  now: number;
}

/** How often the open list asks the server again: who is online, and who was last used when. */
const LIST_MS = 15_000;

/**
 * Every device signed in to this computer's account: the computers, which each device can use, and
 * the phones, which only use them. When the server cannot be asked, the devices this computer let
 * in are still listed, from its own record.
 */
export function AccountDevices(props: {
  status: RemoteStatus;
  busy: boolean;
  onRevoke: (grantId: string) => void;
}) {
  const { status, busy, onRevoke } = props;
  // With when they were read: how long ago one was used is counted from then.
  const [{ devices, now }, setRead] = useState<Read>({ devices: null, now: 0 });
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  const hosts = useOtherComputersStore((s) => s.status?.hosts);
  const joined = useRemoteStore((s) => s.joined);
  const letIn = status.devices.length;

  const read = useCallback(
    () =>
      ipc.remoteDevices().then(
        (listed) => {
          setRead({ devices: listed, now: Date.now() });
          setError(null);
        },
        (reason) => {
          setRead({ devices: null, now: 0 });
          setError(errorMessage(reason));
        },
      ),
    [],
  );
  // Again when one was let in or let go, came or went, and when this computer's own link changes.
  const away = hosts?.map((h) => `${h.hostId}/${h.online}`).join();
  useEffect(() => {
    void read();
    const timer = window.setInterval(() => void read(), LIST_MS);
    return () => window.clearInterval(timer);
  }, [read, joined, letIn, away, status.host?.link.kind]);

  const remove = async (device: RemoteAccountDevice) => {
    setRemoving(true);
    try {
      const left = await removeDevice(device);
      if (left) setRead({ devices: left, now: Date.now() });
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setRemoving(false);
    }
  };

  if (!devices) {
    return error ? (
      <section aria-label="Your devices" className="grid gap-2">
        <h4 className={headingClass}>Your devices</h4>
        <p role="status" className="text-amber-300 select-text">
          The server could not be asked for them: {error}
        </p>
        {letIn > 0 && (
          <ul aria-label="Let in here" className="grid gap-2">
            {status.devices.map((device) => (
              <li key={device.grantId} className={rowClass}>
                <span className="text-ink">{device.name}</span>
                <span className="text-ink-faint">{limits(device) ?? "can use this computer"}</span>
                <span className="flex-1" />
                <TakeBack name={device.name} busy={busy} onClick={() => onRevoke(device.grantId)} />
              </li>
            ))}
          </ul>
        )}
      </section>
    ) : null;
  }

  const row = (device: RemoteAccountDevice) => {
    const here = status.devices.find((d) => d.deviceId === device.id);
    const there = hosts?.find((h) => h.hostId === device.hostId);
    const limited = here && limits(here);
    return (
      <li key={device.id} className={rowClass}>
        {device.computer && <ComputerIcon />}
        <span className="grid min-w-0 flex-1">
          <span className="flex min-w-0 items-center gap-2">
            <span className="truncate text-ink">{device.name}</span>
            {device.computer && (
              <Standing device={device} status={status} there={there} now={now} />
            )}
            {!device.computer && (
              <span className="text-ink-faint">{lastUsed(device.lastSeenAt, now)}</span>
            )}
          </span>
          {there && <Access host={there} />}
          {limited && (
            <span className="text-ink-faint">
              Here it only {limited}, as you chose. Take its access back and pair it with a code to
              change that.
            </span>
          )}
        </span>
        {here && (status.askFirst || limited) && (
          <TakeBack name={device.name} busy={busy} onClick={() => onRevoke(here.grantId)} />
        )}
        {!device.current && (
          <button
            type="button"
            disabled={busy || removing}
            onClick={() => void remove(device)}
            aria-label={`Remove ${device.name}`}
            className={buttonClass}
          >
            Remove
          </button>
        )}
      </li>
    );
  };
  const phones = devices.filter((d) => !d.computer);
  return (
    <>
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
      <section aria-label="Computers" className="grid gap-2">
        <h4 className={headingClass}>Computers</h4>
        <ul className="grid gap-2">{devices.filter((d) => d.computer).map(row)}</ul>
        {devices.filter((d) => d.computer).length === 1 && (
          <p className="text-ink-faint">Sign in on another computer and it shows here.</p>
        )}
      </section>
      <section aria-label="Phones" className="grid gap-2">
        <h4 className={headingClass}>Phones</h4>
        {phones.length > 0 && <ul className="grid gap-2">{phones.map(row)}</ul>}
        <p className="text-ink-faint">
          {phones.length > 0
            ? "A phone uses your computers. Nothing runs on it."
            : "None yet. A phone uses your computers. Nothing runs on it."}
        </p>
      </section>
    </>
  );
}

/** Whether a computer can be used now, in a few words after a dot. */
function Standing(props: {
  device: RemoteAccountDevice;
  status: RemoteStatus;
  there: OtherHost | undefined;
  now: number;
}) {
  const { device, status, there, now } = props;
  // This one knows better than the server whether it is connected.
  const online = device.current
    ? status.host && status.host.link.kind === "connected"
    : (device.online ?? (there?.link ? there.link.kind === "online" : null));
  const words = device.current
    ? !status.host
      ? "this computer, not shared"
      : `${online ? "online" : "offline"} · this computer`
    : !device.hostId
      ? "does not let other devices use it"
      : online === null
        ? lastUsed(device.lastSeenAt, now)
        : online
          ? "online"
          : device.lastSeenAt === null
            ? "offline"
            : `offline · ${roughly(now - device.lastSeenAt)}`;
  return (
    <>
      {online !== null && (
        <span
          aria-hidden
          className={`size-2 shrink-0 rounded-full ${online ? "bg-green-400" : "bg-ink-faint"}`}
        />
      )}
      <span className="truncate text-ink-faint">{words}</span>
    </>
  );
}

/** Why this computer cannot use that one yet, and what to do about it. Nothing once it can. */
function Access({ host }: { host: OtherHost }) {
  const [busy, setBusy] = useState(false);
  const error = useOtherComputersStore((s) => s.error);
  switch (host.pairing) {
    case "paired":
      return null;
    case "notAsked":
      return host.online === false ? null : (
        <span className="text-ink-faint">
          This computer is not let in there yet. If that does not change, pair with a code.
        </span>
      );
    case "waiting":
      return <span className="text-ink-faint">It asks first. Say yes on that computer.</span>;
    case "refused":
      return (
        <span className="text-ink-faint">
          It said no to this computer. Pair with a code it shows to ask again.
        </span>
      );
    case "revoked":
      return (
        <span className="text-ink-faint">
          It took this computer&rsquo;s access back. Pair with a code it shows to ask again.
        </span>
      );
    case "lapsed":
      return (
        <span className="text-ink-faint">
          It asks first, and nobody answered there in time.{" "}
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              void useOtherComputersStore
                .getState()
                .run(() => ipc.otherComputersAsk(host.hostId))
                .finally(() => setBusy(false));
            }}
            className="text-ink-muted underline hover:text-ink"
          >
            Ask again
          </button>
          {error && (
            <span role="alert" className="block text-red-400">
              {error}
            </span>
          )}
        </span>
      );
  }
}

/** Only here: the device stays on the account, and asks again if it wants back in. */
function TakeBack(props: { name: string; busy: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      disabled={props.busy}
      onClick={props.onClick}
      aria-label={`Take back ${props.name}'s access`}
      title="It stays on your account, and no longer reaches this computer"
      className={buttonClass}
    >
      Take back access
    </button>
  );
}

/** What a device let in with limits may do here; `null` for one that may do everything. */
function limits(device: RemoteDevice): string | null {
  const count = device.projects?.length;
  if (device.control && count === undefined) return null;
  const what = device.control ? "watches and types" : "watches";
  return count === undefined
    ? what
    : `${what}, in ${count === 1 ? "1 project" : `${count} projects`}`;
}

function lastUsed(at: number | null, now: number): string {
  return at === null ? "not used yet" : `last used ${roughly(now - at)} ago`;
}

/** A length of time in its largest part: `5 min`, `2 h`, `3 days`. */
function roughly(ms: number): string {
  const minutes = Math.max(1, Math.floor(ms / 60_000));
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h`;
  const days = Math.floor(hours / 24);
  return days === 1 ? "1 day" : `${days} days`;
}
