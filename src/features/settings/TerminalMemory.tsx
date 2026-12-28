import { useState } from "react";
import { errorMessage, ipc, type SettingsInfo, type TerminalMemoryDto } from "@/lib/ipc";
import { buttonClass, Field, inputClass, Switch } from "./fields";

const gigabytes = (mb: number) => `${Math.round(mb / 1024)} GB`;

/**
 * The memory every terminal's programs may use together. Shown only where it can be limited, which
 * the core says. Saved on its own, and in force at once for the agents already at work.
 */
export function TerminalMemory({
  memory,
  onSaved,
}: {
  memory: TerminalMemoryDto;
  onSaved: (settings: SettingsInfo) => void;
}) {
  const [percent, setPercent] = useState(String(memory.percent));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const wanted = Number(percent);
  const valid =
    Number.isInteger(wanted) && wanted >= memory.minPercent && wanted <= memory.maxPercent;

  const save = async (limit: boolean, share: number) => {
    setSaving(true);
    setError(null);
    try {
      onSaved(await ipc.settingsSaveTerminalMemory(limit, share));
    } catch (reason) {
      setError(errorMessage(reason));
      // It may be saved and only not in force yet: show what the file says now.
      await ipc.settingsGet().then(onSaved, () => undefined);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="grid gap-2">
      <Switch
        label="Limit the memory agents and their builds use together"
        hint="When they reach it, Linux ends one program, usually the largest, such as a compiler, and the others go on. Off, builds running side by side can use all the memory and slow the whole computer."
        on={memory.limit}
        disabled={saving}
        // The percentage as saved: one being typed is not what was asked for here.
        onChange={(on) => void save(on, memory.percent)}
      />
      {memory.limit && (
        <div className="pl-11">
          <Field
            label="Limit, in percent of this computer's memory"
            error={
              valid ? null : `A whole number between ${memory.minPercent} and ${memory.maxPercent}.`
            }
            hint={`${gigabytes((memory.totalMb / 100) * wanted)} of ${gigabytes(memory.totalMb)}.`}
            trailing={
              <button
                type="button"
                disabled={saving || !valid || wanted === memory.percent}
                onClick={() => void save(true, wanted)}
                className={buttonClass}
              >
                Set limit
              </button>
            }
          >
            <input
              type="number"
              min={memory.minPercent}
              max={memory.maxPercent}
              value={percent}
              onChange={(event) => setPercent(event.target.value)}
              // Enter would save the form around this, which is not where the limit is.
              onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault();
                if (!saving && valid && wanted !== memory.percent) void save(true, wanted);
              }}
              className={`${inputClass} w-24`}
            />
          </Field>
        </div>
      )}
      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}
    </div>
  );
}
