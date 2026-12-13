// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The channel against a relay and a computer that misbehave on purpose, over a real WebSocket on
// this machine: going quiet, skipping a number, closing with each of the relay's codes, sending
// what no computer sends. The well-behaved path, against the real server and host, is in
// `server.test.ts`.

import { afterEach, describe, expect, test } from "bun:test";
import type { ServerWebSocket } from "bun";

import {
  type AttachmentEnd,
  ChannelClosed,
  type ChannelEnd,
  Client,
  ClientError,
  type ControlLoss,
  encodeFrame,
  type HostId,
  MAX_COMMIT_MESSAGE,
  MAX_FILE,
  MAX_FILE_CHUNK,
  MAX_OUTPUT_CHUNK,
  MAX_PULL_REQUEST_BODY,
  MAX_UPLOAD_CHUNK,
  openChannel,
  type ProjectId,
  Secret,
  type TerminalId,
  type WorkspaceId,
} from "../src/index.ts";

type Request = { requestId: string; op: string; params?: Record<string, unknown> };
type Host = (request: Request, socket: ServerWebSocket<Stage>) => void;
type Stage = { greeted: boolean; welcomed: boolean };

const servers: { stop(force?: boolean): void }[] = [];
afterEach(() => {
  for (const server of servers.splice(0)) server.stop(true);
});

const WELCOME = {
  welcome: {
    protocol: { major: 1, minor: 5 },
    host: {
      host: "h",
      name: "Pretend",
      platform: "linux",
      appVersion: "0",
      protocol: { major: 1, minor: 5 },
      capabilities: [],
    },
  },
};

/** A relay with one computer behind it, which answers each request as `host` says. */
function relay(host: Host, greeting: unknown = { connected: { host: "h" } }) {
  const asked: Request[] = [];
  const server = Bun.serve<Stage>({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request, server) {
      const path = new URL(request.url).pathname;
      if (path === "/v1/relay/tickets")
        return Response.json({ ticket: "a-ticket", expiresInMs: 60_000 });
      if (
        path === "/v1/relay" &&
        server.upgrade(request, { data: { greeted: false, welcomed: false } })
      ) {
        return undefined;
      }
      return new Response("no", { status: 404 });
    },
    websocket: {
      message(socket, message) {
        const value = JSON.parse(String(message)) as Record<string, unknown>;
        if (!socket.data.greeted) {
          expect(value).toEqual({ ticket: "a-ticket" });
          socket.data.greeted = true;
          socket.send(JSON.stringify(greeting));
          return;
        }
        if (!socket.data.welcomed) {
          expect(value.protocols).toEqual([1]);
          socket.data.welcomed = true;
          socket.send(JSON.stringify(WELCOME));
          return;
        }
        asked.push(value as Request);
        host(value as Request, socket);
      },
    },
  });
  servers.push(server);
  return { client: new Client(`http://127.0.0.1:${server.port}`), asked };
}

const answer = (socket: ServerWebSocket<Stage>, request: Request, result: unknown) =>
  socket.send(JSON.stringify({ requestId: request.requestId, result }));

/** Wait, briefly, for `done`. */
async function until(done: () => boolean): Promise<void> {
  for (let tries = 0; !done(); tries++) {
    if (tries > 200) throw new Error("it did not happen in time");
    await Bun.sleep(5);
  }
}

const HOST = "h" as HostId;
const TERMINAL = "t" as TerminalId;
const access = new Secret("access");

describe("opening", () => {
  test("a relay that refuses says why", async () => {
    const { client } = relay(() => {}, {
      refused: { code: "forbidden", message: "Not let in.", retryable: false },
    });
    const error = await openChannel(client, access, HOST, { client: "test/1" }).catch(
      (e: unknown) => e,
    );
    expect((error as ClientError).code).toBe("forbidden");
  });

  test("a greeting from another computer is not taken", async () => {
    const { client } = relay(() => {}, { connected: { host: "someone-else" } });
    const error = await openChannel(client, access, HOST, { client: "test/1" }).catch(
      (e: unknown) => e,
    );
    expect((error as ClientError).kind).toBe("unexpected");
  });
});

