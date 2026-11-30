// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The stores' screenshots, taken the same way each time: the screenshots build of the app
 * (`APP_VARIANT=shots`, app.config.ts) on an Android emulator or an iOS simulator already running
 * with it installed, signed in to the stand-in dressed as a demo (`YARDSORT_STAND_IN_DEMO=1`,
 * crates/server/examples/stand-in.rs), paired, and walked through `store/flows/` by Maestro. Nothing
 * real is on screen: the computer, its projects, the account and the agent's turn are made up.
 *
 * Run with `bun`, from `apps/mobile`, with the stand-in built (`cargo build -p yardsort-server
 * --example stand-in`) and `maestro` on `PATH`:
 *
 *   bun scripts/store-shots.ts android <folder>
 *   bun scripts/store-shots.ts ios <folder> [simulator udid]
 *
 * It saves `1-computer.png` to `4-notifications.png` in the folder. Android's display is set to
 * 1080×2160 first, as Play takes nothing longer than twice its width, and both platforms' status
 * bars show 9:41, full signal and battery, and no notifications.
 */

import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, readdirSync, renameSync, rmSync } from "node:fs";
import { createInterface } from "node:readline";
import { join, resolve } from "node:path";

const ROOT = join(import.meta.dir, "..");
const FLOWS = join(ROOT, "store", "flows");
const STAND_IN = process.env.STAND_IN ?? join(ROOT, "../../target/debug/examples/stand-in");
const APP_ID = "dev.yardsort.mobile";

type Platform = "android" | "ios";

function run(program: string, args: string[], quiet = false): string {
  const done = spawnSync(program, args, { encoding: "utf8" });
  if (done.status !== 0) {
    throw new Error(`${program} ${args.join(" ")} failed:\n${done.stderr || done.stdout}`);
  }
  if (!quiet && done.stdout.trim()) console.log(done.stdout.trim());
  return done.stdout;
}

