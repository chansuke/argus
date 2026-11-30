import { useState } from "react";
import {
  activityText,
  age,
  agentName,
  gateLabel,
  lastToolCall,
  percent,
  stateLabel,
  taskLabel,
  type AgentNow,
  type Attention,
  type JobDetail as Detail,
  type PermissionAnswer,
  type PlanRow,
  type TaskStatus,
} from "@argus/client";
import { useCommand, useNow, useQuery, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { ConfirmButton, ErrorNote, Field, JobPage, Loaded, RawLink, Status } from "../parts";
import { href } from "../route";

type Permission = Extract<Attention, { kind: "AwaitingPermission" }>;

/** How far back the tool call behind a permission prompt is looked for. */
const LOOK_BACK_MS = 10 * 60_000;

export function JobDetail({ job }: { job: string }) {
  const live = useSubscription(useApi().job, { job });
  return (
    <JobPage job={job} screen="job">
      <Loaded live={live}>{({ detail }) => <Body detail={detail} />}</Loaded>
    </JobPage>
  );
}

function Body({ detail }: { detail: Detail }) {
  const { card, head } = detail;
  const now = useNow();
  const over = card.state.kind === "Merged" || card.state.kind === "Abandoned" || card.state.kind === "Merging";
  return (
    <>
      <header className="row">
        <div className="stack tight grow">
          <h1>{card.title}</h1>
          <span className="muted">{stateLabel(card.state).text}</span>
        </div>
        {card.share !== null && (
          <div className="stack grow" style={{ maxWidth: 420 }}>
            <span className="row small">
              <span className="soft grow">Plan progress</span>
              <span className="mono">{percent(card.share)}</span>
            </span>
            <div className="bar" role="img" aria-label={`${percent(card.share)} of the plan is done`}>
              <div style={{ width: percent(card.share) }} />
            </div>
          </div>
        )}
      </header>
      {card.attention
        .filter((a): a is Permission => a.kind === "AwaitingPermission")
        .map((a) => (
          <PermissionPanel key={`${a.run}:${String(a.since_ms)}`} job={card.job} ask={a} agent={card.agents.find((n) => n.run === a.run)} now={now} />
        ))}
      <div className="columns">
        <Plan job={card.job} rows={detail.plan} />
        <aside className="side stack">
          {card.agents.map((agent) => (
            <AgentPanel key={agent.run} job={card.job} agent={agent} now={now} />
          ))}
          <section className="panel">
            <h2>Code</h2>
            <dl>
              <dt>Worktree</dt>
              <dd className="mono">{detail.worktree}</dd>
              <dt>Base</dt>
              <dd className="mono">{detail.base}</dd>
              <dt>Snapshot</dt>
              <dd>{head === null ? "None yet" : <a href={href({ screen: "review", job: card.job })}>#{head.seq}</a>}</dd>
            </dl>
            <span className="row">
              <Status name="Review" label={gateLabel(card.review)} />
              <Status name="Checks" label={gateLabel(card.checks)} />
            </span>
            {head === null && !over && (
              <a className="tap" href={href({ screen: "decide", job: card.job, tree: null })}>
                Abandon this job
              </a>
            )}
          </section>
        </aside>
      </div>
    </>
  );
}

function PermissionPanel({ job, ask, agent, now }: { job: string; ask: Permission; agent: AgentNow | undefined; now: number }) {
  const api = useApi();
  const command = useCommand();
  const [sent, setSent] = useState(false);
  const { live } = useQuery(api.timeline, { job, from_ms: ask.since_ms - LOOK_BACK_MS, to_ms: ask.since_ms + 1, bucket: null });
  const call = live.kind === "ready" ? lastToolCall(live.value.items, ask.run, ask.since_ms) : undefined;
  const answer = async (answer: PermissionAnswer) => {
    const ack = await command.run([ask, answer], () => api.answer_permission({ job, run: ask.run, since_ms: ask.since_ms, answer }));
    if (ack !== undefined) setSent(true);
  };
  return (
    <section aria-labelledby="permission" className="panel alarm">
      <h2 id="permission">
        {agent === undefined ? "The agent" : agentName(agent)} needs permission · {age(ask.since_ms, now)}
      </h2>
      {agent?.activity.kind === "AwaitingHuman" && <p>{agent.activity.permission}</p>}
      {call !== undefined ? (
        <div className="stack tight">
          <span className="soft small">Last recorded tool call. Check that it is the one being asked about.</span>
          <span className="mono">{call.title}</span>
          <RawLink job={job} fact={call.fact}>
            See the full call in the raw log
          </RawLink>
        </div>
      ) : (
        live.kind !== "loading" && <p className="soft">argus has no record of the call. Check the agent&apos;s terminal before you allow it.</p>
      )}
      {sent ? (
        <p role="status">Your answer was sent to the agent&apos;s terminal. If the prompt is still there, answer it in the terminal.</p>
      ) : (
        <div className="row">
          <button type="button" disabled={command.busy} onClick={() => void answer("Deny")}>
            Deny
          </button>
          <button type="button" className="main" disabled={command.busy} onClick={() => void answer("Allow")}>
            Allow once
          </button>
          <span className="soft small grow">To always allow this, answer in Claude&apos;s terminal. argus can&apos;t send that answer yet.</span>
        </div>
      )}
      <ErrorNote error={command.error} />
    </section>
  );
}

function AgentPanel({ job, agent, now }: { job: string; agent: AgentNow; now: number }) {
  const api = useApi();
  const input = useCommand();
  const cancel = useCommand();
  const [text, setText] = useState("");
  const asksPermission = agent.activity.kind === "AwaitingHuman" && agent.activity.permission !== null;
  const { run } = agent;
  return (
    <section className="panel" aria-label={agentName(agent)}>
      <div className="row">
        <h2 className="grow">Agent</h2>
        <span className="mono">{agentName(agent)}</span>
      </div>
      <span>{activityText(agent.activity, now)}</span>
      <span className="muted small">Tool calls since the plan last changed: {agent.calls_since_plan_change}</span>
      {agent.activity.kind !== "Exited" && (
        <>
          {agent.agent === "Claude" ? (
            <form
              className="stack"
              onSubmit={(e) => {
                e.preventDefault();
                // The agent reads a terminal: a carriage return is its Enter key.
                void input.run([run, text], (request_id) => api.send_input({ request_id, job, run, text: `${text}\r` })).then((ack) => {
                  if (ack !== undefined) setText("");
                });
              }}
            >
              <Field label={asksPermission ? "Answer the permission prompt first" : "Send to the terminal"}>
                <input
                  type="text"
                  value={text}
                  disabled={asksPermission}
                  onChange={(e) => {
                    setText(e.target.value);
                  }}
                />
              </Field>
              <button type="submit" className="second" disabled={input.busy || asksPermission || text === ""}>
                Send
              </button>
            </form>
          ) : (
            <span className="muted small">Codex runs on its own and takes no input while it works.</span>
          )}
          <ConfirmButton
            text="Cancel run"
            confirm="Cancel this run"
            disabled={cancel.busy}
            onConfirm={() => void cancel.run(run, () => api.cancel_run({ job, run }))}
          />
        </>
      )}
      <ErrorNote error={input.error ?? cancel.error} />
    </section>
  );
}

const STATUSES: readonly TaskStatus[] = [{ kind: "Pending" }, { kind: "InProgress" }, { kind: "Done", result: null }, { kind: "Dropped" }];

function Plan({ job, rows }: { job: string; rows: PlanRow[] }) {
  const api = useApi();
  const command = useCommand();
  const [title, setTitle] = useState("");
  const set = (task: string | null, change: { title?: string; status?: TaskStatus }) =>
    command.run([task, change], () => api.set_task({ job, task, parent: null, title: change.title ?? null, weight: null, status: change.status ?? null }));
  return (
    <section aria-labelledby="plan" className="wide panel flush">
      <div className="row" style={{ padding: 16 }}>
        <h2 id="plan">Plan</h2>
      </div>
      {rows.length === 0 && <p className="muted" style={{ padding: "0 16px 16px" }}>No plan yet.</p>}
      <ul className="lines">
        {rows.map((row, i) => (
          <Task key={row.key ?? `${String(i)}:${row.title}`} row={row} busy={command.busy} onStatus={(status) => void set(row.key, { status })} />
        ))}
        <li>
          <form
            className="row"
            onSubmit={(e) => {
              e.preventDefault();
              void set(null, { title: title.trim() }).then((saved) => {
                if (saved !== undefined) setTitle("");
              });
            }}
          >
            <span className="grow">
              <Field label="New task">
                <input
                  type="text"
                  value={title}
                  onChange={(e) => {
                    setTitle(e.target.value);
                  }}
                />
              </Field>
            </span>
            <button type="submit" style={{ alignSelf: "flex-end" }} disabled={command.busy || title.trim() === ""}>
              Add task
            </button>
          </form>
          <ErrorNote error={command.error} />
        </li>
      </ul>
    </section>
  );
}

function Task({ row, busy, onStatus }: { row: PlanRow; busy: boolean; onStatus: (s: TaskStatus) => void }) {
  const label = taskLabel(row.status);
  return (
    <li className="row" style={{ paddingLeft: 16 + row.depth * 24 }}>
      <span className="stack tight grow">
        <span>{row.title}</span>
        {row.status.kind === "Blocked" && <span className="small soft">{row.status.reason}</span>}
      </span>
      {row.key === null ? (
        <Status label={label} />
      ) : (
        <select
          aria-label={`Status of ${row.title}`}
          style={{ width: "auto" }}
          value={row.status.kind}
          disabled={busy}
          onChange={(e) => {
            const status = STATUSES.find((s) => s.kind === e.target.value);
            if (status !== undefined) onStatus(status);
          }}
        >
          {row.status.kind === "Blocked" && <option value="Blocked">{label.text}</option>}
          {STATUSES.map((s) => (
            <option key={s.kind} value={s.kind}>
              {taskLabel(s).text}
            </option>
          ))}
        </select>
      )}
    </li>
  );
}
