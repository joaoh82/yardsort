// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * A server, as far as these screens ask one, answering through `fetch`. Its answers are read by
 * the real protocol client, so a shape it gets wrong fails there. What the real server does is
 * tested in `test/lib/`, against the real server.
 */

import { createHash, webcrypto } from "node:crypto";

import { type Crypto, encodeFrame, type Socket } from "@yardsort/remote-client";

import type { Env } from "../../src/lib/accounts";

export const ADDRESS = "https://remote.example.com/";

interface Device {
  id: string;
  name: string;
  kind: string;
  platform: string;
  createdAt: number;
  lastSeenAt: number | null;
  revokedAt: number | null;
}

interface Grant {
  id: string;
  host: string;
  hostName: string;
  device: string;
  deviceName: string;
  state: string;
  requested: string[];
  scopes: string[];
  projects: { kind: "all" } | null;
  createdAt: number;
  decidedAt: number | null;
  expiresInMs: number | null;
}

/** What a computer has none of. */
class NotThere extends Error {}

export class FakeServer {
  name = "Example Remote";
  server = "srv-example";
  /** Who signs in, as the identity provider says; `null` for a server that does not say. */
  email: string | null = "ana@example.com";
  /** The refresh credential in force for each device, by device id. */
  refresh = new Map<string, string>();
  devices: Device[] = [
    {
      id: "dev-workstation",
      name: "Workstation",
      kind: "computer",
      platform: "linux",
      createdAt: 1_700_000_000_000,
      lastSeenAt: 1_700_000_100_000,
      revokedAt: null,
    },
  ];
  /** Every request, by method and path. */
  asked: string[] = [];
  /** When set, the server cannot be reached. */
  down = false;
  /** When set, access is refused, as the server does for access that has lapsed. */
  refuseAccess = false;
  /** When set, the device list is answered only after this. */
  devicesAfter: Promise<void> | null = null;
  /**
   * Its protocol minor. From 17 on it says which device each computer is and whether it is there,
   * and a device asks for access with no code.
   */
  minor = 4;
  /** The computers that let a device in as it asks, rather than asking their person first. */
  letsIn = new Set<string>();
  /** The computers on the account. */
  hosts = [
    {
      id: "host-work",
      name: "Workstation",
      createdAt: 1_700_000_000_000,
      lastSeenAt: 1_700_000_100_000,
      current: false,
    },
  ];
  /** Every grant and request. */
  grants: Grant[] = [];
  /** The notices a phone may open, by id, as the server's read answers them. */
  notices = new Map<string, Record<string, unknown>>();
  /**
   * What the account is set to receive, as the server answers it. A server from before a
   * switch leaves it out: delete the field. Null for one from before any of this.
   */
  preferences: Record<string, boolean> | null = {
    muted: false,
    task: true,
    review: true,
    failure: true,
    desktopUpdate: true,
    workflow: true,
    agent: true,
    agentFinished: true,
  };
  /** Each replacement of them a phone sent, as it came. */
  savedPreferences: Record<string, boolean>[] = [];
  /** What a pairing may redeem, by what it presents. Each goes once. */
  offers = new Set<string>(["ABCD2345"]);
  /** Every offer presented to this server, as it was presented. */
  presented: string[] = [];
  /** Offers answered only after their promise. */
  pairAfter = new Map<string, Promise<void>>();
  /** When set, a merge is done at once and answered only after this. */
  mergeAfter: Promise<void> | null = null;
  /** Computers the relay says are offline. */
  offline = new Set<string>();
  /** What a computer answers through a channel. */
  computer = {
    projects: [{ id: "project-1", name: "demo", missing: false }],
    workspaces: [
      {
        id: "workspace-1",
        project: "project-1",
        name: "fix-login",
        kind: "worktree",
        branch: { label: "ys/fix-login", detached: false, unborn: false },
        archived: false,
        missing: false,
        tasks: [],
        runningSessions: 1,
      },
    ],
    /** A second page of workspaces, when set. */
    moreWorkspaces: null as null | Record<string, unknown>[],
    /** The projects of the second page's workspaces. */
    moreProjects: [] as Record<string, unknown>[],
    sessions: [
      {
        id: "session-1",
        workspace: "workspace-1",
        harness: "claude",
        model: "a-model",
        effort: null,
        title: "The login page times out",
        forkedFrom: null,
        startedAt: 1_700_000_000_000,
        endedAt: null,
        exitCode: null,
        process: "running",
        terminal: {
          id: "terminal-1",
          activity: "quiet",
          idleMs: 180_000,
          size: { cols: 80, rows: 24 },
          exitCode: null,
        },
      },
    ],
    endedSessions: [] as Record<string, unknown>[],
    terminals: [] as Record<string, unknown>[],
    terminalEpoch: 1,
    terminalSize: { cols: 120, rows: 40 },
    terminalScreen: "the screen as it is",
    events: [event("event-1", "process.started", { harness: "claude", model: "a-model" })],
    olderEvents: null as null | Record<string, unknown>[],
    notes: [
      {
        id: "note-1",
        project: "project-1",
        text: "Migrations are append-only.",
        author: "ana",
        harness: null,
        createdAt: 1_700_000_000_000,
        updatedAt: 1_700_000_000_000,
      },
    ],
    /** Operations refused, as a computer refuses what a grant does not reach. */
    refuses: new Map<string, string>(),
    /** What it says it answers beyond reading and terminals: nothing, as before minor 5. */
    capabilities: [] as string[],
    harnesses: [
      { id: "claude", name: "Claude Code" },
      { id: "codex", name: "Codex" },
    ],
    /** Where an upload lands. */
    uploadPath: "/home/ana/My Data/uploads/workspace-1/1-photo.jpg",
    /** What `conversation.read` answers, by conversation: its turns, oldest first. */
    turns: [
      {
        n: 1,
        at: 1_700_000_000_000,
        user: "Add an --imperial option to weather-cli",
        said: [
          "Units go through render.js.",
          "I added the `--imperial` flag.\n\n- `src/cli.js` parses it",
        ],
        cut: false,
      },
    ] as Record<string, unknown>[],
    /** The questions its agent has open. */
    asks: [] as Record<string, unknown>[],
    /** Smoke test runs waiting for a person, oldest first, as `test.waiting` shows the first. */
    tests: [] as Record<string, unknown>[],
    /** The pull requests it last read, in its order, as `pull.list` gives them. */
    pulls: [] as Record<string, unknown>[],
    /** What `pull.describe` adds to one: its checks and reviewers, by `followed#number`. */
    pullDetails: {} as Record<string, Record<string, unknown>>,
    /** How many more answers say it is still reading them from the forge. */
    pullsReading: 0,
    /** Its Notifications list, as `notification.list` gives it: what waits first. */
    notifications: [] as Record<string, unknown>[],
    /** Whether that list says it was cut to what one answer carries. */
    notificationsCut: false,
    /** What `workspace.publish` answers: where a workspace stands, with its pull request. */
    publish: null as Record<string, unknown> | null,
  };
  /** Another computer's Notifications list, by its id: one not named has `computer`'s. */
  listsOf = new Map<string, Record<string, unknown>[]>();
  /** What `notification.seen` was sent, each as it came, with the computer it was sent to. */
  seen: { host: string; ids: string[]; all: boolean }[] = [];
  /** Sockets told when their computer's list changes. */
  #listFollowers = new Set<Socket>();
  /** The questions answered, each as it came. */
  answers: { ask: string; decision: string }[] = [];
  /** What `test.decide` was sent. */
  decisions: { run: string; contentHash: string; decision: string }[] = [];
  /** What was uploaded, each as it came. */
  uploads: { workspace: string; name: string; size: number; bytes: number[] }[] = [];
  /** Every operation a computer was asked, in order. */
  operations: { op: string; params: Record<string, unknown> | undefined }[] = [];
  /** The sockets open. */
  relaySockets = new Set<Socket>();
  /** Which computer each open relay socket reaches. */
  #hostOf = new Map<Socket, string>();
  /** Where each attachment asked to resume from, in order. */
  attaches: ({ epoch: number; seq: number } | null)[] = [];
  /** Each request for control: whether it was a take-over. */
  acquires: boolean[] = [];
  releases = 0;
  inputs: { data: string; paste: boolean }[] = [];
  resizes: { cols: number; rows: number }[] = [];
  /** Answer `GET /v1/account/export`, as a server that can export does. */
  exports = true;
  /** List `account.delete` and answer `POST /v1/account/delete`, as a server that can delete does. */
  deletes = true;
  /** The bodies of each deletion asked for. */
  deletions: unknown[] = [];
  /** The account was deleted: every credential is refused, saying why. */
  deleted = false;
  /** Answer requests for control as if someone else held it. */
  refuseControl = false;
  /** Operations taken and never answered, as when a link goes quiet just after one. */
  unanswered = new Set<string>();
  #watching = new Map<Socket, { stream: number; epoch: number; seq: number }>();
  #nextStream = 1;
  /** Sockets with a subscription open, to tell of what is recorded. */
  #following = new Map<Socket, number>();
  /** How many relay sockets are open, and how many ever were. */
  sockets = { open: 0, ever: 0 };
  #issued = 0;