/** The stand-in, dressed as a demo, answering one command at a time. */
async function standIn(): Promise<{
  ready: { server: string; host: string };
  ask: (command: object) => Promise<{ ok?: unknown; error?: string }>;
  stop: () => void;
}> {
  const child = spawn(STAND_IN, [], {
    env: { ...process.env, YARDSORT_STAND_IN_DEMO: "1" },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const lines = createInterface({ input: child.stdout! })[Symbol.asyncIterator]();
  const next = async () => {
    const line = await lines.next();
    if (line.done) throw new Error("The stand-in stopped.");
    return JSON.parse(line.value) as Record<string, unknown>;
  };
  const ready = (await next()).ready as { server: string; host: string };
  return {
    ready,
    ask: async (command) => {
      child.stdin!.write(`${JSON.stringify(command)}\n`);
      return (await next()) as { ok?: unknown; error?: string };
    },
    stop: () => child.stdin!.end(),
  };
}

/** Where Maestro keeps each run's record (its screens and hierarchy), for a failure to be read. */
let debugOutput: string | undefined;

function maestro(flow: string, vars: Record<string, string>, device?: string, out?: string): void {
  const args = [
    ...(device ? ["--device", device] : []),
    "test",
    ...(out ? ["--test-output-dir", out] : []),
    ...(debugOutput ? ["--debug-output", join(debugOutput, flow.replace(/\.yaml$/, ""))] : []),
    join(FLOWS, flow),
  ];
  for (const [name, value] of Object.entries(vars)) args.push("-e", `${name}=${value}`);
  run("maestro", args);
}

/** Open `url` in the app, as the system hands it a link. */
function open(platform: Platform, url: string, device?: string): void {
  if (platform === "android") {
    // `am start` passes its arguments through the device's shell, which a link's `&` would split.
    run("adb", ["shell", `am start -a android.intent.action.VIEW -d '${url}' ${APP_ID}`], true);
  } else {
    run("xcrun", ["simctl", "openurl", device ?? "booted", url], true);
  }
}

/** The device reaches the stand-in's server and identity provider, and its status bar is tidy. */
function prepare(platform: Platform, ports: number[], device?: string): void {
  if (platform === "android") {
    run("adb", ["reverse", "--remove-all"], true);
    for (const port of ports) run("adb", ["reverse", `tcp:${port}`, `tcp:${port}`], true);
    run("adb", ["shell", "wm size 1080x2160"], true);
    run("adb", ["shell", "settings put global sysui_demo_allowed 1"], true);
    for (const command of [
      "-e command enter",
      "-e command clock -e hhmm 0941",
      "-e command network -e wifi show -e level 4 -e fully true",
      "-e command network -e mobile hide",
      "-e command battery -e level 100 -e plugged false",
      "-e command notifications -e visible false",
    ]) {
      run("adb", ["shell", `am broadcast -a com.android.systemui.demo ${command}`], true);
    }
    run("adb", ["shell", `pm clear ${APP_ID}`], true);
  } else {
    const target = device ?? "booted";
    run(
      "xcrun",
      [
        "simctl",
        "status_bar",
        target,
        "override",
        "--time",
        "9:41",
        "--dataNetwork",
        "wifi",
        "--wifiMode",
        "active",
        "--wifiBars",
        "3",
        "--cellularMode",
        "active",
        "--cellularBars",
        "4",
        "--batteryState",
        "charged",
        "--batteryLevel",
        "100",
      ],
      true,
    );
    // A simulator reaches this machine's loopback as its own: nothing to forward.
  }
}

async function main(): Promise<void> {
  const [platform, folder, device] = process.argv.slice(2) as [Platform, string, string?];
  if ((platform !== "android" && platform !== "ios") || !folder) {
    console.error("usage: bun scripts/store-shots.ts android|ios <folder> [device]");
    process.exit(2);
  }
  const out = resolve(folder);
  mkdirSync(out, { recursive: true });
  debugOutput = join(out, "debug");

  const stand = await standIn();
  try {
    const server = new URL(stand.ready.server);
    const about = (await (await fetch(new URL("v1/server", server))).json()) as { issuer: string };
    prepare(platform, [Number(server.port), Number(new URL(about.issuer).port)], device);

    const vars = {
      APP_ID,
      PHONE_NAME: platform === "android" ? "Pixel" : "iPhone",
      HOST: stand.ready.host,
    };
    // A first launch, its own: a link that also starts the app has more to wait on.
    if (platform === "ios") run("xcrun", ["simctl", "launch", device ?? "booted", APP_ID], true);
    else run("adb", ["shell", `monkey -p ${APP_ID} -c android.intent.category.LAUNCHER 1`], true);
    await new Promise((done) => setTimeout(done, 8_000));
    open(platform, `yardsort://connect?address=${encodeURIComponent(server.origin)}`, device);
    maestro("sign-in.yaml", vars, device);

    const offer = (await stand.ask({ op: "offer" })).ok as { link: string };
    open(platform, offer.link, device);
    maestro("ask.yaml", vars, device);
    const grant = (await stand.ask({ op: "pending" })).ok as { id: string } | null;
    if (!grant) throw new Error("The phone's request never reached the computer.");
    const approved = await stand.ask({ op: "approve", grant: grant.id });
    if (approved.error) throw new Error(approved.error);
    // Its agent asks for a permission, after finishing once: both lists of Notifications have a row.
    await stand.ask({ op: "agentFinished" });
    await stand.ask({ op: "agentWaits" });

    // Maestro keeps a run's screenshots in a dated folder of its own; the stores want them flat.
    const taken = join(out, "maestro");
    rmSync(taken, { recursive: true, force: true });
    maestro("shots.yaml", vars, device, taken);
    for (const file of readdirSync(taken, { recursive: true, encoding: "utf8" })) {
      if (file.endsWith(".png") && file.includes("takeScreenshot")) {
        renameSync(join(taken, file), join(out, file.split("/").at(-1)!));
      }
    }
    rmSync(taken, { recursive: true, force: true });
    rmSync(debugOutput, { recursive: true, force: true });
    console.log(`Saved in ${out}`);
  } finally {
    stand.stop();
  }
}

await main();
