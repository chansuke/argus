import { useState, type ReactNode } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { View } from "react-native";
import { age, agentName, answeredText, type Ack, type JobCard, type PermissionAnswer } from "@argus/client";
import { useCommand, useNow, usePermissionCall, useSubscription, type PermissionAsk } from "@argus/client/react";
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
  const now = useNow();
  const command = useCommand();
  const [sent, setSent] = useState<Ack | null>(null);
  const call = usePermissionCall(api, card.job, ask);
  const agent = card.agents.find((a) => a.run === ask.run);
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
          <Button main text="Allow once" disabled={command.busy} onPress={() => void answer("Allow")} />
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
          {agent?.activity.kind === "AwaitingHuman" && agent.activity.permission !== null && <Body strong>{agent.activity.permission}</Body>}
          <Loaded live={call}>
            {(found) =>
              found === null ? (
                <Body tone="bad">argus has no record of the call. Check the agent&apos;s terminal before you allow it.</Body>
              ) : (
                <>
                  <Note>Last recorded tool call: {found.title}. Check that it is the one being asked about.</Note>
                  <Code label="Recorded tool call">{found.record}</Code>
                </>
              )
            }
          </Loaded>
          <Note>To always allow this, answer in Claude&apos;s terminal. argus can&apos;t send that answer yet.</Note>
        </>
      )}
    </Home>
  );
}
