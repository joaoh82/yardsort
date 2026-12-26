// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The few pieces every screen is built from, as the design has them (docs/design/33). Native
 * components only: text scales with the system's size, and every control says what it is to a
 * screen reader.
 */

import { Children, type ReactNode, useSyncExternalStore } from "react";
import {
  ActivityIndicator,
  Pressable,
  RefreshControl,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  type TextInputProps,
  useColorScheme,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import Svg, { Path } from "react-native-svg";

import { appearance } from "../lib/appearance";

// The desktop app's own, with faint text and amber words made stronger for a phone's small text,
// and the bright amber kept in light mode too, as buttons are filled with it (docs/design/33).
const LIGHT = {
  background: "#f4f5f7",
  surface: "#ffffff",
  raised: "#eceef1",
  line: "#d9dde3",
  lineStrong: "#b9c0ca",
  ink: "#14171c",
  muted: "#4b5563",
  faint: "#636c7a",
  accent: "#f5b83d",
  onAccent: "#14171c",
  accentText: "#8a5c00",
  accentTint: "#fbf0d6",
  online: "#1f7a45",
  onlineTint: "#e3f3e8",
  danger: "#b3261e",
  dangerTint: "#fbe9e7",
  merged: "#6b46c1",
  mergedTint: "#ece6fb",
  claude: "#c2603f",
  codex: "#2f74c0",
};

const DARK: typeof LIGHT = {
  background: "#0f1115",
  surface: "#14171c",
  raised: "#1b1f26",
  line: "#262b34",
  lineStrong: "#3a414d",
  ink: "#e8eaed",
  muted: "#9aa3af",
  faint: "#858d9a",
  accent: "#f5b83d",
  onAccent: "#14171c",
  accentText: "#f5b83d",
  accentTint: "#2a2413",
  online: "#4fbf7a",
  onlineTint: "#14271c",
  danger: "#f28b82",
  dangerTint: "#2b1716",
  merged: "#b79cf2",
  mergedTint: "#241d36",
  claude: "#cf6a48",
  codex: "#4a8ad0",
};

export type Colors = typeof LIGHT;

/** Both themes, for the test that holds their text to WCAG's contrast (test/screens/accessibility). */
export const THEMES = { light: LIGHT, dark: DARK } as const;

/** What this person chose, or else as the phone is. */
export function useScheme(): "light" | "dark" {
  const chosen = useSyncExternalStore(appearance.subscribe, appearance.get);
  const phone = useColorScheme();
  if (chosen !== "automatic") return chosen;
  return phone === "dark" ? "dark" : "light";
}

export function useColors(): Colors {
  return useScheme() === "dark" ? DARK : LIGHT;
}

/** Embedded by the build (app.config.ts). A weight is its own family, so nothing sets `fontWeight`. */
export const FONTS = {
  regular: "Inter-Regular",
  medium: "Inter-Medium",
  semibold: "Inter-SemiBold",
  mono: "JetBrainsMono-Regular",
  monoMedium: "JetBrainsMono-Medium",
};

const ICONS = {
  check: "M5 12.5l4.5 4.5L19 7.5",
  chevron: "M9 6l6 6-6 6",
  cross: "M6.5 6.5l11 11M17.5 6.5l-11 11",
  warning: "M12 4l9.5 16h-19L12 4zM12 10.5v4.5M12 17.6v.4",
  computer: "M4 5h16v11H4zM9 20h6M12 16v4",
  phone: "M8 3h8a1 1 0 011 1v16a1 1 0 01-1 1H8a1 1 0 01-1-1V4a1 1 0 011-1zM11 18h2",
  note: "M7 4h7l4 4v12H7zM14 4v4h4M10 13h5M10 16h5",
  server: "M5 5h14v6H5zM5 13h14v6H5zM8 8h.01M8 16h.01",
  settings:
    "M12.22 2h-.44a2 2 0 00-2 2v.18a2 2 0 01-1 1.73l-.43.25a2 2 0 01-2 0l-.15-.08a2 2 0 00-2.73.73l-.22.38a2 2 0 00.73 2.73l.15.1a2 2 0 011 1.72v.51a2 2 0 01-1 1.74l-.15.09a2 2 0 00-.73 2.73l.22.38a2 2 0 002.73.73l.15-.08a2 2 0 012 0l.43.25a2 2 0 011 1.73V20a2 2 0 002 2h.44a2 2 0 002-2v-.18a2 2 0 011-1.73l.43-.25a2 2 0 012 0l.15.08a2 2 0 002.73-.73l.22-.39a2 2 0 00-.73-2.73l-.15-.08a2 2 0 01-1-1.74v-.5a2 2 0 011-1.74l.15-.09a2 2 0 00.73-2.73l-.22-.38a2 2 0 00-2.73-.73l-.15.08a2 2 0 01-2 0l-.43-.25a2 2 0 01-1-1.73V4a2 2 0 00-2-2zM15 12a3 3 0 11-6 0 3 3 0 016 0z",
  terminal: "M5 7l5 5-5 5M12 18h7",
  bell: "M6 16.5V11a6 6 0 0112 0v5.5l1.5 2h-15l1.5-2zM10 20.5a2.2 2.2 0 004 0",
};

export function Icon({
  name,
  color,
  size = 24,
}: {
  name: keyof typeof ICONS;
  color?: string;
  /** Its side, in points. Smaller beside a line of small text. */
  size?: number;
}) {
  const colors = useColors();
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24" fill="none">
      <Path
        d={ICONS[name]}
        stroke={color ?? colors.muted}
        strokeWidth={1.8}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </Svg>
  );
}