  fetch = (async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = new URL(typeof input === "string" ? input : input.toString());
    const method = init?.method ?? "GET";
    this.asked.push(`${method} ${url.pathname}`);
    if (this.down) throw new TypeError("Network request failed");
    const access = /^Bearer access-(.+)$/.exec(
      new Headers(init?.headers).get("authorization") ?? "",
    )?.[1];
    const signedIn = access ? this.devices.find((d) => d.id === access && !d.revokedAt) : undefined;

    if (method === "GET" && url.pathname === "/v1/server") {
      return Response.json({
        server: this.server,
        name: this.name,
        protocol: { major: 1, minor: this.minor },
        issuer: "https://auth.example.com",
        capabilities: this.deletes ? ["account.export", "account.delete"] : ["account.export"],
      });
    }
    if (this.deleted && (access || url.pathname === "/v1/token")) {
      return Response.json(
        {
          code: "unauthenticated",
          message: "This account was deleted from the server.",
          retryable: false,
          reason: "accountDeleted",
        },
        { status: 401 },
      );
    }
    if (method === "POST" && url.pathname === "/v1/token") {
      const body = JSON.parse(String(init?.body));
      if (body.grant === "signIn") {
        const id = `dev-phone-${++this.#issued}`;
        this.devices.unshift({
          id,
          name: body.device.name,
          kind: body.device.kind,
          platform: body.device.platform,
          createdAt: 1_700_000_200_000,
          lastSeenAt: null,
          revokedAt: null,
        });
        // Only a sign-in says who signed in; a refresh never does.
        return this.#issue(id, this.email);
      }
      const device = [...this.refresh].find(([, r]) => r === body.refresh)?.[0];
      if (!device || this.devices.find((d) => d.id === device)?.revokedAt) {
        return refused("This device is signed out.");
      }
      return this.#issue(device);
    }
    if (!signedIn) return refused("Sign in first.");
    if (this.refuseAccess) return refused("It has lapsed.");
    if (method === "POST" && url.pathname === "/v1/account/delete" && this.deletes) {
      this.deletions.push(JSON.parse(String(init?.body)));
      this.deleted = true;
      return Response.json({ devices: this.devices.length, hosts: this.hosts.length, records: 3 });
    }
    if (method === "GET" && url.pathname === "/v1/devices") {
      await this.devicesAfter;
      return Response.json({
        devices: this.devices.map((d) => ({ ...d, current: d.id === signedIn.id })),
      });
    }
    const notice = /^\/v1\/notifications\/([0-9a-f-]{36})$/.exec(url.pathname)?.[1];
    if (method === "GET" && notice) {
      const view = this.notices.get(notice);
      return view
        ? Response.json(view)
        : Response.json(
            { code: "not_found", message: "Not found.", retryable: false },
            { status: 404 },
          );
    }
    if (url.pathname === "/v1/notifications/preferences" && this.preferences) {
      if (method === "GET") return Response.json(this.preferences);
      if (method === "POST") {
        const sent = JSON.parse(String(init?.body)) as Record<string, boolean>;
        this.savedPreferences.push(sent);
        // What a phone leaves out, the server keeps as it was.
        this.preferences = { ...this.preferences, ...sent };
        return new Response(null, { status: 204 });
      }
    }
    if (method === "GET" && url.pathname === "/v1/account/export") {
      if (!this.exports) {
        return Response.json(
          { code: "not_found", message: "Nothing is there.", retryable: false },
          { status: 404 },
        );
      }
      const after = url.searchParams.get("after");
      const note = (id: string) => ({ kind: "note", id, body: { text: `note ${id}` } });
      return Response.json(
        after === null
          ? {
              account: {
                subject: "ana",
                devices: this.devices.map((d) => ({ ...d, current: d.id === signedIn.id })),
                hosts: this.hosts,
              },
              records: [note("a"), note("b")],
              next: "b",
            }
          : { records: [note("c")] },
      );
    }
    if (method === "GET" && url.pathname === "/v1/hosts") {
      return Response.json({
        hosts: this.hosts.map((h) =>
          this.minor >= 17
            ? { ...h, device: `dev-of-${h.id}`, online: !this.offline.has(h.id) }
            : h,
        ),
      });
    }
    if (method === "GET" && url.pathname === "/v1/grants") {
      return Response.json({ grants: this.grants.filter((g) => g.device === signedIn.id) });
    }
    if (method === "POST" && url.pathname === "/v1/pairings") {
      const { offer, scopes } = JSON.parse(String(init?.body));
      this.presented.push(offer.value);
      await this.pairAfter.get(offer.value);
      if (!this.offers.delete(offer.value.replace(/-/g, ""))) {
        return Response.json(
          {
            code: "not_found",
            message: "That pairing code is wrong or has expired. Ask the host for a new one.",
            retryable: false,
          },
          { status: 404 },
        );
      }
      const host = this.hosts[0] as (typeof this.hosts)[number];
      const grant: Grant = {
        id: `grant-${this.grants.length + 1}`,
        host: host.id,
        hostName: host.name,
        device: signedIn.id,
        deviceName: signedIn.name,
        state: "pending",
        requested: scopes,
        scopes: [],
        projects: null,
        createdAt: 1_700_000_200_000,
        decidedAt: null,
        expiresInMs: 300_000,
      };
      this.grants.push(grant);
      return Response.json(grant);
    }
    const wanted = /^\/v1\/hosts\/([^/]+)\/access$/.exec(url.pathname)?.[1];
    const askedOf = this.minor >= 17 ? this.hosts.find((h) => h.id === wanted) : undefined;
    if (method === "POST" && askedOf) {
      const last = this.grants.findLast((g) => g.host === askedOf.id && g.device === signedIn.id);
      if (last?.state === "pending" || last?.state === "approved") return Response.json(last);
      if (last?.state === "denied" || last?.state === "revoked") {
        return Response.json(
          { code: "forbidden", message: "Refused or taken back.", retryable: false },
          { status: 403 },
        );
      }
      const grant: Grant = {
        id: `grant-${this.grants.length + 1}`,
        host: askedOf.id,
        hostName: askedOf.name,
        device: signedIn.id,
        deviceName: signedIn.name,
        state: "pending",
        requested: JSON.parse(String(init?.body)).scopes,
        scopes: [],
        projects: null,
        createdAt: 1_700_000_200_000 + this.grants.length,
        decidedAt: null,
        expiresInMs: 300_000,
      };
      this.grants.push(grant);
      // Asked and not answered yet, as the real one says; a computer that lets it in does so next.
      const answer = Response.json(grant);
      if (this.letsIn.has(askedOf.id)) this.answer("approved");
      return answer;
    }
    const oneGrant = /^\/v1\/grants\/([^/]+)(\/revoke)?$/.exec(url.pathname);
    if (oneGrant) {
      const grant = this.grants.find((g) => g.id === oneGrant[1]);
      if (grant && oneGrant[2] && method === "POST") {
        grant.state = "revoked";
        return new Response(null, { status: 204 });
      }
      if (grant && method === "GET") return Response.json(grant);
    }
    if (method === "POST" && url.pathname === "/v1/relay/tickets") {
      const { host } = JSON.parse(String(init?.body));
      return Response.json({ ticket: `ticket-${host}`, expiresInMs: 60_000 });
    }
    const revoke = /^\/v1\/devices\/([^/]+)\/revoke$/.exec(url.pathname);
    if (method === "POST" && revoke) {
      this.revoke(revoke[1] as string);
      return new Response(null, { status: 204 });
    }
    return Response.json(
      { code: "not_found", message: "No such thing.", retryable: false },
      { status: 404 },
    );
  }) as typeof fetch;

  /** The person at the computer answering the newest request. */
  answer(state: "approved" | "denied" | "expired"): void {
    const grant = this.grants.at(-1);
    if (!grant) throw new Error("nobody asked");
    grant.state = state;
    grant.expiresInMs = null;
    if (state === "approved") {
      grant.scopes = grant.requested;
      grant.projects = { kind: "all" };
    }
  }

  /** A relay and the computers behind it, as far as opening a channel goes. */
  socket = (): Socket => {
    let stage: "greeting" | "hello" | "open" = "greeting";
    let host = "";
    const socket: Socket = {
      binaryType: "",
      readyState: 0,
      onopen: null,
      onmessage: null,
      onclose: null,
      onerror: null,
      send: (data) => {
        setTimeout(() => {
          const say = (value: unknown) => socket.onmessage?.({ data: JSON.stringify(value) });
          if (stage === "greeting") {
            host = String(JSON.parse(data).ticket).replace("ticket-", "");
            this.#hostOf.set(socket, host);
            if (this.offline.has(host)) {
              say({
                refused: { code: "host_offline", message: "It is offline.", retryable: true },
              });
              return;
            }
            stage = "hello";
            say({ connected: { host } });
          } else if (stage === "hello") {
            stage = "open";
            const protocol = { major: 1, minor: 4 };
            say({
              welcome: {
                protocol,
                host: {
                  host,
                  name: this.hosts.find((h) => h.id === host)?.name ?? "Workstation",
                  platform: "linux",
                  appVersion: "0",
                  protocol,
                  capabilities: this.computer.capabilities,
                },
              },
            });
          } else {
            const { requestId, op, params } = JSON.parse(data);
            this.operations.push({ op, params });
            const refusal = this.computer.refuses.get(op);
            if (op === "pull_request.merge" && this.mergeAfter) {
              const answer = this.#answered(requestId, op, params, socket);
              void this.mergeAfter.then(() => say(answer));
              return;
            }
            if (this.unanswered.has(op)) {
              this.#answer(op, params, socket);
              return;
            }
            say(
              op === "terminal.acquire" && this.refuseControl
                ? {
                    requestId,
                    error: { code: "control_conflict", message: "Held.", retryable: false },
                  }
                : refusal
                  ? { requestId, error: { code: "forbidden", message: refusal, retryable: false } }
                  : this.#answered(requestId, op, params, socket),
            );
          }
        }, 0);
      },
      close: (code = 1000) => {
        this.relaySockets.delete(socket);
        this.#hostOf.delete(socket);
        this.#following.delete(socket);
        this.#listFollowers.delete(socket);
        this.#watching.delete(socket);
        this.sockets.open -= 1;
        setTimeout(() => socket.onclose?.({ code, reason: "" }), 0);
      },
    };
    this.relaySockets.add(socket);
    this.sockets.open += 1;
    this.sockets.ever += 1;
    setTimeout(() => socket.onopen?.({}), 0);
    return socket;
  };

  /** The relay closing every channel to `host`, as it does with 4003 for anything revoked. */
  closeChannelsTo(host: string, code: number): void {
    for (const [socket, to] of [...this.#hostOf]) if (to === host) socket.close(code);
  }

  /** A computer's response to one request: its answer, or that it has no such thing. */
  #answered(requestId: string, op: string, params: Record<string, never>, socket: Socket): unknown {
    try {
      return { requestId, result: this.#answer(op, params, socket) };
    } catch (error) {
      if (!(error instanceof NotThere)) throw error;
      return { requestId, error: { code: "not_found", message: "Not found.", retryable: false } };
    }
  }

  /** A computer's answer to one operation. */
  #answer(op: string, params: Record<string, never>, socket: Socket): unknown {
    const { computer } = this;
    switch (op) {
      case "workspace.list":
        return params.cursor
          ? {
              kind: "workspaces",
              projects: computer.moreProjects,
              workspaces: computer.moreWorkspaces,
              next: null,
            }
          : {
              kind: "workspaces",
              projects: computer.projects,
              workspaces: computer.workspaces,
              next: computer.moreWorkspaces ? "k1.more" : null,
            };
      case "workspace.describe":
        return {
          kind: "workspace",
          workspace: computer.workspaces[0],
          project: computer.projects[0],
        };
      case "session.list":
        return {
          kind: "sessions",
          sessions: params.includeEnded
            ? [...computer.sessions, ...computer.endedSessions]
            : computer.sessions,
          terminals: computer.terminals,
          next: null,
        };
      case "activity.list":
        return params.cursor
          ? { kind: "activity", events: computer.olderEvents, older: null, newer: "a1.n1" }
          : {
              kind: "activity",
              events: computer.events,
              older: computer.olderEvents ? "a1.older" : null,
              newer: "a1.n1",
            };
      case "activity.subscribe":
        this.#following.set(socket, this.#following.size + 1);
        return { kind: "subscribed", subscription: this.#following.get(socket), newer: "a1.n1" };
      case "activity.unsubscribe":
        this.#following.delete(socket);
        return { kind: "done" };
      case "terminal.attach": {
        const resume = params.resumeAfter as unknown as { epoch: number; seq: number } | null;
        // A resume in the terminal's own epoch goes on from there. Otherwise, a snapshot.
        const resumed = resume !== null && resume.epoch === computer.terminalEpoch;
        const stream = this.#nextStream;
        this.#nextStream += 1;
        const seq = resumed ? resume.seq : 5;
        const watching = { stream, epoch: computer.terminalEpoch, seq };
        this.#watching.set(socket, watching);
        this.attaches.push(resume);
        if (!resumed) {
          setTimeout(() => {
            socket.onmessage?.({
              data: encodeFrame({
                stream,
                position: { epoch: watching.epoch, seq },
                bytes: new TextEncoder().encode(computer.terminalScreen),
              }).buffer as ArrayBuffer,
            });
          }, 0);
        }
        return {
          kind: "attached",
          stream,
          start: resumed ? "resumed" : "snapshot",
          position: { epoch: watching.epoch, seq },
          size: computer.terminalSize,
          controller: { kind: "nobody" },
        };
      }
      case "terminal.detach":
        this.#watching.delete(socket);
        return { kind: "done" };
      case "terminal.acquire": {
        this.acquires.push(params.takeOver as unknown as boolean);
        return { kind: "lease", id: "lease-1", generation: 1, ttlMs: 30000, renewEveryMs: 10000 };
      }
      case "terminal.renew":
        return { kind: "lease", id: "lease-1", generation: 1, ttlMs: 30000, renewEveryMs: 10000 };
      case "terminal.release":
        this.releases += 1;
        return { kind: "done" };
      case "terminal.input":
        this.inputs.push({
          data: params.data as unknown as string,
          paste: params.paste as unknown as boolean,
        });
        return { kind: "done" };
      case "terminal.resize":
        this.resizes.push(params.size as unknown as { cols: number; rows: number });
        return { kind: "done" };
      case "memory.list":
        return { kind: "memory", notes: computer.notes, next: null };
      case "conversation.read": {
        const from = params.from as unknown as number | undefined;
        return {
          kind: "conversation",
          session: params.session,
          total: computer.turns.length,
          turns:
            from === undefined
              ? computer.turns
              : computer.turns.filter((t) => (t.n as number) >= from),
          asks: computer.asks,
          answersAsks: true,
        };
      }
      case "approval.answer":
        this.answers.push({
          ask: params.ask as unknown as string,
          decision: params.decision as unknown as string,
        });
        computer.asks = computer.asks.filter((a) => a.id !== (params.ask as unknown as string));
        return { kind: "done" };
      case "test.waiting":
        return {
          kind: "testsWaiting",
          ...(computer.tests[0] ? { first: computer.tests[0] } : {}),
          behind: Math.max(0, computer.tests.length - 1),
        };
      case "test.decide":
        this.decisions.push({
          run: params.run as unknown as string,
          contentHash: params.contentHash as unknown as string,
          decision: params.decision as unknown as string,
        });
        computer.tests = computer.tests.filter((t) => t.run !== (params.run as unknown as string));
        return { kind: "done" };
      case "pull.list": {
        const of = (params.of as unknown as string | undefined) ?? "workspaces";
        const reading = computer.pullsReading > 0;
        if (reading) computer.pullsReading -= 1;
        const all = computer.pulls as { state: string; workspaces: string[] }[];
        return {
          kind: "pulls",
          pulls: all.filter((pull) =>
            of === "workspaces" ? pull.workspaces.length > 0 : pull.state === of,
          ),
          next: null,
          open: all.filter((pull) => pull.state === "open").length,
          reading,
        };
      }
      case "pull.describe": {
        const pull = computer.pulls.find(
          (held) =>
            held.project === (params.project as unknown as string) &&
            held.number === (params.number as unknown as number) &&
            (held.followed ?? null) ===
              ((params.followed as unknown as string | undefined) ?? null),
        );
        if (!pull) throw new NotThere();
        return {
          kind: "pull",
          pull,
          checks: [],
          moreChecks: 0,
          reviews: [],
          waitingOn: [],
          ...computer.pullDetails[`${pull.followed ?? ""}#${pull.number}`],
        };
      }
      case "notification.list": {
        const rows = this.#listOf(socket);
        const count = (part: string) => rows.filter((row) => row.part === part).length;
        return {
          kind: "notifications",
          notifications: rows,
          needs: count("needs"),
          finished: count("finished"),
          more: computer.notificationsCut,
        };
      }
      case "notification.seen": {
        const ids = params.ids as unknown as string[];
        const all = params.all as unknown as boolean;
        this.seen.push({ host: this.#hostOf.get(socket) ?? "", ids, all });
        for (const row of this.#listOf(socket)) {
          if (row.part === "finished" && (all || ids.includes(row.id as string))) {
            row.part = "earlier";
            row.settledAt = 1_700_000_400_000;
          }
        }
        this.listChanged();
        return { kind: "done" };
      }
      case "notification.follow":
        this.#listFollowers.add(socket);
        return { kind: "done" };
      case "notification.unfollow":
        this.#listFollowers.delete(socket);
        return { kind: "done" };
      case "workspace.publish":
        if (!computer.publish) throw new NotThere();
        return { kind: "publish", ahead: 0, behind: 0, ...computer.publish };
      case "pull_request.merge": {
        const pull = computer.pulls.find((held) => held.number === params.number) as
          Record<string, unknown> | undefined;
        if (pull) pull.state = "merged";
        return { kind: "done" };
      }
      case "harness.list":
        return { kind: "harnesses", harnesses: computer.harnesses };
      case "workspace.start":
      case "session.start":
        return {
          kind: "started",
          workspace: (params.workspace as unknown as string | undefined) ?? "workspace-1",
          terminal: "terminal-1",
          harness: (params.harness as unknown as string | undefined) ?? "claude",
        };
      case "session.resume":
        return {
          kind: "started",
          workspace: "workspace-1",
          terminal: "terminal-1",
          harness: "claude",
        };
      case "upload.begin":
        this.uploads.push({
          workspace: params.workspace as unknown as string,
          name: params.name as unknown as string,
          size: params.size as unknown as number,
          bytes: [],
        });
        return { kind: "upload", upload: this.uploads.length };
      case "upload.chunk": {
        const upload = this.uploads[(params.upload as unknown as number) - 1];
        if (!upload) throw new Error("no such upload");
        upload.bytes.push(...Buffer.from(params.data as unknown as string, "base64"));
        return upload.bytes.length < upload.size
          ? { kind: "done" }
          : { kind: "uploaded", upload: params.upload, path: computer.uploadPath };
      }
      default:
        return {
          kind: "host",
          host: "host-work",
          name: "Workstation",
          platform: "linux",
          appVersion: "0",
          protocol: { major: 1, minor: 4 },
          capabilities: computer.capabilities,
        };
    }
  }

  #listOf(socket: Socket): Record<string, unknown>[] {
    return this.listsOf.get(this.#hostOf.get(socket) ?? "") ?? this.computer.notifications;
  }

  /** A computer's list changing, told to whoever follows it. */
  listChanged(): void {
    for (const socket of this.#listFollowers) {
      setTimeout(
        () => socket.onmessage?.({ data: JSON.stringify({ event: "notifications.changed" }) }),
        0,
      );
    }
  }

  /** A terminal printing, to whoever is watching it. */
  print(text: string): void {
    for (const [socket, watching] of this.#watching) {
      watching.seq += 1;
      socket.onmessage?.({
        data: encodeFrame({
          stream: watching.stream,
          position: { epoch: watching.epoch, seq: watching.seq },
          bytes: new TextEncoder().encode(text),
        }).buffer as ArrayBuffer,
      });
    }
  }

  /** Who controls the terminal from now on, told to whoever is watching it. */
  controlNow(controller: Record<string, unknown>): void {
    for (const [socket, { stream }] of this.#watching) {
      socket.onmessage?.({
        data: JSON.stringify({ event: "terminal.control", stream, controller }),
      });
    }
  }

  /** The computer detaching whoever is watching, who fell behind, for a new snapshot. */
  needsSnapshot(): void {
    for (const [socket, { stream }] of this.#watching) {
      const error = { code: "resnapshot_required", message: "Behind.", retryable: true };
      socket.onmessage?.({ data: JSON.stringify({ event: "terminal.detached", stream, error }) });
    }
  }

  /** A terminal's program ending, told to whoever is watching it. */
  programEnded(exit: { code: number; success: boolean }): void {
    for (const [socket, { stream }] of this.#watching) {
      socket.onmessage?.({ data: JSON.stringify({ event: "terminal.exited", stream, exit }) });
    }
  }

  /** The computer recording something, told to whoever is following. */
  record(...events: Record<string, unknown>[]): void {
    for (const [socket, subscription] of this.#following) {
      socket.onmessage?.({
        data: JSON.stringify({ event: "activity.events", subscription, events, newer: "a1.n2" }),
      });
    }
  }

  /** Revoke a device, as another of the account's devices would. */
  revoke(id: string): void {
    const device = this.devices.find((d) => d.id === id);
    if (device) device.revokedAt = 1_700_000_300_000;
    this.refresh.delete(id);
  }

  #issue(device: string, email: string | null = null): Response {
    const refresh = `refresh-${device}-${++this.#issued}`;
    this.refresh.set(device, refresh);
    return Response.json({
      device,
      access: `access-${device}`,
      accessExpiresInMs: 3_600_000,
      refresh,
      ...(email ? { email } : {}),
    });
  }
}

/** What a computer that keeps a Notifications list, and says when it changes, answers. */
export const LIST_CAPABILITIES = [
  "notification.list",
  "notification.seen",
  "notification.follow",
  "notification.unfollow",
];

/** A row of a computer's Notifications list as it sends one: an agent that finished, unless said. */
export function notification(id: string, change: Record<string, unknown> = {}) {
  return {
    id,
    kind: "agent.finished",
    part: "finished",
    project: "project-1",
    projectName: "demo",
    workspace: "workspace-1",
    workspaceName: "fix-login",
    branch: "ys/fix-login",
    session: "session-1",
    title: "The login page times out",
    harness: "claude",
    terminal: "terminal-1",
    at: Date.now() - 4 * 60_000,
    workedMs: 12 * 60_000,
    ...change,
  };
}

/** An activity event as a computer sends it. */
export function event(id: string, kind: string, detail: Record<string, unknown> = {}) {
  return {
    id,
    workspace: "workspace-1",
    session: null,
    run: null,
    occurredAt: 1_700_000_000_000,
    kind,
    source: { producer: "app", method: "launcher", fidelity: "observed" },
    detail,
  };
}

function refused(message: string): Response {
  return Response.json({ code: "unauthenticated", message, retryable: false }, { status: 401 });
}

const crypto: Crypto = {
  random: (length) => webcrypto.getRandomValues(new Uint8Array(length)),
  // Not `subtle.digest`, which takes real time on a thread: these screens run under fake timers, so
  // `findBy` gives up after a few real milliseconds, and on a loaded runner the digest lost that race.
  sha256: async (data) => new Uint8Array(createHash("sha256").update(data).digest()),
};

export function envFor(server: FakeServer): Env {
  return {
    crypto,
    platform: "ios",
    userAgent: "yardsort-mobile/test (ios)",
    fetch: server.fetch,
    socket: server.socket,
  };
}
