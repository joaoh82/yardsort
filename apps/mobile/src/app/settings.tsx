// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The servers this phone is signed in to, and appearance, stay on this phone. Notification choices live on the account, on their own screen.
 * Diagnostics are read here, then shared from their own screen. The privacy policy opens on the
 * website: both stores ask for a link to it inside the app.
 */

import { useRouter } from "expo-router";
import { useSyncExternalStore } from "react";
import { Linking } from "react-native";

import { appearance, type Choice, CHOICES } from "../lib/appearance";
import { useSnapshot } from "../lib/context";
import { Body, Group, Row, Screen, Section } from "../ui/parts";

/** docs/privacy/policy.md, as the website renders it. */
export const PRIVACY_POLICY_URL = "https://www.yardsort.sh/privacy/";

const NAMES: Record<Choice, string> = {
  automatic: "Automatic",
  light: "Light",
  dark: "Dark",
};

export default function Settings() {
  const chosen = useSyncExternalStore(appearance.subscribe, appearance.get);
  const router = useRouter();
  const snapshot = useSnapshot();
  return (
    <Screen>
      {snapshot.profiles.length > 0 && (
        <Section title="Servers">
          <Group>
            <Row title="Servers on this phone" onPress={() => router.push("/servers")} />
          </Group>
          <Body muted>
            Switch to another server this phone is signed in to, add one, or remove one.
          </Body>
        </Section>
      )}
      {snapshot.active && (
        <Section title="Your account">
          <Group>
            <Row title="Export my account’s data" onPress={() => router.push("/export")} />
            <Row title="Delete my account" onPress={() => router.push("/delete-account")} />
          </Group>
          <Body muted>
            Everything {snapshot.active.serverName} keeps of your account, as a file you keep, or
            gone for every device. Nothing on your computers is deleted.
          </Body>
        </Section>
      )}
      <Section title="Notifications">
        <Group>
          <Row title="Notifications" onPress={() => router.push("/notifications")} />
        </Group>
        <Body muted>
          A notification opens the item on this phone. You answer a workflow, approve it, and
          install an update on the computer.
        </Body>
      </Section>
      <Section title="Appearance">
        <Group>
          {CHOICES.map((choice) => (
            <Row
              key={choice}
              title={NAMES[choice]}
              plainTitle
              {...(choice === "automatic" ? { detail: "As this phone is set" } : {})}
              checked={choice === chosen}
              onPress={() => appearance.choose(choice)}
            />
          ))}
        </Group>
        <Body muted>A terminal stays dark in all of them.</Body>
      </Section>
      <Section title="Diagnostics">
        <Group>
          <Row title="Diagnostics" onPress={() => router.push("/diagnostics")} />
        </Group>
        <Body muted>
          What happened to this phone’s connections, to read and then share when something goes
          wrong.
        </Body>
      </Section>
      <Section title="Privacy">
        <Group>
          <Row
            title="Privacy policy"
            onPress={() => void Linking.openURL(PRIVACY_POLICY_URL).catch(() => {})}
          />
        </Group>
        <Body muted>
          What Yardsort’s service keeps about you, and why. A server someone else runs has its own.
        </Body>
      </Section>
    </Screen>
  );
}
