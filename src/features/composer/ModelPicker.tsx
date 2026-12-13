import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { ModelChoice } from "@/lib/ipc";

/** Rows drawn at once. An agent set up with a gateway lists hundreds; typing narrows them. */
const MAX_ROWS = 100;

/** Every word typed is somewhere in the model's name, id or alias, in any order. */
const matches = (model: ModelChoice, query: string) => {
  const text = `${model.name} ${model.id} ${model.alias ?? ""}`.toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word));
};

/** How well a model fits what was typed, best first: one typed in full comes before those that only
 *  contain it, as "Opus 5.5" does "opus 5", since Enter takes the first. */
const rank = (model: ModelChoice, query: string) => {
  if (model.id === query) return 0;
  const typed = query.toLowerCase();
  if (model.id.toLowerCase() === typed) return 1;
  return model.name.toLowerCase() === typed ? 2 : 3;
};

/** `id` is what is passed, when the name does not say it; `note` is said of a row with none. */
type Row = { value: string; name: string; id?: string; note?: string; title?: string };

const rowOf = (model: ModelChoice): Row => ({
  value: model.id,
  name: model.name,
  id: model.name === model.id ? undefined : model.id,
  title: model.description ?? undefined,
});

/**
 * Which model the agent starts with. The button says it by name; pressed, it lists the models
 * the agent has, to pick or to narrow by typing. One that is not listed can still be named: the
 * list is what the agent says, not a limit.
 */