describe("liveness", () => {
  test("a computer that stops answering is taken to be gone, and what was asked fails", async () => {
    const { client, asked } = relay(() => {});
    const channel = await openChannel(client, access, HOST, {
      client: "test/1",
      probeAfterMs: 100,
      probeTimeoutMs: 100,
    });
    const waiting = channel.workspaces().catch((e: unknown) => e);
    const end = await channel.ended;
    expect(end.reason).toBe("silent");
    expect(await waiting).toBeInstanceOf(ChannelClosed);
    expect(asked.map((r) => r.op)).toEqual(["workspace.list", "host.describe"]);
  });

  test("a computer that answers is asked again after each quiet spell, and kept", async () => {
    const { client, asked } = relay((request, socket) =>
      answer(socket, request, { kind: "host", ...WELCOME.welcome.host }),
    );
    const channel = await openChannel(client, access, HOST, {
      client: "test/1",
      probeAfterMs: 60,
      probeTimeoutMs: 60,
    });
    await Bun.sleep(400);
    expect(channel.open).toBe(true);
    expect(asked.filter((r) => r.op === "host.describe").length).toBeGreaterThanOrEqual(3);
    channel.close();
    expect((await channel.ended).reason).toBe("closedHere");
  });

  test("checked at once, a dead link is found without waiting out the quiet spell", async () => {
    const { client, asked } = relay(() => {});
    const channel = await openChannel(client, access, HOST, {
      client: "test/1",
      probeAfterMs: 60_000,
      probeTimeoutMs: 60_000,
    });
    const started = Date.now();
    channel.check(100);
    expect((await channel.ended).reason).toBe("silent");
    expect(Date.now() - started).toBeLessThan(5_000);
    expect(asked.map((r) => r.op)).toEqual(["host.describe"]);
  });

  test("checked at once, a link that answers is kept", async () => {
    const { client } = relay((request, socket) =>
      answer(socket, request, { kind: "host", ...WELCOME.welcome.host }),
    );
    const channel = await openChannel(client, access, HOST, {
      client: "test/1",
      probeAfterMs: 60_000,
    });
    channel.check(100);
    await Bun.sleep(300);
    expect(channel.open).toBe(true);
    channel.close();
  });

  test("a lease's renewals going unanswered do not keep a dead channel open", async () => {
    // The computer grants the lease and then hears nothing more: renewals go out, nothing comes.
    const { client, asked } = relay((request, socket) => {
      if (request.op === "terminal.acquire") {
        answer(socket, request, {
          kind: "lease",
          id: "l",
          generation: 1,
          ttlMs: 30_000,
          renewEveryMs: 30,
        });
      }
    });
    // Long enough for several renewals to arrive, even on a loaded runner.
    const channel = await openChannel(client, access, HOST, {
      client: "test/1",
      probeAfterMs: 600,
      probeTimeoutMs: 100,
    });
    const losses: ControlLoss[] = [];
    const control = await channel.acquire(TERMINAL, { lost: (why) => losses.push(why) });
    const typed = control.input("ls\r").catch((e: unknown) => e);
    expect((await channel.ended).reason).toBe("silent");
    expect(asked.filter((r) => r.op === "terminal.renew").length).toBeGreaterThanOrEqual(3);
    expect(asked.some((r) => r.op === "host.describe")).toBe(true);
    expect(control.held).toBe(false);
    expect(losses.map((l) => l.kind)).toEqual(["closed"]);
    expect(await typed).toBeInstanceOf(ChannelClosed);
  });
});

