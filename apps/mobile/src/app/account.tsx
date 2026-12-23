// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/** The active profile: where it stands, its computers, the account's devices, and signing out. */

import type { DevicePage, DeviceSummary } from "@yardsort/remote-client";
import { Redirect, Stack } from "expo-router";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { Alert } from "react-native";

import { messageOf } from "../lib/accounts";
import { useApp, useSnapshot } from "../lib/context";
import { moment } from "../lib/format";
import type { Profile } from "../lib/profiles";
import { Computers } from "../ui/computers";
import { stillSignedIn } from "../ui/leaving";
import { SeenComputers } from "../ui/live";
import { Corner } from "../ui/notifications";
import { SettingsCorner } from "../ui/settings-corner";
import {
  Body,
  Button,
  Group,
  Icon,
  Mono,
  Problem,
  Row,
  Screen,
  Section,
  Waiting,
} from "../ui/parts";

export default function Account() {
  const { accounts } = useApp();
  const snapshot = useSnapshot();
  const profile = snapshot.active;
  const standing = snapshot.standing;

  if (!snapshot.loaded) return <Screen>{null}</Screen>;
  if (!profile) return <Redirect href="/connect" />;

  const title = (
    <>
      <Stack.Screen options={{ title: profile.serverName }} />
      <SettingsCorner />
    </>
  );

  if (!standing || standing.kind === "opening") {
    return (
      <Screen>
        {title}
        <Waiting label={`Signing in to ${profile.serverName}`} />
        <SeenComputers key={profile.id} />
      </Screen>
    );
  }

  if (standing.kind === "unreachable") {
    return (
      <Screen>
        {title}
        <Problem>
          {profile.serverName} could not be reached. {standing.message}
        </Problem>
        <Body muted>Nothing was changed on this phone. Your computers keep working.</Body>
        <Button title="Try again" kind="primary" onPress={() => void accounts.open()} />
        <SeenComputers key={profile.id} />
      </Screen>
    );
  }

  if (standing.kind === "otherServer") {
    return (
      <Screen>
        {title}
        <Problem>
          {profile.address} now answers as another server, “{standing.name}”. This phone sent it
          nothing, and will not.
        </Problem>
        <Body muted>
          If the server was moved or set up again, remove it from this phone and sign in again.
        </Body>
        <Button
          title="Remove from this phone"
          kind="danger"
          onPress={() => confirmForget(profile, () => void accounts.forgetHere(profile.id))}
        />
      </Screen>
    );
  }

  // Keyed, so one server's devices never show under another's name, and a late answer lands nowhere.
  return <SignedIn key={profile.id} profile={profile} title={title} />;
}

