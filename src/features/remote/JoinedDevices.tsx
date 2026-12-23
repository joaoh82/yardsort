import { useState } from "react";
import { errorMessage } from "@/lib/ipc";
import { buttonClass, primaryButtonClass } from "@/features/settings/fields";
import { useRemoteStore } from "@/stores/remote";
import { removeDevice } from "./removeDevice";

/**
 * A device signed in to the account and was let in here without anyone being asked: said in the
 * corner of the window until the person answers, since it may not have been them.
 */
export function JoinedDevices() {
  const joined = useRemoteStore((s) => s.joined);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const device = joined[0];
  if (!device) return null;

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await removeDevice({ id: device.deviceId, name: device.deviceName });
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section
      role="status"
      aria-label={`${device.deviceName} signed in to your account`}
      className="fixed right-3 bottom-10 z-30 grid w-100 max-w-[calc(100vw-1.5rem)] gap-2 rounded-md border border-line bg-raised p-4 shadow-xl shadow-black/40"
    >
      <p className="font-medium text-ink">{device.deviceName} signed in to your account</p>
      <p className="text-ink-muted">
        It can now use this computer, and your others that do not ask first. If this was not you,
        remove it and change your password.
      </p>
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={busy}
          onClick={() => useRemoteStore.getState().known(device.deviceId)}
          className={primaryButtonClass}
        >
          It was me
        </button>
        <button type="button" disabled={busy} onClick={() => void remove()} className={buttonClass}>
          Remove it
        </button>
        {joined.length > 1 && (
          <span className="ml-auto text-small text-ink-faint">{joined.length - 1} more</span>
        )}
      </div>
    </section>
  );
}
