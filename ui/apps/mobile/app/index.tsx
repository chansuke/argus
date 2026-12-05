import { useState } from "react";
import { useRouter, type Href } from "expo-router";
import { Pressable, Text, View } from "react-native";
import { activityText, age, attentionLabel, percent, type JobCard, type Overview, type QueueEntry } from "@argus/client";
import { useNow, useSubscription } from "@argus/client/react";
import { ConnectionNote } from "../src/ConnectionNote";
import { Body, Button, Loaded, Note, Panel, Pill, Screen, styles } from "../src/parts";
import { useSession } from "../src/session";

const NO_INPUT = {};

/** The phone screen that answers an item. Where only the desktop can answer, the
 * conversation shows what happened. */
function target({ job, attention }: QueueEntry): { to: Href; answers: boolean } {
  if (attention.kind === "AwaitingPermission") {
    return { to: { pathname: "/jobs/[job]/permission", params: { job, run: attention.run, since: String(attention.since_ms) } }, answers: true };
  }
  if (attentionLabel(attention).place === "job") return { to: conversation(job), answers: false };
  return { to: { pathname: "/jobs/[job]/review", params: { job } }, answers: true };
}

const conversation = (job: string): Href => ({ pathname: "/jobs/[job]/conversation", params: { job } });

export default function Home() {
  const { api, unpair } = useSession();
  const live = useSubscription(api.overview, NO_INPUT);
  const now = useNow();
  const [leaving, setLeaving] = useState(false);
  return (
    <Screen title="Needs you" detail="Most urgent first">
      <ConnectionNote />
      <Loaded live={live}>{(overview) => <Queue overview={overview} now={now} />}</Loaded>
      {leaving ? (
        <View style={styles.gap}>
          <Note>This forgets the host on this phone. To revoke the token, remove this device from the host&apos;s settings.</Note>
          <View style={styles.row}>
            <Button
              text="Stay paired"
              onPress={() => {
                setLeaving(false);
              }}
            />
            <Button text="Unpair" onPress={() => void unpair()} />
          </View>
        </View>
      ) : (
        <Button
          text="Unpair this phone"
          onPress={() => {
            setLeaving(true);
          }}
        />
      )}
    </Screen>
  );
}

function Queue({ overview, now }: { overview: Overview; now: number }) {
  const waiting = new Set(overview.queue.map((e) => e.job));
  const running = overview.jobs.filter((j) => j.state.kind === "Working" && !waiting.has(j.job));
  return (
    <>
      {overview.queue.length === 0 && <Note>Nothing needs you.</Note>}
      {overview.queue.map((entry) => (
        <Item key={`${entry.job}:${JSON.stringify(entry.attention)}`} entry={entry} now={now} />
      ))}
      {running.length > 0 && <Note>Also running</Note>}
      {running.map((j) => (
        <Running key={j.job} card={j} now={now} />
      ))}
    </>
  );
}

function Running({ card, now }: { card: JobCard; now: number }) {
  const router = useRouter();
  return (
    <Pressable
      accessibilityRole="link"
      accessibilityLabel={`${card.title}: what it's doing`}
      onPress={() => {
        router.push(conversation(card.job));
      }}
    >
      <Panel>
        <Body strong>{card.title}</Body>
        {card.agents.map((a) => (
          <Note key={a.run}>{activityText(a.activity, now)}</Note>
        ))}
        <Note>{card.share === null ? "No plan yet" : percent(card.share)}</Note>
      </Panel>
    </Pressable>
  );
}

function Item({ entry, now }: { entry: QueueEntry; now: number }) {
  const router = useRouter();
  const label = attentionLabel(entry.attention);
  const { to, answers } = target(entry);
  const content = (
    <Panel tone={label.tone}>
      <View style={styles.row}>
        <Pill tone={label.tone}>{label.text}</Pill>
        <Text style={styles.mono}>{age(entry.attention.since_ms, now)}</Text>
      </View>
      <Body strong>{entry.title}</Body>
      <Note>
        {label.detail}
        {!answers && ". Answer it on the desktop; here you can see what happened."}
      </Note>
    </Panel>
  );
  return (
    <Pressable
      accessibilityRole="link"
      accessibilityLabel={`${entry.title}: ${label.text}`}
      onPress={() => {
        router.push(to);
      }}
    >
      {content}
    </Pressable>
  );
}
