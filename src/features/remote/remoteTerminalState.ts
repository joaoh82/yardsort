import type { RemoteController, RemoteTerminalSeen } from "@/lib/ipc";

/** How the terminal stands, by what its channel last said. */
export interface RemoteState {
  controller: RemoteController | null;
  /** This computer has control: the view fits it, and typing goes there. */
  held: boolean;
  /** What the person should know about the last thing that happened to control. */
  notice: string | null;
  /** Not reached just now, and why. */
  away: string | null;
  /** It cannot be watched any more, and why. */
  gone: string | null;
  exit: { code: number; success: boolean } | null;
}

export const WATCHING: RemoteState = {
  controller: null,
  held: false,
  notice: null,
  away: null,
  gone: null,
  exit: null,
};

/** What one thing the channel said changes. */
export function seenBy(state: RemoteState, seen: RemoteTerminalSeen): RemoteState {
  switch (seen.kind) {
    case "reset":
    case "resized":
      return { ...state, away: null };
    case "controller":
      return { ...state, controller: seen.controller, away: null };
    case "exited":
      return { ...state, exit: { code: seen.code, success: seen.success } };
    case "held":
      return { ...state, held: true, notice: null };
    case "notHeld":
      return { ...state, held: false, notice: seen.why };
    case "away":
      return { ...state, away: seen.why };
    case "gone":
      return { ...state, held: false, gone: seen.why };
  }
}

/** Who else is typing there, in words: nothing while it is this computer, or nobody. */
export function typingText(state: RemoteState, hostName: string): string {
  if (state.held) return "";
  switch (state.controller?.kind) {
    case "local":
      return `Somebody is typing at ${hostName}.`;
    case "device":
      return `${state.controller.name || "Another device"} is typing.`;
    default:
      return "";
  }
}
