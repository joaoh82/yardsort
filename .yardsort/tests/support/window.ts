// Drive the app's own window through WebKit's inspector, for a smoke test that has no person at it.
// The app is started with WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:<port>.
//
//   bun .yardsort/tests/support/window.ts <port> <what to do> [run dir | what] [more]

const [port, doing, runDir] = process.argv.slice(2);
const SECTION = '[aria-label="Terminals cannot be shared yet"]';
const WAIT_MS = 30_000;

function connect(): Promise<(expression: string) => Promise<unknown>> {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(`ws://127.0.0.1:${port}/socket/1/1/WebPage`);
    const waiting = new Map<number, (value: unknown) => void>();
    let target = "";
    let next = 1;
    socket.onerror = () => reject(new Error("The window's inspector did not answer."));
    socket.onmessage = (event) => {
      const message = JSON.parse(String(event.data));
      if (message.method === "Target.targetCreated" && message.params.targetInfo.type === "page") {
        target = message.params.targetInfo.targetId;
        resolve(
          (expression) =>
            new Promise((done) => {
              const id = next++;
              waiting.set(id, done);
              const inner = {
                id,
                method: "Runtime.evaluate",
                params: { expression, returnByValue: true, awaitPromise: true },
              };
              socket.send(
                JSON.stringify({
                  id: next++,
                  method: "Target.sendMessageToTarget",
                  params: { targetId: target, message: JSON.stringify(inner) },
                }),
              );
            }),
        );
      }
      if (message.method === "Target.dispatchMessageFromTarget") {
        const inner = JSON.parse(message.params.message);
        const done = waiting.get(inner.id);
        if (done) done(inner.result?.result?.value);
      }
    };
  });
}

async function until<T>(what: string, look: () => Promise<T>, waitMs = WAIT_MS): Promise<T> {
  const deadline = Date.now() + waitMs;
  for (;;) {
    const found = await look();
    if (found) return found;
    if (Date.now() > deadline) throw new Error(`Never saw: ${what}`);
    await Bun.sleep(200);
  }
}

// A socket that opens before the page is listed hears nothing, then or later.
const listed = () =>
  fetch(`http://127.0.0.1:${port}/`)
    .then((answer) => answer.text())
    .then((list) => list.includes("/socket/1/1/WebPage"))
    .catch(() => false);
await until("the window's page", listed);
const page = await until("the inspector", () => connect().catch(() => null));
const clicked = (text: string) => `(() => {
  const button = [...document.querySelectorAll("button,[role=tab]")].find(
    (b) => b.textContent.trim() === ${JSON.stringify(text)},
  );
  button?.click();
  return Boolean(button);
})()`;
const click = (text: string) => until(`a button "${text}"`, () => page(clicked(text)));
/** Whether the switch labelled `label` is `on`, clicking it when it is not. */
const switched = (label: string, on: boolean) => `(() => {
  const named = [...document.querySelectorAll("label")].find((l) =>
    l.textContent.includes(${JSON.stringify(label)}),
  );
  const box = named?.querySelector("input");
  if (box && !box.disabled && box.checked !== ${on}) box.click();
  return box?.checked === ${on} && !box.disabled;
})()`;
const notice = () =>
  page(`document.querySelector(${JSON.stringify(SECTION)})?.textContent ?? ""`) as Promise<string>;
const expectIn = async (wanted: string) => {
  const text = await until(`"${wanted}" in the notice`, async () => {
    const said = await notice();
    return said.includes(wanted) ? said : "";
  });
  console.log(`saw: ${wanted}`);
  return text;
};
const openRemote = async () => {
  await until("the app", () => page(`Boolean(document.querySelector("button"))`));
  await page(clicked("Skip tour"));
  await page(clicked("Not now"));
  await click("Shortcuts");
  await click("Remote");
  await until("Settings → Remote", () =>
    page(`document.body.textContent.includes("Remote is still under development")`),
  );
};

const everything = () => page(`document.body.textContent`) as Promise<string>;
const expectToSee = async (wanted: string) => {
  await until(`"${wanted}"`, async () => (await everything()).includes(wanted));
  console.log(`saw: ${wanted}`);
};
/** Settings → Remote with this computer signed out. */
const SIGNED_OUT = "Sign in once on each computer and phone.";
const connected = () => expectToSee("Connected to the relay.");
/** Fill a field as typing does: `false` while it is not there. */
const fillOnce = (placeholder: string, value: string) =>
  page(`(() => {
    const input = document.querySelector(${JSON.stringify(`input[placeholder="${placeholder}"]`)});
    if (!input) return false;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, ${JSON.stringify(value)});
    input.dispatchEvent(new Event("input", { bubbles: true }));
    return true;
  })()`);
/** The stand-in instead of the server the form begins with, which is the real one. */
const chooseServer = async (server: string) => {
  await click("Use another server…");
  await until("the server field", () => fillOnce("https://remote.example.com", server));
};
/** Click the button whose accessible name begins with `label`. */
const clickedNamed = (label: string) => `(() => {
  const button = [...document.querySelectorAll("button")].find(
    (b) => (b.getAttribute("aria-label") ?? "").startsWith(${JSON.stringify(label)}),
  );
  button?.click();
  return Boolean(button);
})()`;
/** Set a form field as typing does, so React hears it. */
const setField = (selector: string, value: string) =>
  page(`(() => {
    const field = document.querySelector(${JSON.stringify(selector)});
    if (!field) return false;
    const kind =
      field instanceof HTMLSelectElement
        ? HTMLSelectElement
        : field instanceof HTMLInputElement
          ? HTMLInputElement
          : HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(kind.prototype, "value").set.call(field, ${JSON.stringify(value)});
    field.dispatchEvent(new Event(field instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
    return true;
  })()`);
