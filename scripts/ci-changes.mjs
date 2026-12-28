// Which parts of CI a change can affect, for the `changes` job of .github/workflows/ci.yml.
//
//   node scripts/ci-changes.mjs     prints `rust=true`, `web=false`, … and appends them to
//                                   $GITHUB_OUTPUT when that is set
//
// A path nobody has sorted here runs everything, and so does any trouble finding out what
// changed. Formatting, lint, types and the website's build are not decided here: they always run.

import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/**
 * - `rust`: the workspace's lints and tests, the bindings, and the server's image end to end
 * - `web`: the desktop frontend's tests and build
 * - `phone`: the phone app and the protocol client
 * - `host`: the headless host's tarball and images
 */
const AREAS = ["rust", "web", "phone", "host"];

/** The first pattern that matches a path says what it affects. */
const RULES = [
  // Written by the Rust tests, which must find it current.
  [/^src\/lib\/bindings\.ts$/, ["rust", "web"]],
  [/^(src|public)\/|^(index\.html|vite\.config\.ts)$/, ["web"]],
  [/^apps\/mobile\//, ["phone"]],
  // The host image's check pairs a phone through the smoke tests' helpers, which use the client.
  [/^packages\/remote-client\//, ["phone", "host"]],
  [/^\.yardsort\//, ["host"]],
  [/^(docs|website)\/|^[^/]+\.md$/, []],
  // Rust is not listed, so it runs everything: the frontend's tests read the fixtures and plugins
  // in `crates/`, and the phone's run against the server.
];

/** The areas that changes to `paths` can affect. No paths at all means all of them. */
export function affected(paths) {
  if (paths.length === 0) return new Set(AREAS);
  return new Set(paths.flatMap((path) => RULES.find(([rule]) => rule.test(path))?.[1] ?? AREAS));
}

const run = (program, ...args) => execFileSync(program, args, { encoding: "utf8" }).trim();

/** The commit to compare with, or nothing to run everything. */
function base() {
  switch (process.env.GITHUB_EVENT_NAME) {
    // What is checked out is the pull request merged into its base: the first parent is the base.
    case "pull_request":
      return run("git", "rev-parse", "HEAD^1");
    // Not the push before this one: its run may have failed, or been cancelled by this one, and
    // what it brought would then never be checked.
    case "push": {
      const runs = `repos/${process.env.GITHUB_REPOSITORY}/actions/workflows/ci.yml/runs`;
      const query = "branch=main&event=push&status=success&per_page=1";
      const passed = run(
        "gh",
        "api",
        `${runs}?${query}`,
        "-q",
        ".workflow_runs[0].head_sha // empty",
      );
      if (passed) run("git", "fetch", "--quiet", "--depth=1", "origin", passed);
      return passed;
    }
    default:
      return "";
  }
}

function changed() {
  try {
    const from = base();
    if (!from) return [];
    // Without renames, a file that moved is listed where it was and where it is.
    return run("git", "diff", "--name-only", "--no-renames", "-z", from, "HEAD")
      .split("\0")
      .filter(Boolean);
  } catch (error) {
    console.error(`Could not tell what changed, so everything runs: ${error.message}`);
    return [];
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const paths = changed();
  const found = affected(paths);
  const lines = AREAS.map((area) => `${area}=${found.has(area)}`).join("\n");
  console.error(`${paths.length} changed files`);
  console.log(lines);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${lines}\n`);
}