export function Screen({
  children,
  refreshing,
  onRefresh,
}: {
  children: ReactNode;
  /** Pull to refresh, when given. */
  refreshing?: boolean;
  onRefresh?: () => void;
}) {
  const colors = useColors();
  return (
    <SafeAreaView
      edges={["bottom", "left", "right"]}
      style={[styles.fill, { backgroundColor: colors.background }]}
    >
      {/* From iOS 26 the header is glass over the screen, so the content has to start below it. */}
      <ScrollView
        testID="screen"
        contentInsetAdjustmentBehavior="automatic"
        contentContainerStyle={styles.screen}
        keyboardShouldPersistTaps="handled"
        refreshControl={
          onRefresh ? (
            <RefreshControl refreshing={refreshing ?? false} onRefresh={onRefresh} />
          ) : undefined
        }
      >
        {children}
      </ScrollView>
    </SafeAreaView>
  );
}

export function Title({ children }: { children: ReactNode }) {
  const colors = useColors();
  return (
    <Text accessibilityRole="header" style={[styles.title, { color: colors.ink }]}>
      {children}
    </Text>
  );
}

export function Body({ children, muted }: { children: ReactNode; muted?: boolean }) {
  const colors = useColors();
  return (
    <Text style={[styles.body, { color: muted ? colors.muted : colors.ink }]}>{children}</Text>
  );
}

/** What a machine says rather than a person: an address, a branch. */
export function Mono({ children }: { children: ReactNode }) {
  const colors = useColors();
  return <Text style={[styles.mono, { color: colors.muted }]}>{children}</Text>;
}

export function Card({
  children,
  label,
  onPress,
}: {
  children: ReactNode;
  label?: string;
  /** What pressing it does, when it does anything. */
  onPress?: () => void;
}) {
  const colors = useColors();
  if (onPress) {
    return (
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={label}
        onPress={onPress}
        style={({ pressed }) => [
          styles.card,
          {
            backgroundColor: colors.surface,
            borderColor: colors.line,
            opacity: pressed ? 0.7 : 1,
          },
        ]}
      >
        {children}
      </Pressable>
    );
  }
  return (
    <View
      accessibilityLabel={label}
      style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.line }]}
    >
      {children}
    </View>
  );
}

export function Field({
  label,
  hint,
  ...input
}: { label: string; hint?: string } & TextInputProps) {
  const colors = useColors();
  return (
    <View style={styles.field}>
      <Text style={[styles.caption, { color: colors.muted }]}>{label}</Text>
      <TextInput
        accessibilityLabel={label}
        {...(hint ? { accessibilityHint: hint } : {})}
        placeholderTextColor={colors.faint}
        style={[
          styles.input,
          { color: colors.ink, borderColor: colors.lineStrong, backgroundColor: colors.surface },
        ]}
        {...input}
      />
      {hint && <Text style={[styles.caption, { color: colors.muted }]}>{hint}</Text>}
    </View>
  );
}

