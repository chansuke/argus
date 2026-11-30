import { useEffect, useState } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { View } from "react-native";
import { openItems, type ReviewScreen } from "@argus/client";
import { useCommand, useQuery, useSubscription } from "@argus/client/react";
import { ConnectionNote } from "../../../src/ConnectionNote";
import { Body, Button, Code, ErrorNote, Field, Loaded, Note, Panel, Screen, styles } from "../../../src/parts";
import { useSession } from "../../../src/session";

/** `tree` is the snapshot the human reviewed. Every verdict and merge here is about it. */
export default function Decide() {
  const { job, tree } = useLocalSearchParams<{ job: string; tree: string }>();
  const router = useRouter();
  const live = useSubscription(useSession().api.review, { job });
  return (
    <Screen
      title="Verdict"
      detail={`Applies only to tree ${tree}, the code you reviewed.`}
      onBack={() => {
        router.back();
      }}
    >
      <ConnectionNote />
      <Loaded live={live}>{(screen) => <Current job={job} tree={tree} screen={screen} />}</Loaded>
    </Screen>
  );
}

function Current({ job, tree, screen }: { job: string; tree: string; screen: ReviewScreen }) {
  const router = useRouter();
  const { state } = screen;
  if (screen.head?.tree !== tree) {
    return (
      <Panel tone="bad">
        <Body strong>The code changed while you were reviewing</Body>
        <Body>This is no longer the latest snapshot, so it can&apos;t take a verdict. Your drafts are still there.</Body>
        <Button
          main
          text="Review the new snapshot"
          onPress={() => {
            // Not back: that screen still shows the older snapshot.
            router.dismissTo("/");
            router.push({ pathname: "/jobs/[job]/review", params: { job } });
          }}
        />
      </Panel>
    );
  }
  switch (state.kind) {
    case "Merged":
      return <Outcome title="Merged" body="This job is done." />;
    case "Merging":
      return <Outcome title="Merging…" body="The merge has started. If it fails, it appears as a failed run." />;
    case "Abandoned":
      return <Outcome title="Job abandoned" body="Nothing was merged." />;
    case "ChangesRequested":
      return (
        <Outcome
          title="Changes requested"
          body={state.delivered ? "Delivery to the agent has started." : "The agent has not received your feedback yet. If delivery fails, the job returns to “Needs you”."}
        />
      );
    case "Approved":
      return <Approved job={job} tree={tree} canMerge={screen.can_merge} />;
    case "Working":
    case "AwaitingDecision":
      return <VerdictForm job={job} tree={tree} screen={screen} />;
  }
}

function Outcome({ title, body }: { title: string; body: string }) {
  const router = useRouter();
  return (
    <Panel>
      <Body strong>{title}</Body>
      <Body>{body}</Body>
      <Button
        text="Back to Needs you"
        onPress={() => {
          router.dismissTo("/");
        }}
      />
    </Panel>
  );
}

function Approved({ job, tree, canMerge }: { job: string; tree: string; canMerge: boolean }) {
  const { api } = useSession();
  const command = useCommand();
  const [started, setStarted] = useState(false);
  return (
    <Panel tone="good">
      <Body strong>Snapshot approved, not merged yet</Body>
      <Body>The approval covers only this tree. If a newer snapshot arrives, you will need to review it.</Body>
      <Button
        main
        text="Merge"
        disabled={!canMerge || command.busy || started}
        onPress={() =>
          void command.run(tree, () => api.merge({ job, tree })).then((run) => {
            setStarted(run !== undefined);
          })
        }
      />
      {started && <Note>Merge requested. If it fails, it appears as a failed run.</Note>}
      <ErrorNote error={command.error} />
    </Panel>
  );
}

function VerdictForm({ job, tree, screen }: { job: string; tree: string; screen: ReviewScreen }) {
  const { api } = useSession();
  const command = useCommand();
  const [verdict, setVerdict] = useState<"RequestChanges" | "Approve">("RequestChanges");
  const [note, setNote] = useState("");
  const [sent, setSent] = useState(false);
  const changes = verdict === "RequestChanges";
  const { live, reload } = useQuery(api.preview_feedback, changes ? { job, note } : null);
  // The text depends on the drafts, and a pushed screen may mean they changed.
  useEffect(reload, [screen, reload]);
  const ready = !changes || (live.kind === "ready" && live.value.text !== "");
  const open = screen.headline === null ? [] : openItems(screen.headline);
  return (
    <>
      <View style={styles.row} accessibilityRole="radiogroup">
        <Button
          text={changes ? "✓ Request changes" : "Request changes"}
          onPress={() => {
            setVerdict("RequestChanges");
          }}
        />
        <Button
          text={changes ? "Approve" : "✓ Approve"}
          onPress={() => {
            setVerdict("Approve");
          }}
        />
      </View>
      <Field label="Note" value={note} onChangeText={setNote} multiline />
      {changes ? (
        <>
          <Body strong>The agent will receive exactly this</Body>
          <Loaded live={live}>
            {({ text }) => (text === "" ? <Note>Nothing to send. Write a note, or add comments on the desktop.</Note> : <Code label="Feedback preview">{text}</Code>)}
          </Loaded>
        </>
      ) : (
        <Panel tone={open.length > 0 ? "bad" : "plain"}>
          <Body strong>Still open on this snapshot</Body>
          {open.length === 0 && <Note>No open items were found. Checks that were never requested are not counted.</Note>}
          {open.map((text) => (
            <Body key={text} tone="bad">
              {text}
            </Body>
          ))}
          <Note>
            {screen.drafts > 0 && `Your drafts (${String(screen.drafts)}) will not be sent. `}
            Merging is a separate step.
          </Note>
        </Panel>
      )}
      <Button
        main
        text={changes ? "Send request for changes" : "Approve this snapshot"}
        disabled={command.busy || sent || !ready}
        onPress={() =>
          void command.run([tree, verdict, note], (request_id) => api.decide({ request_id, job, tree, verdict, note })).then((ack) => {
            setSent(ack !== undefined);
          })
        }
      />
      {sent && <Note>Verdict recorded.</Note>}
      <ErrorNote error={command.error} />
    </>
  );
}
