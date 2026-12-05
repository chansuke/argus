import { useState } from "react";
import type { BookmarkKind, RawRecord } from "@argus/client";
import { useCommand, useQuery, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { ErrorNote, Field, JobPage, Loaded, RawLink, Segments } from "../parts";
import { href } from "../route";

const PAGE = 50;
type View = "both" | "stored";

export function Raw({ job, fact, source }: { job: string; fact: string | null; source: string | null }) {
  const [view, setView] = useState<View>("both");
  return (
    <JobPage job={job} screen="raw">
      <header className="row">
        <div className="stack tight grow">
          <h1>Raw log</h1>
          <span className="muted small">Left: how argus reads each record. Right: the stored text, not summarized.</span>
        </div>
        <Segments
          label="View"
          options={[
            ["both", "Side by side"],
            ["stored", "Stored text only"],
          ]}
          value={view}
          onPick={setView}
        />
      </header>
      {fact === null && source === null ? <Start job={job} /> : <Page job={job} fact={fact} source={source} view={view} />}
    </JobPage>
  );
}

/** A log is read from a record: these are the ways to one. */
function Start({ job }: { job: string }) {
  const live = useSubscription(useApi().review, { job });
  const first = live.kind === "ready" ? live.value.window[0] : undefined;
  return (
    <section className="panel">
      <h2>Choose where to start</h2>
      {first !== undefined && (
        <RawLink job={job} fact={first}>
          The edits that made the latest snapshot
        </RawLink>
      )}
      <a className="tap" href={href({ screen: "conversation", job })}>
        Any entry of the conversation
      </a>
      <a className="tap" href={href({ screen: "timeline", job })}>
        Any event on the timeline
      </a>
    </section>
  );
}

function Page({ job, fact, source, view }: { job: string; fact: string | null; source: string | null; view: View }) {
  const { live } = useQuery(useApi().raw, { job, source, around_fact: fact, limit: PAGE });
  const [more, setMore] = useState(false);
  return (
    <Loaded live={live}>
      {({ records, next }) => {
        const log = source ?? records[0]?.source ?? null;
        return (
          <>
            {fact !== null && source === null && log !== null && (
              <a className="tap" href={href({ screen: "raw", job, fact: null, source: log })}>
                Read this log from its start
              </a>
            )}
            {records.length === 0 && <p className="muted">This log has no records.</p>}
            {records.map((r) => (
              <Record key={r.fact} job={job} record={r} view={view} />
            ))}
            {next !== null &&
              (more ? (
                <Page job={job} fact={next} source={log} view={view} />
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    setMore(true);
                  }}
                >
                  Load more
                </button>
              ))}
          </>
        );
      }}
    </Loaded>
  );
}

function Record({ job, record: r, view }: { job: string; record: RawRecord; view: View }) {
  const [marking, setMarking] = useState(false);
  return (
    <article className="panel flush" aria-label={`Record ${r.fact}`}>
      <div className="row" style={{ padding: "8px 16px" }}>
        <span className="mono muted">{r.stamp}</span>
        <span className="chip">{r.format === "Event" ? "argus event" : r.format}</span>
        <span className="mono muted grow">{r.fact}</span>
        {r.repeat && <span className="chip">Repeat: shown here, counted once</span>}
        {!r.is_utf8 && <span className="chip">Not valid UTF-8: some bytes can&apos;t be shown</span>}
        <button
          type="button"
          aria-expanded={marking}
          onClick={() => {
            setMarking(!marking);
          }}
        >
          Bookmark
        </button>
      </div>
      {marking && (
        <Bookmark
          job={job}
          fact={r.fact}
          onDone={() => {
            setMarking(false);
          }}
        />
      )}
      <div className="record">
        {view === "both" && (
          <div>
            <pre>{JSON.stringify(r.reading, null, 2)}</pre>
          </div>
        )}
        <pre>{r.text}</pre>
      </div>
    </article>
  );
}

const KINDS: readonly BookmarkKind[] = ["Idea", "Improvement", "Pitfall", "Exemplar"];

function Bookmark({ job, fact, onDone }: { job: string; fact: string; onDone: () => void }) {
  const api = useApi();
  const command = useCommand();
  const [kind, setKind] = useState<BookmarkKind>("Idea");
  const [note, setNote] = useState("");
  return (
    <form
      className="composer"
      onSubmit={(e) => {
        e.preventDefault();
        void command.run([fact, kind, note], (request_id) => api.bookmark({ request_id, job, fact, kind, note })).then((ack) => {
          if (ack !== undefined) onDone();
        });
      }}
    >
      <Field label="Kind">
        <select
          value={kind}
          onChange={(e) => {
            setKind(KINDS.find((k) => k === e.target.value) ?? "Idea");
          }}
        >
          {KINDS.map((k) => (
            <option key={k}>{k}</option>
          ))}
        </select>
      </Field>
      <Field label="Note">
        <input
          type="text"
          value={note}
          onChange={(e) => {
            setNote(e.target.value);
          }}
        />
      </Field>
      <div className="row end">
        <button type="submit" className="second" disabled={command.busy}>
          Save bookmark
        </button>
      </div>
      <ErrorNote error={command.error} />
    </form>
  );
}