export function ModelPicker({
  agent,
  value,
  onChange,
  models,
  asking = false,
  problem = null,
  maxLength,
  disabled,
}: {
  /** The agent's name, for what the list says about itself. */
  agent: string;
  /** What is passed to the agent; empty for its own default. */
  value: string;
  onChange: (model: string) => void;
  models: ModelChoice[];
  /** The agent has not answered yet: what is listed may grow. */
  asking?: boolean;
  /** Why the agent's own list is missing. */
  problem?: string | null;
  maxLength?: number;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  // `null` until the arrows or the pointer move it: the row chosen now, wherever the list puts it.
  const [index, setIndex] = useState<number | null>(null);
  const [at, setAt] = useState({ x: 0, y: 0 });
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const listId = useId();

  const chosen = value ? models.find((model) => model.id === value) : undefined;
  const shown = value ? (chosen?.name ?? value) : "default";

  const typed = query.trim();
  const found = typed
    ? models
        .filter((model) => matches(model, typed))
        .sort((a, b) => rank(a, typed) - rank(b, typed))
    : models;
  const listed = found.slice(0, MAX_ROWS);
  const rows: Row[] = [
    ...(typed ? [] : [{ value: "", name: "Default", note: "what the agent is set to" }]),
    // The one chosen now is always there, whether or not the agent lists it.
    ...(typed || !value || (chosen && listed.includes(chosen))
      ? []
      : [chosen ? rowOf(chosen) : { value, name: value, note: "as typed" }]),
    ...listed.map(rowOf),
    // Last, so that Enter takes a model the agent has when one matches.
    ...(typed && !models.some((model) => model.id === typed)
      ? [{ value: typed, name: `Use “${typed}”`, note: "as typed" }]
      : []),
  ];
  const ticked = (row: Row) => row.value === value;
  const active =
    index === null ? Math.max(0, rows.findIndex(ticked)) : Math.min(index, rows.length - 1);

  const show = () => {
    setQuery("");
    setIndex(null);
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };
  const choose = (row: Row | undefined) => {
    if (!row) return;
    onChange(row.value);
    close();
  };

  // Under the button, and inside the window: above it when there is no room below. Placed again
  // as the list grows or narrows, since its height is what decides.
  const height = rows.length;
  useLayoutEffect(() => {
    if (!open || !button.current || !panel.current) return;
    const from = button.current.getBoundingClientRect();
    const { offsetWidth, offsetHeight } = panel.current;
    const below = from.bottom + 4;
    const fits = below + offsetHeight + 4 <= window.innerHeight;
    setAt({
      x: Math.max(4, Math.min(from.left, window.innerWidth - offsetWidth - 4)),
      y: fits ? below : Math.max(4, from.top - offsetHeight - 4),
    });
  }, [open, height, asking, problem]);

  useEffect(() => {
    if (open)
      document.getElementById(`${listId}-${active}`)?.scrollIntoView?.({ block: "nearest" });
  }, [open, active, listId]);

  useEffect(() => {
    if (!open) return;
    const dismiss = () => setOpen(false);
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!panel.current?.contains(target) && !button.current?.contains(target)) dismiss();
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", dismiss);
    window.addEventListener("resize", dismiss);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", dismiss);
      window.removeEventListener("resize", dismiss);
    };
  }, [open]);

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape" || event.key === "Tab") {
      // The composer behind it gives up on Escape: this one closes the list and no more.
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setIndex((active + step + rows.length) % rows.length);
    } else if (event.key === "Enter") {
      // It is inside the composer's form, which Enter would otherwise start.
      event.preventDefault();
      choose(rows[active]);
    }
  };

  const note = asking
    ? `Asking ${agent} for its models…`
    : problem
      ? problem
      : found.length > MAX_ROWS
        ? `${MAX_ROWS} of ${found.length} shown: type to narrow them.`
        : null;

  return (
    <>
      <button
        ref={button}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`Model: ${shown}`}
        title={value && shown !== value ? `${shown} (${value})` : "The model the agent starts with"}
        disabled={disabled}
        onClick={() => (open ? close() : show())}
        className="flex h-9 max-w-64 min-w-36 items-center gap-2 rounded border border-line bg-canvas px-2 text-left text-ink outline-none focus:border-accent disabled:opacity-50"
      >
        <span className="truncate">{value ? shown : "model: default"}</span>
        <span aria-hidden className="ml-auto text-small text-ink-faint">
          ▾
        </span>
      </button>
      {open && (
        <div
          ref={panel}
          style={{ left: at.x, top: at.y }}
          className="fixed z-50 w-104 max-w-[calc(100vw-0.5rem)] overflow-hidden rounded-md border border-line bg-raised text-left shadow-xl shadow-black/40"
        >
          <input
            autoFocus
            role="combobox"
            aria-label="Find a model"
            aria-expanded="true"
            aria-controls={listId}
            aria-autocomplete="list"
            aria-activedescendant={`${listId}-${active}`}
            placeholder="Find a model, or type any name"
            value={query}
            maxLength={maxLength}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => {
              setQuery(event.target.value);
              setIndex(event.target.value.trim() ? 0 : null);
            }}
            onKeyDown={onKeyDown}
            className="w-full border-b border-line bg-transparent px-3 py-2 text-ink outline-none select-text"
          />
          <ul
            id={listId}
            role="listbox"
            aria-label="Models"
            className="max-h-72 overflow-y-auto py-1"
          >
            {rows.map((row, i) => (
              <li
                key={row.value}
                id={`${listId}-${i}`}
                role="option"
                aria-selected={i === active}
                title={row.title}
                onMouseMove={() => setIndex(i)}
                onClick={() => choose(row)}
                className={`flex cursor-pointer items-center gap-2 px-3 py-1.5 ${i === active ? "bg-line" : ""}`}
              >
                <span aria-hidden className="w-3 shrink-0 text-accent">
                  {ticked(row) ? "✓" : ""}
                </span>
                <span className="truncate text-ink">{row.name}</span>
                <span
                  className={`ml-auto max-w-[55%] truncate pl-3 text-small text-ink-faint ${row.id ? "font-mono" : ""}`}
                >
                  {row.id ?? row.note}
                </span>
              </li>
            ))}
          </ul>
          {note && (
            <p
              role="status"
              className="border-t border-line px-3 py-1.5 text-small break-words text-ink-faint"
            >
              {note}
            </p>
          )}
        </div>
      )}
    </>
  );
}
