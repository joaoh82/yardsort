/**
 * What a terminal sends without anyone typing: focus coming and going, the mouse (movement, a
 * click, the wheel), and its answers to what a program asks it (what it is, where its cursor is,
 * its colours, its modes, its size).
 */
const NOT_TYPED = new RegExp(
  [
    // Focus, and the mouse in each encoding.
    "\\x1b\\[[IO]",
    "\\x1b\\[<[\\d;]+[Mm]",
    "\\x1b\\[\\d+;\\d+;\\d+M",
    "\\x1b\\[M[\\s\\S]{3}",
    // What it is (DA), its status and cursor (DSR), its modes, its size, its keyboard flags.
    "\\x1b\\[[?>=]?[\\d;]*c",
    "\\x1b\\[0n",
    "\\x1b\\[\\??\\d+;\\d+R",
    "\\x1b\\[\\??\\d+;\\d+\\$y",
    "\\x1b\\[[468];\\d+;\\d+t",
    "\\x1b\\[\\?\\d+u",
    // Colours (OSC), and settings (DCS), up to their terminator.
    "\\x1b\\][\\s\\S]*?(?:\\x07|\\x1b\\\\)",
    "\\x1bP[\\s\\S]*?\\x1b\\\\",
  ].join("|"),
  "g",
);

/**
 * The part of what a terminal view sends that a person typed or pasted. For a terminal where
 * typing takes control from somebody: what the view says by itself must not.
 */
export function typedPart(data: string): string {
  return data.replace(NOT_TYPED, "");
}
