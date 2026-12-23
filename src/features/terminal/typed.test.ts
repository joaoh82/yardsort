import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { typedPart } from "./typed";

describe("typedPart", () => {
  it("keeps what a person types and pastes", () => {
    for (const keys of [
      "a",
      "\r",
      "\x03",
      "\x1b",
      "\x1b[A",
      "\x1b[1;5C",
      "\x1bOP",
      "\x1b[Z",
      "\x1b[3~",
      "\x1bb",
      "\x1b[13;2u",
      "é漢",
      "\x1b[200~two\rlines\x1b[201~",
    ]) {
      expect(typedPart(keys)).toBe(keys);
    }
  });

  it("drops focus and the mouse, and keeps a key that came with them", () => {
    expect(typedPart("\x1b[I\x1b[O")).toBe("");
    expect(typedPart("\x1b[<35;12;4M\x1b[<0;12;4M\x1b[<0;12;4m\x1b[<64;1;1M")).toBe("");
    expect(typedPart("\x1b[M !!\x1b[32;12;4M")).toBe("");
    expect(typedPart("\x1b[Ix\x1b[<64;1;1M")).toBe("x");
  });

  it("drops everything the terminal itself answers", async () => {
    const term = new Terminal({ allowProposedApi: true });
    const sent: string[] = [];
    term.onData((data) => sent.push(data));
    const queries = [
      "\x1b[c",
      "\x1b[>c",
      "\x1b[5n",
      "\x1b[6n",
      "\x1b[?6n",
      "\x1b[?25$p",
      "\x1b[4$p",
      "\x1bP$qm\x1b\\",
      "\x1bP$q q\x1b\\",
    ];
    for (const query of queries) {
      const before = sent.length;
      await new Promise<void>((done) => term.write(query, done));
      // The terminal really does answer each, so this stays a test of what it says.
      expect(sent.length, JSON.stringify(query)).toBeGreaterThan(before);
    }
    expect(sent.map(typedPart).join("")).toBe("");
    // These need a screen to answer: as xterm writes them.
    expect(typedPart("\x1b]11;rgb:1010/1212/1616\x1b\\\x1b]10;rgb:e6/e6/e6\x07")).toBe("");
    expect(typedPart("\x1b[4;600;800t\x1b[6;16;8t\x1b[8;24;80t")).toBe("");
    term.dispose();
  });
});
