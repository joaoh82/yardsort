// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * What the Play workflow (`.github/workflows/play.yml`) needs that a shell step says badly: the
 * build's version code, the release manifest's permissions held to a list, and the upload to Play's
 * internal track through the Play Developer API, as a draft the owner releases in the Console.
 *
 * Run with `bun`:
 * - `bun scripts/play.ts version-code` prints the version code for a build made now;
 * - `bun scripts/play.ts permissions <manifest.xml>` fails if the manifest asks for a permission
 *   `android-permissions.txt` does not list, or no longer asks for one it does;
 * - `bun scripts/play.ts upload <app.aab>` uploads it, with the service account's key in
 *   `PLAY_SERVICE_ACCOUNT_JSON`. Play refuses an app's first release through the API: that one is
 *   uploaded by hand in the Console (apps/mobile/README.md).
 *
 * No third-party action does the upload: the service account's key reaches only this script.
 */

import { createSign } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dir, "..");

/** The release's application id, the same as iOS's bundle identifier (app.config.ts). */
export const PACKAGE = "dev.yardsort.mobile";

/** Version codes count minutes from here, so each build's is higher than the one before. */
const EPOCH_MS = Date.UTC(2020, 0, 1);

/**
 * The version code of a build made at `now`: whole minutes since 2020. Play needs each upload's
 * higher than every one before and below 2,100,000,000, which this stays under for 3,900 years.
 */
export function versionCode(now: Date): number {
  const minutes = Math.floor((now.getTime() - EPOCH_MS) / 60_000);
  if (minutes < 1) throw new Error(`${now.toISOString()} is before version codes start.`);
  return minutes;
}

/** The permissions a manifest asks for, by name, sorted. */
export function manifestPermissions(xml: string): string[] {
  const names = new Set<string>();
  for (const found of xml.matchAll(
    /<uses-permission(?:-sdk-23)?\b[^>]*\bandroid:name="([^"]+)"/g,
  )) {
    names.add(found[1]!);
  }
  return [...names].sort();
}

/** The permissions a release may ask for: `android-permissions.txt`, one per line, `#` comments. */
export function allowedPermissions(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.replace(/#.*/, "").trim())
    .filter(Boolean)
    .sort();
}

/** What differs between what the manifest asks for and the list, each said. Empty when they match. */
export function permissionProblems(asked: string[], allowed: string[]): string[] {
  const problems: string[] = [];
  for (const name of asked) {
    if (!allowed.includes(name)) {
      problems.push(
        `${name} is asked for and not in android-permissions.txt: block it in app.config.ts, or list it with why.`,
      );
    }
  }
  for (const name of allowed) {
    if (!asked.includes(name)) {
      problems.push(`${name} is in android-permissions.txt and no longer asked for: take it off.`);
    }
  }
  return problems;
}

type ServiceAccount = { client_email: string; private_key: string; token_uri?: string };

function base64url(data: string | Buffer): string {
  return Buffer.from(data).toString("base64url");
}

/** A signed JWT asking for the Play Developer API's scope, as Google's service accounts sign them. */
export function assertion(account: ServiceAccount, now: Date): string {
  const issued = Math.floor(now.getTime() / 1000);
  const head = base64url(JSON.stringify({ alg: "RS256", typ: "JWT" }));
  const claims = base64url(
    JSON.stringify({
      iss: account.client_email,
      scope: "https://www.googleapis.com/auth/androidpublisher",
      aud: account.token_uri ?? "https://oauth2.googleapis.com/token",
      iat: issued,
      exp: issued + 600,
    }),
  );
  const signer = createSign("RSA-SHA256");
  signer.update(`${head}.${claims}`);
  return `${head}.${claims}.${signer.sign(account.private_key, "base64url")}`;
}

async function call(url: string, init: RequestInit, what: string): Promise<unknown> {
  const answer = await fetch(url, init);
  const text = await answer.text();
  if (!answer.ok) throw new Error(`${what}: Play answered ${answer.status}: ${text}`);
  return text ? JSON.parse(text) : null;
}

/** Upload `aab` to the internal track as a draft release, in one edit. */
export async function upload(
  account: ServiceAccount,
  aab: Uint8Array,
  base = "https://androidpublisher.googleapis.com",
): Promise<number> {
  const token = (await call(
    account.token_uri ?? "https://oauth2.googleapis.com/token",
    {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion: assertion(account, new Date()),
      }),
    },
    "Signing in as the service account",
  )) as { access_token: string };
  const auth = { authorization: `Bearer ${token.access_token}` };
  const app = `${base}/androidpublisher/v3/applications/${PACKAGE}`;

  const edit = (await call(
    `${app}/edits`,
    { method: "POST", headers: auth },
    "Opening an edit",
  )) as {
    id: string;
  };
  const bundle = (await call(
    `${base}/upload/androidpublisher/v3/applications/${PACKAGE}/edits/${edit.id}/bundles?uploadType=media`,
    {
      method: "POST",
      headers: { ...auth, "content-type": "application/octet-stream" },
      body: new Blob([aab as Uint8Array<ArrayBuffer>]),
    },
    "Uploading the bundle",
  )) as { versionCode: number };
  await call(
    `${app}/edits/${edit.id}/tracks/internal`,
    {
      method: "PUT",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({
        track: "internal",
        releases: [{ versionCodes: [String(bundle.versionCode)], status: "draft" }],
      }),
    },
    "Putting it on the internal track",
  );
  await call(
    `${app}/edits/${edit.id}:commit`,
    { method: "POST", headers: auth },
    "Committing the edit",
  );
  return bundle.versionCode;
}

if (import.meta.main) {
  const [command, path] = process.argv.slice(2);
  if (command === "version-code") {
    console.log(versionCode(new Date()));
  } else if (command === "permissions" && path) {
    const asked = manifestPermissions(readFileSync(path, "utf8"));
    const allowed = allowedPermissions(readFileSync(join(ROOT, "android-permissions.txt"), "utf8"));
    const problems = permissionProblems(asked, allowed);
    for (const name of asked) console.log(name);
    for (const problem of problems) console.error(`::error::${problem}`);
    process.exit(problems.length ? 1 : 0);
  } else if (command === "upload" && path) {
    const key = process.env.PLAY_SERVICE_ACCOUNT_JSON;
    if (!key) throw new Error("PLAY_SERVICE_ACCOUNT_JSON is not set.");
    const code = await upload(JSON.parse(key) as ServiceAccount, readFileSync(path));
    console.log(`Version code ${code} is a draft on the internal track.`);
  } else {
    console.error(
      "usage: bun scripts/play.ts version-code | permissions <manifest.xml> | upload <app.aab>",
    );
    process.exit(2);
  }
}
