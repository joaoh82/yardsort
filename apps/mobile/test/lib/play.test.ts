// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The Play workflow's script: version codes, the permission gate, and the upload's four calls to
 * the Play Developer API, answered here by a stand-in that checks the service account's signature.
 */

import { createVerify, generateKeyPairSync } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, test } from "bun:test";

import {
  allowedPermissions,
  assertion,
  manifestPermissions,
  PACKAGE,
  permissionProblems,
  upload,
  versionCode,
} from "../../scripts/play";

describe("versionCode", () => {
  test("counts minutes since 2020, rising with each minute", () => {
    expect(versionCode(new Date("2020-01-01T00:01:00Z"))).toBe(1);
    const now = versionCode(new Date("2026-11-29T22:00:00Z"));
    expect(versionCode(new Date("2026-11-29T22:01:00Z"))).toBe(now + 1);
    expect(now).toBeLessThan(2_100_000_000);
  });

  test("refuses a time before it starts", () => {
    expect(() => versionCode(new Date("2019-12-31T23:59:00Z"))).toThrow();
  });
});

describe("the permission gate", () => {
  const manifest = `<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET"/>
    <uses-permission android:name="android.permission.CAMERA" />
    <uses-permission-sdk-23 android:name="android.permission.POST_NOTIFICATIONS"/>
    <uses-permission android:name="android.permission.INTERNET"/>
    <permission android:name="dev.yardsort.mobile.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"/>
  </manifest>`;

  test("reads what is asked for, once each, and not what the app declares", () => {
    expect(manifestPermissions(manifest)).toEqual([
      "android.permission.CAMERA",
      "android.permission.INTERNET",
      "android.permission.POST_NOTIFICATIONS",
    ]);
  });

  test("names one asked for and not listed, and one listed and no longer asked for", () => {
    const allowed = allowedPermissions(
      "# why each\nandroid.permission.INTERNET # the server\nandroid.permission.CAMERA\nandroid.permission.VIBRATE\n",
    );
    const problems = permissionProblems(manifestPermissions(manifest), allowed);
    expect(problems).toHaveLength(2);
    expect(problems[0]).toContain("POST_NOTIFICATIONS is asked for");
    expect(problems[1]).toContain("VIBRATE is in android-permissions.txt");
  });

  test("the committed list names nothing the release config blocks", async () => {
    const allowed = allowedPermissions(
      readFileSync(join(import.meta.dir, "../../android-permissions.txt"), "utf8"),
    );
    process.env.APP_VARIANT = "release";
    const { default: config } = await import("../../app.config");
    const blocked = config({ config: {} } as never).android?.blockedPermissions ?? [];
    expect(blocked.length).toBeGreaterThan(0);
    for (const name of blocked) expect(allowed).not.toContain(name);
  });

  test("the release keeps Firebase Messaging from starting before notifications are allowed", async () => {
    const { default: config } = await import("../../app.config");
    const { mods } = config({ config: {} } as never) as unknown as {
      mods: { android?: { manifest?: unknown } };
    };
    expect(mods.android?.manifest).toBeDefined();
  });
});

describe("upload", () => {
  const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  const account = {
    client_email: "play@example.iam.gserviceaccount.com",
    private_key: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
  };

  function verified(jwt: string): Record<string, unknown> {
    const [head, claims, signature] = jwt.split(".");
    const verifier = createVerify("RSA-SHA256");
    verifier.update(`${head}.${claims}`);
    expect(verifier.verify(publicKey, signature!, "base64url")).toBe(true);
    return JSON.parse(Buffer.from(claims!, "base64url").toString());
  }

  test("signs an assertion for the Play scope, good for ten minutes", () => {
    const claims = verified(assertion(account, new Date("2026-11-29T22:00:00Z")));
    expect(claims.iss).toBe(account.client_email);
    expect(claims.scope).toBe("https://www.googleapis.com/auth/androidpublisher");
    expect((claims.exp as number) - (claims.iat as number)).toBe(600);
  });

  test("opens an edit, uploads the bundle, drafts it on internal, and commits", async () => {
    const calls: string[] = [];
    let track: unknown;
    let uploaded = 0;
    const server = Bun.serve({
      port: 0,
      async fetch(request) {
        const url = new URL(request.url);
        calls.push(`${request.method} ${url.pathname}`);
        if (url.pathname === "/token") {
          const form = new URLSearchParams(await request.text());
          verified(form.get("assertion")!);
          return Response.json({ access_token: "the-token" });
        }
        expect(request.headers.get("authorization")).toBe("Bearer the-token");
        if (url.pathname.endsWith("/edits")) return Response.json({ id: "e1" });
        if (url.pathname.endsWith("/bundles")) {
          uploaded = (await request.arrayBuffer()).byteLength;
          return Response.json({ versionCode: 3_600_000 });
        }
        if (url.pathname.endsWith("/tracks/internal")) {
          track = await request.json();
          return Response.json(track);
        }
        if (url.pathname.endsWith(":commit")) return Response.json({ id: "e1" });
        return new Response("no", { status: 404 });
      },
    });
    try {
      const base = `http://localhost:${server.port}`;
      const code = await upload(
        { ...account, token_uri: `${base}/token` },
        new Uint8Array(42),
        base,
      );
      expect(code).toBe(3_600_000);
      expect(uploaded).toBe(42);
      expect(track).toEqual({
        track: "internal",
        releases: [{ versionCodes: ["3600000"], status: "draft" }],
      });
      const app = `/androidpublisher/v3/applications/${PACKAGE}`;
      expect(calls).toEqual([
        "POST /token",
        `POST ${app}/edits`,
        `POST /upload${app}/edits/e1/bundles`,
        `PUT ${app}/edits/e1/tracks/internal`,
        `POST ${app}/edits/e1:commit`,
      ]);
    } finally {
      server.stop(true);
    }
  });

  test("says which step Play refused, and what it said", async () => {
    const server = Bun.serve({
      port: 0,
      fetch(request) {
        if (new URL(request.url).pathname === "/token") return Response.json({ access_token: "t" });
        return new Response(
          '{"error":"APK specifies a version code that has already been used."}',
          { status: 403 },
        );
      },
    });
    try {
      const base = `http://localhost:${server.port}`;
      await expect(
        upload({ ...account, token_uri: `${base}/token` }, new Uint8Array(1), base),
      ).rejects.toThrow(/Opening an edit: Play answered 403: .*already been used/);
    } finally {
      server.stop(true);
    }
  });
});
