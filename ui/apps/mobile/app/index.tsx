import { useState } from "react";
import { useRouter, type Href } from "expo-router";
import { Pressable, Text, View } from "react-native";
import { activityText, age, attentionLabel, percent, type Overview, type QueueEntry } from "@argus/client";
import { useNow, useSubscription } from "@argus/client/react";
import { ConnectionNote } from "../src/ConnectionNote";
import { Body, Button, Loaded, Note, Panel, Pill, Screen, styles } from "../src/parts";
import { useSession } from "../src/session";

const NO_INPUT = {};

/** The phone screen that answers an item; `null`: only the desktop has one. */
function target({ job, attention }: QueueEntry): Href | null {
  if (attention.kind === "AwaitingPermission") {
    return { pathname: "/jobs/[job]/permission", params: { job, run: attention.run, since: String(attention.since_ms) } };
  }
  return attentionLabel(attention).place === "job" ? null : { pathname: "/jobs/[job]/review", params: { job } };
}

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
        <Panel key={j.job}>
          <Body strong>{j.title}</Body>
          {j.agents.map((a) => (
            <Note key={a.run}>{activityText(a.activity, now)}</Note>
          ))}
          <Note>{j.share === null ? "No plan yet" : percent(j.share)}</Note>
        </Panel>
      ))}
    </>
  );
}

function Item({ entry, now }: { entry: QueueEntry; now: number }) {
  const router = useRouter();
  const label = attentionLabel(entry.attention);
  const to = target(entry);
  const content = (
    <Panel tone={label.tone}>
      <View style={styles.row}>
        <Pill tone={label.tone}>{label.text}</Pill>
        <Text style={styles.mono}>{age(entry.attention.since_ms, now)}</Text>
      </View>
      <Body strong>{entry.title}</Body>
      <Note>
        {label.detail}
        {to === null && ". Open it on the desktop."}
      </Note>
    </Panel>
  );
  if (to === null) return content;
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
