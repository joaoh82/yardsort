// The operator of a computer with no screen, for a smoke test with no person at it: signs
// `yardsort-host` in by pasting the address a browser came back to, and pairs the pretend phone at
// a terminal of their own.
//
//   bun .yardsort/tests/support/host.ts <run dir> sign-in <name>
//   bun .yardsort/tests/support/host.ts <run dir> pair [watching | window <port> [v|t]]
//   bun .yardsort/tests/support/host.ts <run dir> sign-in-open <name> | pair-open | pair-waiting
//   bun .yardsort/tests/support/host.ts <run dir> review <project> | ask-first-off
//   bun .yardsort/tests/support/host.ts <run dir> deletes
//
// It signs in to the stand-in, or to `YS_SERVER` when set: a cable to it (cable.ts), say.
//
// The pretend phone is let watch and type, or with `watching` only watch. With `window`, the app's
// window is the device that asks, through its inspector on `port`. It asks to watch and type, as
// the phone does, and is let watch (`v`, the default) or type too (`t`).
//
// `deletes` runs `account delete` at a terminal of the operator's own: first answered with
// something other than `delete`, which deletes nothing; then confirmed, signed in again by
// following the address it prints, a wrong address pasted and then the right one.
//
// `sign-in` has the computer ask first, so that `pair` answers. `sign-in-open` leaves it letting its
// account's devices in, and `pair-open` expects the phone in with nobody answering.
//
// `yardsort-host` runs through headless.sh: the build headless-build.sh made, on this run's profile.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [dir, doing, named, port, answer] = process.argv.slice(2);
const HOST = ["sh", ".yardsort/tests/support/headless.sh", "yardsort-host"];
const server =
  process.env.YS_SERVER ??
  JSON.parse(readFileSync(join(dir, "stand-in.json"), "utf8").split("\n")[0]).ready.server;

/** This run's environment without a launched session's markers: the operator's own terminal. */
function own(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value !== undefined && !/^YARDSORT_(RUN|WORKSPACE|SESSION_RECORD)_ID$/.test(key))
      env[key] = value;
  }
  return env;
}

/** Everything a process prints, and a wait for something in it. */
function reading(stream: ReadableStream<Uint8Array>) {
  let text = "";
  const waiting: { want: RegExp; found: (m: RegExpMatchArray) => void }[] = [];
  (async () => {
    const decoder = new TextDecoder();
    for await (const chunk of stream) {
      text += decoder.decode(chunk, { stream: true });
      process.stdout.write(decoder.decode(chunk));
      for (const w of waiting.splice(0)) {
        const m = text.match(w.want);
        if (m) w.found(m);
        else waiting.push(w);
      }
    }
  })();
  return {
    until(want: RegExp, seconds = 60): Promise<RegExpMatchArray> {
      const m = text.match(want);
      if (m) return Promise.resolve(m);
      return new Promise((found, failed) => {
        waiting.push({ want, found });
        setTimeout(
          () => failed(new Error(`Not printed within ${seconds}s: ${want}`)),
          seconds * 1000,
        );
      });
    },
  };
}

/** Where the browser ends up, followed one hop at a time, as a browser on another computer. */
async function signInIn(browser: string): Promise<string> {
  let at = browser;
  for (let hops = 0; hops < 10; hops++) {
    const answer = await fetch(at, { redirect: "manual" });
    const next = answer.headers.get("location");
    if (!next) throw new Error(`The sign-in stopped at ${at} (${answer.status}).`);
    const url = new URL(next, at);
    // On the other computer this address goes nowhere: it is what gets pasted.
    if (url.hostname === "127.0.0.1" && url.pathname === "/signed-in") return url.href;
    at = url.href;
  }
  throw new Error("Too many redirects.");
}