describe("how a channel ends", () => {
  for (const [code, reason] of [
    [4003, "revoked"],
    [4004, "hostOffline"],
    [4008, "overloaded"],
    [4503, "restarting"],
    [4321, "unknown"],
    [1000, "gone"],
  ] as const) {
    test(`close code ${code} is ${reason}`, async () => {
      const { client } = relay((request, socket) => {
        if (request.op === "workspace.list") socket.close(code, "bye");
      });
      const channel = await openChannel(client, access, HOST, { client: "test/1" });
      const asked = channel.workspaces().catch((e: unknown) => e);
      const end: ChannelEnd = await channel.ended;
      expect(end.reason).toBe(reason);
      expect(end.code).toBe(code);
      if (reason === "unknown") expect(end.text).toContain(String(code));
      expect(((await asked) as ChannelClosed).end).toEqual(end);
    });
  }

  test("a message larger than any may be closes it as broken", async () => {
    const { client } = relay((_, socket) =>
      socket.send(JSON.stringify({ event: "x", pad: "a".repeat(70_000) })),
    );
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    void channel.workspaces().catch(() => {});
    expect((await channel.ended).reason).toBe("invalid");
  });

  test("an event or a frame from a newer computer is passed over, not taken as broken", async () => {
    const { client } = relay((request, socket) => {
      socket.send(JSON.stringify({ event: "terminal.someday", stream: 1 }));
      const future = encodeFrame({
        stream: 1,
        position: { epoch: 0, seq: 0 },
        bytes: new Uint8Array(),
      });
      future[1] = 2;
      socket.send(future);
      answer(socket, request, { kind: "workspaces", projects: [], workspaces: [], next: null });
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    expect((await channel.workspaces()).workspaces).toEqual([]);
    expect(channel.open).toBe(true);
    channel.close();
  });
});

describe("a terminal's stream", () => {
  test("is drawn in order, a split piece included, and ends at the first gap", async () => {
    const frame = (seq: number, text: string) =>
      encodeFrame({
        stream: 3,
        position: { epoch: 0, seq },
        bytes: new TextEncoder().encode(text),
      });
    const { client, asked } = relay((request, socket) => {
      if (request.op !== "terminal.attach") return answer(socket, request, { kind: "done" });
      answer(socket, request, {
        kind: "attached",
        stream: 3,
        start: "snapshot",
        position: { epoch: 0, seq: 5 },
        size: { cols: 80, rows: 24 },
        controller: { kind: "local" },
      });
      for (const [seq, text] of [
        [5, "snap"],
        [5, "shot"],
        [6, "!"],
        [8, "lost"],
      ] as const) {
        socket.send(frame(seq, text));
      }
      socket.send(
        JSON.stringify({
          event: "terminal.resized",
          stream: 3,
          position: { epoch: 0, seq: 9 },
          size: { cols: 1, rows: 1 },
        }),
      );
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const drawn: string[] = [];
    const ended = new Promise<AttachmentEnd>((resolve) => {
      void channel.attach(TERMINAL, {
        output: (bytes) => drawn.push(new TextDecoder().decode(bytes)),
        ended: resolve,
      });
    });
    expect(await ended).toEqual({
      kind: "gap",
      expected: { epoch: 0, seq: 7 },
      got: { epoch: 0, seq: 8 },
    });
    expect(drawn).toEqual(["snap", "shot", "!"]);
    await Bun.sleep(50);
    // The computer is told to stop sending it.
    expect(asked.at(-1)).toMatchObject({
      op: "terminal.detach",
      params: { terminal: "t", stream: 3 },
    });
    channel.close();
  });

  test("a resumed stream goes on after the position it was given", async () => {
    const { client } = relay((request, socket) => {
      answer(socket, request, {
        kind: "attached",
        stream: 4,
        start: "resumed",
        position: { epoch: 2, seq: 41 },
        size: { cols: 80, rows: 24 },
        controller: { kind: "nobody" },
      });
      socket.send(
        encodeFrame({ stream: 4, position: { epoch: 2, seq: 42 }, bytes: Uint8Array.from([0x61]) }),
      );
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    let seen = 0;
    const attachment = await channel.attach(
      TERMINAL,
      { output: () => (seen += 1) },
      { epoch: 2, seq: 41 },
    );
    expect(attachment.start).toBe("resumed");
    expect(attachment.drawn).toEqual({ epoch: 2, seq: 41 });
    await Bun.sleep(50);
    expect(seen).toBe(1);
    expect(attachment.drawn).toEqual({ epoch: 2, seq: 42 });
    channel.close();
  });

  const SNAPSHOT_AT_5 = {
    kind: "attached",
    stream: 5,
    start: "snapshot",
    position: { epoch: 0, seq: 5 },
    size: { cols: 80, rows: 24 },
    controller: { kind: "nobody" },
  };
  const piece = (length: number) =>
    encodeFrame({ stream: 5, position: { epoch: 0, seq: 5 }, bytes: new Uint8Array(length) });

  test("a piece cut short by a dropped connection is not offered to resume from", async () => {
    const { client } = relay((request, socket) => {
      answer(socket, request, SNAPSHOT_AT_5);
      // The first of a large snapshot's frames, and then the connection goes.
      socket.send(piece(MAX_OUTPUT_CHUNK));
      setTimeout(() => socket.close(4004, "gone"), 50);
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    let bytes = 0;
    const attachment = await channel.attach(TERMINAL, { output: (b) => (bytes += b.length) });
    await channel.ended;
    expect(bytes).toBe(MAX_OUTPUT_CHUNK);
    // Attaching again from nothing asks for a snapshot, rather than skipping the rest.
    expect(attachment.drawn).toBeNull();
  });

  test("a piece is whole once a shorter frame or the next item comes", async () => {
    const { client } = relay((request, socket) => {
      answer(socket, request, SNAPSHOT_AT_5);
      socket.send(piece(MAX_OUTPUT_CHUNK));
      socket.send(piece(3));
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const attachment = await channel.attach(TERMINAL, { output: () => {} });
    await Bun.sleep(50);
    expect(attachment.drawn).toEqual({ epoch: 0, seq: 5 });
    channel.close();

    const exact = relay((request, socket) => {
      answer(socket, request, SNAPSHOT_AT_5);
      // Exactly one full frame, so only the next item says the piece was whole.
      socket.send(piece(MAX_OUTPUT_CHUNK));
      setTimeout(() => {
        socket.send(
          JSON.stringify({
            event: "terminal.resized",
            stream: 5,
            position: { epoch: 0, seq: 6 },
            size: { cols: 100, rows: 30 },
          }),
        );
      }, 50);
    });
    const second = await openChannel(exact.client, access, HOST, { client: "test/1" });
    let resize!: () => void;
    const resized = new Promise<void>((resolve) => (resize = resolve));
    let bytes = 0;
    const again = await second.attach(TERMINAL, {
      output: (b) => (bytes += b.length),
      resized: () => resize(),
    });
    await until(() => bytes === MAX_OUTPUT_CHUNK);
    expect(again.drawn).toBeNull();
    await resized;
    expect(again.drawn).toEqual({ epoch: 0, seq: 6 });
    second.close();
  });
});

describe("control", () => {
  test("input is numbered within the lease; what was in flight when the channel closed is uncertain", async () => {
    const { client, asked } = relay((request, socket) => {
      if (request.op === "terminal.acquire") {
        return answer(socket, request, {
          kind: "lease",
          id: "l",
          generation: 7,
          ttlMs: 30_000,
          renewEveryMs: 10_000,
        });
      }
      if (request.op === "terminal.input" && request.params?.seq === 1)
        return answer(socket, request, { kind: "done" });
      socket.close(4004, "gone");
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const losses: ControlLoss[] = [];
    const control = await channel.acquire(TERMINAL, { lost: (why) => losses.push(why) });
    await control.input("ls\r");
    const uncertain = await control.input("rm\r").catch((e: unknown) => e);
    expect(uncertain).toBeInstanceOf(ChannelClosed);
    expect(asked.filter((r) => r.op === "terminal.input").map((r) => r.params)).toEqual([
      { terminal: "t", lease: "l", generation: 7, seq: 1, data: "ls\r", paste: false },
      { terminal: "t", lease: "l", generation: 7, seq: 2, data: "rm\r", paste: false },
    ]);
    expect(losses.map((l) => l.kind)).toEqual(["closed"]);
    // Nothing is sent again by itself: there is no channel to send it on, and no lease.
    expect(control.held).toBe(false);
  });

  test("input refused here takes no number, so what is typed next is still taken", async () => {
    const { client, asked } = relay((request, socket) => {
      if (request.op === "terminal.acquire") {
        return answer(socket, request, {
          kind: "lease",
          id: "l",
          generation: 1,
          ttlMs: 30_000,
          renewEveryMs: 10_000,
        });
      }
      answer(socket, request, { kind: "done" });
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const control = await channel.acquire(TERMINAL);
    // Over the input limit, and under it but larger than a request once escaped as JSON.
    for (const data of ["a".repeat(32 * 1024 + 1), "\u0001".repeat(16 * 1024)]) {
      const refused = await control.input(data, { paste: true }).catch((e: unknown) => e);
      expect((refused as ClientError).kind).toBe("invalid");
    }
    await control.input("x");
    await control.input("y");
    expect(
      asked.filter((r) => r.op === "terminal.input").map((r) => [r.params?.seq, r.params?.data]),
    ).toEqual([
      [1, "x"],
      [2, "y"],
    ]);
    expect(control.held).toBe(true);
    channel.close();
  });

  test("a lease is renewed while held, and lost when the computer says so", async () => {
    let renewals = 0;
    const { client } = relay((request, socket) => {
      if (request.op === "terminal.acquire") {
        return answer(socket, request, {
          kind: "lease",
          id: "l",
          generation: 1,
          ttlMs: 300,
          renewEveryMs: 40,
        });
      }
      if (request.op === "terminal.renew" && ++renewals < 3) {
        return answer(socket, request, {
          kind: "lease",
          id: "l",
          generation: 1,
          ttlMs: 300,
          renewEveryMs: 40,
        });
      }
      socket.send(
        JSON.stringify({
          requestId: request.requestId,
          error: { code: "lease_lost", message: "Someone else has control.", retryable: false },
        }),
      );
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const lost = new Promise<ControlLoss>((resolve) => {
      void channel.acquire(TERMINAL, { lost: resolve });
    });
    const why = await lost;
    expect(why.kind === "lost" && why.error.code).toBe("lease_lost");
    expect(renewals).toBe(3);
    channel.close();
  });
});

describe("uploading", () => {
  /** A computer that keeps what it is sent, piece by piece, refusing the piece numbered `refuse`. */
  function keeper(refuse = -1) {
    const kept: number[] = [];
    let size = 0;
    const host: Host = (request, socket) => {
      const params = request.params as Record<string, unknown>;
      if (request.op === "upload.begin") {
        size = params.size as number;
        return answer(socket, request, { kind: "upload", upload: 3 });
      }
      if (request.op !== "upload.chunk") return;
      const piece = [...Buffer.from(params.data as string, "base64")];
      if (params.offset !== kept.length || kept.length / MAX_UPLOAD_CHUNK === refuse) {
        return socket.send(
          JSON.stringify({
            requestId: request.requestId,
            error: { code: "invalid_request", message: "Out of order.", retryable: false },
          }),
        );
      }
      kept.push(...piece);
      answer(
        socket,
        request,
        kept.length < size ? { kind: "done" } : { kind: "uploaded", upload: 3, path: "/up/a.jpg" },
      );
    };
    return { kept, host };
  }

  test("goes in order, a few pieces ahead, and comes back as the computer's path", async () => {
    const { kept, host } = keeper();
    const { client, asked } = relay(host);
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const photo = Uint8Array.from({ length: MAX_UPLOAD_CHUNK * 5 + 7 }, (_, n) => n % 251);
    const progress: number[] = [];
    const path = await channel.upload("w" as WorkspaceId, "a.jpg", photo, (n) => progress.push(n));
    expect(path).toBe("/up/a.jpg");
    expect(Uint8Array.from(kept)).toEqual(photo);
    expect(asked[0]).toMatchObject({
      op: "upload.begin",
      params: { workspace: "w", name: "a.jpg", size: photo.length },
    });
    const offsets = asked.filter((r) => r.op === "upload.chunk").map((r) => r.params?.offset);
    expect(offsets).toEqual([0, 1, 2, 3, 4, 5].map((n) => n * MAX_UPLOAD_CHUNK));
    expect(progress.at(-1)).toBe(photo.length);
    channel.close();
  });

  test("ends at the first piece refused", async () => {
    const { host } = keeper(2);
    const { client } = relay(host);
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const photo = new Uint8Array(MAX_UPLOAD_CHUNK * 6);
    const failed = await channel.upload("w" as WorkspaceId, "a.jpg", photo).catch((e) => e);
    expect(failed).toBeInstanceOf(ClientError);
    expect((failed as ClientError).message).toContain("Out of order.");
    channel.close();
  });
});

describe("looking after projects and workspaces", () => {
  const PROJECT = "p" as ProjectId;
  const WORKSPACE = "w" as WorkspaceId;

  test("each is asked under its name, and its reply read", async () => {
    const { client, asked } = relay((request, socket) => {
      const results: Record<string, unknown> = {
        "project.branches": { kind: "branches", branches: ["main", "dev"], default: "main" },
        "harness.models": { kind: "models", models: [{ id: "opus-5", name: "Opus 5" }] },
        "project.clone": { kind: "cloned", project: "p2", name: "app" },
        "shell.start": { kind: "started", workspace: "w", terminal: "t", harness: "" },
        "workspace.start": { kind: "started", workspace: "w2", terminal: "t2", harness: "claude" },
        "workspace.rename": { kind: "done" },
      };
      answer(socket, request, results[request.op]);
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    expect(await channel.branches(PROJECT)).toEqual({ branches: ["main", "dev"], default: "main" });
    expect(await channel.models({ harness: "claude", project: PROJECT })).toEqual({
      models: [{ id: "opus-5", name: "Opus 5" }],
    });
    expect(await channel.cloneProject({ remote: "https://example.com/app.git" })).toEqual({
      project: "p2" as ProjectId,
      name: "app",
    });
    expect((await channel.startShell(WORKSPACE)).harness).toBe("");
    const started = await channel.startWorkspace({
      project: PROJECT,
      prompt: "Fix it",
      model: "opus",
      baseBranch: "dev",
    });
    expect(started.terminal as string).toBe("t2");
    await channel.renameWorkspace({ workspace: WORKSPACE, name: "Login spacing" });
    expect(asked.map(({ op, params }) => ({ op, params }))).toEqual([
      { op: "project.branches", params: { project: "p" } },
      { op: "harness.models", params: { harness: "claude", project: "p" } },
      { op: "project.clone", params: { remote: "https://example.com/app.git" } },
      { op: "shell.start", params: { workspace: "w" } },
      {
        op: "workspace.start",
        params: { project: "p", prompt: "Fix it", model: "opus", baseBranch: "dev" },
      },
      { op: "workspace.rename", params: { workspace: "w", name: "Login spacing" } },
    ]);
    channel.close();
  });

  test("uncommitted work is not lost until the request says force", async () => {
    const { client, asked } = relay((request, socket) => {
      if (request.params?.force === true) return answer(socket, request, { kind: "done" });
      socket.send(
        JSON.stringify({
          requestId: request.requestId,
          error: { code: "uncommitted_work", message: "It has changes.", retryable: false },
        }),
      );
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    for (const remove of [
      (force?: boolean) =>
        channel.archiveWorkspace({ workspace: WORKSPACE, ...(force ? { force } : {}) }),
      (force?: boolean) =>
        channel.deleteWorkspace({ workspace: WORKSPACE, ...(force ? { force } : {}) }),
    ]) {
      const refused = await remove().catch((e: unknown) => e);
      expect((refused as ClientError).code).toBe("uncommitted_work");
      await remove(true);
    }
    // A force of false says nothing, as one left out.
    await channel.deleteWorkspace({ workspace: WORKSPACE, force: false }).catch(() => {});
    expect(asked.map(({ op, params }) => ({ op, params }))).toEqual([
      { op: "workspace.archive", params: { workspace: "w" } },
      { op: "workspace.archive", params: { workspace: "w", force: true } },
      { op: "workspace.delete", params: { workspace: "w" } },
      { op: "workspace.delete", params: { workspace: "w", force: true } },
      { op: "workspace.delete", params: { workspace: "w" } },
    ]);
    channel.close();
  });

  test("what no computer would take is refused here, and nothing is sent", async () => {
    const { client, asked } = relay(() => {});
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    for (const refused of [
      channel.cloneProject({ remote: "--upload-pack=x" }),
      channel.renameWorkspace({ workspace: WORKSPACE, name: " " }),
      channel.startWorkspace({
        project: PROJECT,
        prompt: "Fix it",
        existingBranch: "kept",
        baseBranch: "main",
      }),
    ]) {
      expect(((await refused.catch((e: unknown) => e)) as ClientError).kind).toBe("invalid");
    }
    expect(asked).toEqual([]);
    channel.close();
  });
});

describe("reading a workspace's changes and files", () => {
  const WORKSPACE = "w" as WorkspaceId;
  const FILE = { workspace: WORKSPACE, path: "src/a.txt", of: "working" } as const;

  /**
   * A computer that sends a file a piece at a time, as a host does: `file` says what the file
   * holds when the read numbered `nth` arrives.
   */
  function serving(file: (nth: number) => Uint8Array): Host {
    let nth = 0;
    return (request, socket) => {
      const bytes = file(++nth);
      const offset = request.params?.offset as number;
      const end = Math.min(bytes.length, offset + MAX_FILE_CHUNK);
      answer(socket, request, {
        kind: "file",
        state: "text",
        size: bytes.length,
        offset,
        data: Buffer.from(bytes.subarray(offset, end)).toString("base64"),
        done: end === bytes.length,
      });
    };
  }

  const offsets = (asked: Request[]) => asked.map((r) => r.params?.offset);

  test("each is asked under its name, and its reply read", async () => {
    const { client, asked } = relay((request, socket) => {
      const results: Record<string, unknown> = {
        "workspace.changes": {
          kind: "changes",
          uncommitted: [{ path: "src/a.txt", kind: "modified", additions: 2, deletions: 1 }],
          committed: [{ path: "b.txt", oldPath: "a.txt", kind: "renamed" }],
          base: "main",
        },
        "workspace.files": {
          kind: "files",
          entries: [{ name: "src", dir: true }, { name: "b.txt" }],
          more: true,
        },
        "file.read": {
          kind: "file",
          state: "text",
          size: 5,
          offset: request.params?.offset,
          data: "aGVsbG8=",
          done: true,
        },
      };
      answer(socket, request, results[request.op]);
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    expect(await channel.changes(WORKSPACE)).toEqual({
      uncommitted: [{ path: "src/a.txt", kind: "modified", additions: 2, deletions: 1 }],
      committed: [{ path: "b.txt", oldPath: "a.txt", kind: "renamed" }],
      base: "main",
    });
    expect(await channel.files({ workspace: WORKSPACE })).toEqual({
      entries: [{ name: "src", dir: true }, { name: "b.txt" }],
      more: true,
    });
    await channel.files({ workspace: WORKSPACE, dir: "src/auth" });
    // One piece, as it came: from the start unless the request says where.
    expect(await channel.readFile(FILE)).toEqual({
      state: "text",
      size: 5,
      offset: 0,
      data: "aGVsbG8=",
      done: true,
    });
    await channel.readFile({ ...FILE, of: "committedOld", oldPath: "src/b.txt", offset: 4 });
    expect(asked.map(({ op, params }) => ({ op, params }))).toEqual([
      { op: "workspace.changes", params: { workspace: "w" } },
      { op: "workspace.files", params: { workspace: "w" } },
      { op: "workspace.files", params: { workspace: "w", dir: "src/auth" } },
      { op: "file.read", params: { workspace: "w", path: "src/a.txt", of: "working", offset: 0 } },
      {
        op: "file.read",
        params: {
          workspace: "w",
          path: "src/a.txt",
          oldPath: "src/b.txt",
          of: "committedOld",
          offset: 4,
        },
      },
    ]);
    channel.close();
  });

  test("a whole file is put together from its pieces, a character cut between two included", async () => {
    // One byte, then characters of two: every piece but the last ends inside one.
    const text = `a${"é".repeat(MAX_FILE_CHUNK + 100)}`;
    const file = new TextEncoder().encode(text);
    expect(file.length).toBeGreaterThan(MAX_FILE_CHUNK * 2);
    expect((file[MAX_FILE_CHUNK] as number) & 0xc0).toBe(0x80);
    const { client, asked } = relay(serving(() => file));
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const whole = await channel.wholeFile(FILE);
    expect(whole.state).toBe("text");
    expect(whole.size).toBe(file.length);
    expect(whole.bytes).toEqual(file);
    expect(new TextDecoder("utf-8", { fatal: true }).decode(whole.bytes)).toBe(text);
    expect(offsets(asked)).toEqual([0, MAX_FILE_CHUNK, MAX_FILE_CHUNK * 2]);
    expect(asked.every((r) => r.op === "file.read" && r.params?.path === "src/a.txt")).toBe(true);
    channel.close();

    // A file of no bytes is one piece of none, and one of exactly a piece is one piece too.
    for (const length of [0, MAX_FILE_CHUNK]) {
      const exact = relay(serving(() => new Uint8Array(length).fill(0x61)));
      const second = await openChannel(exact.client, access, HOST, { client: "test/1" });
      const read = await second.wholeFile(FILE);
      expect([read.state, read.size, read.bytes.length]).toEqual(["text", length, length]);
      expect(offsets(exact.asked)).toEqual([0]);
      second.close();
    }
  });

  test("a file that changes while it is read is read again from the start", async () => {
    const before = new Uint8Array(MAX_FILE_CHUNK * 2 + 10).fill(0x62);
    const after = new Uint8Array(MAX_FILE_CHUNK + 10).fill(0x61);
    // Written to between the first piece and the second.
    const { client, asked } = relay(serving((nth) => (nth === 1 ? before : after)));
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const whole = await channel.wholeFile(FILE);
    expect(whole.size).toBe(after.length);
    expect(whole.bytes).toEqual(after);
    expect(offsets(asked)).toEqual([0, MAX_FILE_CHUNK, 0, MAX_FILE_CHUNK]);
    channel.close();

    // One that never holds still is given up on, after a few readings.
    const restless = relay(serving((nth) => new Uint8Array(MAX_FILE_CHUNK * 2 + nth)));
    const second = await openChannel(restless.client, access, HOST, { client: "test/1" });
    const failed = await second.wholeFile(FILE).catch((e: unknown) => e);
    expect((failed as ClientError).kind).toBe("unexpected");
    expect((failed as ClientError).message).toContain("kept changing");
    expect(offsets(restless.asked)).toEqual([
      0,
      MAX_FILE_CHUNK,
      0,
      MAX_FILE_CHUNK,
      0,
      MAX_FILE_CHUNK,
    ]);
    second.close();
  });

  test("a piece that does not fit is refused", async () => {
    const piece = (more: Record<string, unknown>) => ({
      kind: "file",
      state: "text",
      size: 6,
      offset: 0,
      data: "aGVsbG8=",
      done: false,
      ...more,
    });
    const full = Buffer.alloc(MAX_FILE_CHUNK).toString("base64");
    for (const [misfit, why] of [
      // It starts somewhere other than where the last one ended.
      [piece({ offset: 3 }), "does not fit"],
      // It carries more than the file is said to hold.
      [piece({ size: 4 }), "does not fit"],
      // It carries nothing, and is not the last.
      [piece({ data: "" }), "does not fit"],
      [piece({ data: undefined }), "does not fit"],
      // A file larger than any a computer sends.
      [piece({ size: MAX_FILE + 1 }), "does not fit"],
      [piece({ data: "aGVsbG8" }), "not base64"],
      [piece({ data: "aGVs*G8=" }), "not base64"],
      // More than one piece carries does not read at all.
      [piece({ size: MAX_FILE, data: `${full}AAAA` }), "not understood"],
    ] as const) {
      const { client, asked } = relay((request, socket) => answer(socket, request, misfit));
      const channel = await openChannel(client, access, HOST, { client: "test/1" });
      const refused = await channel.wholeFile(FILE).catch((e: unknown) => e);
      expect(refused).toBeInstanceOf(ClientError);
      expect((refused as ClientError).kind).toBe("unexpected");
      expect((refused as ClientError).message).toContain(why);
      // Nothing more is asked for once a piece is refused.
      expect(asked).toHaveLength(1);
      channel.close();
    }

    // The second piece going back over the first is no better than the first not fitting.
    const { client, asked } = relay((request, socket) =>
      answer(socket, request, piece({ size: 12, offset: 0 })),
    );
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const refused = await channel.wholeFile(FILE).catch((e: unknown) => e);
    expect((refused as ClientError).message).toContain("does not fit");
    expect(offsets(asked)).toEqual([0, 5]);
    channel.close();
  });

  test("a file that is not text comes with its state and no bytes", async () => {
    for (const [state, size, read] of [
      ["absent", 0, "absent"],
      ["binary", 0, "binary"],
      ["tooLarge", 5 * 1024 * 1024, "tooLarge"],
      ["notShown", 0, "notShown"],
      // A state from a newer computer is not text either.
      ["encrypted", 12, "unknown"],
    ] as const) {
      const { client, asked } = relay((request, socket) =>
        answer(socket, request, { kind: "file", state, size, offset: 0, done: true }),
      );
      const channel = await openChannel(client, access, HOST, { client: "test/1" });
      expect(await channel.wholeFile(FILE)).toEqual({ state: read, size, bytes: new Uint8Array() });
      expect(asked).toHaveLength(1);
      channel.close();
    }
  });

  test("what no computer would take is refused here, and nothing is sent", async () => {
    const { client, asked } = relay(() => {});
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    for (const refused of [
      channel.files({ workspace: WORKSPACE, dir: "../up" }),
      channel.readFile({ ...FILE, path: "/etc/passwd" }),
      channel.readFile({ ...FILE, oldPath: "C:\\Users\\me" }),
      channel.readFile({ ...FILE, offset: MAX_FILE + 1 }),
      channel.wholeFile({ ...FILE, path: "src/../../secrets" }),
    ]) {
      expect(((await refused.catch((e: unknown) => e)) as ClientError).kind).toBe("invalid");
    }
    expect(asked).toEqual([]);
    channel.close();
  });
});

describe("sending a workspace's work on", () => {
  const WORKSPACE = "w" as WorkspaceId;
  const HEAD = "3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a";
  const PULL_REQUEST = {
    number: 91,
    url: "https://example.com/app/pull/91",
    title: "Fix it",
    state: "open",
    checks: "passing",
    headOid: HEAD,
  };

  test("each is asked under its name, and its reply read", async () => {
    const { client, asked } = relay((request, socket) => {
      const standing = { branch: "ys/fix", base: "main", remote: true, behind: 0 };
      const results: Record<string, unknown> = {
        "workspace.publish": request.params?.forge
          ? { kind: "publish", ...standing, pushed: true, ahead: 0, pullRequest: PULL_REQUEST }
          : { kind: "publish", ...standing, ahead: 0, canOpen: false, gh: false, unpushed: [] },
        "workspace.commit": { kind: "publish", ...standing, ahead: 1, unpushed: ["Fix it"] },
        "workspace.push": { kind: "publish", ...standing, pushed: true, ahead: 0, canOpen: true },
        "pull_request.open": {
          kind: "pullRequestOpened",
          url: PULL_REQUEST.url,
          created: request.params?.draft !== true,
        },
        "pull_request.merge": { kind: "done" },
      };
      answer(socket, request, results[request.op]);
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    // What is false or empty comes as left out, as the computer writes it.
    expect(await channel.publishState({ workspace: WORKSPACE })).toEqual({
      branch: "ys/fix",
      base: "main",
      remote: true,
      ahead: 0,
      behind: 0,
    });
    expect(await channel.commit({ workspace: WORKSPACE, message: "Fix it" })).toEqual({
      branch: "ys/fix",
      base: "main",
      remote: true,
      ahead: 1,
      behind: 0,
      unpushed: ["Fix it"],
    });
    const pushed = await channel.push(WORKSPACE);
    expect([pushed.pushed, pushed.ahead, pushed.canOpen]).toEqual([true, 0, true]);
    expect(await channel.openPullRequest({ workspace: WORKSPACE, title: "Fix it" })).toEqual({
      url: PULL_REQUEST.url,
      created: true,
    });
    const form = await channel.openPullRequest({
      workspace: WORKSPACE,
      title: "Fix it",
      body: "Why.",
      draft: true,
    });
    expect(form.created).toBe(false);
    const withForge = await channel.publishState({ workspace: WORKSPACE, forge: true });
    expect(withForge.pullRequest).toEqual(PULL_REQUEST as never);
    // The head merged is the one the reply showed.
    expect(
      await channel.mergePullRequest({
        workspace: WORKSPACE,
        number: withForge.pullRequest?.number ?? 0,
        headOid: withForge.pullRequest?.headOid ?? "",
        method: "squash",
      }),
    ).toBeUndefined();
    // Not asking the forge, no description and not a draft each say nothing, as ones left out.
    await channel.publishState({ workspace: WORKSPACE, forge: false });
    await channel.openPullRequest({
      workspace: WORKSPACE,
      title: "Fix it",
      body: "",
      draft: false,
    });
    expect(asked.map(({ op, params }) => ({ op, params }))).toEqual([
      { op: "workspace.publish", params: { workspace: "w" } },
      { op: "workspace.commit", params: { workspace: "w", message: "Fix it" } },
      { op: "workspace.push", params: { workspace: "w" } },
      { op: "pull_request.open", params: { workspace: "w", title: "Fix it" } },
      {
        op: "pull_request.open",
        params: { workspace: "w", title: "Fix it", body: "Why.", draft: true },
      },
      { op: "workspace.publish", params: { workspace: "w", forge: true } },
      {
        op: "pull_request.merge",
        params: { workspace: "w", number: 91, headOid: HEAD, method: "squash" },
      },
      { op: "workspace.publish", params: { workspace: "w" } },
      { op: "pull_request.open", params: { workspace: "w", title: "Fix it" } },
    ]);
    channel.close();
  });

  test("a refusal there is passed on with its words, and nothing is sent again", async () => {
    const { client, asked } = relay((request, socket) =>
      socket.send(
        JSON.stringify({
          requestId: request.requestId,
          error: {
            code: "invalid_request",
            message: "The pull request changed or is no longer ready to merge.",
            retryable: false,
          },
        }),
      ),
    );
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const refused = await channel
      .mergePullRequest({ workspace: WORKSPACE, number: 91, headOid: HEAD, method: "merge" })
      .catch((e: unknown) => e);
    expect(refused).toBeInstanceOf(ClientError);
    expect((refused as ClientError).code).toBe("invalid_request");
    expect((refused as ClientError).message).toContain("no longer ready to merge");
    expect(asked.map((r) => r.op)).toEqual(["pull_request.merge"]);
    channel.close();
  });

  test("a reply of another kind is not taken for the one asked for", async () => {
    const { client } = relay((request, socket) => answer(socket, request, { kind: "done" }));
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    for (const misfit of [
      channel.publishState({ workspace: WORKSPACE }),
      channel.commit({ workspace: WORKSPACE, message: "Fix it" }),
      channel.push(WORKSPACE),
      channel.openPullRequest({ workspace: WORKSPACE, title: "Fix it" }),
    ]) {
      expect(((await misfit.catch((e: unknown) => e)) as ClientError).kind).toBe("unexpected");
    }
    channel.close();
  });

  test("what no computer would take is refused here, and nothing is sent", async () => {
    const { client, asked } = relay(() => {});
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const merge = (number: number, headOid: string) =>
      channel.mergePullRequest({ workspace: WORKSPACE, number, headOid, method: "squash" });
    for (const refused of [
      channel.commit({ workspace: WORKSPACE, message: " \n" }),
      channel.commit({ workspace: WORKSPACE, message: "a\u0000b" }),
      channel.commit({ workspace: WORKSPACE, message: "m".repeat(MAX_COMMIT_MESSAGE + 1) }),
      channel.openPullRequest({ workspace: WORKSPACE, title: "" }),
      channel.openPullRequest({ workspace: WORKSPACE, title: "--web" }),
      channel.openPullRequest({ workspace: WORKSPACE, title: "two\nlines" }),
      channel.openPullRequest({
        workspace: WORKSPACE,
        title: "ok",
        body: "b".repeat(MAX_PULL_REQUEST_BODY + 1),
      }),
      merge(0, HEAD),
      merge(91, ""),
      merge(91, "HEAD"),
      merge(91, "--admin"),
      channel.push("../w" as WorkspaceId),
      channel.publishState({ workspace: "a b" as WorkspaceId }),
    ]) {
      expect(((await refused.catch((e: unknown) => e)) as ClientError).kind).toBe("invalid");
    }
    expect(asked).toEqual([]);
    channel.close();
  });
});

describe("a computer's notifications", () => {
  const LIST = {
    kind: "notifications",
    notifications: [
      {
        id: "n-1",
        kind: "agent.finished",
        part: "finished",
        project: "p",
        projectName: "weather-cli",
        workspace: "w",
        workspaceName: "fix",
        title: "Cover half-hour zones",
        at: 1_700_000_000_000,
      },
    ],
    needs: 0,
    finished: 1,
    more: false,
  };

  test("the list is read, a row is marked seen, and all of them", async () => {
    const { client, asked } = relay((request, socket) =>
      answer(socket, request, request.op === "notification.list" ? LIST : { kind: "done" }),
    );
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    const page = await channel.notifications();
    expect(page.finished).toBe(1);
    expect(page.notifications[0]?.id).toBe("n-1");
    await channel.notificationsSeen({ ids: ["n-1"] });
    await channel.notificationsSeen({ all: true });
    expect(asked).toMatchObject([
      { op: "notification.list", params: {} },
      { op: "notification.seen", params: { ids: ["n-1"], all: false } },
      { op: "notification.seen", params: { ids: [], all: true } },
    ]);
    // Nothing named and not all is refused here, and never sent.
    const refused = await channel.notificationsSeen({}).catch((e: unknown) => e);
    expect((refused as ClientError).kind).toBe("invalid");
    expect(asked).toHaveLength(3);
    channel.close();
  });

  test("following is told of each change until it is stopped", async () => {
    let host: ServerWebSocket<Stage> | null = null;
    const { client, asked } = relay((request, socket) => {
      host = socket;
      answer(socket, request, { kind: "done" });
    });
    const channel = await openChannel(client, access, HOST, { client: "test/1" });
    let told = 0;
    const stop = await channel.followNotifications(() => (told += 1));
    const changed = () => host?.send(JSON.stringify({ event: "notifications.changed" }));
    changed();
    await until(() => told === 1);
    changed();
    await until(() => told === 2);

    await stop();
    expect(asked.map((r) => r.op)).toEqual(["notification.follow", "notification.unfollow"]);
    // A word that was already on its way is not passed on.
    changed();
    await Bun.sleep(30);
    expect(told).toBe(2);
    channel.close();
  });
});
