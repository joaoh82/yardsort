import type { ReactNode } from "react";

export const inputClass =
  "h-9 w-full rounded border border-line bg-canvas px-2 text-ink outline-none select-text focus:border-accent disabled:opacity-50";

export const buttonClass =
  "h-9 rounded border border-line px-3 text-ink-muted hover:border-accent hover:text-ink disabled:opacity-40 disabled:hover:border-line disabled:hover:text-ink-muted";

export const primaryButtonClass =
  "h-9 rounded bg-accent px-4 font-medium text-canvas disabled:opacity-40";

/** A section's name, above it. */
export const headingClass = "text-small font-semibold tracking-wider text-ink-muted uppercase";

/** One thing in a list, with its buttons at the end. */
export const rowClass = "flex min-h-11 items-center gap-3 rounded border border-line px-3 py-1.5";

/** A switch with what it does beside it, and what that means under that. */
export function Switch(props: {
  label: string;
  hint: ReactNode;
  on: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <label className="flex items-start gap-3">
      <input
        type="checkbox"
        role="switch"
        checked={props.on}
        disabled={props.disabled}
        onChange={(event) => props.onChange(event.target.checked)}
        className="peer sr-only"
      />
      <span
        aria-hidden
        className="mt-0.5 flex h-4.5 w-8 shrink-0 items-center rounded-full bg-line p-0.5 transition-colors peer-checked:bg-accent peer-focus-visible:ring-2 peer-focus-visible:ring-accent peer-disabled:opacity-50 peer-checked:[&>span]:translate-x-3.5 peer-checked:[&>span]:bg-canvas"
      >
        <span className="size-3.5 rounded-full bg-ink-muted transition-transform" />
      </span>
      <span>
        {props.label}
        <span className="block text-ink-faint">{props.hint}</span>
      </span>
    </label>
  );
}

/**
 * A labelled form row. Only the label text and the control live inside `<label>`, so the
 * control's accessible name is exactly the label: hints, errors and side buttons sit outside.
 */
export function Field(props: {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  /** Rendered beside the control, e.g. a "Browse…" button. */
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="grid content-start gap-1">
      <div className="flex items-end gap-2">
        <label className="grid min-w-0 flex-1 gap-1">
          <span className="text-ink-muted">{props.label}</span>
          {props.children}
        </label>
        {props.trailing}
      </div>
      {props.error ? (
        <span role="alert" className="text-small text-red-400">
          {props.error}
        </span>
      ) : (
        props.hint && <span className="text-small text-ink-faint">{props.hint}</span>
      )}
    </div>
  );
}