export function Button({
  title,
  label,
  onPress,
  kind = "plain",
  busy = false,
  disabled = false,
  compact = false,
}: {
  title: string;
  /** What a screen reader says, when the title alone does not say of what. */
  label?: string;
  onPress: () => void;
  kind?: "primary" | "plain" | "quiet" | "danger";
  busy?: boolean;
  disabled?: boolean;
  /** As tall as a key, to sit beside a field. */
  compact?: boolean;
}) {
  const colors = useColors();
  const primary = kind === "primary";
  const off = disabled || busy;
  const words =
    kind === "primary"
      ? colors.onAccent
      : kind === "danger"
        ? colors.danger
        : kind === "quiet"
          ? colors.muted
          : colors.ink;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label ?? title}
      accessibilityState={{ disabled: off, busy }}
      disabled={off}
      onPress={onPress}
      style={({ pressed }) => [
        styles.button,
        compact && styles.compact,
        {
          backgroundColor: primary ? colors.accent : kind === "plain" ? colors.raised : undefined,
          borderColor: kind === "danger" ? colors.danger : colors.line,
          borderWidth:
            primary || kind === "quiet" ? 0 : kind === "danger" ? 1 : StyleSheet.hairlineWidth,
          opacity: off ? 0.5 : pressed ? 0.7 : 1,
        },
      ]}
    >
      {busy ? (
        <ActivityIndicator color={words} />
      ) : (
        <Text style={[styles.buttonText, { color: words }]}>{title}</Text>
      )}
    </Pressable>
  );
}

/** A small heading inside a section. */
export function Label({ children, note }: { children: ReactNode; note?: ReactNode }) {
  const colors = useColors();
  return (
    <View style={styles.labelLine}>
      <Text accessibilityRole="header" style={[styles.label, { color: colors.faint }]}>
        {children}
      </Text>
      {note !== undefined && <Text style={[styles.label, { color: colors.faint }]}>{note}</Text>}
    </View>
  );
}

/** A part of a screen, under its heading. */
export function Section({
  title,
  note,
  children,
}: {
  title?: ReactNode;
  /** Beside the heading: how many, or what the section is doing. */
  note?: ReactNode;
  children: ReactNode;
}) {
  return (
    <View style={styles.section}>
      {title !== undefined && <Label note={note}>{title}</Label>}
      {children}
    </View>
  );
}

/**
 * A part of a screen that folds away under its heading: pressing the heading hides what is in it,
 * and pressing it again shows it. Whether it is open is the screen's to keep.
 */
