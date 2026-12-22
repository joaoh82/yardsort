// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The HTTP client and the session, against small real servers on this machine.

import { afterEach, describe, expect, spyOn, test } from "bun:test";

import {
  challengeFor,
  Client,
  ClientError,
  codeFromRedirect,
  confirmsDeletion,
  type DeviceId,
  NotKept,
  Secret,
  Session,
  webCrypto,
} from "../src/index.ts";

const servers: { stop(force?: boolean): void }[] = [];
afterEach(() => {
  for (const server of servers.splice(0)) server.stop(true);
});

function serve(fetch: (request: Request) => Response | Promise<Response>): string {
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch });
  servers.push(server);
  return `http://127.0.0.1:${server.port}`;
}

describe("a server's address", () => {
  test("is https, or plain http on a loopback address written as one", () => {
    for (const ok of [
      "https://remote.example.com",
      "https://example.com/yardsort/",
      "http://127.0.0.1:8787",
      "http://[::1]:8787",
      " https://Remote.Example.com ",
    ]) {
      expect(() => new Client(ok)).not.toThrow();
    }
    for (const bad of [
      "http://remote.example.com",
      "http://localhost:8787",
      "ftp://example.com",
      "https://example.com/?next=x",
      "https://example.com/#x",
      "https://user@example.com",
      "https://example.com:99999",
      "not an address",
    ]) {
      expect(() => new Client(bad)).toThrow(ClientError);
    }
  });

  test("ends in a slash, so paths join onto it, and names the relay", () => {
    const client = new Client("https://Example.com/yardsort");
    expect(client.address).toBe("https://example.com/yardsort/");
    expect(client.relayAddress()).toBe("wss://example.com/yardsort/v1/relay");
    expect(client.relayAddress("i-1")).toBe("wss://example.com/yardsort/v1/relay?route=i-1");
    expect(new Client("http://127.0.0.1:8787").relayAddress()).toBe("ws://127.0.0.1:8787/v1/relay");
  });
});

