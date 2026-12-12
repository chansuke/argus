import { useState } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { ScrollView, StyleSheet, Text, View } from "react-native";
import {
  checkName,
  gateLabel,
  hunkLines,
  modelName,
  reviewRunText,
  severityTone,
  signalText,
  stateLabel,
  threadLabel,
  verdictLabel,
  type AgendaItem,
  type FindingView,
  type ReviewScreen,
  type ThreadView,
  type Tier,
  type Tone,
} from "@argus/client";
import { useReview } from "@argus/client/react";
import { ConnectionNote } from "../../../src/ConnectionNote";
import { Body, Button, Code, Loaded, Note, Panel, Pill, Screen, color, mono, styles } from "../../../src/parts";
import { useSession } from "../../../src/session";

const TIER_TONE: Record<Tier, Tone> = { Blocking: "bad", Suspicious: "note", Normal: "plain", Collapsed: "plain" };

export default function Review() {
  const { job } = useLocalSearchParams<{ job: string }>();
  const router = useRouter();
  const { live, newer, showNewer } = useReview(useSession().api, job);
  const screen = live.kind === "ready" ? live.value : undefined;
  const head = screen?.head ?? null;
  return (
    <Screen
      title="Review"
      {...(screen !== undefined && { detail: summary(screen) })}
      onBack={() => {
        router.dismissTo("/");
      }}
      footer={
        head !== null && (
          <Button
            main
            text={screen !== undefined && screen.drafts > 0 ? `Give a verdict · drafts: ${String(screen.drafts)}` : "Give a verdict"}
            onPress={() => {
              router.push({ pathname: "/jobs/[job]/decide", params: { job, tree: head.tree } });
            }}
          />
        )
      }
    >
      <ConnectionNote />
      <Button
        text="What led here"
        onPress={() => {
          router.push({ pathname: "/jobs/[job]/conversation", params: { job } });
        }}
      />
      {newer && (
        <Panel tone="note">
          <Body>A newer snapshot arrived. You are still reading the older one.</Body>
          <Button text="Show the new snapshot" onPress={showNewer} />
        </Panel>
      )}
      <Loaded live={live}>{(s) => (s.head === null ? <Note>There is no snapshot to review yet.</Note> : <Packet screen={s} />)}</Loaded>
    </Screen>
  );
}

function summary({ state, head, headline: h }: ReviewScreen): string {
  const parts = [stateLabel(state).text];
  if (head !== null) parts.push(`snapshot #${String(head.seq)}`);
  if (h !== null) parts.push(`files: ${String(h.files)}`, `+${String(h.added)} −${String(h.removed)}`);
  return parts.join(" · ");
}

