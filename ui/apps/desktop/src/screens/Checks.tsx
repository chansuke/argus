import { useState } from "react";
import { checkName, checkTool, verdictLabel, type CheckCard, type CheckChoice, type Engine } from "@argus/client";
import { useCommand, useReview } from "@argus/client/react";
import { useApi } from "../api";
import { ConfirmButton, ErrorNote, Field, JobPage, Loaded, Pill, Segments } from "../parts";

export function Checks({ job }: { job: string }) {
  const { live, newer, showNewer } = useReview(useApi(), job);
  return (
    <JobPage job={job} screen="checks">
      <Loaded live={live}>
        {({ head, checks }) => (
          <>
            <header className="row">
              <h1 className="grow">Checks {head !== null && <small>— snapshot #{head.seq}</small>}</h1>
              {newer && (
                <button type="button" className="main" onClick={showNewer}>
                  Show the new snapshot
                </button>
              )}
            </header>
            <div className="columns">
              <section aria-label="Results" className="wide stack">
                {checks.length === 0 && <p className="muted">No checks have run on this job.</p>}
                {checks.map((c) => (
                  <Result key={c.run} job={job} check={c} head={head?.tree ?? null} />
                ))}
              </section>
              <aside className="side">{head === null ? <p className="muted">A check needs a snapshot. There is none yet.</p> : <RunCheck job={job} head={head.tree} />}</aside>
            </div>
          </>
        )}
      </Loaded>
    </JobPage>
  );
}

function Result({ job, check, head }: { job: string; check: CheckCard; head: string | null }) {
  const api = useApi();
  const command = useCommand();
  const label = verdictLabel(check.verdict);
  const { verdict, applicability } = check;
  return (
    <article className={`panel ${label.tone}`} aria-label={`${label.text}: ${checkName(check)}`}>
      <header className="row">
        <Pill tone={label.tone}>{label.text}</Pill>
        <h2 className="mono grow">{checkName(check)}</h2>
        <span className="muted small">{checkTool(check)}</span>
        {verdict === null && (
          <ConfirmButton
            text="Cancel"
            confirm="Cancel this check"
            disabled={command.busy}
            onConfirm={() => void command.run(check.run, () => api.cancel_run({ job, run: check.run }))}
          />
        )}
      </header>
      {label.detail !== "" && <p className="pre">{label.detail}</p>}
      {verdict?.kind === "Refuted" && verdict.trace.length > 0 && (
        <>
          <h3>States up to the violation</h3>
          <ol className="stack">
            {verdict.trace.map((state, i) => (
              <li key={i}>
                <pre className="code">{state}</pre>
              </li>
            ))}
          </ol>
        </>
      )}
      <span className="muted small">
        {applicability.kind === "CarriedForward"
          ? "Carried forward: every file this check can depend on is unchanged."
          : check.tree === head
            ? "On this snapshot."
            : "Of an older snapshot."}
      </span>
      {check.evidence.map((e) => {
        const url = api.blobUrl(job, e.blob);
        return e.media_type.startsWith("image/") ? (
          <img key={e.blob} className="evidence" src={url} alt={e.name} />
        ) : (
          <span key={e.blob} className="small soft">
            {e.name} ({e.media_type})
          </span>
        );
      })}
      <ErrorNote error={command.error} />
    </article>
  );
}

const orNull = (text: string) => (text.trim() === "" ? null : text.trim());

function RunCheck({ job, head }: { job: string; head: string }) {
  const api = useApi();
  const command = useCommand();
  const [kind, setKind] = useState<"Tla" | "Lean">("Tla");
  const [spec, setSpec] = useState("");
  const [config, setConfig] = useState("");
  const [engine, setEngine] = useState<Engine>("JavaTlc");
  const [workers, setWorkers] = useState("");
  const [root, setRoot] = useState("");
  const [files, setFiles] = useState("");
  const [asked, setAsked] = useState<string | null>(null);

  const target = kind === "Tla" ? orNull(spec) : orNull(root);
  const check = (at: string): CheckChoice =>
    kind === "Tla"
      ? { kind, spec: at, config: orNull(config), engine, workers: workers === "" ? null : Number(workers) }
      : { kind, root: at, files: files.split("\n").flatMap((f) => orNull(f) ?? []) };
  const text = (label: string, value: string, set: (v: string) => void, placeholder: string) => (
    <Field label={label}>
      <input
        type="text"
        className="mono"
        placeholder={placeholder}
        value={value}
        onChange={(e) => {
          set(e.target.value);
        }}
      />
    </Field>
  );
  return (
    <form
      className="panel"
      onSubmit={(e) => {
        e.preventDefault();
        if (target === null) return;
        const what = check(target);
        setAsked(null);
        void command.run([head, what], (request_id) => api.request_check({ request_id, job, check: what })).then((run) => {
          setAsked(run?.run ?? null);
        });
      }}
    >
      <h2>Run a check</h2>
      <Segments
        label="Kind of check"
        options={[
          ["Tla", "TLA+"],
          ["Lean", "Lean"],
        ]}
        value={kind}
        onPick={setKind}
      />
      {kind === "Tla" ? (
        <>
          {text("Spec", spec, setSpec, "specs/Example.tla")}
          {text("Config (optional)", config, setConfig, "specs/Example.cfg")}
          <Field label="Engine">
            <select
              value={engine}
              onChange={(e) => {
                setEngine(e.target.value === "Tlars" ? "Tlars" : "JavaTlc");
              }}
            >
              <option value="JavaTlc">Java TLC</option>
              <option value="Tlars">tlars</option>
            </select>
          </Field>
          <Field label="Workers (optional)">
            <input
              type="number"
              min={1}
              max={65535}
              value={workers}
              onChange={(e) => {
                setWorkers(e.target.value);
              }}
            />
          </Field>
        </>
      ) : (
        <>
          {text("Lean project", root, setRoot, "proofs")}
          <Field label="Files, one per line (empty builds the project)">
            <textarea
              rows={4}
              className="mono"
              value={files}
              onChange={(e) => {
                setFiles(e.target.value);
              }}
            />
          </Field>
        </>
      )}
      <button type="submit" className="main" disabled={command.busy || target === null}>
        Check the latest snapshot
      </button>
      {asked !== null && <span role="status">Check requested.</span>}
      <ErrorNote error={command.error} />
      <span className="muted small">Device checks cannot be requested yet.</span>
    </form>
  );
}