/** The computers in the sidebar: a tree, this one first, each with its projects under it. */
const TREE = `aside[aria-label="Projects"] [role="tree"][aria-label="Computers"]`;
/** Who has control of the terminal in view: `here`, `nobody`, `local` or `device`. */
const control = async () =>
  String(
    await page(`document.querySelector("[data-control]")?.getAttribute("data-control") ?? ""`),
  );
/**
 * Wait for the other computer called `name` to be online in the sidebar, and leave Settings. Its
 * row says `online`, or `watch only` when this computer is let watch there and not type.
 */
const onlineThere = async (name: string) => {
  await until(`${name} online in the sidebar`, async () =>
    /online|watch only/.test(await textOf(`${TREE} [role="treeitem"][aria-label="${name}"] > div`)),
  );
  await page(clicked("Done"));
};
/** Open the workspace called `workspace` under the other computer called `name`, as a click does. */
const openThere = async (name: string, workspace: string) => {
  await onlineThere(name);
  const row = `${TREE} [role="treeitem"][aria-label="${name}"] [role="treeitem"][aria-label="${workspace}"] button`;
  try {
    await until(`${workspace} under ${name}`, () =>
      page(`(() => {
        const button = document.querySelector(${JSON.stringify(row)});
        button?.click();
        return Boolean(button);
      })()`),
    );
    await until(
      "the workspace there",
      async () => (await textOf(viewThere(name, workspace))) !== "",
    );
  } catch (error) {
    console.log(`the sidebar said: ${await textOf(TREE)}`);
    throw error;
  }
};
/** The composer for a new workspace on this computer. */
const HERE = `form[aria-label="New workspace"]`;
/** Open the composer for this computer's own project called `project`, as its + does. */
const composeHere = async (project: string) => {
  const plus = `aside[aria-label="Projects"] button[aria-label="New workspace in ${project}"]`;
  await until(`the + on ${project}`, () =>
    page(`(() => {
      const button = document.querySelector(${JSON.stringify(plus)});
      button?.click();
      return Boolean(button);
    })()`),
  );
  await until("this computer's composer", async () =>
    (await textOf(HERE)).includes(`New workspace in ${project} on`),
  );
};
/** In the composer's title, choose the other computer called `name`, which must be offered. */
const chooseThere = async (name: string) => {
  await until("the menu", () => page(clickedNamed("Run on: This computer")));
  const row = `[role="menu"][aria-label="Run on"] [role="menuitemradio"][aria-label="${name}, online"]`;
  await until(`${name}, offered in the menu`, () =>
    page(`(() => {
      const row = document.querySelector(${JSON.stringify(row)});
      if (!row || row.disabled) return false;
      row.click();
      return true;
    })()`),
  );
};
/** A workspace on another computer, in the center panel. */
const viewThere = (name: string, workspace: string) =>
  `section[aria-label="${workspace} on ${name}"]`;