function Packet({ screen }: { screen: ReviewScreen }) {
  const [showCollapsed, setShowCollapsed] = useState(false);
  const { headline: h } = screen;
  const open = screen.agenda.filter((item) => item.tier !== "Collapsed");
  const collapsed = screen.agenda.filter((item) => item.tier === "Collapsed");
  return (
    <>
      {h !== null && (
        <Panel>
          <Body tone={gateLabel(h.checks).tone}>Checks: {gateLabel(h.checks).text}</Body>
          <Body tone={h.unaddressed > 0 ? "bad" : "plain"}>Unaddressed comments: {h.unaddressed}</Body>
          <Body tone={h.unexplained > 0 ? "note" : "plain"}>Unexplained hunks: {h.unexplained}</Body>
          {h.pending_reviews > 0 && <Body tone="busy">Reviews running: {h.pending_reviews}</Body>}
          {h.withheld.length > 0 && <Body tone="note">Files left out of the snapshot: {h.withheld.join(", ")}</Body>}
        </Panel>
      )}
      {screen.checks.map((c) => {
        const label = verdictLabel(c.verdict);
        return (
          <Panel key={c.run} tone={label.tone}>
            <View style={styles.row}>
              <Pill tone={label.tone}>{label.text}</Pill>
              {c.applicability.kind === "CarriedForward" && <Note>Carried forward</Note>}
              {c.applicability.kind === "Current" && c.tree !== screen.head?.tree && <Note>Of an older snapshot</Note>}
            </View>
            <Text style={styles.mono}>{checkName(c)}</Text>
            {label.detail !== "" && <Body>{label.detail}</Body>}
            {c.verdict?.kind === "Refuted" && c.verdict.trace.map((state, i) => <Code key={i} label={`State ${String(i + 1)}`}>{state}</Code>)}
          </Panel>
        );
      })}
      {screen.reviews.map((r) => (
        <Panel key={r.run}>
          <Text style={styles.mono}>{modelName(r.model)}</Text>
          <Note>
            {r.lens} · {reviewRunText(r.state)}
            {r.tree !== screen.head?.tree && " · of an older snapshot"}
          </Note>
          {r.state.kind === "Unstructured" && <Code label="Answer">{r.state.text}</Code>}
        </Panel>
      ))}
      {open.length === 0 && <Note>No changes need a closer look.</Note>}
      {open.map((item) => (
        <Hunk key={hunkKey(item)} item={item} />
      ))}
      {screen.unattached.map((f) => (
        <Panel key={f.id}>
          <Finding finding={f} />
        </Panel>
      ))}
      {screen.threads.map((t) => (
        <Panel key={t.id}>
          <Thread thread={t} />
        </Panel>
      ))}
      {collapsed.length > 0 && !showCollapsed && (
        <Button
          text={`Show collapsed hunks: ${String(collapsed.length)}`}
          onPress={() => {
            setShowCollapsed(true);
          }}
        />
      )}
      {showCollapsed && collapsed.map((item) => <Hunk key={hunkKey(item)} item={item} />)}
    </>
  );
}

function hunkKey({ hunk }: AgendaItem): string {
  return `${hunk.path}:${String(hunk.old_start)}:${String(hunk.new_start)}`;
}

function Hunk({ item }: { item: AgendaItem }) {
  const { hunk } = item;
  return (
    <Panel tone={TIER_TONE[item.tier]}>
      <View style={styles.row}>
        <Pill tone={TIER_TONE[item.tier]}>{item.tier}</Pill>
        <Text style={styles.mono}>
          {hunk.path}:{hunk.new_start}
        </Text>
      </View>
      {item.signals.map((s) => (
        <Note key={JSON.stringify(s)}>{signalText(s)}</Note>
      ))}
      <ScrollView horizontal style={diff.box}>
        <View>
          {hunkLines(hunk).map((l, i) => (
            <Text key={i} style={[diff.line, diff[l.kind]]}>
              {l.text === "" ? " " : l.text}
            </Text>
          ))}
        </View>
      </ScrollView>
      {item.findings.map((f) => (
        <Finding key={f.id} finding={f} />
      ))}
      {item.threads.map((t) => (
        <Thread key={t.id} thread={t} />
      ))}
    </Panel>
  );
}

function Finding({ finding: f }: { finding: FindingView }) {
  return (
    <View style={styles.gap}>
      <View style={styles.row}>
        <Pill tone={severityTone(f.severity)}>{f.severity}</Pill>
        <Note>
          {modelName(f.model)}
          {f.agreeing_models > 1 && ` · ${String(f.agreeing_models)} models agree`}
          {f.dismissed && " · dismissed"}
          {f.promoted && " · made into a comment"}
        </Note>
      </View>
      <Body strong>{f.title}</Body>
      {f.body !== "" && <Note>{f.body}</Note>}
    </View>
  );
}

function Thread({ thread: t }: { thread: ThreadView }) {
  const label = threadLabel(t);
  return (
    <View style={styles.gap}>
      <Pill tone={label.tone}>{label.text}</Pill>
      {t.comments.map((c) => (
        <Body key={c.id}>
          {c.draft && "(draft) "}
          {c.body}
        </Body>
      ))}
    </View>
  );
}

const diff = StyleSheet.create({
  box: { borderRadius: 8, backgroundColor: color.ground },
  line: { paddingHorizontal: 12, fontFamily: mono, fontSize: 12, lineHeight: 19, fontVariant: ["no-common-ligatures"] },
  add: { backgroundColor: "#14261D", color: "#BFE8D2" },
  remove: { backgroundColor: "#2B1A14", color: "#F6C2A4" },
  context: { color: color.soft },
});
