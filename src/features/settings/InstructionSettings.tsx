import { useEffect, useState } from "react";
import {
  errorMessage,
  ipc,
  type HarnessInfo,
  type StandingInstruction,
  type StandingInstructionInfo,
} from "@/lib/ipc";
import { useHarnessStore } from "@/stores/harnesses";
import { buttonClass, inputClass, primaryButtonClass } from "./fields";

const chipClass =
  "rounded border border-line px-2 py-0.5 text-small text-ink-muted hover:border-accent hover:text-ink aria-pressed:border-accent aria-pressed:bg-raised aria-pressed:text-ink disabled:opacity-40";

/**
 * Standing instructions: the user's own rules, which Yardsort gives every agent it starts, or
 * the harnesses each names. The built-ins ship switched off; every one can be edited. The list
 * and what each says live in the core (`crate::instructions`); this only shows and saves them.
 */
export function InstructionSettings() {
  const harnesses = useHarnessStore((s) => s.harnesses);
  const [list, setList] = useState<StandingInstructionInfo[] | null>(null);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void useHarnessStore.getState().load();
    ipc.instructionsList().then(setList, (reason) => setError(errorMessage(reason)));
  }, []);

  if (!list) return <p className="p-5 text-ink-faint">{error ?? "Loading…"}</p>;

  const on = list.filter((item) => item.enabled).length;
  return (
    <div className="grid max-w-3xl gap-4 p-5">
      <div className="grid gap-1">
        <h3 className="font-semibold">Standing instructions</h3>
        <p className="text-ink-faint">
          Rules every agent you start here is given, so steps like fetching before new work or
          running the checks before saying it is done are not left to chance. They go into the
          agent&rsquo;s system prompt where its harness has one — Claude Code, Codex, Grok, OMP and
          Pi — and after your first message where it does not. Claude Code, OMP and Pi also receive
          changes when you resume or fork a conversation.{" "}
          {on === 0 ? "None is switched on." : `${on} switched on.`}
        </p>
      </div>

      <ul aria-label="Standing instructions" className="grid gap-3">
        {list.map((item) => (
          <li key={item.id}>
            <InstructionCard
              // One card per instruction for as long as it is listed: switching it on or off must
              // not throw away an edit still being made in it.
              key={item.id}
              item={item}
              harnesses={harnesses}
              onList={setList}
            />
          </li>
        ))}
        {adding && (
          <li>
            <InstructionCard
              item={{
                id: "",
                text: "",
                enabled: true,
                harnesses: [],
                builtin: false,
                modified: false,
              }}
              harnesses={harnesses}
              onList={(next) => {
                setList(next);
                setAdding(false);
              }}
              onCancel={() => setAdding(false)}
            />
          </li>
        )}
      </ul>

      {!adding && (
        <div>
          <button type="button" onClick={() => setAdding(true)} className={buttonClass}>
            Add instruction
          </button>
        </div>
      )}
    </div>
  );
}

