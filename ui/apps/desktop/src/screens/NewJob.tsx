import { useState, type ReactNode } from "react";
import type { Agent, AgentChoice } from "@argus/client";
import { useCommand } from "@argus/client/react";
import { useApi } from "../api";
import { ErrorNote, Field, Segments } from "../parts";
import { href } from "../route";

const orNull = (text: string) => (text.trim() === "" ? null : text.trim());

export function NewJob() {
  const [mode, setMode] = useState<"start" | "import">("start");
  return (
    <main className="page narrow">
      <a className="back" href={href({ screen: "glance" })}>
        ← Glance
      </a>
      <h1>{mode === "start" ? "New job" : "Import a session"}</h1>
      <Segments
        label="What to add"
        options={[
          ["start", "Start agents"],
          ["import", "Import a session"],
        ]}
        value={mode}
        onPick={setMode}
      />
      {mode === "start" ? <Start /> : <Import />}
    </main>
  );
}

function Text(props: { label: string; value: string; onChange: (v: string) => void; placeholder?: string; mono?: boolean }) {
  return (
    <Field label={props.label}>
      <input
        type="text"
        className={props.mono === true ? "mono" : ""}
        placeholder={props.placeholder}
        value={props.value}
        onChange={(e) => {
          props.onChange(e.target.value);
        }}
      />
    </Field>
  );
}

function AgentSelect({ value, onChange }: { value: Agent; onChange: (a: Agent) => void }) {
  return (
    <Field label="Agent">
      <select
        value={value}
        onChange={(e) => {
          onChange(e.target.value === "Codex" ? "Codex" : "Claude");
        }}
      >
        <option>Claude</option>
        <option>Codex</option>
      </select>
    </Field>
  );
}

function Submit({ note, text, disabled }: { note: ReactNode; text: string; disabled: boolean }) {
  return (
    <div className="row">
      <span className="soft grow">{note}</span>
      <button type="submit" className="main" disabled={disabled}>
        {text}
      </button>
    </div>
  );
}

interface Row {
  id: number;
  agent: Agent;
  model: string;
}

function Start() {
  const api = useApi();
  const command = useCommand();
  const [title, setTitle] = useState("");
  const [prompt, setPrompt] = useState("");
  const [repo, setRepo] = useState("");
  const [base, setBase] = useState("");
  const [rows, setRows] = useState<Row[]>([{ id: 0, agent: "Claude", model: "" }]);
  const change = (id: number, patch: Partial<Row>) => {
    setRows(rows.map((r) => (r.id === id ? { ...r, ...patch } : r)));
  };
  const agents: AgentChoice[] = rows.map((r) => ({ agent: r.agent, model: orNull(r.model) }));
  const missing = [title, prompt, repo].some((t) => t.trim() === "");
  return (
    <form
      className="panel"
      aria-label="Start agents"
      onSubmit={(e) => {
        e.preventDefault();
        const what = { repo: repo.trim(), base: orNull(base), title: title.trim(), prompt, agents };
        void command.run(what, (request_id) => api.start_jobs({ request_id, ...what })).then((started) => {
          if (started === undefined) return;
          const [only, ...others] = started.jobs;
          window.location.hash = href(only !== undefined && others.length === 0 ? { screen: "job", job: only } : { screen: "glance" });
        });
      }}
    >
      <Text label="Title" value={title} onChange={setTitle} />
      <Field label="Prompt">
        <textarea
          rows={5}
          value={prompt}
          onChange={(e) => {
            setPrompt(e.target.value);
          }}
        />
      </Field>
      <div className="grid" style={{ "--cell": "280px" }}>
        <Text mono label="Repository" placeholder="/path/to/repository" value={repo} onChange={setRepo} />
        <Text mono label="Base (optional)" placeholder="HEAD" value={base} onChange={setBase} />
      </div>
      <fieldset className="stack">
        <legend className="strong">Agents</legend>
        {rows.map((r) => (
          <div key={r.id} className="row" style={{ alignItems: "flex-end" }}>
            <AgentSelect
              value={r.agent}
              onChange={(agent) => {
                change(r.id, { agent });
              }}
            />
            <span className="grow">
              <Text
                mono
                label="Model (optional)"
                placeholder="The agent's default"
                value={r.model}
                onChange={(model) => {
                  change(r.id, { model });
                }}
              />
            </span>
            <button
              type="button"
              disabled={rows.length === 1}
              onClick={() => {
                setRows(rows.filter((x) => x.id !== r.id));
              }}
            >
              Remove
            </button>
          </div>
        ))}
        <span>
          <button
            type="button"
            onClick={() => {
              setRows([...rows, { id: Math.max(...rows.map((r) => r.id)) + 1, agent: "Codex", model: "" }]);
            }}
          >
            Add an agent
          </button>
        </span>
      </fieldset>
      <Submit
        note="Each agent gets its own job and worktree. If Claude asks whether you trust the repository, argus says yes, and Claude remembers it. Agent runs may be billed."
        text={rows.length === 1 ? "Start 1 job" : `Start ${String(rows.length)} jobs`}
        disabled={command.busy || missing}
      />
      <ErrorNote error={command.error} />
    </form>
  );
}

function Import() {
  const api = useApi();
  const command = useCommand();
  const [agent, setAgent] = useState<Agent>("Claude");
  const [transcript, setTranscript] = useState("");
  const [repo, setRepo] = useState("");
  const [title, setTitle] = useState("");
  return (
    <form
      className="panel"
      aria-label="Import a session"
      onSubmit={(e) => {
        e.preventDefault();
        const what = { transcript: transcript.trim(), agent, repo: repo.trim(), title: orNull(title) };
        void command.run(what, () => api.import(what)).then((run) => {
          if (run !== undefined) window.location.hash = href({ screen: "job", job: run.job });
        });
      }}
    >
      <p className="soft">Add a session from before argus. Its history is read, but no agent starts.</p>
      <AgentSelect value={agent} onChange={setAgent} />
      <Text mono label="Transcript file" placeholder="/path/to/session.jsonl" value={transcript} onChange={setTranscript} />
      <Text mono label="Repository it worked in" placeholder="/path/to/repository" value={repo} onChange={setRepo} />
      <Text label="Title (optional)" placeholder="File name" value={title} onChange={setTitle} />
      <Submit
        note="If you import the same file again, argus opens the same job."
        text="Import session"
        disabled={command.busy || transcript.trim() === "" || repo.trim() === ""}
      />
      <ErrorNote error={command.error} />
    </form>
  );
}