function SignedIn({ profile, title }: { profile: Profile; title: ReactNode }) {
  const { accounts } = useApp();
  const [page, setPage] = useState<DevicePage | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [signingOut, setSigningOut] = useState(false);
  /** The device being signed out of the account. */
  const [removing, setRemoving] = useState<DeviceSummary["id"] | null>(null);
  /** Goes up with each pull to refresh, for the computers to ask again too. */
  const [asked, setAsked] = useState(0);

  const fetchDevices = useCallback(
    () =>
      accounts.devices().then(
        (devices) => ({ devices, problem: null }),
        (error: unknown) => ({ devices: null, problem: messageOf(error) }),
      ),
    [accounts],
  );
  const show = (answer: { devices: DevicePage | null; problem: string | null }) => {
    if (answer.devices) setPage(answer.devices);
    setProblem(answer.problem);
  };

  useEffect(() => {
    let live = true;
    void fetchDevices().then((answer) => live && show(answer));
    return () => {
      live = false;
    };
  }, [fetchDevices, profile.id]);

  useEffect(() => {
    // The queue can flush without a token. Asking for permission stays on Settings → Notifications.
    void accounts.refreshQueuedNotifications().catch(() => {});
  }, [accounts, profile.id]);

  const refresh = async () => {
    setRefreshing(true);
    setAsked((n) => n + 1);
    show(await fetchDevices());
    setRefreshing(false);
  };

  const remove = async (device: DeviceSummary) => {
    setRemoving(device.id);
    try {
      await accounts.removeDevice(device.id);
      setAsked((n) => n + 1);
      show(await fetchDevices());
    } catch (error) {
      setProblem(messageOf(error));
    } finally {
      setRemoving(null);
    }
  };

  const signOut = async () => {
    setSigningOut(true);
    try {
      await accounts.signOut();
    } catch (error) {
      setSigningOut(false);
      stillSignedIn(profile.serverName, error, () => void accounts.forgetHere(profile.id));
    }
  };

  return (
    <Screen refreshing={refreshing} onRefresh={() => void refresh()}>
      {title}
      {/* Signed in, the corner has the bell too: how many things need you, on every computer. */}
      <Corner settings />
      <Body>
        Signed in to {profile.serverName} as {profile.deviceName}.
      </Body>
      <Mono>{profile.address}</Mono>
      {/* Two sign-ins at one server can be two accounts; a computer in another sees nothing here. */}
      {profile.email ? (
        <Body>Account: {profile.email}</Body>
      ) : (
        <Body muted>
          The account is not known here: this phone signed in before Yardsort kept it, or the server
          did not say. It shows from the next sign-in.
        </Body>
      )}

      <Computers asked={asked} />

      <Section title="This account’s devices" note={page?.devices.length}>
        {problem && <Problem>{problem}</Problem>}
        {!page && !problem && <Waiting label="Asking the server" />}
        <Group>
          {page?.devices.map((device) => (
            <DeviceRow
              key={device.id}
              device={device}
              busy={removing === device.id}
              onRemove={() => confirmRemove(device, () => void remove(device))}
            />
          ))}
        </Group>
        <Body muted>
          Every device signed in to your account uses its computers. If one is not yours, remove it
          and change your account’s password.
        </Body>
      </Section>

      <Button
        title="Sign out"
        kind="danger"
        busy={signingOut}
        onPress={() =>
          Alert.alert(
            `Sign out of ${profile.serverName}?`,
            "This phone stops reaching your computers, and they keep working. To use them again, sign in again.",
            [
              { text: "Cancel", style: "cancel" },
              { text: "Sign out", style: "destructive", onPress: () => void signOut() },
            ],
          )
        }
      />
    </Screen>
  );
}

function DeviceRow({
  device,
  busy,
  onRemove,
}: {
  device: DeviceSummary;
  busy: boolean;
  onRemove: () => void;
}) {
  const when = device.revokedAt
    ? `Signed out ${moment(device.revokedAt)}`
    : device.lastSeenAt
      ? `Last seen ${moment(device.lastSeenAt)}`
      : "Not seen yet";
  return (
    <Row
      title={device.name}
      plainTitle
      detail={`${KINDS[device.kind]} · ${PLATFORMS[device.platform]} · ${when}`}
      leading={<Icon name={device.kind === "phone" ? "phone" : "computer"} />}
      label={device.current ? `${device.name}, this phone` : device.name}
      {...(device.current ? { tag: "This phone" } : {})}
      trailing={
        device.current || device.revokedAt ? undefined : (
          <Button
            title="Remove"
            label={`Remove ${device.name}`}
            kind="quiet"
            compact
            busy={busy}
            onPress={onRemove}
          />
        )
      }
    />
  );
}

function confirmRemove(device: DeviceSummary, remove: () => void): void {
  const stops =
    device.kind === "phone"
      ? "It can no longer use any of your computers."
      : "It can no longer use your computers, and none of your devices can reach it. Agents running on it carry on.";
  Alert.alert(
    `Remove ${device.name}?`,
    `It is signed out of your account. ${stops} It gets back in by signing in again.`,
    [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: remove },
    ],
  );
}

function confirmForget(profile: Profile, forget: () => void): void {
  Alert.alert(
    `Remove ${profile.serverName}?`,
    "Its sign-in is deleted from this phone. Nothing is sent to the server.",
    [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: forget },
    ],
  );
}

const KINDS: Record<DeviceSummary["kind"], string> = {
  phone: "Phone",
  computer: "Computer",
  host: "Computer",
  other: "Device",
};

const PLATFORMS: Record<DeviceSummary["platform"], string> = {
  linux: "Linux",
  macos: "macOS",
  windows: "Windows",
  ios: "iOS",
  android: "Android",
  other: "Other",
};