switch (doing) {
  case "sign-in":
  case "sign-in-open": {
    // Asking first unless the test is about a computer that lets its account's devices in.
    const first = doing === "sign-in" ? ["--ask-first"] : [];
    const signing = Bun.spawn([...HOST, "sign-in", server, "--name", named, ...first], {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env: own(),
    });
    const out = reading(signing.stdout);
    const err = reading(signing.stderr);
    const [, address] = await out.until(/^ {2}(http\S+)$/m);
    const back = await signInIn(address);
    await err.until(/Address: /);
    // Not the address first: a wrong paste is said, and asked for again.
    signing.stdin.write("http://127.0.0.1:1/signed-in?code=not-this-one\n");
    await err.until(/not the address this sign-in waits for/);
    signing.stdin.write(`${back}\n`);
    await signing.stdin.flush();
    await out.until(/Signed in as /);
    process.exit(await signing.exited);
    break;
  }
  case "ask-first-off":
  case "review": {
    // Both need a terminal of the operator's own. Review mode prints why it will not start.
    const words = doing === "review" ? `pair --review ${named} --yes` : "ask-first off";
    const asked = Bun.spawnSync(["script", "-qefc", `${HOST.join(" ")} ${words}`, "/dev/null"], {
      stdin: "ignore",
      stdout: "inherit",
      stderr: "inherit",
      env: own(),
    });
    process.exit(asked.exitCode);
    break;
  }
  case "pair-open": {
    // The device enters the code and is let in: nobody here answers.
    const pairing = Bun.spawn(["script", "-qefc", `${HOST.join(" ")} pair`, "/dev/null"], {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "inherit",
      env: own(),
    });
    const out = reading(pairing.stdout);
    const [, code] = await out.until(/^ {2}([A-Z0-9-]{6,})\s*$/m);
    writeFileSync(join(dir, "pairing-code"), code);
    const asking = Bun.spawnSync(["bun", ".yardsort/tests/support/phone.ts", dir, "ask"], {
      stdout: "inherit",
      stderr: "inherit",
    });
    if (asking.exitCode !== 0) throw new Error("The device could not ask.");
    await out.until(/was let in\. It reaches this computer now\./);
    process.exit(await pairing.exited);
    break;
  }
  case "pair-waiting": {
    // A device asked before anyone was here: `pair` asks about it at once, with no code entered.
    const pairing = Bun.spawn(["script", "-qefc", `${HOST.join(" ")} pair`, "/dev/null"], {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "inherit",
      env: own(),
    });
    const out = reading(pairing.stdout);
    await out.until(/Allow \[v\]iewing, allow viewing and \[t\]yping, or \[d\]eny\?/);
    pairing.stdin.write("v\n");
    await pairing.stdin.flush();
    await out.until(/Let in\./);
    process.exit(await pairing.exited);
    break;
  }
  case "pair": {
    // A terminal of the operator's own: `script` gives the command one.
    const pairing = Bun.spawn(["script", "-qefc", `${HOST.join(" ")} pair`, "/dev/null"], {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "inherit",
      env: own(),
    });
    const out = reading(pairing.stdout);
    const [, code] = await out.until(/^ {2}([A-Z0-9-]{6,})\s*$/m);
    writeFileSync(join(dir, "pairing-code"), code);
    const window = named === "window";
    const asker = window
      ? ["bun", ".yardsort/tests/support/window.ts", port, "enter-code", dir]
      : ["bun", ".yardsort/tests/support/phone.ts", dir, "ask"];
    const asking = Bun.spawnSync(asker, { stdout: "inherit", stderr: "inherit" });
    if (asking.exitCode !== 0) throw new Error("The device could not ask.");
    await out.until(/Allow \[v\]iewing, allow viewing and \[t\]yping, or \[d\]eny\?/);
    pairing.stdin.write(window ? `${answer ?? "v"}\n` : named === "watching" ? "v\n" : "t\n");
    await pairing.stdin.flush();
    await out.until(/Let in\./);
    pairing.kill();
    process.exit(0);
    break;
  }
  case "deletes": {
    const deleting = (answer: string) => {
      const running = Bun.spawn(
        ["script", "-qefc", `${HOST.join(" ")} account delete`, "/dev/null"],
        { stdin: "pipe", stdout: "pipe", stderr: "inherit", env: own() },
      );
      const out = reading(running.stdout);
      return {
        running,
        out,
        async confirm() {
          await out.until(/Type delete to confirm: /);
          running.stdin.write(`${answer}\n`);
          await running.stdin.flush();
        },
      };
    };
    const kept = deleting("keep");
    await kept.confirm();
    await kept.out.until(/Nothing was deleted\./);
    if ((await kept.running.exited) === 0) throw new Error("Not deleting exited 0.");

    const gone = deleting("delete");
    await gone.confirm();
    const [, address] = await gone.out.until(/^ {2}(http\S+)\r?$/m);
    const back = await signInIn(address);
    await gone.out.until(/Address: /);
    gone.running.stdin.write("http://127.0.0.1:1/signed-in?code=not-this-one\n");
    await gone.running.stdin.flush();
    await gone.out.until(/not the address this sign-in waits for/);
    gone.running.stdin.write(`${back}\n`);
    await gone.running.stdin.flush();
    await gone.out.until(/Your account was deleted at the server/);
    process.exit(await gone.running.exited);
    break;
  }
  default:
    throw new Error(`Nothing called ${doing}.`);
}
