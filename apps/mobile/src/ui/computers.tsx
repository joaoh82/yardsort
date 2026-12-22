// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The account's computers: those this phone uses, each with whether it can be reached (31 §5), and
 * those it cannot use yet, each with why (51 §2). Channels are held only while this is on screen
 * and the app is in the foreground.
 */

import type { GrantId, HostId } from "@yardsort/remote-client";
import { useRouter } from "expo-router";
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";

import { type Computer, type ComputerList, messageOf, type Outside } from "../lib/accounts";
import { useApp, useSnapshot } from "../lib/context";
import { Presence, type Reach } from "../lib/presence";
import {
  describeReach,
  PARTED,
  reachDot,
  SeenComputers,
  UNREACHABLE,
  useLive,
  useNetworkChanges,
} from "./live";
import { countWords } from "../lib/notifications";
import { useLists, useListsOf } from "./notifications";
import { Body, Button, Card, Dot, Group, Problem, Row, Section, Waiting } from "./parts";

/** How often the list is asked again while a request waits at a computer (31 §5). */
const WAITING_POLL_MS = 2_000;
/** And while a computer is away, or none is signed in yet: its person may be at it now. */
const SETTLING_POLL_MS = 15_000;

export function Computers({ asked }: { asked: number }) {
  const { accounts, diagnostics } = useApp();
  const { lost } = useSnapshot();
  const router = useRouter();
  const presence = useMemo(
    () =>
      new Presence({
        open: (host) => accounts.openChannel(host),
        explain: (host) => accounts.explain(host),
        diagnostics,
      }),
    [accounts, diagnostics],
  );
  const reach = useSyncExternalStore(presence.subscribe, presence.getSnapshot);
  useNetworkChanges(presence);
  const [list, setList] = useState<ComputerList | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const live = useLive();

  const load = useCallback(
    () =>
      accounts.computers().then(
        (answer) => {
          setList(answer);
          setProblem(null);
        },
        (error: unknown) => setProblem(messageOf(error)),
      ),
    [accounts],
  );

  // Asked again on coming back, and on each pull to refresh.
  useEffect(() => {
    if (live) void load();
  }, [live, asked, load]);

  // Held only while someone can see the answer.
  const hosts = useMemo(() => list?.computers.map((c) => c.host) ?? [], [list]);
  useEffect(() => {
    if (live) presence.watch(hosts);
    else presence.stop();
  }, [live, hosts, presence]);
  useEffect(() => () => presence.stop(), [presence]);

  // Each computer's Notifications list, read through the channel already held to it.
  useListsOf(list?.computers ?? null, reach, presence);
  const { held } = useLists();

  // A computer that stopped letting this phone in: the list knows what became of it.
  const gone = [...reach.values()].filter((r) => r.kind === "gone").length;
  useEffect(() => {
    if (gone > 0) void load();
  }, [gone, load]);

  const waiting =
    (list?.waiting.length ?? 0) > 0 || (list?.outside.some((c) => c.why === "waiting") ?? false);
  const settling = list !== null && (list.onAccount.size === 0 || list.outside.length > 0);
  const every = waiting ? WAITING_POLL_MS : settling ? SETTLING_POLL_MS : null;
  useEffect(() => {
    if (!live || every === null) return;
    const timer = setInterval(() => void load(), every);
    return () => clearInterval(timer);
  }, [live, every, load]);

  const takeBack = async (grant: GrantId) => {
    try {
      await accounts.unpair(grant);
    } catch (error) {
      setProblem(messageOf(error));
    }
    await load();
  };

  const askAgain = async (host: HostId) => {
    try {
      await accounts.askAgain(host);
    } catch (error) {
      setProblem(messageOf(error));
      return;
    }
    await load();
  };

  const anyIs = (kind: Reach["kind"]) =>
    list?.computers.some((c) => reach.get(c.host)?.kind === kind) ?? false;

  // A server from before a device could ask by itself: a code is the only way in.
  const older = list !== null && list.onAccount.size > 0 && list.byCode && !list.outside.length;

  return (
    <Section
      title="Computers"
      note={list ? list.computers.length + list.outside.length : undefined}
    >
      {lost.map(({ host, name, why }) => (
        <Card key={host} label={`${name} ${PARTED[why].what}`}>
          <Body>
            {name} {PARTED[why].what} {PARTED[why].next}
          </Body>
          <Button title="OK" onPress={() => accounts.dismissLost(host)} />
        </Card>
      ))}
      {problem && <Problem>{problem}</Problem>}
      {list?.problem && !problem && <Problem>{list.problem}</Problem>}
      {!list && !problem && <Waiting label="Asking the server" />}
      {!list && <SeenComputers />}
      {list?.onAccount.size === 0 && (
        <Body muted>
          No computer is signed in to this account yet. On your computer, open Yardsort’s Settings →
          Remote and sign in with the same account. It then shows here.
        </Body>
      )}
      {older && list.computers.length === 0 && !waiting && (
        <Body muted>
          No computer lets this phone in yet. On one, open Yardsort’s Settings → Remote and show a
          pairing code, then pair here.
        </Body>
      )}
      <Group>
        {list?.computers.map((computer) => (
          <ComputerRow
            key={computer.grant}
            computer={computer}
            reach={reach.get(computer.host)}
            waits={
              reach.get(computer.host)?.kind === "online"
                ? countWords(
                    held.get(computer.host)?.page?.needs ?? 0,
                    held.get(computer.host)?.page?.finished ?? 0,
                  )
                : null
            }
            onOpen={() => router.push({ pathname: "/computer", params: { host: computer.host } })}
          />
        ))}
        {list?.outside.map((computer) => (
          <OutsideRow
            key={computer.host}
            computer={computer}
            onCode={() => router.push("/pair")}
            onAskAgain={() => void askAgain(computer.host)}
          />
        ))}
      </Group>
      {anyIs("offline") && <Body muted>Offline does not mean its agents stopped.</Body>}
      {anyIs("unreachable") && <Body muted>{UNREACHABLE}</Body>}
      {list?.waiting.map((grant) => (
        <Card key={grant.id} label={`Waiting for ${grant.hostName}`}>
          <Body>Waiting for an answer at {grant.hostName}.</Body>
          <Button title="Cancel the request" onPress={() => void takeBack(grant.id)} />
        </Card>
      ))}
      {list?.byCode && (
        <Button
          title="Pair with a code"
          kind={older ? "primary" : "plain"}
          onPress={() => router.push("/pair")}
        />
      )}
    </Section>
  );
}

