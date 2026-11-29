// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The accessibility pass (46 §16) held in place: every text color readable on every surface it is
// drawn on, in both themes, at WCAG's 4.5:1; the agents' marks, which are not text, at 3:1; every
// control a screen reader can name; and text that grows with the system's size everywhere.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

import { describe, expect, test } from "@jest/globals";

import { THEMES } from "../../src/ui/parts";

const SRC = join(__dirname, "../../src");

function luminance(hex: string): number {
  const channel = (at: number) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

function contrast(a: string, b: string): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (light + 0.05) / (dark + 0.05);
}

const TEXT = ["ink", "muted", "faint", "accentText", "online", "danger", "merged"] as const;
const SURFACES = ["background", "surface", "raised"] as const;
const ON_TINT = [
  ["accentText", "accentTint"],
  ["online", "onlineTint"],
  ["danger", "dangerTint"],
  ["merged", "mergedTint"],
  ["onAccent", "accent"],
] as const;

describe.each(Object.entries(THEMES))("the %s theme", (_, colors) => {
  test.each(TEXT.flatMap((fg) => SURFACES.map((bg) => [fg, bg])))("%s on %s is 4.5:1", (fg, bg) => {
    expect(
      contrast(colors[fg as keyof typeof colors], colors[bg as keyof typeof colors]),
    ).toBeGreaterThanOrEqual(4.5);
  });

  test.each(ON_TINT)("%s on %s is 4.5:1", (fg, bg) => {
    expect(contrast(colors[fg], colors[bg])).toBeGreaterThanOrEqual(4.5);
  });

  test.each(["claude", "codex"] as const)("the %s mark is 3:1 on every surface", (mark) => {
    for (const bg of SURFACES) expect(contrast(colors[mark], colors[bg])).toBeGreaterThanOrEqual(3);
  });
});

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return path.endsWith(".tsx") ? [path] : [];
  });
}

/** Each opening tag of `names` in `text`, whole, braces and all. */
function openingTags(text: string, names: string[]): { tag: string; name: string; line: number }[] {
  const found: { tag: string; name: string; line: number }[] = [];
  for (const match of text.matchAll(new RegExp(`<(${names.join("|")})\\b`, "g"))) {
    let depth = 0;
    let end = match.index + match[0].length;
    for (; end < text.length; end++) {
      const c = text[end];
      if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) break;
    }
    found.push({
      tag: text.slice(match.index, end),
      name: match[1]!,
      line: text.slice(0, match.index).split("\n").length,
    });
  }
  return found;
}

describe("every screen", () => {
  const files = sources(SRC).map((path) => ({
    path: relative(SRC, path),
    text: readFileSync(path, "utf8"),
  }));

  test("is read", () => {
    expect(files.length).toBeGreaterThan(20);
  });

  // A pressable's label may be its own text, which a screen reader reads; its role it cannot guess.
  test("says what each pressable is", () => {
    const unnamed = files.flatMap(({ path, text }) =>
      openingTags(text, ["Pressable", "TouchableOpacity"])
        .filter(({ tag }) => !tag.includes("accessibilityRole"))
        .map(({ line }) => `${path}:${line}`),
    );
    expect(unnamed).toEqual([]);
  });

  test("names each field and switch", () => {
    const unnamed = files.flatMap(({ path, text }) =>
      openingTags(text, ["TextInput", "Switch"])
        .filter(({ tag }) => !tag.includes("accessibilityLabel") && !tag.includes("{...rest}"))
        .map(({ line }) => `${path}:${line}`),
    );
    expect(unnamed).toEqual([]);
  });

  // The terminal's grid is a WebView of its own and keeps its columns; every other word scales.
  test("lets text grow with the system's size", () => {
    const fixed = files.flatMap(({ path, text }) =>
      /allowFontScaling=\{false\}|maxFontSizeMultiplier=\{1\}/.test(text) ? [path] : [],
    );
    expect(fixed).toEqual([]);
  });
});