describe("signing in", () => {
  test("the challenge is the RFC 7636 one", async () => {
    const crypto = webCrypto();
    if (!crypto) throw new Error("no Web Crypto");
    expect(await challengeFor(crypto, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")).toBe(
      "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
    );
  });

  test("the browser is sent with the challenge, never the verifier", async () => {
    const started = await new Client("https://example.com").beginSignIn("yardsort://signed-in");
    const verifier = started.verifier.expose();
    expect(verifier).toHaveLength(43);
    expect(started.url).not.toContain(verifier);
    const crypto = webCrypto();
    if (!crypto) throw new Error("no Web Crypto");
    expect(started.url).toBe(
      `https://example.com/v1/login?challenge=${await challengeFor(crypto, verifier)}` +
        "&challengeMethod=S256&redirect=yardsort%3A%2F%2Fsigned-in",
    );
  });

  test("the code comes back on the redirect; a refusal says so without echoing the page", () => {
    expect(codeFromRedirect("yardsort://signed-in?code=the-code&x=1").expose()).toBe("the-code");
    try {
      codeFromRedirect("yardsort://signed-in?error=%3Cscript%3Eunauthenticated");
      throw new Error("read a code");
    } catch (error) {
      expect(error).toBeInstanceOf(ClientError);
      expect((error as ClientError).code).toBe("unauthenticated");
      expect((error as Error).message).not.toContain("<");
    }
  });
});

describe("answers", () => {
  test("a refusal is the server's own reason; anything else is unexpected", async () => {
    const base = serve((request) => {
      if (new URL(request.url).pathname === "/v1/devices") {
        return Response.json(
          { code: "unauthenticated", message: "Sign in again.", retryable: false },
          { status: 401 },
        );
      }
      return new Response("<html>a proxy's page</html>", { status: 502 });
    });
    const client = new Client(base);
    const refused = await client.devices(new Secret("a")).catch((e: unknown) => e);
    expect(refused).toBeInstanceOf(ClientError);
    expect((refused as ClientError).code).toBe("unauthenticated");
    const odd = await client.hosts(new Secret("a")).catch((e: unknown) => e);
    expect((odd as ClientError).kind).toBe("unexpected");
    expect((odd as Error).message).not.toContain("proxy");
  });

  test("an answer that does not read is unexpected, and a redirect is not followed", async () => {
    let followed = false;
    const base = serve((request) => {
      const path = new URL(request.url).pathname;
      if (path === "/elsewhere") followed = true;
      if (path === "/v1/server") return Response.json({ server: "../etc", name: "x" });
      return new Response(null, { status: 302, headers: { location: "/elsewhere" } });
    });
    const client = new Client(base);
    expect(((await client.describe().catch((e: unknown) => e)) as ClientError).kind).toBe(
      "unexpected",
    );
    expect(
      ((await client.hosts(new Secret("a")).catch((e: unknown) => e)) as ClientError).kind,
    ).toBe("unexpected");
    expect(followed).toBe(false);
  });

  test("a server that does not answer in time says so", async () => {
    const base = serve(() => new Promise<Response>(() => {}));
    const client = new Client(base, { timeoutMs: 100 });
    expect(((await client.describe().catch((e: unknown) => e)) as ClientError).kind).toBe(
      "timedOut",
    );
  });

  test("a refresh is given up on in time for the server to take the next try", async () => {
    // The server takes a refresh credential again for 30 seconds (REFRESH_RETRY_MS).
    const base = serve(() => Response.json({}));
    const timers = spyOn(globalThis, "setTimeout");
    try {
      const refresh = new Client(base).refresh(new Secret("ys1.rt.one"));
      const longest = Math.max(...timers.mock.calls.map(([, ms]) => Number(ms ?? 0)));
      await refresh.catch(() => {});
      expect(longest).toBeGreaterThan(0);
      expect(longest * 2).toBeLessThan(30_000);
    } finally {
      timers.mockRestore();
    }
  });

  test("the access credential goes in the header, nowhere else", async () => {
    let seen: { authorization: string | null; url: string } | undefined;
    const base = serve((request) => {
      seen = { authorization: request.headers.get("authorization"), url: request.url };
      return Response.json({ hosts: [] });
    });
    await new Client(base).hosts(new Secret("ys1.at.the-access"));
    expect(seen?.authorization).toBe("Bearer ys1.at.the-access");
    expect(seen?.url).not.toContain("the-access");
  });
});

/** A stand-in for `POST /v1/token` that answers each refresh, slowly, with the next credentials. */
function tokenServer(expiresInMs: number) {
  const presented: string[] = [];
  let issued = 0;
  const base = serve(async (request) => {
    const body = (await request.json()) as { refresh: string };
    presented.push(body.refresh);
    issued += 1;
    await Bun.sleep(50);
    return Response.json({
      device: "4f1c2a3b-5d6e-4f70-8192-a3b4c5d6e7f8",
      access: `ys1.at.${issued}`,
      accessExpiresInMs: expiresInMs,
      refresh: `ys1.rt.${issued}`,
    });
  });
  return { client: new Client(base), presented };
}

const first = {
  device: "4f1c2a3b-5d6e-4f70-8192-a3b4c5d6e7f8" as DeviceId,
  access: new Secret("ys1.at.0"),
  accessExpiresInMs: 0,
  refresh: new Secret("ys1.rt.0"),
};

describe("a session", () => {
  test("refreshes once for every caller waiting, and keeps the new credential before any uses it", async () => {
    const { client, presented } = tokenServer(15 * 60_000);
    const order: string[] = [];
    const session = new Session(client, first, async (refresh) => {
      await Bun.sleep(20);
      order.push(`kept ${refresh.expose()}`);
    });
    const accesses = await Promise.all(
      Array.from({ length: 5 }, () =>
        session.access().then((a) => (order.push("used"), a.expose())),
      ),
    );
    expect(presented).toEqual(["ys1.rt.0"]);
    expect(accesses).toEqual(Array(5).fill("ys1.at.1"));
    expect(order[0]).toBe("kept ys1.rt.1");
    // Not due again for another 14 minutes: no second refresh.
    expect((await session.access()).expose()).toBe("ys1.at.1");
    expect(presented).toHaveLength(1);
  });

  test("a refresh credential that could not be kept is still the one used next", async () => {
    const { client, presented } = tokenServer(0);
    let failing = true;
    const kept: string[] = [];
    const keep = (refresh: Secret) => {
      if (failing) throw new Error("the credential store is locked");
      kept.push(refresh.expose());
    };
    // Resuming spends the one given: when its replacement cannot be kept, the session comes with
    // the failure, holding the only copy.
    const failed = await Session.resume(client, new Secret("ys1.rt.0"), keep).catch(
      (e: unknown) => e,
    );
    expect(failed).toBeInstanceOf(NotKept);
    const session = (failed as NotKept).session;
    expect(session.refreshCredential.expose()).toBe("ys1.rt.1");

    expect(await session.access().catch((e: unknown) => e)).toBeInstanceOf(NotKept);
    failing = false;
    const access = await session.access();
    // Each the one issued with the failed keep, never a spent one.
    expect(presented).toEqual(["ys1.rt.0", "ys1.rt.1", "ys1.rt.2"]);
    expect(access.expose()).toBe("ys1.at.3");
    expect(kept).toEqual(["ys1.rt.3"]);
  });

  test("access refused is replaced once for everyone refused it, and only then", async () => {
    const { client, presented } = tokenServer(15 * 60_000);
    const fresh = { ...first, accessExpiresInMs: 15 * 60_000 };
    const session = new Session(client, fresh, () => {});
    const refused = await session.access();
    expect(presented).toEqual([]);

    const replaced = await Promise.all(
      Array.from({ length: 3 }, () => session.accessAfterRefusal(refused)),
    );
    expect(replaced.map((a) => a.expose())).toEqual(Array(3).fill("ys1.at.1"));
    // Refused the old one after it was replaced: the new one, with no refresh.
    expect((await session.accessAfterRefusal(refused)).expose()).toBe("ys1.at.1");
    expect(presented).toEqual(["ys1.rt.0"]);
    // Refused the new one too: another refresh.
    expect((await session.accessAfterRefusal(replaced[0] as Secret)).expose()).toBe("ys1.at.2");
    expect(presented).toEqual(["ys1.rt.0", "ys1.rt.1"]);
  });

  test("a check before refreshing, on every path, sends nothing when it refuses", async () => {
    const { client, presented } = tokenServer(15 * 60_000);
    const no = new Error("not this server");
    let allowed = false;
    const checks: number[] = [];
    const options = {
      beforeRefresh: () => {
        checks.push(presented.length);
        if (!allowed) throw no;
      },
    };

    // Resuming, access that is due, and access refused.
    const resumed = Session.resume(client, new Secret("ys1.rt.0"), () => {}, options);
    expect(await resumed.catch((e: unknown) => e)).toBe(no);
    const session = new Session(client, first, () => {}, options);
    expect(await session.access().catch((e: unknown) => e)).toBe(no);
    const fresh = { ...first, accessExpiresInMs: 15 * 60_000 };
    const open = new Session(client, fresh, () => {}, options);
    const refused = await open.access();
    expect(await open.accessAfterRefusal(refused).catch((e: unknown) => e)).toBe(no);
    expect(presented).toEqual([]);
    expect(checks).toHaveLength(3);

    // The credential was not spent, so the same one goes when the check passes.
    allowed = true;
    expect((await session.access()).expose()).toBe("ys1.at.1");
    expect(presented).toEqual(["ys1.rt.0"]);
    expect(checks).toEqual([0, 0, 0, 0]);
  });
});

describe("exporting an account", () => {
  const server = {
    server: "4b3c2d1e-0f9a-4b8c-9d7e-6f5a4b3c2d1e",
    name: "Example",
    protocol: { major: 1, minor: 0 },
    issuer: "https://id.example",
    capabilities: ["account.export"],
  };
  const note = (id: string) => ({ kind: "note", id, body: { text: id }, aNewerField: 1 });

  test("every page is put together, by id, and what it holds is kept as sent", async () => {
    const asked: (string | null)[] = [];
    const base = serve((request) => {
      const url = new URL(request.url);
      if (url.pathname === "/v1/server") return Response.json(server);
      expect(request.headers.get("authorization")).toBe("Bearer the-access");
      const after = url.searchParams.get("after");
      asked.push(after);
      if (after === null) {
        return Response.json({
          account: { subject: "ada", devices: [] },
          records: [note("a"), note("b")],
          next: "b",
        });
      }
      return Response.json({ records: [note("c")] });
    });
    const exported = await new Client(base).exportAccount(new Secret("the-access"), 7);
    expect(asked).toEqual([null, "b"]);
    expect(exported).toEqual({
      format: 1,
      server: server.server,
      serverName: "Example",
      exportedAt: 7,
      account: { subject: "ada", devices: [] },
      records: [note("a"), note("b"), note("c")],
    });
  });

  test("a rate-limited page is asked for again, and the pages before it are kept", async () => {
    const asked: (string | null)[] = [];
    let refusals = 2;
    const base = serve((request) => {
      const url = new URL(request.url);
      if (url.pathname === "/v1/server") return Response.json(server);
      const after = url.searchParams.get("after");
      asked.push(after);
      if (after === null) {
        return Response.json({ account: { subject: "ada" }, records: [note("a")], next: "a" });
      }
      if (refusals-- > 0) {
        return Response.json(
          { code: "rate_limited", message: "Too many.", retryable: true },
          { status: 429, headers: { "retry-after": "1" } },
        );
      }
      return Response.json({ records: [note("b")] });
    });
    const exported = await new Client(base).exportAccount(new Secret("x"), 1);
    expect(exported.records.map((r) => r.id)).toEqual(["a", "b"]);
    expect(asked).toEqual([null, "a", "a", "a"]);
  });

  test("a page that does not move on stops it, and an older server says so", async () => {
    const base = serve((request) => {
      const url = new URL(request.url);
      if (url.pathname === "/v1/server") return Response.json(server);
      return Response.json({ account: {}, records: [note("a")], next: "a" });
    });
    const stuck = await new Client(base).exportAccount(new Secret("x"), 1).catch((e: unknown) => e);
    expect((stuck as ClientError).kind).toBe("unexpected");

    const older = serve((request) =>
      new URL(request.url).pathname === "/v1/server"
        ? Response.json(server)
        : Response.json(
            { code: "not_found", message: "Nothing is there.", retryable: false },
            { status: 404 },
          ),
    );
    const refused = await new Client(older)
      .exportAccount(new Secret("x"), 1)
      .catch((e: unknown) => e);
    expect((refused as ClientError).code).toBe("not_found");
  });
});

describe("deleting an account", () => {
  test("a confirming sign-in says so, and its code deletes with its verifier and the access", async () => {
    const asked: { request?: { authorization: string | null; body: unknown } } = {};
    const base = serve(async (request) => {
      if (new URL(request.url).pathname !== "/v1/account/delete" || request.method !== "POST") {
        return new Response(null, { status: 404 });
      }
      asked.request = {
        authorization: request.headers.get("authorization"),
        body: await request.json(),
      };
      return Response.json({ devices: 3, hosts: 1, records: 42 });
    });
    const client = new Client(base);
    const confirm = await client.beginSignIn("yardsort://signed-in", "confirm");
    expect(new URL(confirm.url).searchParams.get("purpose")).toBe("confirm");
    const plain = await client.beginSignIn("yardsort://signed-in");
    expect(new URL(plain.url).searchParams.has("purpose")).toBe(false);

    const deleted = await client.deleteAccount(
      new Secret("the-access"),
      new Secret("the-code"),
      confirm.verifier,
    );
    expect(deleted).toEqual({ devices: 3, hosts: 1, records: 42 });
    expect(asked.request).toEqual({
      authorization: "Bearer the-access",
      body: { code: "the-code", verifier: confirm.verifier.expose() },
    });
    expect(confirmsDeletion(" Delete ")).toBe(true);
    expect(confirmsDeletion("delet")).toBe(false);
  });

  test("a device of a deleted account is told why; a reason it does not know reads as unknown", async () => {
    const base = serve((request) =>
      Response.json(
        {
          code: "unauthenticated",
          message: "This account was deleted from the server.",
          retryable: false,
          reason: new URL(request.url).pathname === "/v1/devices" ? "accountDeleted" : "later",
        },
        { status: 401 },
      ),
    );
    const client = new Client(base);
    const deleted = (await client.devices(new Secret("a")).catch((e: unknown) => e)) as ClientError;
    expect(deleted.accountDeleted).toBe(true);
    const later = (await client.hosts(new Secret("a")).catch((e: unknown) => e)) as ClientError;
    expect(later.remote?.reason).toBe("unknown");
    expect(later.accountDeleted).toBe(false);
  });

  test("a plan with no room says so in the operator's words", async () => {
    const base = serve(() =>
      Response.json(
        {
          code: "forbidden",
          message: "Your plan has one device.",
          retryable: false,
          reason: "planLimit",
        },
        { status: 403 },
      ),
    );
    const refused = (await new Client(base)
      .devices(new Secret("a"))
      .catch((e: unknown) => e)) as ClientError;
    expect(refused.planLimit).toBe(true);
    expect(refused.accountDeleted).toBe(false);
    expect(refused.message).toBe("Your plan has one device.");
  });
});