function ComputerRow({
  computer,
  reach,
  waits,
  onOpen,
}: {
  computer: Computer;
  reach: Reach | undefined;
  /** How many things need you there and how many finished, in words, when any do. */
  waits: string | null;
  onOpen: () => void;
}) {
  return (
    <Row
      title={computer.name}
      detail={describeReach(reach, computer.lastSeenAt)}
      monoDetail
      attention={waits ?? undefined}
      leading={<Dot kind={reachDot(reach)} />}
      onPress={onOpen}
    />
  );
}

/** Why a computer cannot be used yet, and what to do about it. */
const OUTSIDE: Record<Outside["why"], string> = {
  waiting: "Waiting for its answer. If it asks first, say yes there.",
  unanswered: "It asks first, and nobody answered there in time. Tap to ask again.",
  refused: "It said no to this phone. Tap to enter a code it shows.",
  takenBack: "It no longer lets this phone in. Tap to enter a code it shows.",
  offline: "Offline. This phone asks to use it once it is back.",
  notAsked: "It could not be asked to let this phone in.",
};

function OutsideRow({
  computer: { name, why },
  onCode,
  onAskAgain,
}: {
  computer: Outside;
  onCode: () => void;
  onAskAgain: () => void;
}) {
  const press =
    why === "unanswered"
      ? onAskAgain
      : why === "refused" || why === "takenBack"
        ? onCode
        : undefined;
  return (
    <Row
      title={name}
      detail={OUTSIDE[why]}
      leading={<Dot kind={why === "waiting" ? "trying" : "off"} />}
      {...(press ? { onPress: press } : {})}
    />
  );
}
