import { describe, expect, it } from "vitest";
import { affected } from "./ci-changes.mjs";

const of = (...paths) => [...affected(paths)].sort();
const ALL = ["host", "phone", "rust", "web"];

describe("what CI runs for a change", () => {
  it("runs no tests for documentation and the website", () => {
    expect(
      of("docs/guide/phone.md", "docs/images/a.png", "CHANGELOG.md", "website/bun.lock"),
    ).toEqual([]);
  });

  it("runs only the phone's for the phone app", () => {
    expect(of("apps/mobile/src/app/pulls.tsx", "docs/guide/phone.md")).toEqual(["phone"]);
  });

  it("runs only the frontend's for the frontend, and Rust too for the bindings", () => {
    expect(of("src/App.tsx")).toEqual(["web"]);
    expect(of("src/lib/bindings.ts")).toEqual(["rust", "web"]);
  });

  it("runs the host's for the protocol client and the smoke tests' helpers", () => {
    expect(of("packages/remote-client/src/channel.ts")).toEqual(["host", "phone"]);
    expect(of(".yardsort/tests/support/host.ts")).toEqual(["host"]);
  });

  it.each([
    "crates/core/src/lib.rs",
    "crates/core/fixtures/claude/README.md",
    "src-tauri/tauri.conf.json",
    "Cargo.lock",
    "package.json",
    "bun.lock",
    ".github/workflows/ci.yml",
    "scripts/ci-changes.mjs",
    "something/new.txt",
  ])("runs everything for %s", (path) => {
    expect(of(path)).toEqual(ALL);
    expect(of("docs/README.md", path)).toEqual(ALL);
  });

  it("runs everything when it is not known what changed", () => {
    expect(of()).toEqual(ALL);
  });
});
