// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * Phone notifications. The server chooses the words. A one-time code is never in the payload,
 * and this client has no way to answer or approve from the notice itself.
 */

import { bool, DecodeError, integer, object, optional, text, type Decoder } from "./decode.ts";

export type NoticeCategory =
  | "task"
  | "review"
  | "failure"
  | "desktopUpdate"
  | "workflow"
  | "agent"
  /** A device signed in to the account. Told only to a phone that registered with its `minor`. */
  | "device";

export interface NotificationPreferences {
  muted: boolean;
  task: boolean;
  review: boolean;
  failure: boolean;
  desktopUpdate: boolean;
  workflow: boolean;
  /**
   * Agents that need a person. An older server does not know it and leaves it out; saving
   * without it keeps what the server has.
   */
  agent?: boolean;
  /**
   * Agents that finished and were not looked at: the `agent` category's `finished` kind, with a
   * switch of its own. Left out by a server from before it, as `agent` is.
   */
  agentFinished?: boolean;
  /** A device that signed in to the account. Left out by a server from before it, as `agent` is. */
  device?: boolean;
}

export interface PushRegistration {
  platform: "apns" | "fcm";
  token: string;
  /**
   * The protocol minor this app speaks, so that it is sent only what it can open. A server from
   * before minor 17 refuses the field: leave it out there.
   */
  minor?: number;
}

export interface NoticeView {
  id: string;
  category: NoticeCategory;
  kind: string;
  title: string;
  body: string;
  deepLink: string;
  /** A workflow notice's run and step, and the computer that submitted it. */
  runId?: string;
  stepId?: string;
  /** An agent notice's workspace and terminal, as the computer's own ids. */
  workspaceId?: string;
  terminalId?: string;
  hostId?: string;
}

export interface ReachableReceipt {
  sent: number;
}

const category: Decoder<NoticeCategory> = (value, path) => {
  const name = text(32)(value, path);
  if (
    name === "task" ||
    name === "review" ||
    name === "failure" ||
    name === "desktopUpdate" ||
    name === "workflow" ||
    name === "agent" ||
    name === "device"
  ) {
    return name;
  }
  throw new DecodeError(path, "is not one this build knows");
};

export const notificationPreferences: Decoder<NotificationPreferences> = object({
  muted: bool,
  task: bool,
  review: bool,
  failure: bool,
  desktopUpdate: bool,
  workflow: bool,
  agent: optional(bool),
  agentFinished: optional(bool),
  device: optional(bool),
});

export const noticeView: Decoder<NoticeView> = object({
  id: text(80),
  category,
  kind: text(32),
  title: text(200),
  body: text(500),
  deepLink: text(300),
  runId: optional(text(128)),
  stepId: optional(text(128)),
  workspaceId: optional(text(128)),
  terminalId: optional(text(128)),
  hostId: optional(text(128)),
});

export const reachableReceipt: Decoder<ReachableReceipt> = object({
  sent: integer(0, 1_000_000),
});