/** The Notifications list in the center panel, and its part for what finished unseen. */
const LIST = `section[aria-label="Notifications"]`;
const UNSEEN = `${LIST} section[aria-label="Finished, not seen"]`;
const textOf = (selector: string) =>
  page(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? ""`) as Promise<string>;

switch (doing) {
  case "add-project": {
    // As adding a folder in the window does, without the system's folder picker. The inspector
    // does not wait for a promise, so its outcome is left on the window and looked for.
    // What is left on a page that is still loading goes with it.
    await until("the app", () => page(`Boolean(document.querySelector("button"))`));
    await page(
      `void (window.__added = "", window.__TAURI_INTERNALS__.invoke("project_open", { path: ${JSON.stringify(`${runDir}/${process.argv[5] ?? "repo"}`)}, initGit: false }).then(() => { window.__added = "added"; }, (e) => { window.__added = JSON.stringify(e); }))`,
    );
    const added = await until("the project added", () => page(`window.__added ?? ""`));
    if (added !== "added") throw new Error(`The project was not added: ${String(added)}`);
    console.log("added the project");
    break;
  }
  case "load-again":
    // The window reads its projects when it loads, so one added past it, through the core, shows
    // once it is loaded again. Whatever looks next connects anew, to the page as it then is.
    void page(`location.reload()`);
    await Bun.sleep(1_000);
    console.log("asked the window to load again");
    break;
  case "shows-projects": {
    // Here the last arguments are the names of projects that must be in the sidebar.
    const names = process.argv.slice(4);
    await until(`${names.join(" and ")} in the sidebar`, async () => {
      const said = await textOf(`aside[aria-label="Projects"]`);
      return names.every((name) => said.includes(name));
    });
    console.log(`saw: ${names.join(" and ")} among this computer's projects`);
    break;
  }
  case "sees":
    // Here the last argument is what to look for.
    await expectToSee(runDir as string);
    break;
  case "says-why":
    await openRemote();
    await expectIn("A phone cannot open this computer's terminals yet.");
    await expectIn("new ones too");
    await expectIn("from Yardsort 0.20.2");
    break;
  case "a-no-stops-nothing":
    await click("Stop everything and restart…");
    await expectIn("This stops 1 agent and 1 shell");
    await click("Keep them running");
    await until("the question gone", async () => !(await notice()).includes("This stops"));
    console.log("saw: the question gone, nothing stopped");
    break;
  case "replace":
    await click("Stop everything and restart…");
    await click("Stop them and restart");
    console.log("asked to stop them and restart");
    break;
  case "says-nothing-now":
    await openRemote();
    if (await notice()) throw new Error("The notice is still there.");
    console.log("saw: Settings → Remote, with no notice");
    break;
  case "turn-on": {
    const stood = await Bun.file(`${runDir}/stand-in.json`).text();
    await openRemote();
    await chooseServer(JSON.parse(stood.split("\n")[0]).ready.server);
    await until("the name field", () => fillOnce("Workstation", "Smoke computer"));
    // These tests answer the phone themselves: "let-it-in", below.
    await until("asked before a device gets in", () =>
      page(`(() => {
        const label = [...document.querySelectorAll("label")].find((l) => l.textContent.includes("Ask here before a new device"));
        const box = label?.querySelector("input");
        if (box && !box.checked && !box.disabled) box.click();
        return box?.checked === true;
      })()`),
    );
    await click("Sign in");
    await connected();
    break;
  }
  case "asks-nobody":
    // Settings → Remote, open: the account's devices get in by themselves from here on.
    await until("no longer asked first", () =>
      page(switched("Ask here before a new device", false)),
    );
    console.log("saw: no longer asked before a device gets in");
    break;
  case "goes-offline-when-closed":
    await openRemote();
    await connected();
    await until("the switch turned off", () =>
      page(switched("Stay reachable when Yardsort is closed", false)),
    );
    console.log("saw: it no longer stays reachable");
    break;
  case "waits-when-closed":
    // Settings → General: what fires by itself, and runs under way, wait for the window.
    await until("the app", () => page(`Boolean(document.querySelector("button"))`));
    await page(clicked("Skip tour"));
    await page(clicked("Not now"));
    await click("Shortcuts");
    await click("General");
    await until("the switch turned off", () =>
      page(switched("Run schedules, triggers and workflows when Yardsort is closed", false)),
    );
    console.log("saw: nothing runs with the window closed any more");
    break;
  case "exports": {
    // Settings → Remote → Your account, up to the system's save dialog, which a page cannot answer:
    // the window's internals are fixed. So the section is read and closed, then the command the
    // dialog's answer goes to is asked with `<run dir>/desktop-export.json`, as if the person had
    // chosen it, as `add-project` stands in for the folder picker.
    const path = `${runDir}/desktop-export.json`;
    await click("Export my account's data…");
    await expectToSee("every synced project, note and workspace name");
    await expectToSee("Never a credential.");
    await click("Cancel");
    await page(
      `void (window.__exported = "", window.__TAURI_INTERNALS__.invoke("remote_export", { path: ${JSON.stringify(path)} }).then((saved) => { window.__exported = JSON.stringify(saved); }, (e) => { window.__exported = "failed: " + JSON.stringify(e); }))`,
    );
    const saved = String(await until("the export saved", () => page(`window.__exported ?? ""`)));
    if (saved.startsWith("failed")) throw new Error(`Not saved: ${saved}`);
    const counts = JSON.parse(saved);
    console.log(
      `saw: Saved ${counts.path}: ${counts.devices} devices, ${counts.hosts} computers, ${counts.records} records`,
    );
    break;
  }
  case "deletes": {
    // Settings → Remote → Your account → Delete my account…: what goes and what stays, the
    // confirmation typed, then the browser, which the stand-in answers as the person signing in
    // again would.
    await click("Delete my account…");
    await expectToSee("every phone and computer signed in to it, each of them signed out");
    await expectToSee("everything on this computer and on your other devices");
    await until("the confirmation typed", () =>
      page(`(() => {
        const input = document.querySelector('[aria-label="Delete your account"] input');
        if (!input) return false;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, "delete");
        input.dispatchEvent(new Event("input", { bubbles: true }));
        return true;
      })()`),
    );
    await click("Sign in again and delete");
    await expectToSee("Your account was deleted at the server");
    await expectToSee(SIGNED_OUT);
    break;
  }
  case "pairing-code": {
    await page(clicked("Pair with a code…"));
    await click("Show a code for another device");
    const code = await until("a pairing code", () =>
      page(`document.querySelector('[aria-label="Pairing code"]')?.textContent`),
    );
    await Bun.write(`${runDir}/pairing-code`, String(code));
    console.log("saw: a pairing code");
    break;
  }
  case "let-it-in":
    await click("Let it watch and type");
    await expectToSee("Smoke test phone");
    await until("the question gone", async () => !(await everything()).includes("Waiting for you"));
    console.log("saw: the phone let in");
    break;
  case "says-signed-out": {
    await openRemote();
    await expectToSee("This computer was signed out at the server.");
    await expectToSee("Sign in again");
    if ((await everything()).includes("off, then on")) throw new Error("It still says off and on.");
    console.log("saw: no advice to turn it off and on");
    break;
  }
  case "sign-in-again":
    await click("Sign in again");
    await connected();
    await expectToSee("Smoke test phone");
    break;
  case "turn-off":
    await click("Sign out");
    await expectToSee(SIGNED_OUT);
    break;
  case "turn-on-again":
    await click("Sign in");
    await connected();
    break;
  case "client-sign-in": {
    const stood = await Bun.file(`${runDir}/stand-in.json`).text();
    await openRemote();
    const server = JSON.parse(stood.split("\n")[0]).ready.server;
    await chooseServer(server);
    await until("the name field", () => fillOnce("Workstation", "Smoke laptop"));
    await click("Sign in");
    await until("signed in", async () =>
      (await everything()).includes("This computer is Smoke laptop."),
    );
    console.log("saw: Signed in as Smoke laptop");
    break;
  }
  case "enter-code": {
    // The host asks first, and was asked by this computer itself: the code answers that request.
    const code = (await Bun.file(`${runDir}/pairing-code`).text()).trim();
    await openRemote();
    await click("Pair with a code…");
    await until("the pairing code field", () => fillOnce("ABCD-EFGH", code));
    await click("Pair");
    await expectToSee("It asks first. Say yes on that computer.");
    break;
  }
  case "sees-the-host": {
    // Here the last argument is the host's name. Its project and its workspace are under it in the
    // sidebar, and the workspace opens as one of this computer's does, with nothing that acts.
    const name = runDir as string;
    await onlineThere(name);
    // The host let it watch and no more, and its row says so once the host was read.
    await until(`${name}'s row saying watch only`, async () =>
      (await textOf(`${TREE} [role="treeitem"][aria-label="${name}"] > div`)).includes(
        "watch only",
      ),
    );
    console.log(`saw: ${name}, online and watch only, in the list of computers`);
    await until("its project and its workspace under it", async () => {
      const said = await textOf(`${TREE} [role="treeitem"][aria-label="${name}"]`);
      return said.includes("repo") && said.includes("smoke");
    });
    console.log("saw: its project repo and its workspace smoke under it");
    await openThere(name, "smoke");
    const view = viewThere(name, "smoke");
    await until("the computer's bar", async () =>
      (await textOf(`${view} [role="group"][aria-label="${name}, another computer"]`)).includes(
        "online",
      ),
    );
    console.log(`saw: ${name} named across the top`);
    await until("its shell, as a tab", async () =>
      (await textOf(`${view} [role="tablist"]`)).includes("sh"),
    );
    console.log("saw: the workspace smoke and its shell");
    if (!(await textOf(`${view} footer`)).includes(name))
      throw new Error(`The bottom line does not name ${name}.`);
    console.log(`saw: ${name} named in the bottom line`);
    // Let in to watch only: nothing takes control, and nothing starts.
    const offered = await page(
      `[...document.querySelectorAll(${JSON.stringify(`${view} button`)})].filter((b) => !b.matches('[role="tab"]')).map((b) => b.getAttribute("aria-label") ?? b.textContent.trim()).join(",")`,
    );
    if (offered !== "") throw new Error(`It offers something that acts: ${String(offered)}`);
    console.log("saw: nothing to press but its tabs");
    const changes = await textOf(`[data-navigation="Changes"]`);
    if (!changes.includes(`Changes and files stay on ${name}`))
      throw new Error(`The Changes panel shows: ${changes}`);
    console.log("saw: no Changes panel for it");
    break;
  }
  case "watches": {
    // Here the last argument is the host's name. Its workspace opens from the sidebar with its one
    // shell in front, watched, at its size there.
    const name = runDir as string;
    await openThere(name, "smoke");
    try {
      await until("the terminal", () => page(`Boolean(document.querySelector(".xterm"))`));
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    console.log(`saw: the shell on ${name}, watched`);
    const who = await until("who has control", control);
    // It was running there already: its control is never taken by looking at it.
    if (who === "here") throw new Error("It had control before anything was typed.");
    console.log(`saw: control is with ${who}`);
    break;
  }
  case "types-to-take-control": {
    // Here the last argument is the line to type.
    const line = runDir as string;
    // As the keyboard does: xterm reads its hidden field.
    const typed = await page(`(() => {
      const field = document.querySelector(".xterm-helper-textarea");
      if (!field) return false;
      field.focus();
      field.dispatchEvent(new InputEvent("input", { data: ${JSON.stringify(`${line}
`)}, inputType: "insertText", bubbles: true }));
      return true;
    })()`);
    if (!typed) throw new Error("No terminal to type into.");
    console.log(`typed: ${line}`);
    await until("control", async () => (await control()) === "here");
    console.log("saw: typing took control");
    break;
  }
  case "lost-control": {
    // Here the last argument is who took it.
    const who = runDir as string;
    await expectToSee(`${who} took over here. Type to take it back.`);
    // The phone's step has ended by now, and its control with it, so either may be said.
    const has = await until("who has it", async () => {
      const said = await control();
      return said === "device" || said === "nobody" ? said : "";
    });
    console.log(`saw: ${who} took it; control is with ${has}`);
    break;
  }
  case "starts-there": {
    // Here the last arguments are the host's name and what its agent is to do. A new workspace in
    // its one project, composed from the + on that project in the sidebar, with its stand-in
    // agent. Once started it is in view, and this computer has control of it without a press.
    const name = runDir as string;
    const message = process.argv[5] as string;
    await onlineThere(name);
    await until("New workspace, offered on its project", () =>
      page(clickedNamed("New workspace in repo on")),
    );
    const form = `form[aria-label="New workspace on ${name}"]`;
    await until("its agents", () =>
      page(`Boolean(document.querySelector('${form} option[value="stand-in"]'))`),
    );
    await setField(`${form} select[aria-label="Harness"]`, "stand-in");
    await setField(`${form} textarea`, message);
    await click("Start");
    try {
      await until("the started agent's terminal", () =>
        page(`Boolean(document.querySelector(".xterm"))`),
      );
      await until("control of what it started", async () => (await control()) === "here");
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    console.log("saw: This computer has control, without a press");
    console.log(`saw: a workspace started on ${name}, watched`);
    break;
  }
  case "resumes-there": {
    // Here the last argument is the host's name. The workspace it started is still in view; its
    // one ended conversation is resumed from there, and this computer has control of it at once.
    const name = runDir as string;
    try {
      await until("Resume, offered", () => page(clickedNamed("Resume ")));
      await until("control of what it resumed", async () => (await control()) === "here");
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    await until("the resumed agent's terminal", () =>
      page(`Boolean(document.querySelector(".xterm"))`),
    );
    console.log(`saw: a conversation resumed on ${name}, watched`);
    break;
  }
  case "runs-on": {
    // Here the last arguments are the host's name and what its agent is to do. From the composer
    // of this computer's own project repo: the host is chosen in its title, its project of the
    // same name is the one offered, what was typed comes along, and Start makes the workspace
    // there, under the host in the sidebar and this computer's to type into.
    const name = runDir as string;
    const message = process.argv[5] as string;
    await onlineThere(name);
    await composeHere("repo");
    await setField(`${HERE} textarea`, message);
    await chooseThere(name);
    const form = `form[aria-label="New workspace on ${name}"]`;
    await until("the composer for it", async () => (await textOf(form)) !== "");
    const typed = await page(`document.querySelector(${JSON.stringify(`${form} textarea`)}).value`);
    if (typed !== message) throw new Error(`What was typed did not come along: ${String(typed)}`);
    console.log("saw: what was typed, in the composer for it");
    const offered = await page(
      `(() => { const field = document.querySelector(${JSON.stringify(`${form} select:not([aria-label])`)}); return field?.selectedOptions[0]?.textContent ?? ""; })()`,
    );
    if (offered !== "repo") throw new Error(`The project offered there is: ${String(offered)}`);
    if (!(await textOf(form)).includes("same name as here"))
      throw new Error(`It does not say why repo is offered: ${await textOf(form)}`);
    console.log(`saw: Project on ${name} is repo, same name as here`);
    await until("its agents", () =>
      page(`Boolean(document.querySelector('${form} option[value="stand-in"]'))`),
    );
    await setField(`${form} select[aria-label="Harness"]`, "stand-in");
    await click("Start");
    try {
      await until("the started agent's terminal", () =>
        page(`Boolean(document.querySelector(".xterm"))`),
      );
      await until("control of what it started", async () => (await control()) === "here");
      await until("the new workspace under it in the sidebar", () =>
        page(
          `Boolean(document.querySelector(${JSON.stringify(`${TREE} [role="treeitem"][aria-label="${name}"] [role="treeitem"][aria-label="repo"] [role="treeitem"][aria-selected="true"]`)}))`,
        ),
      );
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    console.log(`saw: a workspace started on ${name} from this computer's composer`);
    break;
  }
  case "missing-there": {
    // Here the last argument is the host's name. This computer's project notes has no namesake
    // there: the composer says so, and Start waits.
    const name = runDir as string;
    await composeHere("notes");
    await chooseThere(name);
    const form = `form[aria-label="New workspace on ${name}"]`;
    await until("its project said to be missing", async () =>
      (await textOf(`${form} [role="alert"]`)).includes(`${name} has no project called notes`),
    );
    await setField(`${form} textarea`, "nothing to start");
    const waits = await page(
      `[...document.querySelectorAll(${JSON.stringify(`${form} button[type="submit"]`)})].every((b) => b.disabled)`,
    );
    if (!waits) throw new Error("Start is offered with no project there.");
    console.log(`saw: ${name} has no project called notes, and Start waits`);
    break;
  }
  case "not-offered-away": {
    // Here the last argument is the host's name, which has just stopped. It is listed in the
    // composer's menu as offline, and cannot be chosen.
    const name = runDir as string;
    await until(
      `${name} offline in the sidebar`,
      async () =>
        (await textOf(`${TREE} [role="treeitem"][aria-label="${name}"] > div`)).includes("offline"),
      90_000,
    );
    await composeHere("repo");
    await until("the menu", () => page(clickedNamed("Run on: This computer")));
    const row = `[role="menu"][aria-label="Run on"] [role="menuitemradio"][aria-label^="${name}, offline"]`;
    const away = await until("its row in the menu", () =>
      page(
        `(() => { const row = document.querySelector(${JSON.stringify(row)}); return row ? (row.disabled ? "disabled" : "offered") : ""; })()`,
      ),
    );
    if (away !== "disabled") throw new Error(`${name} is away and still offered.`);
    console.log(`saw: ${name} listed as offline, and not offered`);
    break;
  }
  case "runs-on-saying": {
    // Here the last arguments are the host's name and what its agent is to do. As runs-on, with
    // what a host from 0.35.0 takes: a name, a model, an effort and the branch to start from,
    // each chosen from the host's own lists.
    const name = runDir as string;
    const message = process.argv[5] as string;
    await onlineThere(name);
    await composeHere("repo");
    await setField(`${HERE} textarea`, message);
    await chooseThere(name);
    const form = `form[aria-label="New workspace on ${name}"]`;
    await until("its branches", () =>
      page(
        `Boolean(document.querySelector(${JSON.stringify(`${form} select[aria-label="Branch"] option[value="new:develop"]`)}))`,
      ),
    );
    await until("its agents", () =>
      page(`Boolean(document.querySelector('${form} option[value="stand-in"]'))`),
    );
    await setField(`${form} select[aria-label="Harness"]`, "stand-in");
    await until("that agent's efforts", () =>
      page(
        `Boolean(document.querySelector(${JSON.stringify(`${form} select[aria-label="Effort"] option[value="high"]`)}))`,
      ),
    );
    await setField(`${form} input[placeholder^="named by"]`, "tidy");
    await page(
      `document.querySelector(${JSON.stringify(`${form} button[aria-label^="Model:"]`)}).click()`,
    );
    await until("that agent's models", () =>
      page(`(() => {
        const row = [...document.querySelectorAll('[role="listbox"][aria-label="Models"] [role="option"]')].find(
          (option) => option.textContent.startsWith("large"),
        );
        row?.click();
        return Boolean(row);
      })()`),
    );
    await setField(`${form} select[aria-label="Effort"]`, "high");
    await setField(`${form} select[aria-label="Branch"]`, "new:develop");
    console.log("saw: a name, a model, an effort and a branch to choose, from its own lists");
    await click("Start");
    try {
      await until("control of what it started", async () => (await control()) === "here");
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    console.log(`saw: a workspace started on ${name}, saying all four`);
    break;
  }
  case "clones-there":
  case "clone-fails-there": {
    // Here the last arguments are the host's name and this computer's project, which the host has
    // none for. The composer offers Clone it there, never by itself; chosen, Start has the host
    // clone the repository and makes the workspace in it. One the host cannot clone says so.
    const name = runDir as string;
    const project = process.argv[5] as string;
    await composeHere(project);
    await setField(`${HERE} textarea`, `in-the-clone-of-${project}`);
    await chooseThere(name);
    const form = `form[aria-label="New workspace on ${name}"]`;
    await until("Clone it there, offered", () => page(clicked("Clone it there")));
    await until("the clone chosen", async () =>
      (await textOf(form)).includes("projects folder when you start"),
    );
    await until("its agents", () =>
      page(`Boolean(document.querySelector('${form} option[value="stand-in"]'))`),
    );
    await setField(`${form} select[aria-label="Harness"]`, "stand-in");
    await click("Start");
    if (doing === "clone-fails-there") {
      await until("why it could not be cloned", async () =>
        (await textOf(`${form} [role="alert"]`)).includes("could not clone"),
      );
      const kept = await page(
        `document.querySelector(${JSON.stringify(`${form} textarea`)}).value`,
      );
      if (kept !== `in-the-clone-of-${project}`) throw new Error("The message was not kept.");
      console.log(`saw: ${name} could not clone ${project}, and the message is still here`);
      break;
    }
    try {
      await until("control of what it started", async () => (await control()) === "here");
      await until("the clone under it in the sidebar", () =>
        page(
          `Boolean(document.querySelector(${JSON.stringify(`${TREE} [role="treeitem"][aria-label="${name}"] [role="treeitem"][aria-label="${project}"] [role="treeitem"][aria-selected="true"]`)}))`,
        ),
      );
    } catch (error) {
      console.log(`the window said: ${(await everything()).slice(0, 2000)}`);
      throw error;
    }
    console.log(`saw: ${project} cloned on ${name}, and a workspace started in it`);
    break;
  }
  case "shell-there": {
    // Here the last arguments are the host's name and one of its workspaces. Its + opens the
    // host's shell there as another tab, this computer's to type into at once.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    await openThere(name, workspace);
    const view = viewThere(name, workspace);
    const tabs = () =>
      page(`document.querySelectorAll(${JSON.stringify(`${view} [role="tab"]`)}).length`);
    const before = Number(await tabs());
    await until("New shell, offered", () => page(clickedNamed("New shell")));
    await until("another tab", async () => Number(await tabs()) > before, 60_000);
    await until("control of the shell", async () => (await control()) === "here");
    console.log(`saw: a shell on ${name} in ${workspace}, with control`);
    break;
  }
  case "remove-there": {
    // Here the last arguments are the host's name, one of its workspaces, and `force` or nothing.
    // The window's questions are the system's own dialogs, which nothing here can press, so the
    // core is asked as the window asks it once the person has answered: without force first.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    const force = process.argv[6] === "force";
    // The inspector does not wait for a promise, so its outcome is left on the window and looked for.
    await page(`void (window.__removed = "", (async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const status = await invoke("other_computers");
      const host = status.hosts.find((h) => h.name === ${JSON.stringify(name)});
      const view = await invoke("other_host", { hostId: host.hostId });
      const found = view.projects.flatMap((p) => p.workspaces).find((w) => w.name === ${JSON.stringify(workspace)});
      if (!found) return "no such workspace";
      try {
        await invoke("other_host_remove_workspace", { hostId: host.hostId, workspaceId: found.id, remove: true, force: ${force} });
        return "deleted";
      } catch (error) {
        return "refused: " + error.code;
      }
    })().then((outcome) => { window.__removed = outcome; }, (error) => { window.__removed = "failed: " + String(error); }))`);
    const asked = await until("that computer's answer", () => page(`window.__removed ?? ""`));

    console.log(`saw: ${String(asked)}`);
    break;
  }
  case "reads-changes-there": {
    // Here the last arguments are the host's name, one of its workspaces, and a word its changed
    // file must hold. The right panel lists what changed there and opens the change; nothing in
    // it edits a file.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    const word = process.argv[6] as string;
    await openThere(name, workspace);
    const panel = `aside[aria-label="Changes"]`;
    await until("its changed files", async () => {
      const said = await textOf(panel);
      return said.includes("README.md") && said.includes("notes.txt");
    });
    console.log("saw: README.md and notes.txt among its changes");
    const row = `${panel} section[aria-label="Uncommitted"] button[title="README.md"]`;
    await until("the change opened", () =>
      page(`(() => {
        const button = document.querySelector(${JSON.stringify(row)});
        button?.click();
        return Boolean(button);
      })()`),
    );
    await until(
      `its diff, with ${word}`,
      async () => (await textOf(`${panel} section[aria-label="Viewing README.md"]`)).includes(word),
      60_000,
    );
    console.log(`saw: the change to README.md, with ${word}`);
    // Committing and pushing are under the list, in a bar of their own, and are that computer's
    // to do. Nothing here edits a file: there is no editor, and no way to one.
    const edits = await page(
      `[...document.querySelectorAll(${JSON.stringify(`${panel} button, ${panel} textarea, ${panel} input`)})].filter((b) => !b.closest('[role="group"][aria-label^="Send on from"]')).map((b) => (b.getAttribute("aria-label") ?? b.textContent ?? "").trim()).filter((t) => /edit|save|commit|push/i.test(t)).join(",")`,
    );
    if (edits !== "") throw new Error(`The panel offers something that edits: ${String(edits)}`);
    console.log("saw: nothing in the panel that edits a file");
    break;
  }
  case "reads-files-there": {
    // Here the last argument is the host's name. With its workspace in view: the Files tab lists
    // its tree, a folder when it is opened, and leaves out `.git` and what Git ignores there.
    const name = runDir as string;
    const panel = `aside[aria-label="Changes"]`;
    await until("the Files tab", () =>
      page(`(() => {
        const tab = [...document.querySelectorAll(${JSON.stringify(`${panel} [role="tab"]`)})].find((t) => t.textContent.trim() === "Files");
        tab?.click();
        return Boolean(tab);
      })()`),
    );
    const tree = `${panel} [role="tree"][aria-label="Files"]`;
    await until("its tree", async () => (await textOf(tree)).includes("README.md"));
    const listed = await textOf(tree);
    for (const hidden of [".git", "secret.env"]) {
      if (listed.replace(".gitignore", "").includes(hidden))
        throw new Error(`The tree lists ${hidden}: ${listed}`);
    }
    await until("the folder opened", () =>
      page(`(() => {
        const folder = document.querySelector(${JSON.stringify(`${tree} [role="treeitem"][aria-label="docs"] > button`)});
        folder?.click();
        return Boolean(folder);
      })()`),
    );
    await until("what is in it", async () => (await textOf(tree)).includes("guide.md"));
    console.log(`saw: the files of the workspace on ${name}, a folder opened, nothing ignored`);
    break;
  }
  case "outside-there": {
    // Here the last arguments are the host's name, one of its workspaces, and a path. The core
    // is asked for that file as the panel asks: one outside the workspace is refused there.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    const path = process.argv[6] as string;
    await page(`void (window.__read = "", (async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const status = await invoke("other_computers");
      const host = status.hosts.find((h) => h.name === ${JSON.stringify(name)});
      const view = await invoke("other_host", { hostId: host.hostId });
      const found = view.projects.flatMap((p) => p.workspaces).find((w) => w.name === ${JSON.stringify(workspace)});
      if (!found) return "no such workspace";
      try {
        const file = await invoke("other_host_file", { hostId: host.hostId, workspaceId: found.id, path: ${JSON.stringify(path)} });
        return "read: " + file.type;
      } catch (error) {
        return "refused: " + error.code;
      }
    })().then((outcome) => { window.__read = outcome; }, (error) => { window.__read = "failed: " + String(error); }))`);
    const asked = await until("that computer's answer", () => page(`window.__read ?? ""`));
    console.log(`saw: ${path} ${String(asked)}`);
    break;
  }
  case "commits-there": {
    // Here the last arguments are the host's name, one of its workspaces and a commit message.
    // With what changed there listed, the message is typed under it and Commit pressed: the host
    // commits, and the bar then offers to push what it has that its remote lacks.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    const message = process.argv[6] as string;
    await openThere(name, workspace);
    const bar = `aside[aria-label="Changes"] [role="group"][aria-label="Send on from ${name}"]`;
    await until("something to commit there", async () =>
      /Commit \d+ files? on/.test(
        String(
          await page(
            `document.querySelector(${JSON.stringify(`${bar} textarea`)})?.placeholder ?? ""`,
          ),
        ),
      ),
    );
    await setField(`${bar} textarea`, message);
    await until("Commit, pressed", () => page(clicked("Commit")));
    await until(
      "the commit, to push",
      async () => /Push \d+ commits?/.test(await textOf(bar)),
      60_000,
    );
    console.log(`saw: committed on ${name}, with a commit to push`);
    break;
  }
  case "pushes-there": {
    // Here the last arguments are the host's name and `refused` or nothing. Push is pressed: the
    // host pushes and nothing is left to push, or its remote refuses and the bar says why in the
    // host's own words.
    const name = runDir as string;
    const refusal = process.argv[5] === "refused";
    const bar = `aside[aria-label="Changes"] [role="group"][aria-label="Send on from ${name}"]`;
    await until("Push, pressed", () =>
      page(`(() => {
        const button = [...document.querySelectorAll(${JSON.stringify(`${bar} button`)})].find((b) => /^Push \\d+ commits?$/.test(b.textContent.trim()));
        button?.click();
        return Boolean(button);
      })()`),
    );
    if (refusal) {
      await until(
        "why it was refused",
        async () => (await textOf(`${bar} [role="alert"]`)).includes("refused the push"),
        60_000,
      );
      const said = await textOf(`${bar} [role="alert"]`);
      if (said.includes("/")) throw new Error(`It names a folder or an address: ${said}`);
      console.log(`saw: the push refused, said in a sentence with no folder in it`);
      break;
    }
    await until(
      "nothing left to push",
      async () => {
        const said = await textOf(bar);
        return said !== "" && !/Push \d+ commit/.test(said) && !/Pushing/.test(said);
      },
      60_000,
    );
    console.log(`saw: pushed from ${name}, nothing left to push`);
    break;
  }
  case "opens-pull-request-there": {
    // Here the last arguments are the host's name and a title. Open pull request is pressed, the
    // title given and Open pressed: the host opens it, and its line shows under the changes.
    const name = runDir as string;
    const title = process.argv[5] as string;
    const bar = `aside[aria-label="Changes"] [role="group"][aria-label="Send on from ${name}"]`;
    await until("Open pull request, pressed", () => page(clicked("Open pull request")));
    const form = `${bar} form[aria-label="Open pull request"]`;
    await until("its form", async () => (await textOf(form)) !== "");
    await setField(`${form} input`, title);
    await until("Open, pressed", () => page(clicked("Open")));
    await until(
      "its pull request",
      async () =>
        (await textOf(`${bar} [role="group"][aria-label^="Pull request #"]`)).includes(title),
      60_000,
    );
    console.log(`saw: ${await textOf(`${bar} [role="group"][aria-label^="Pull request #"]`)}`);
    break;
  }
  case "merges-there": {
    // Here the last arguments are the host's name, one of its workspaces, and `stale` or nothing.
    // The window's question before a merge is the system's own dialog, which nothing here can
    // press, so the core is asked as the window asks it once the person has said yes: with the
    // commit the forge says is at the pull request's head, or with another for `stale`.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    const stale = process.argv[6] === "stale";
    await page(`void (window.__merged = "", (async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const status = await invoke("other_computers");
      const host = status.hosts.find((h) => h.name === ${JSON.stringify(name)});
      const view = await invoke("other_host", { hostId: host.hostId });
      const found = view.projects.flatMap((p) => p.workspaces).find((w) => w.name === ${JSON.stringify(workspace)});
      if (!found) return "no such workspace";
      const stands = await invoke("other_host_publish_state", { hostId: host.hostId, workspaceId: found.id, forge: true });
      const pr = stands.pullRequest;
      if (!pr || !pr.headOid) return "no pull request to merge";
      try {
        await invoke("other_host_merge_pull_request", { hostId: host.hostId, workspaceId: found.id, number: pr.number, headOid: ${stale} ? "0123456789abcdef0123456789abcdef01234567" : pr.headOid, method: "squash" });
        return "merged #" + pr.number + " at " + pr.headOid;
      } catch (error) {
        return "refused: " + error.message;
      }
    })().then((outcome) => { window.__merged = outcome; }, (error) => { window.__merged = "failed: " + String(error); }))`);
    const asked = await until(
      "that computer's answer",
      () => page(`window.__merged ?? ""`),
      60_000,
    );
    console.log(`saw: ${String(asked)}`);
    break;
  }
  case "seen-from-the-phone": {
    // Here the last argument is the run's folder, where the phone left the name of the
    // workspace whose row it marked seen. The window has nothing unseen, no ring to show for
    // it, and the row under Earlier.
    const workspace = (await Bun.file(`${runDir}/seen-workspace`).text()).trim();
    await until("nothing finished and not seen, on the Notifications row", async () => {
      const label = (await page(
        `[...document.querySelectorAll('aside[aria-label="Projects"] > button')].map((b) => b.getAttribute("aria-label") ?? "").find((label) => label.startsWith("Notifications")) ?? ""`,
      )) as string;
      return label !== "" && !label.includes("finished and not seen");
    });
    if (!(await textOf(LIST))) await page(clickedNamed("Notifications"));
    await until("the list", async () => (await textOf(LIST)) !== "");
    await until(`${workspace} under Earlier`, async () =>
      (await textOf(`${LIST} section[aria-label="Earlier"]`)).includes(workspace),
    );
    if ((await textOf(UNSEEN)).includes(workspace)) {
      throw new Error(`${workspace} is still under Finished, not seen.`);
    }
    console.log(`saw: ${workspace} under Earlier, seen from the phone`);
    break;
  }
  case "lists-there": {
    // Here the last arguments are the host's name and how many of its rows are unseen. The
    // Notifications row counts them, and the list names the host on each.
    const name = runDir as string;
    const count = Number(process.argv[5]);
    await onlineThere(name);
    await until(
      `${count} finished and not seen, on the Notifications row`,
      async () =>
        (
          (await page(
            `[...document.querySelectorAll('aside[aria-label="Projects"] > button')].map((b) => b.getAttribute("aria-label") ?? "").find((label) => label.startsWith("Notifications")) ?? ""`,
          )) as string
        ).includes(`${count} finished and not seen`),
      60_000,
    );
    console.log(`saw: ${count} finished and not seen, on the Notifications row`);
    if (!(await textOf(LIST))) await page(clickedNamed("Notifications"));
    await until("the list", async () => (await textOf(LIST)) !== "");
    const rows = (await page(
      `[...document.querySelectorAll(${JSON.stringify(`${UNSEEN} li`)})].map((row) => row.textContent)`,
    )) as string[];
    if (rows.length !== count) throw new Error(`The list shows: ${rows.join(" | ")}`);
    for (const row of rows) {
      if (!row.includes(`on ${name}`)) throw new Error(`A row does not name ${name}: ${row}`);
    }
    console.log(`saw: ${count} unseen ${count === 1 ? "row" : "rows"}, each on ${name}`);
    break;
  }
  case "marks-seen-there": {
    // Here the last arguments are the host's name and one of its workspaces. Its unseen row is
    // marked seen without going there, and leaves the unseen part here at once.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    if (!(await textOf(LIST))) await page(clickedNamed("Notifications"));
    await until(`${workspace}'s row, marked seen`, () =>
      page(`(() => {
        // A row is named by the button that opens it: "<workspace> in <project> on <computer>: …".
        const row = [...document.querySelectorAll(${JSON.stringify(`${UNSEEN} li`)})].find((row) =>
          [...row.querySelectorAll("button")].some((b) => {
            const label = b.getAttribute("aria-label") ?? "";
            return label.startsWith(${JSON.stringify(`${workspace} in `)}) && label.includes(${JSON.stringify(` on ${name}:`)});
          }),
        );
        const button = [...(row?.querySelectorAll("button") ?? [])].find(
          (b) => b.textContent.trim() === "Mark seen",
        );
        button?.click();
        return Boolean(button);
      })()`),
    );
    await until("the row under Earlier", async () =>
      (await textOf(`${LIST} section[aria-label="Earlier"]`)).includes(workspace),
    );
    console.log(`saw: ${workspace} on ${name}, seen`);
    break;
  }
  case "opens-there-from-the-list": {
    // Here the last arguments are the host's name and one of its workspaces. Pressing its row
    // closes the list and opens the workspace on that computer.
    const name = runDir as string;
    const workspace = process.argv[5] as string;
    if (!(await textOf(LIST))) await page(clickedNamed("Notifications"));
    await until(`${workspace}'s row`, () =>
      page(`(() => {
        const button = [...document.querySelectorAll(${JSON.stringify(`${LIST} li button`)})].find(
          (b) => (b.getAttribute("aria-label") ?? "").startsWith(${JSON.stringify(`${workspace} in `)}) && (b.getAttribute("aria-label") ?? "").includes(${JSON.stringify(` on ${name}:`)}),
        );
        button?.click();
        return Boolean(button);
      })()`),
    );
    await until(
      "the workspace there",
      async () => (await textOf(viewThere(name, workspace))) !== "",
    );
    if (await textOf(LIST)) throw new Error("The list stayed open.");
    console.log(`saw: ${workspace} on ${name}, opened from its row`);
    break;
  }
  default:
    throw new Error(`Nothing called ${doing}.`);
}
process.exit(0);