function InstructionCard({
  item,
  harnesses,
  onList,
  onCancel,
}: {
  item: StandingInstructionInfo;
  harnesses: HarnessInfo[];
  onList: (next: StandingInstructionInfo[]) => void;
  /** Only for one being added: drop it unsaved. */
  onCancel?: () => void;
}) {
  const isNew = item.id === "";
  const [text, setText] = useState(item.text);
  const [chosen, setChosen] = useState<string[]>(item.harnesses);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const dirty =
    isNew || text.trim() !== item.text || chosen.join("\0") !== item.harnesses.join("\0");

  /** `keepDraft`: leave what is being typed alone, as switching it on or off does. */
  const run = async (action: () => Promise<StandingInstructionInfo[]>, keepDraft = false) => {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      onList(next);
      // After its own Save or Restore, the card shows what was saved.
      const saved = keepDraft ? undefined : next.find((other) => other.id === item.id);
      if (saved) {
        setText(saved.text);
        setChosen(saved.harnesses);
      }
      setConfirmDelete(false);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  const save = (next: StandingInstruction, keepDraft = false) =>
    run(() => ipc.instructionSave(next), keepDraft);

  const toggle = (id: string) =>
    setChosen((current) =>
      current.includes(id) ? current.filter((h) => h !== id) : [...current, id],
    );
  // Harnesses it names that are no longer configured stay visible, so they can be taken off.
  const unknown = chosen.filter((id) => !harnesses.some((h) => h.id === id));
  const label = isNew ? "New instruction" : item.text.split("\n")[0]!;
  // Save and Cancel, Restore default, or Delete: the row only when one of them is there.
  const actions = dirty || !item.builtin || item.modified;

  return (
    <div
      role="group"
      aria-label={label}
      className={`grid gap-2 rounded border border-line p-3 ${item.enabled || isNew ? "" : "opacity-80"}`}
    >
      <div className="flex items-center gap-2">
        {!isNew && (
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={item.enabled}
              disabled={busy}
              // The saved text and agents: a toggle never saves an edit still being made.
              onChange={(event) =>
                void save(
                  {
                    id: item.id,
                    text: item.text,
                    harnesses: item.harnesses,
                    enabled: event.target.checked,
                  },
                  true,
                )
              }
              className="accent-(--color-accent)"
            />
            <span className="text-ink-muted">Give to agents</span>
          </label>
        )}
        <span className="ml-auto text-micro text-ink-faint">
          {item.builtin
            ? item.modified
              ? "built in · changed"
              : "built in"
            : isNew
              ? ""
              : "yours"}
        </span>
      </div>

      {dirty && !isNew && (
        <p className="text-small text-ink-faint">
          The switch uses the saved text for{" "}
          {item.harnesses.length
            ? item.harnesses.map((id) => harnesses.find((h) => h.id === id)?.label ?? id).join(", ")
            : "every agent"}
          . Press Save to apply your edits.
        </p>
      )}
      <textarea
        aria-label="Instruction"
        value={text}
        rows={rowsFor(text)}
        placeholder="Always sync the main branch with the remote before starting new work."
        spellCheck
        autoFocus={isNew}
        onChange={(event) => setText(event.target.value)}
        className={`${inputClass} h-auto py-1.5 leading-snug`}
      />

      <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Given to">
        <span className="mr-1 text-small text-ink-faint">For</span>
        <button
          type="button"
          aria-pressed={chosen.length === 0}
          onClick={() => setChosen([])}
          className={chipClass}
        >
          Every agent
        </button>
        {harnesses.map((harness) => (
          <button
            key={harness.id}
            type="button"
            aria-pressed={chosen.includes(harness.id)}
            onClick={() => toggle(harness.id)}
            className={chipClass}
          >
            {harness.label}
          </button>
        ))}
        {unknown.map((id) => (
          <button
            key={id}
            type="button"
            aria-pressed
            title="This harness is no longer configured"
            onClick={() => toggle(id)}
            className={`${chipClass} line-through`}
          >
            {id}
          </button>
        ))}
      </div>

      {error && (
        <p role="alert" className="text-red-400 select-text">
          {error}
        </p>
      )}

      {actions && (
        <div className="flex flex-wrap items-center gap-2">
          {dirty && (
            <>
              <button
                type="button"
                disabled={busy || !text.trim()}
                onClick={() =>
                  void save({
                    id: item.id,
                    text,
                    harnesses: chosen,
                    enabled: item.enabled,
                  })
                }
                className={primaryButtonClass}
              >
                {isNew ? "Add" : "Save"}
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  if (onCancel) return onCancel();
                  setText(item.text);
                  setChosen(item.harnesses);
                  setError(null);
                }}
                className={buttonClass}
              >
                Cancel
              </button>
            </>
          )}
          <span className="flex-1" />
          {item.builtin && item.modified && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void run(() => ipc.instructionReset(item.id))}
              className={buttonClass}
            >
              Restore default
            </button>
          )}
          {!item.builtin &&
            !isNew &&
            (confirmDelete ? (
              <>
                <span className="text-ink-muted">Delete this instruction?</span>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void run(() => ipc.instructionReset(item.id))}
                  className={buttonClass}
                >
                  Delete
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => setConfirmDelete(false)}
                  className={buttonClass}
                >
                  Keep
                </button>
              </>
            ) : (
              <button
                type="button"
                disabled={busy}
                onClick={() => setConfirmDelete(true)}
                className={buttonClass}
              >
                Delete…
              </button>
            ))}
        </div>
      )}
    </div>
  );
}

/** Enough rows to show the whole text, wrapped at about the width of the card, up to eight. */
function rowsFor(text: string) {
  const lines = text
    .split("\n")
    .reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / 90)), 0);
  return Math.min(8, Math.max(2, lines));
}
