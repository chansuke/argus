import { useState, type ReactNode } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { View } from "react-native";
import { age, agentName, answeredText, permissionNote, permissionWait, readable, type Ack, type JobCard, type PermissionAnswer } from "@argus/client";
import { useCommand, useNow, useSubscription, type PermissionAsk } from "@argus/client/react";
import { ConnectionNote } from "../../../src/ConnectionNote";
import { Body, Button, Code, ErrorNote, Loaded, Note, Panel, Screen, styles } from "../../../src/parts";
import { useSession } from "../../../src/session";

export default function Permission() {
  const { job, run, since } = useLocalSearchParams<{ job: string; run: string; since: string }>();
  const live = useSubscription(useSession().api.job, { job });
  const ask: PermissionAsk = { kind: "AwaitingPermission", run, since_ms: Number(since) };
  if (live.kind === "ready") return <Prompt key={`${run}:${since}`} card={live.value.detail.card} ask={ask} />;
  return (
    <Home title="Permission needed">
      <Loaded live={live}>{() => null}</Loaded>
    </Home>
  );
}

function Home(props: { title: string; detail?: string; footer?: ReactNode; children: ReactNode }) {
  const router = useRouter();
  return (
    <Screen
      {...props}
      onBack={() => {
        router.dismissTo("/");
      }}
    >
      <ConnectionNote />
      {props.children}
    </Screen>
  );
}

function Prompt({ card, ask }: { card: JobCard; ask: PermissionAsk }) {
  const { api } = useSession();
  const router = useRouter();
  const now = useNow();
  const command = useCommand();
  const [sent, setSent] = useState<Ack | null>(null);
  const agent = card.agents.find((a) => a.run === ask.run);
  const wait = permissionWait(agent, ask.since_ms);
  const note = wait === null ? null : permissionNote(wait);
  // The screen is about one prompt. Once the agent has moved on, it takes no answer.
  const waiting = card.attention.some((a) => a.kind === "AwaitingPermission" && a.run === ask.run && a.since_ms === ask.since_ms);
  const answer = async (answer: PermissionAnswer) => {
    const ack = await command.run([ask, answer], () => api.answer_permission({ job: card.job, run: ask.run, since_ms: ask.since_ms, answer }));
    if (ack !== undefined) setSent(ack);
  };
  const footer =
    waiting && sent === null ? (
      <>
        <ErrorNote error={command.error} />
        <View style={styles.row}>
          <Button text="Deny" disabled={command.busy} onPress={() => void answer("Deny")} />
          {wait?.can_allow === true && <Button main text="Allow once" disabled={command.busy} onPress={() => void answer("Allow")} />}
        </View>
      </>
    ) : undefined;
  return (
    <Home
      title={waiting ? "Permission needed" : "No longer waiting"}
      detail={`${card.title}${agent === undefined ? "" : ` · ${agentName(agent)}`} · ${age(ask.since_ms, now)}`}
      footer={footer}
    >
      {sent !== null && (
        <Panel tone={sent.duplicate ? "note" : "good"}>
          <Body>{answeredText(sent)}</Body>
        </Panel>
      )}
      {!waiting && sent === null && <Body>The agent no longer waits at this prompt. Nothing was sent.</Body>}
      {waiting && sent === null && (
        <>
          {wait?.tool != null && <Body strong>It wants to use {wait.tool}</Body>}
          {wait?.input != null && <Code label="What it asks to do">{readable(wait.input)}</Code>}
          {note !== null && <Body tone="note">{note}</Body>}
          <Note>Deny stops the agent. It then waits for you to say what to do instead.</Note>
        </>
      )}
      <Button
        text="What led here"
        onPress={() => {
          router.push({ pathname: "/jobs/[job]/conversation", params: { job: card.job } });
        }}
      />
    </Home>
  );
}
