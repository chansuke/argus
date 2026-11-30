import { useEffect, useState } from "react";
import { openItems, type ReviewScreen, type Verdict } from "@argus/client";
import { useCommand, useQuery, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { ErrorNote, Field, Loaded } from "../parts";
import { href } from "../route";

const CHOICES: readonly { verdict: Verdict; text: string; help: string; submit: string }[] = [
  { verdict: "RequestChanges", text: "Request changes", help: "Send your note and drafts to the agent", submit: "Request changes" },
  { verdict: "Approve", text: "Approve", help: "Accept this exact code", submit: "Approve this snapshot" },
  { verdict: "Abandon", text: "Abandon", help: "Stop here without merging", submit: "Abandon this job" },
];

/** `tree` is the snapshot the human reviewed. Every verdict and merge here is about it. */
export function Decide({ job, tree }: { job: string; tree: string | null }) {
  const live = useSubscription(useApi().review, { job });
  return (
    <main className="page">
      <a className="back" href={href(tree === null ? { screen: "job", job } : { screen: "review", job })}>
        ← {tree === null ? "Job" : "Review"}
      </a>
      <header className="stack tight">
        <h1>Verdict</h1>
        {tree !== null && (
          <span className="muted small">
            Applies only to tree <span className="mono">{tree}</span>, the code you reviewed.
          </span>
        )}
      </header>
      <Loaded live={live}>{(screen) => <Current job={job} tree={tree} screen={screen} />}</Loaded>
    </main>
  );
}

function Current({ job, tree, screen }: { job: string; tree: string | null; screen: ReviewScreen }) {
  const [changing, setChanging] = useState(false);
  if ((screen.head?.tree ?? null) !== tree) {
    return (
      <section role="alert" className="panel alarm">
        <h2>The code changed while you were reviewing</h2>
        <p>This is no longer the latest snapshot, so it can&apos;t take a verdict. Review the new one, then decide. Your drafts are still there.</p>
        <span>
          <a className="button main" href={href({ screen: "review", job })}>
            Review the new snapshot
          </a>
        </span>
      </section>
    );
  }
  switch (screen.state.kind) {
    case "Merged":
      return <Outcome job={job} title="Merged" body="This job is done." />;
    case "Merging":
      return <Outcome job={job} title="Merging…" body="The merge has started. If it fails, it appears as a failed run." />;
    case "Abandoned":
      return <Outcome job={job} title="Job abandoned" body="Nothing was merged. The timeline and raw log are still available." />;
    case "ChangesRequested":
      return (
        <Outcome
          job={job}
          title="Changes requested"
          body={screen.state.delivered ? "Delivery to the agent has started." : "The agent has not received your feedback yet. If delivery fails, the job returns to “Needs you”."}
        />
      );
    case "Approved":
      if (tree !== null && !changing) {
        return (
          <Approved
            job={job}
            tree={tree}
            canMerge={screen.can_merge}
            onChange={() => {
              setChanging(true);
            }}
          />
        );
      }
      break;
    case "Working":
    case "AwaitingDecision":
      break;
  }
  return (
    <VerdictForm
      job={job}
      tree={tree}
      screen={screen}
      onDone={() => {
        setChanging(false);
      }}
    />
  );
}

function Outcome({ job, title, body }: { job: string; title: string; body: string }) {
  return (
    <section role="status" className="panel">
      <h2>{title}</h2>
      <p className="soft">{body}</p>
      <span>
        <a className="button" href={href({ screen: "job", job })}>
          Open the job
        </a>
      </span>
    </section>
  );
}

function Approved({ job, tree, canMerge, onChange }: { job: string; tree: string; canMerge: boolean; onChange: () => void }) {
  const api = useApi();
  const command = useCommand();
  const [started, setStarted] = useState(false);
  return (
    <section className="panel good">
      <h2>Snapshot approved, not merged yet</h2>
      <p className="soft">The approval covers only this tree. If a newer snapshot arrives, you will need to review it.</p>
      <div className="row">
        <button
          type="button"
          className="main"
          disabled={!canMerge || command.busy || started}
          onClick={() =>
            void command.run(tree, () => api.merge({ job, tree })).then((run) => {
              setStarted(run !== undefined);
            })
          }
        >
          Merge
        </button>
        <button type="button" onClick={onChange}>
          Change the verdict
        </button>
      </div>
      {started && <p role="status">Merge requested. If it fails, it appears as a failed run.</p>}
      <ErrorNote error={command.error} />
    </section>
  );
}

function VerdictForm({ job, tree, screen, onDone }: { job: string; tree: string | null; screen: ReviewScreen; onDone: () => void }) {
  const api = useApi();
  const command = useCommand();
  const [verdict, setVerdict] = useState<Verdict>(tree === null ? "Abandon" : "RequestChanges");
  const [note, setNote] = useState("");
  const [sent, setSent] = useState(false);
  const preview = useQuery(api.preview_feedback, verdict === "RequestChanges" ? { job, note } : null);
  // The text depends on the drafts, and a pushed screen may mean they changed.
  const { reload } = preview;
  useEffect(reload, [screen, reload]);
  const ready = verdict !== "RequestChanges" || (preview.live.kind === "ready" && preview.live.value.text !== "");
  return (
    <form
      className="columns"
      onSubmit={(e) => {
        e.preventDefault();
        void command.run([tree, verdict, note], (request_id) => api.decide({ request_id, job, tree, verdict, note })).then((ack) => {
          if (ack === undefined) return;
          setSent(true);
          onDone();
        });
      }}
    >
      <section className="side panel" aria-label="Your verdict">
        <fieldset className="stack">
          <legend className="strong">Verdict</legend>
          {CHOICES.map((c) => (
            <label key={c.verdict} className="choice">
              <input
                type="radio"
                name="verdict"
                checked={verdict === c.verdict}
                disabled={tree === null && c.verdict !== "Abandon"}
                onChange={() => {
                  setVerdict(c.verdict);
                }}
              />
              <span className="stack tight">
                <span className="strong">{c.text}</span>
                <span className="small soft">{c.help}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <Field label="Note">
          <textarea
            rows={4}
            value={note}
            onChange={(e) => {
              setNote(e.target.value);
            }}
          />
        </Field>
        <button type="submit" className="main" disabled={command.busy || sent || !ready}>
          {CHOICES.find((c) => c.verdict === verdict)?.submit}
        </button>
        {sent && <span role="status">Verdict recorded.</span>}
        <ErrorNote error={command.error} />
      </section>
      <section className="wide panel" aria-label="What happens">
        {verdict === "RequestChanges" && (
          <>
            <h2>The agent will receive exactly this</h2>
            <Loaded live={preview.live}>
              {({ text, comments }) =>
                text === "" ? (
                  <p className="soft">Nothing to send. Write a note, or add comments in the review.</p>
                ) : (
                  <>
                    <span className="soft small">Comments included: {comments}</span>
                    <pre className="code" aria-label="Feedback preview">
                      {text}
                    </pre>
                  </>
                )
              }
            </Loaded>
          </>
        )}
        {verdict === "Approve" && <BeforeApproving screen={screen} />}
        {verdict === "Abandon" && (
          <>
            <h2>Abandon this job</h2>
            <p className="soft">Nothing is merged, and drafts are not sent. The logs stay available.</p>
          </>
        )}
      </section>
    </form>
  );
}

function BeforeApproving({ screen }: { screen: ReviewScreen }) {
  const open = screen.headline === null ? [] : openItems(screen.headline);
  return (
    <>
      <h2>Still open on this snapshot</h2>
      {open.length === 0 ? (
        <p className="soft">No open items were found. Checks that were never requested are not counted.</p>
      ) : (
        <ul className="stack tight">
          {open.map((text) => (
            <li key={text} style={{ color: "var(--bad)" }}>
              {text}
            </li>
          ))}
        </ul>
      )}
      <p className="soft">
        {screen.drafts > 0 && `Your drafts (${String(screen.drafts)}) will not be sent. `}
        Merging is a separate step.
      </p>
    </>
  );
}
