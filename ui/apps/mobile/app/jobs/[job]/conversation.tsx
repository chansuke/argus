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
  thoughtShown,
  type AgentNow,
  type CallState,
  type ConversationEntry,
  type Said,
} from "@argus/client";
import { useConversation, useNow, useSubscription } from "@argus/client/react";
import { ConnectionNote } from "../../../src/ConnectionNote";
import { Body, Button, Code, ErrorNote, Loaded, Note, Panel, Pill, Screen, styles } from "../../../src/parts";
import { useSession } from "../../../src/session";

/** The phone has no raw log: say where the rest of a cut text can be read. */
const cutNote = (n: string | null) => (n === null ? null : `${n} Open this job on the desktop to read it.`);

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
            {view.gap && (
              <>
                <Note>So much came in while you read older entries that some entries in between are not shown.</Note>
                <Button text="Start over from the newest" onPress={view.newestOnly} />
              </>
            )}
            {view.entries.length === 0 && <Note>Nothing yet. The agent&apos;s words appear here as it writes them.</Note>}
            {view.entries.map((entry) => (
              <Entry key={entry.fact} entry={entry} agents={card?.agents ?? []} now={now} />
            ))}
            {view.newerHidden && (
              <>
                <Note>More came in than one page holds, so newer entries are not shown here.</Note>
                <Button text="Show the newest" onPress={view.newestOnly} />
              </>
            )}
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
          {said.kind === "ToolCall" && <Pill tone={callState(entry.at_ms, said.state, now).tone}>{callState(entry.at_ms, said.state, now).text}</Pill>}
        </View>
        {open ? <Whole said={said} /> : <Text numberOfLines={2} style={said.kind === "Thinking" ? styles.soft : styles.text}>{entryLine(said)}</Text>}
      </Panel>
    </Pressable>
  );
}

function Ended({ state }: { state: CallState }) {
  switch (state.kind) {
    case "Running":
      return null;
    case "NoResult":
      return <Note>It got no result: its run ended first.</Note>;
    case "Unreadable":
      return <Body tone="bad">Its result does not read: {state.what}</Body>;
    case "Done":
      return (
        <>
          <Code label="Output">{state.output.output.text === "" ? "(empty)" : state.output.output.text}</Code>
          {cutNote(clipNote(state.output.output)) !== null && <Note>{cutNote(clipNote(state.output.output))}</Note>}
        </>
      );
  }
}

function Whole({ said }: { said: Said }) {
  const note = (n: string | null) => (cutNote(n) === null ? null : <Note>{cutNote(n)}</Note>);
  switch (said.kind) {
    case "Thinking":
      if (!thoughtShown(said)) return <Text style={styles.soft}>{entryLine(said)}</Text>;
      return (
        <>
          <Text selectable style={styles.soft}>
            {said.text.text}
          </Text>
          {note(clipNote(said.text))}
        </>
      );
    case "Prompt":
    case "Reply":
    case "Result":
      return (
        <>
          <Text selectable style={styles.text}>
            {said.text.text}
          </Text>
          {note(clipNote(said.text))}
        </>
      );
    case "ToolCall":
      return (
        <>
          <Code label="Input">{readable(said.input.text)}</Code>
          {note(clipNote(said.input))}
          <Ended state={said.state} />
        </>
      );
    case "ToolResult":
      return (
        <>
          <Code label="Output">{said.output.output.text === "" ? "(empty)" : said.output.output.text}</Code>
          {note(clipNote(said.output.output))}
        </>
      );
    case "Permission":
      return (
        <>
          <Body>{entryLine(said)}</Body>
          {said.input !== null && <Code label="What it asked to do">{readable(said.input.text)}</Code>}
          {said.input !== null && note(clipNote(said.input))}
        </>
      );
    case "Typed":
      return (
        <>
          <Code label="Keys">{keysText(said.text.text)}</Code>
          {!said.utf8 && <Note>Some of these bytes were not text, so they show as �. The raw log has them as sent.</Note>}
          {note(clipNote(said.text))}
        </>
      );
    case "Interrupted":
    case "TurnEnded":
    case "Unreadable":
      return <Body>{entryLine(said)}</Body>;
  }
}
