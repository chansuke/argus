import { useState } from "react";
import { laneRows, type Bucket, type JobDetail, type LaneRow, type TimelineBucket, type TimelineItem } from "@argus/client";
import { useCommand, useQuery, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { Composer, ErrorNote, JobPage, Loaded, RawLink, Segments } from "../parts";

const MINUTE = 60_000;
const WIDTH: Record<Bucket, number> = { M15: 15 * MINUTE, H1: 60 * MINUTE, H4: 240 * MINUTE };
type Zoom = "Events" | Bucket;
/** How much time each zoom shows. */
const SPAN: Record<Zoom, number> = { Events: 90 * MINUTE, M15: 240 * MINUTE, H1: 1440 * MINUTE, H4: 7 * 1440 * MINUTE };
const TICKS = [0, 0.25, 0.5, 0.75, 1];

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour12: false });
const short = (ms: number) => new Date(ms).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });

export function Timeline({ job }: { job: string }) {
  const live = useSubscription(useApi().job, { job });
  return (
    <JobPage job={job} screen="timeline">
      <Loaded live={live}>{({ detail }) => <Window detail={detail} />}</Loaded>
    </JobPage>
  );
}

function Window({ detail }: { detail: JobDetail }) {
  const { job, title, updated_ms } = detail.card;
  const [zoom, setZoom] = useState<Zoom>("Events");
  /** The end of the window; `null` follows the job's latest activity. */
  const [end, setEnd] = useState<number | null>(null);
  const span = SPAN[zoom];
  const to = end ?? updated_ms + 1;
  const from = to - span;
  const { live } = useQuery(useApi().timeline, { job, from_ms: from, to_ms: to, bucket: zoom === "Events" ? null : zoom });
  return (
    <>
      <header className="row">
        <div className="stack tight grow">
          <h1>
            {title} <small>— timeline</small>
          </h1>
          <span className="muted small">
            {short(from)} – {short(to)}
          </span>
        </div>
        <Segments
          label="Zoom"
          options={[
            ["Events", "Events"],
            ["M15", "15 min"],
            ["H1", "1 h"],
            ["H4", "4 h"],
          ]}
          value={zoom}
          onPick={setZoom}
        />
        <button
          type="button"
          onClick={() => {
            setEnd(from);
          }}
        >
          Earlier
        </button>
        <button
          type="button"
          disabled={end === null}
          onClick={() => {
            setEnd(to + span > updated_ms ? null : to + span);
          }}
        >
          Later
        </button>
      </header>
      <Loaded live={live}>
        {({ items, buckets }) => (
          <>
            <Lanes rows={laneRows(items, from, to)} from={from} to={to} detail={detail} />
            <div className="columns">
              <Events job={job} items={items} />
              {zoom !== "Events" && (
                <aside className="side stack" aria-label="Time windows">
                  {buckets.map((b) => (
                    <Slice key={b.start_ms} job={job} bucket={b} />
                  ))}
                </aside>
              )}
            </div>
          </>
        )}
      </Loaded>
    </>
  );
}

function laneName({ lane }: LaneRow, detail: JobDetail): string {
  switch (lane.kind) {
    case "Agent": {
      const agent = detail.card.agents.find((a) => a.run === lane.run);
      return agent?.model ?? agent?.agent ?? "Agent";
    }
    case "Run":
      return "Reviews, checks, and other runs";
    case "Human":
      return "You";
    case "Host":
      return "Host";
  }
}

function Lanes({ rows, from, to, detail }: { rows: LaneRow[]; from: number; to: number; detail: JobDetail }) {
  return (
    <section aria-label="Lanes" className="panel scroll">
      {rows.length === 0 ? (
        <p className="muted">Nothing happened in this window.</p>
      ) : (
        <div className="lanes">
          <div className="lane">
            <span />
            <div className="times">
              {TICKS.map((t) => (
                <span key={t}>{short(from + (to - from) * t)}</span>
              ))}
            </div>
          </div>
          {rows.map((row) => (
            <div key={row.key} className="lane">
              <span>{laneName(row, detail)}</span>
              <div className="track">
                {row.spans.map(({ item, start, width }) => (
                  <span
                    key={item.fact}
                    className={item.ok === false ? "failed" : row.lane.kind}
                    title={`${clock(item.at_ms)} ${item.title}`}
                    style={{ left: `min(${String(start * 100)}%, 100% - 3px)`, width: `${String(width * 100)}%` }}
                  />
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

const KIND_TEXT: Partial<Record<TimelineItem["kind"], string>> = {
  ToolCall: "Tool call",
  PlanChange: "Plan",
  RunLifecycle: "Run",
  CheckVerdict: "Check",
  TaskChange: "Task",
  HumanInput: "Your input",
};

function Events({ job, items }: { job: string; items: TimelineItem[] }) {
  return (
    <section aria-label="Events, newest first" className="wide panel flush scroll">
      {items.toReversed().map((item) => (
        <div key={item.fact} className="event">
          <span className="mono muted">{clock(item.at_ms)}</span>
          <span className={`small ${item.ok === false ? "" : "soft"}`}>
            {KIND_TEXT[item.kind] ?? item.kind}
            {item.ok === false && " (failed)"}
          </span>
          <span className="pre">{item.title}</span>
          <RawLink job={job} fact={item.fact}>
            Raw →
          </RawLink>
        </div>
      ))}
    </section>
  );
}

function Slice({ job, bucket }: { job: string; bucket: TimelineBucket }) {
  const api = useApi();
  const command = useCommand();
  const [writing, setWriting] = useState(false);
  const { start_ms, width } = bucket;
  return (
    <section className="panel">
      <h2>
        {short(start_ms)} – {clock(start_ms + WIDTH[width]).slice(0, 5)}
      </h2>
      <span className="small">
        Tool calls: {bucket.tool_calls} · errors: {bucket.tool_errors}
      </span>
      {bucket.summary !== null && (
        <>
          <h3 className="muted">Summary, written by a model</h3>
          <p className="pre">{bucket.summary}</p>
          <span className="muted small">A summary can be wrong. The events and raw log are the record.</span>
        </>
      )}
      {writing ? (
        <Composer
          label="Draft comment on this window"
          send="Save draft"
          busy={command.busy}
          onCancel={() => {
            setWriting(false);
          }}
          onSend={async (body) => {
            const anchor = { kind: "Window", start_ms, width } as const;
            const ack = await command.run([anchor, body], (request_id) => api.open_thread({ request_id, job, anchor, body }));
            if (ack !== undefined) setWriting(false);
            return ack !== undefined;
          }}
        />
      ) : (
        <button
          type="button"
          onClick={() => {
            setWriting(true);
          }}
        >
          Comment on this window
        </button>
      )}
      <ErrorNote error={command.error} />
    </section>
  );
}
