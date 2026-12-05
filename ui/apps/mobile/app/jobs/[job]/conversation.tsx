import { useState } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Pressable, Text, View } from "react-native";
import {
  agentName,
  callState,
  clipNote,
  entryLine,
  keysText,
  readable,
  saidLabel,
  type AgentNow,
  type ConversationEntry,
  type Said,
} from "@argus/client";
import { useConversation, useNow, useSubscription } from "@argus/client/react";
import { ConnectionNote } from "../../../src/ConnectionNote";
import { Body, Button, Code, ErrorNote, Loaded, Note, Panel, Pill, Screen, styles } from "../../../src/parts";
import { useSession } from "../../../src/session";

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour12: false });

/** What the agents said and ran, newest last. One line each; a tap shows all of it. */
export default function Conversation() {
  const { job } = useLocalSearchParams<{ job: string }>();
  const router = useRouter();
  const { api } = useSession();
  const view = useConversation(api, job, 30);
  const pulse = useSubscription(api.job, { job });
  const card = pulse.kind === "ready" ? pulse.value.detail.card : undefined;
  const now = useNow();
  return (
    <Screen
      title="What it's doing"
      detail={card?.title ?? "Conversation"}
      follow
      onBack={() => {
        router.back();
      }}
    >
      <ConnectionNote />
      <Loaded live={view.live}>
        {() => (
          <>
            {view.earlier && <Button text={view.loadingEarlier ? "Loading…" : "Show earlier"} disabled={view.loadingEarlier} onPress={view.loadEarlier} />}
            <ErrorNote error={view.error} />
            {view.gap && <Note>More came in while you read older entries, so some entries in between are not loaded.</Note>}
            {view.entries.length === 0 && <Note>Nothing yet. The agent&apos;s words appear here as it writes them.</Note>}
            {view.entries.map((entry) => (
              <Entry key={entry.fact} entry={entry} agents={card?.agents ?? []} now={now} />
            ))}
          </>
        )}
      </Loaded>
    </Screen>
  );
}

function Entry({ entry, agents, now }: { entry: ConversationEntry; agents: AgentNow[]; now: number }) {
  const [open, setOpen] = useState(false);
  const { said } = entry;
  const label = saidLabel(said);
  const agent = agents.find((a) => a.run === entry.run);
  const who = said.kind === "Reply" && agent !== undefined ? agentName(agent) : label.text;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${who}: ${entryLine(said)}`}
      accessibilityHint={open ? "Shows one line" : "Shows all of it"}
      onPress={() => {
        setOpen((o) => !o);
      }}
    >
      <Panel tone={label.tone}>
        <View style={styles.row}>
          <Text style={styles.mono}>{clock(entry.at_ms)}</Text>
          <Pill tone={label.tone}>{who}</Pill>
          {entry.sidechain && <Note>subagent</Note>}
          {said.kind === "ToolCall" && <Pill tone={callState(entry.at_ms, said.result, now).tone}>{callState(entry.at_ms, said.result, now).text}</Pill>}
        </View>
        {open ? <Whole said={said} /> : <Text numberOfLines={2} style={said.kind === "Thinking" ? styles.soft : styles.text}>{entryLine(said)}</Text>}
      </Panel>
    </Pressable>
  );
}

function Whole({ said }: { said: Said }) {
  const note = (n: string | null) => (n === null ? null : <Note>{n}</Note>);
  switch (said.kind) {
    case "Prompt":
    case "Reply":
    case "Thinking":
    case "Result":
      return (
        <>
          <Text selectable style={said.kind === "Thinking" ? styles.soft : styles.text}>
            {said.text.text}
          </Text>
          {note(clipNote(said.text))}
        </>
      );
    case "ToolCall":
      return (
        <>
          <Code label="Input">{readable(said.input.text)}</Code>
          {said.result !== null && <Code label="Output">{said.result.output.text === "" ? "(empty)" : said.result.output.text}</Code>}
          {said.result !== null && note(clipNote(said.result.output))}
        </>
      );
    case "ToolResult":
      return <Code label="Output">{said.output.output.text}</Code>;
    case "Permission":
      return (
        <>
          <Body>{entryLine(said)}</Body>
          {said.input !== null && <Code label="What it asked to do">{readable(said.input.text)}</Code>}
        </>
      );
    case "Typed":
      return <Code label="Keys">{keysText(said.text)}</Code>;
    case "Interrupted":
    case "TurnEnded":
    case "Unreadable":
      return <Body>{entryLine(said)}</Body>;
  }
}
