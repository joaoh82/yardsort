import { useEffect, useState } from "react";
import { buttonClass, primaryButtonClass } from "@/features/settings/fields";
import { errorMessage, hasCore, ipc } from "@/lib/ipc";
import { useRemoteStore } from "@/stores/remote";

/**
 * Said once, to a person who has a schedule or a trigger on: that they fire with Yardsort closed.
 * The core decides whether there is anybody to tell, and either answer settles it.
 */
export function RunsWhenClosed() {
  const [untold, setUntold] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The corner is taken: who signed in matters more, and this can wait.
  const joined = useRemoteStore((s) => s.joined.length > 0);

  useEffect(() => {
    if (!hasCore()) return;
    let gone = false;
    const look = () =>
      void ipc.settingsGet().then(
        (settings) => !gone && setUntold(settings.runsWhenClosedUntold),
        () => {},
      );
    // Listening first, so that one added as this looks is not missed.
    const listening = [ipc.onSchedulesChanged(look), ipc.onTriggersChanged(look)];
    void Promise.all(listening).then(look, look);
    return () => {
      gone = true;
      for (const one of listening) void one.then((stop) => stop()).catch(() => {});
    };
  }, []);

  if (!untold || joined) return null;

  const answer = async (on: boolean) => {
    setBusy(true);
    setError(null);
    try {
      setUntold((await ipc.settingsSaveRunsWhenClosed(on)).runsWhenClosedUntold);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section
      role="status"
      aria-label="Schedules and triggers run when Yardsort is closed"
      className="fixed right-3 bottom-10 z-30 grid w-100 max-w-[calc(100vw-1.5rem)] gap-2 rounded-md border border-line bg-raised p-4 shadow-xl shadow-black/40"
    >
      <p className="font-medium text-ink">Schedules and triggers now run when Yardsort is closed</p>
      <p className="text-ink-muted">
        They fire after you close the window, and from when you log in, while this computer is
        awake. You can change this in Settings → General.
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
          onClick={() => void answer(true)}
          className={primaryButtonClass}
        >
          That is fine
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void answer(false)}
          className={buttonClass}
        >
          Turn it off
        </button>
      </div>
    </section>
  );
}