export function Fold({
  title,
  note,
  attention,
  open,
  keep = false,
  onToggle,
  children,
}: {
  title: string;
  /** Beside the heading: how many. */
  note?: string | number;
  /** After the note, something inside worth opening it for. */
  attention?: string | undefined;
  open: boolean;
  /** Folding only hides what is in it, for something under way in there that must not be lost. */
  keep?: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const colors = useColors();
  const says = [title, note, attention].filter((part) => part !== undefined).join(", ");
  return (
    <View style={styles.fold}>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={says}
        accessibilityState={{ expanded: open }}
        hitSlop={FOLD_SLOP}
        onPress={onToggle}
        style={({ pressed }) => [styles.foldLine, { opacity: pressed ? 0.6 : 1 }]}
      >
        <Text style={[styles.foldMark, { color: colors.faint }]}>{open ? "▾" : "▸"}</Text>
        <Text numberOfLines={1} style={[styles.label, styles.foldTitle, { color: colors.faint }]}>
          {title}
        </Text>
        {note !== undefined && <Text style={[styles.label, { color: colors.faint }]}>{note}</Text>}
        {attention !== undefined && (
          <Text style={[styles.label, { color: colors.accentText }]}>· {attention}</Text>
        )}
      </Pressable>
      {keep ? <View style={open ? undefined : styles.hidden}>{children}</View> : open && children}
    </View>
  );
}

/** A heading is a thin line of text: this makes it as easy to press as a row. */
const FOLD_SLOP = { top: 8, bottom: 8, left: 8, right: 8 };

/** Rows that belong together, with a line between each. */
export function Group({ children }: { children: ReactNode }) {
  const colors = useColors();
  const rows = Children.toArray(children);
  if (rows.length === 0) return null;
  return (
    <View style={[styles.group, { backgroundColor: colors.surface, borderColor: colors.line }]}>
      {rows.map((row, at) => (
        <View key={at}>
          {at > 0 && <View style={[styles.divider, { backgroundColor: colors.line }]} />}
          {row}
        </View>
      ))}
    </View>
  );
}

/** One line of a group: pressable when it goes somewhere, and with a chevron to say so. */
export function Row({
  title,
  about,
  detail,
  monoDetail,
  attention,
  plainTitle,
  leading,
  tag,
  badge,
  badgeKind = "now",
  trailing,
  label,
  selected,
  checked,
  busy,
  disabled,
  onPress,
}: {
  title: string;
  /** A line a machine says, under the title. */
  about?: string;
  detail?: string;
  /** The detail is a branch, a state or an address, not a sentence. */
  monoDetail?: boolean;
  /** After the detail, in amber: something here that wants its person. */
  attention?: string | undefined;
  /** The title reads as text in a list, rather than as a name. */
  plainTitle?: boolean;
  leading?: ReactNode;
  /** Words at the end, outlined. */
  tag?: string;
  /** Something at the end that is happening now. */
  badge?: string;
  /**
   * What the badge says by its look as well as its words: `now` for something going on, `needs`
   * (filled) for something that waits for its person, `finished` (outlined) for something done
   * and not looked at.
   */
  badgeKind?: "now" | "needs" | "finished";
  /** At the end, under the badge when there is one: something of the row's own to press. */
  trailing?: ReactNode;
  /** What a screen reader says, when not the title and detail. */
  label?: string;
  selected?: boolean;
  /** One of a choice, this one or not, rather than somewhere to go. */
  checked?: boolean;
  busy?: boolean;
  disabled?: boolean;
  onPress?: () => void;
}) {
  const colors = useColors();
  const says = label ?? [title, detail, attention].filter(Boolean).join(", ");
  const inside = (
    <>
      {leading}
      <View style={styles.rowText}>
        <Text style={[plainTitle ? styles.rowPlain : styles.rowTitle, { color: colors.ink }]}>
          {title}
        </Text>
        {about ? <Text style={[styles.monoSmall, { color: colors.muted }]}>{about}</Text> : null}
        {detail || attention ? (
          <Text style={[monoDetail ? styles.monoSmall : styles.caption, { color: colors.muted }]}>
            {detail}
            {attention ? (
              <Text style={{ color: colors.accentText }}>
                {detail ? " · " : ""}
                {attention}
              </Text>
            ) : null}
          </Text>
        ) : null}
      </View>
      {badge || trailing ? (
        <View style={styles.rowEnd}>
          {badge ? (
            <View
              style={[
                styles.badge,
                badgeKind === "needs"
                  ? { backgroundColor: colors.accent }
                  : badgeKind === "finished"
                    ? styles.badgeOutlined
                    : { backgroundColor: colors.accentTint },
                badgeKind === "finished" && { borderColor: colors.accentText },
              ]}
            >
              <Text
                style={[
                  styles.monoSmall,
                  { color: badgeKind === "needs" ? colors.onAccent : colors.accentText },
                ]}
              >
                {badge}
              </Text>
            </View>
          ) : null}
          {trailing}
        </View>
      ) : null}
      {tag ? (
        <View style={[styles.tag, { borderColor: colors.lineStrong }]}>
          <Text style={[styles.monoSmall, { color: colors.accentText }]}>{tag}</Text>
        </View>
      ) : null}
      {checked ? <Icon name="check" color={colors.accentText} /> : null}
      {onPress && checked === undefined ? <Icon name="chevron" color={colors.faint} /> : null}
    </>
  );
  if (!onPress) {
    return (
      <View accessibilityLabel={says} style={styles.row}>
        {inside}
      </View>
    );
  }
  return (
    <Pressable
      accessibilityRole={checked === undefined ? "button" : "radio"}
      accessibilityLabel={says}
      {...(selected !== undefined || busy !== undefined
        ? { accessibilityState: { selected: selected ?? false, busy: busy ?? false } }
        : {})}
      {...(checked !== undefined ? { accessibilityState: { checked } } : {})}
      disabled={disabled ?? false}
      onPress={onPress}
      style={({ pressed }) => [styles.row, { opacity: pressed ? 0.7 : 1 }]}
    >
      {inside}
    </Pressable>
  );
}

/** A computer's standing at a glance. Filled or hollow as well as its color, for those who can't tell. */
export function Dot({ kind }: { kind: "on" | "off" | "trying" | "bad" }) {
  const colors = useColors();
  const color =
    kind === "on"
      ? colors.online
      : kind === "trying"
        ? colors.accentText
        : kind === "bad"
          ? colors.danger
          : colors.faint;
  return (
    <View
      style={[
        styles.dot,
        kind === "on" ? { backgroundColor: color } : { borderColor: color, borderWidth: 2 },
      ]}
    />
  );
}

/** Something that went wrong, announced to a screen reader as it appears. */
export function Problem({
  children,
  attention,
}: {
  children: ReactNode;
  /** Something to look at before going on, rather than something that failed. */
  attention?: boolean;
}) {
  const colors = useColors();
  return (
    <Text
      accessibilityRole="alert"
      accessibilityLiveRegion="polite"
      style={[
        styles.body,
        styles.problem,
        attention
          ? { color: colors.accentText, backgroundColor: colors.accentTint }
          : { color: colors.danger, backgroundColor: colors.dangerTint },
      ]}
    >
      {children}
    </Text>
  );
}

export function Waiting({ label }: { label: string }) {
  const colors = useColors();
  return (
    <View style={styles.waiting} accessibilityLabel={label}>
      <ActivityIndicator color={colors.muted} />
      <Text style={[styles.body, { color: colors.muted }]}>{label}</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  screen: { padding: 16, gap: 16 },
  title: { fontFamily: FONTS.semibold, fontSize: 22, lineHeight: 28 },
  body: { fontFamily: FONTS.regular, fontSize: 15, lineHeight: 21 },
  caption: { fontFamily: FONTS.regular, fontSize: 13, lineHeight: 18 },
  mono: { fontFamily: FONTS.mono, fontSize: 13, lineHeight: 18 },
  monoSmall: { fontFamily: FONTS.mono, fontSize: 12, lineHeight: 16 },
  card: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 14, padding: 16, gap: 12 },
  field: { gap: 6 },
  label: {
    fontFamily: FONTS.monoMedium,
    fontSize: 11,
    lineHeight: 14,
    letterSpacing: 0.7,
    textTransform: "uppercase",
  },
  labelLine: {
    flexDirection: "row",
    justifyContent: "space-between",
    gap: 8,
    paddingHorizontal: 4,
  },
  section: { gap: 8, marginTop: 8 },
  fold: { marginTop: 2 },
  hidden: { display: "none" },
  foldLine: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingHorizontal: 4,
    paddingVertical: 8,
  },
  foldMark: { fontSize: 12, lineHeight: 14, width: 12 },
  foldTitle: { flex: 1 },
  group: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 14, overflow: "hidden" },
  divider: { height: StyleSheet.hairlineWidth },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 60,
    paddingVertical: 12,
    paddingLeft: 16,
    paddingRight: 12,
  },
  rowText: { flex: 1, gap: 4 },
  rowEnd: { alignItems: "flex-end", gap: 6 },
  rowTitle: { fontFamily: FONTS.semibold, fontSize: 16, lineHeight: 21 },
  rowPlain: { fontFamily: FONTS.medium, fontSize: 15, lineHeight: 21 },
  badge: { borderRadius: 6, paddingHorizontal: 8, paddingVertical: 4 },
  badgeOutlined: { borderWidth: 1, paddingHorizontal: 7, paddingVertical: 3 },
  tag: {
    borderWidth: StyleSheet.hairlineWidth,
    borderRadius: 6,
    paddingHorizontal: 8,
    paddingVertical: 4,
  },
  dot: { width: 10, height: 10, borderRadius: 5, margin: 1 },
  input: {
    borderWidth: StyleSheet.hairlineWidth,
    borderRadius: 10,
    minHeight: 48,
    paddingHorizontal: 14,
    paddingVertical: 10,
    fontFamily: FONTS.mono,
    fontSize: 13,
  },
  button: {
    borderRadius: 10,
    minHeight: 48,
    paddingHorizontal: 16,
    alignItems: "center",
    justifyContent: "center",
  },
  compact: { minHeight: 44 },
  buttonText: { fontFamily: FONTS.medium, fontSize: 15, lineHeight: 21 },
  problem: {
    borderRadius: 10,
    overflow: "hidden",
    paddingHorizontal: 14,
    paddingVertical: 12,
  },
  waiting: { flexDirection: "row", gap: 10, alignItems: "center" },
});
