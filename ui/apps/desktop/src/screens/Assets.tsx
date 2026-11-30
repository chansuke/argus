import { useState } from "react";
import { parseModel, type Candidate, type GroupBy, type StatsRow } from "@argus/client";
import { useCommand, useQuery } from "@argus/client/react";
import { useApi } from "../api";
import { ErrorNote, Field, Loaded } from "../parts";
import { href } from "../route";

const NO_INPUT = {};
const GROUPS: readonly GroupBy[] = ["Model", "Agent", "Job", "Day", "Tool"];
const COLUMNS = [
  ["prompts", "Prompts"],
  ["tool_calls", "Tool calls"],
  ["tool_errors", "Tool errors"],
  ["input_tokens", "Input tokens"],
  ["output_tokens", "Output tokens"],
  ["human_inputs", "Your inputs"],
] as const satisfies readonly (readonly [keyof StatsRow, string])[];

/** Counts arrive as decimal strings, as they can pass 2^53. */
const grouped = (n: string) => n.replace(/\B(?=(\d{3})+$)/g, ",");

export function Assets() {
  const api = useApi();
  const [typed, setTyped] = useState("this-week");
  const [period, setPeriod] = useState("this-week");
  const [group, setGroup] = useState<GroupBy>("Model");
  const { live } = useQuery(api.stats, { period, group_by: group });
  return (
    <main className="page">
      <a className="back" href={href({ screen: "glance" })}>
        ← Glance
      </a>
      <header className="row">
        <div className="stack tight grow">
          <h1>Conversation assets</h1>
          <span className="muted small">Every job, including imported sessions</span>
        </div>
        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault();
            setPeriod(typed.trim());
          }}
        >
          <Field label="Period">
            <input
              type="text"
              className="mono"
              title="2026-11, 2026-11-17, 2026-11-01..2026-11-15, today, this-week, last-24h, last-7d"
              value={typed}
              onChange={(e) => {
                setTyped(e.target.value);
              }}
            />
          </Field>
          <Field label="Group by">
            <select
              value={group}
              onChange={(e) => {
                setGroup(GROUPS.find((g) => g === e.target.value) ?? "Model");
              }}
            >
              {GROUPS.map((g) => (
                <option key={g}>{g}</option>
              ))}
            </select>
          </Field>
          <button type="submit" style={{ alignSelf: "flex-end" }}>
            Show
          </button>
        </form>
      </header>
      <section aria-labelledby="activity" className="stack">
        <h2 id="activity">Activity by {group.toLowerCase()}</h2>
        <Loaded live={live}>
          {({ rows, exact }) => (
            <>
              {rows.length === 0 ? (
                <p className="muted">Nothing was recorded in this period.</p>
              ) : (
                <div className="panel flush scroll">
                  <table>
                    <thead>
                      <tr>
                        <th scope="col">{group}</th>
                        <th scope="col">Runs</th>
                        {(group === "Tool" ? COLUMNS.slice(1, 2) : COLUMNS).map(([key, name]) => (
                          <th key={key} scope="col">
                            {name}
                          </th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {rows.map((r) => (
                        <tr key={r.key}>
                          <th scope="row" className="mono">
                            {r.key}
                          </th>
                          <td>{r.runs}</td>
                          {(group === "Tool" ? COLUMNS.slice(1, 2) : COLUMNS).map(([key]) => (
                            <td key={key}>{grouped(r[key])}</td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
              {!exact && <span className="muted small">This period starts or ends partway through an hour. Only the whole hours inside it are counted.</span>}
            </>
          )}
        </Loaded>
      </section>
      <Skills period={period} />
    </main>
  );
}

function Skills({ period }: { period: string }) {
  const api = useApi();
  const command = useCommand();
  const { live, reload } = useQuery(api.candidates, NO_INPUT);
  const [model, setModel] = useState("claude:opus");
  const [asked, setAsked] = useState(false);
  const pick = parseModel(model);
  return (
    <section aria-labelledby="skills" className="stack">
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault();
          if (pick === null) return;
          setAsked(false);
          void command.run([period, pick], (request_id) => api.request_insights({ request_id, period, model: pick })).then((run) => {
            setAsked(run !== undefined);
          });
        }}
      >
        <h2 id="skills" className="grow">
          Skill candidates
        </h2>
        <Field label="Model">
          <input
            type="text"
            className="mono"
            value={model}
            onChange={(e) => {
              setModel(e.target.value);
            }}
          />
        </Field>
        <button type="submit" style={{ alignSelf: "flex-end" }} disabled={command.busy || pick === null}>
          Find skills in {period}
        </button>
        <button type="button" style={{ alignSelf: "flex-end" }} onClick={reload}>
          Refresh
        </button>
      </form>
      <span className="muted small">Finding skills sends parts of your sessions to the model, and may be billed.</span>
      {asked && <p role="status">Requested. Refresh to see new candidates when the model is done.</p>}
      <ErrorNote error={command.error} />
      <Loaded live={live}>
        {({ candidates }) =>
          candidates.length === 0 ? (
            <p className="muted">No candidates.</p>
          ) : (
            candidates.map((c) => <Skill key={c.id} candidate={c} onChange={reload} />)
          )
        }
      </Loaded>
    </section>
  );
}

function Skill({ candidate: c, onChange }: { candidate: Candidate; onChange: () => void }) {
  const api = useApi();
  const command = useCommand();
  const [name, setName] = useState(c.name);
  const [body, setBody] = useState(c.body);
  const [target, setTarget] = useState("");
  const [written, setWritten] = useState(false);
  return (
    <article className="panel" aria-label={c.name}>
      <div className="columns">
        <div className="grow stack">
          <h3 className="mono">{c.name}</h3>
          <p className="pre">{c.description}</p>
          <h3 className="muted">Why</h3>
          <p className="pre">{c.why}</p>
          <h3 className="muted">Evidence</h3>
          {c.evidence.map((at) => {
            const slash = at.indexOf("/");
            return (
              <a key={at} className="tap mono" href={href({ screen: "raw", job: at.slice(0, slash), fact: at.slice(slash + 1), source: null })}>
                {at}
              </a>
            );
          })}
        </div>
        <form
          className="wide stack"
          onSubmit={(e) => {
            e.preventDefault();
            void command
              .run([c.id, name, body, target], (request_id) => api.accept_candidate({ request_id, candidate: c.id, name, body, target }))
              .then((run) => {
                setWritten(run !== undefined);
              });
          }}
        >
          <Field label="Skill name">
            <input
              type="text"
              className="mono"
              value={name}
              onChange={(e) => {
                setName(e.target.value);
              }}
            />
          </Field>
          <Field label="Instructions">
            <textarea
              rows={8}
              className="mono"
              value={body}
              onChange={(e) => {
                setBody(e.target.value);
              }}
            />
          </Field>
          <Field label="Skills directory (full path)">
            <input
              type="text"
              className="mono"
              placeholder="/home/me/.claude/skills"
              value={target}
              onChange={(e) => {
                setTarget(e.target.value);
              }}
            />
          </Field>
          {target !== "" && (
            <span className="muted small mono">
              Writes {target}/{name}/SKILL.md
            </span>
          )}
          <div className="row end">
            <button
              type="button"
              disabled={command.busy}
              onClick={() =>
                void command.run(c.id, () => api.dismiss_candidate({ candidate: c.id })).then((ack) => {
                  if (ack !== undefined) onChange();
                })
              }
            >
              Dismiss
            </button>
            <button type="submit" className="main" disabled={command.busy || written || !target.startsWith("/") || name === ""}>
              Write skill
            </button>
          </div>
          {written && <span role="status">Requested. Check that the file was written.</span>}
          <ErrorNote error={command.error} />
        </form>
      </div>
    </article>
  );
}
