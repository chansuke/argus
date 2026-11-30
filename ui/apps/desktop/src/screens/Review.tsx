import { useState } from "react";
import {
  gateLabel,
  hunkLines,
  modelName,
  parseModel,
  provenanceLink,
  reviewRunText,
  severityTone,
  signalText,
  stateLabel,
  threadLabel,
  checkName,
  checkTool,
  verdictLabel,
  type AgendaItem,
  type AiTally,
  type FindingView,
  type Label,
  type Lens,
  type ModelPick,
  type Reviewers,
  type ReviewScreen,
  type ThreadView,
  type Tier,
  type Tone,
} from "@argus/client";
import { useCommand, useQuery, useReview } from "@argus/client/react";
import { useApi } from "../api";
import { Composer, ErrorNote, Field, JobPage, Loaded, Pill, RawLink, Status } from "../parts";
import { href } from "../route";

const NO_INPUT = {};
const TIER_TONE: Record<Tier, Tone> = { Blocking: "bad", Suspicious: "note", Normal: "plain", Collapsed: "plain" };

export function Review({ job }: { job: string }) {
  const { live, newer, showNewer } = useReview(useApi(), job);
  return (
    <JobPage job={job} screen="review">
      {newer && (
        <div role="status" className="panel note">
          <div className="row">
            <span className="grow">A newer snapshot arrived. You are still reading the older one.</span>
            <button type="button" className="main" onClick={showNewer}>
              Show the new snapshot
            </button>
          </div>
        </div>
      )}
      <Loaded live={live}>{(screen) => <Packet screen={screen} />}</Loaded>
    </JobPage>
  );
}

function Packet({ screen }: { screen: ReviewScreen }) {
  const { head, headline, job } = screen;
  if (head === null) {
    return (
      <>
        <h1>Review</h1>
        <p className="muted">There is no snapshot to review yet.</p>
      </>
    );
  }
  const open = screen.agenda.filter((item) => item.tier !== "Collapsed");
  const collapsed = screen.agenda.filter((item) => item.tier === "Collapsed");
  return (
    <>
      <header className="row">
        <div className="stack tight grow">
          <h1>
            Review <small>— snapshot #{head.seq}</small>
          </h1>
          <span className="muted small">
            {stateLabel(screen.state).text}
            {headline !== null && ` · round ${String(headline.round)} · files: ${String(headline.files)} · +${String(headline.added)} −${String(headline.removed)}`}
          </span>
        </div>
        <a className="button main" href={href({ screen: "decide", job, tree: head.tree })}>
          Give a verdict{screen.drafts > 0 && ` · drafts: ${String(screen.drafts)}`}
        </a>
      </header>
      {headline !== null && (
        <section aria-label="Headline" className="grid" style={{ "--cell": "190px" }}>
          <Cell name="Checks" label={gateLabel(headline.checks)} />
          {headline.ai.map((t) => (
            <Cell key={modelName(t.model)} name={modelName(t.model)} label={tallyLabel(t)} />
          ))}
          {headline.pending_reviews > 0 && <Cell name="Reviews running" label={{ text: String(headline.pending_reviews), tone: "busy" }} />}
          <Cell name="Unaddressed comments" label={{ text: String(headline.unaddressed), tone: headline.unaddressed > 0 ? "bad" : "plain" }} />
          <Cell name="Unexplained hunks" label={{ text: String(headline.unexplained), tone: headline.unexplained > 0 ? "note" : "plain" }} />
          {headline.withheld.length > 0 && <Cell name="Files left out of the snapshot" label={{ text: headline.withheld.join(", "), tone: "note" }} />}
        </section>
      )}
      <div className="columns">
        <section aria-label="Agenda" className="wide stack">
          {open.length === 0 && <p className="muted">No changes need a closer look.</p>}
          {open.map((item) => (
            <Hunk key={hunkKey(item)} job={job} tree={head.tree} item={item} />
          ))}
          {collapsed.length > 0 && (
            <details className="stack">
              <summary>Collapsed hunks, already seen with nothing new attached: {collapsed.length}</summary>
              {collapsed.map((item) => (
                <Hunk key={hunkKey(item)} job={job} tree={head.tree} item={item} />
              ))}
            </details>
          )}
          {(screen.unattached.length > 0 || screen.threads.length > 0) && (
            <section className="panel flush">
              <h2 style={{ padding: 16 }}>Not on a changed line</h2>
              <div className="lines">
                {screen.unattached.map((f) => (
                  <Finding key={f.id} job={job} finding={f} />
                ))}
                {screen.threads.map((t) => (
                  <Thread key={t.id} job={job} thread={t} />
                ))}
              </div>
            </section>
          )}
        </section>
        <aside aria-label="Reviewers and checks" className="side stack">
          <RequestReview job={job} seq={head.seq} />
          <section className="panel">
            <h2>Review runs</h2>
            {screen.reviews.length === 0 && <span className="muted">No AI review yet.</span>}
            {screen.reviews.map((r) => (
              <div key={r.run} className="stack tight">
                <div className="row">
                  <span className="mono grow">{modelName(r.model)}</span>
                  {r.raw_source !== null && (
                    <a className="tap" href={href({ screen: "raw", job, fact: null, source: r.raw_source })}>
                      Raw
                    </a>
                  )}
                </div>
                <span className="soft small">
                  {r.lens} · {reviewRunText(r.state)}
                  {r.tree !== head.tree && " · of an older snapshot"}
                </span>
                {r.state.kind === "Unstructured" && <p className="code">{r.state.text}</p>}
              </div>
            ))}
          </section>
          <section className="panel">
            <h2>Checks</h2>
            {screen.checks.length === 0 && <span className="muted">No checks yet.</span>}
            {screen.checks.map((c) => (
              <div key={c.run} className="row">
                <span className="stack tight grow">
                  <span className="mono">{checkName(c)}</span>
                  <span className="muted small">
                    {checkTool(c)}
                    {c.applicability.kind === "CarriedForward" && " · carried forward"}
                  </span>
                </span>
                <Status label={verdictLabel(c.verdict)} />
              </div>
            ))}
            <a className="tap" href={href({ screen: "checks", job })}>
              Open checks
            </a>
          </section>
          {screen.window[0] !== undefined && (
            <section className="panel">
              <h2>This round</h2>
              <RawLink job={job} fact={screen.window[0]}>
                Read the edits that made this snapshot
              </RawLink>
            </section>
          )}
        </aside>
      </div>
    </>
  );
}

function hunkKey({ hunk }: AgendaItem): string {
  return `${hunk.path}:${String(hunk.old_start)}:${String(hunk.new_start)}`;
}

function tallyLabel(t: AiTally): Label {
  if (t.unstructured) return { text: "Read its answer", tone: "note" };
  const parts = (["high", "medium", "low", "nit"] as const).filter((k) => t[k] > 0).map((k) => `${String(t[k])} ${k}`);
  return { text: parts.length === 0 ? "No findings" : parts.join(" · "), tone: t.high > 0 ? "bad" : t.medium > 0 ? "note" : "plain" };
}

function Cell({ name, label }: { name: string; label: Label }) {
  return (
    <div className={`panel ${label.tone}`} style={{ gap: 4 }}>
      <span className="muted small">{name}</span>
      <span className="strong pre">{label.text}</span>
    </div>
  );
}

function Hunk({ job, tree, item }: { job: string; tree: string; item: AgendaItem }) {
  const api = useApi();
  const command = useCommand();
  const [line, setLine] = useState<number | null>(null);
  const { hunk } = item;
  const link = provenanceLink(item.provenance);
  return (
    <article className={`panel flush ${TIER_TONE[item.tier]}`} aria-label={`${hunk.path}, line ${String(hunk.new_start)}`}>
      <header className="row" style={{ padding: "12px 16px" }}>
        <Pill tone={TIER_TONE[item.tier]}>{item.tier}</Pill>
        <span className="mono grow">
          {hunk.path}:{hunk.new_start}
        </span>
        {link !== null && (
          <RawLink job={job} fact={link.fact}>
            {link.text} →
          </RawLink>
        )}
      </header>
      {item.signals.length > 0 && (
        <div className="row" style={{ padding: "0 16px 12px" }}>
          {item.signals.map((s) => (
            <span key={JSON.stringify(s)} className="chip">
              {signalText(s)}
            </span>
          ))}
        </div>
      )}
      <div className="diff">
        <ol>
          {hunkLines(hunk).map((l, i) => (
            <li key={i} className={l.kind}>
              {l.line === null ? (
                <span className="gutter" />
              ) : (
                <button
                  type="button"
                  className="gutter"
                  aria-label={`Comment on line ${String(l.line)}`}
                  onClick={() => {
                    setLine(l.line);
                  }}
                >
                  {l.line}
                </button>
              )}
              {l.text}
            </li>
          ))}
        </ol>
      </div>
      {line !== null && (
        <Composer
          key={line}
          label={`Draft comment on line ${String(line)}`}
          send="Save draft"
          busy={command.busy}
          onCancel={() => {
            setLine(null);
          }}
          onSend={async (body) => {
            const anchor = { kind: "Code", tree, path: hunk.path, start: line, end: line } as const;
            const ack = await command.run([anchor, body], (request_id) => api.open_thread({ request_id, job, anchor, body }));
            if (ack !== undefined) setLine(null);
            return ack !== undefined;
          }}
        />
      )}
      <ErrorNote error={command.error} />
      <div className="lines">
        {item.findings.map((f) => (
          <Finding key={f.id} job={job} finding={f} />
        ))}
        {item.threads.map((t) => (
          <Thread key={t.id} job={job} thread={t} />
        ))}
      </div>
    </article>
  );
}

function Finding({ job, finding: f }: { job: string; finding: FindingView }) {
  const api = useApi();
  const command = useCommand();
  const dismiss = (dismissed: boolean) => void command.run([f.id, dismissed], () => api.dismiss_finding({ job, finding: f.id, dismissed }));
  return (
    <div className="stack">
      <div className="row">
        <Pill tone={severityTone(f.severity)}>{f.severity}</Pill>
        <div className="stack tight grow">
          <span className="strong">{f.title}</span>
          <span className="soft small">
            {modelName(f.model)}
            {f.agreeing_models > 1 && ` · ${String(f.agreeing_models)} models agree`}
            {f.at !== null && ` · ${f.at.path}:${String(f.at.start)}-${String(f.at.end)}`}
            {f.applicability.kind === "CarriedForward" && " · carried forward"}
          </span>
        </div>
        {f.promoted ? (
          <span className="small soft">Made into a comment</span>
        ) : f.dismissed ? (
          <button
            type="button"
            disabled={command.busy}
            onClick={() => {
              dismiss(false);
            }}
          >
            Dismissed: restore
          </button>
        ) : (
          <>
            <button
              type="button"
              disabled={command.busy}
              onClick={() => {
                dismiss(true);
              }}
            >
              Dismiss
            </button>
            <button
              type="button"
              disabled={command.busy}
              onClick={() => void command.run(f.id, (request_id) => api.promote_finding({ request_id, job, finding: f.id }))}
            >
              Promote to draft
            </button>
          </>
        )}
      </div>
      {f.body !== "" && <p className="soft pre">{f.body}</p>}
      <ErrorNote error={command.error} />
    </div>
  );
}

function Thread({ job, thread: t }: { job: string; thread: ThreadView }) {
  const api = useApi();
  const command = useCommand();
  const [replying, setReplying] = useState(false);
  return (
    <div className="stack">
      <div className="row">
        <span className="row grow">
          <Status label={threadLabel(t)} />
          <span className="muted small">
            {t.at !== null && `${t.at.path}:${String(t.at.start)}`}
            {t.outdated && " · those lines have changed"}
          </span>
        </span>
        <button
          type="button"
          onClick={() => {
            setReplying(true);
          }}
        >
          Reply
        </button>
        <button type="button" disabled={command.busy} onClick={() => void command.run([t.id, !t.resolved], () => api.resolve({ job, thread: t.id, resolved: !t.resolved }))}>
          {t.resolved ? "Reopen" : "Resolve"}
        </button>
      </div>
      {t.comments.map((c) => (
        <p key={c.id} className="pre">
          {c.draft && <span className="chip">Draft</span>} {c.body}
        </p>
      ))}
      {replying && (
        <Composer
          label="Draft reply"
          send="Save draft"
          busy={command.busy}
          onCancel={() => {
            setReplying(false);
          }}
          onSend={async (body) => {
            const ack = await command.run([t.id, body], (request_id) => api.reply({ request_id, job, thread: t.id, body }));
            if (ack !== undefined) setReplying(false);
            return ack !== undefined;
          }}
        />
      )}
      <ErrorNote error={command.error} />
    </div>
  );
}

const LENSES: readonly Lens[] = ["General", "Correctness", "Security", "Tests"];

function RequestReview({ job, seq }: { job: string; seq: number }) {
  const api = useApi();
  const command = useCommand();
  const { live } = useQuery(api.presets, NO_INPUT);
  const [choice, setChoice] = useState("default");
  const [models, setModels] = useState("");
  const [lens, setLens] = useState<Lens>("General");
  const [focus, setFocus] = useState("");
  const [asked, setAsked] = useState(false);

  const picks = models.split(",").map(parseModel);
  const reviewers: Reviewers | null =
    choice === "default"
      ? { kind: "Default" }
      : choice.startsWith("preset:")
        ? { kind: "Preset", name: choice.slice("preset:".length) }
        : picks.every((m): m is ModelPick => m !== null)
          ? { kind: "Models", models: picks }
          : null;
  return (
    <form
      className="panel"
      onSubmit={(e) => {
        e.preventDefault();
        if (reviewers === null) return;
        const what = { reviewers, lens, focus: focus.trim() === "" ? null : focus.trim() };
        setAsked(false);
        void command.run([seq, what], (request_id) => api.request_review({ request_id, job, ...what })).then((runs) => {
          setAsked(runs !== undefined);
        });
      }}
    >
      <h2>Request AI review</h2>
      <Field label="Reviewers">
        <select
          value={choice}
          onChange={(e) => {
            setChoice(e.target.value);
          }}
        >
          <option value="default">Default{live.kind === "ready" && ` (${live.value.default})`}</option>
          {live.kind === "ready" &&
            live.value.presets.map((p) => (
              <option key={p.name} value={`preset:${p.name}`}>
                {p.name}: {p.models.map(modelName).join(", ")}
              </option>
            ))}
          <option value="models">Choose models…</option>
        </select>
      </Field>
      {choice === "models" && (
        <Field label="Models, separated by commas">
          <input
            type="text"
            className="mono"
            placeholder="claude:opus, codex:gpt-5:high"
            value={models}
            onChange={(e) => {
              setModels(e.target.value);
            }}
          />
        </Field>
      )}
      <Field label="Lens">
        <select
          value={lens}
          onChange={(e) => {
            setLens(LENSES.find((l) => l === e.target.value) ?? "General");
          }}
        >
          {LENSES.map((l) => (
            <option key={l}>{l}</option>
          ))}
        </select>
      </Field>
      <Field label="Focus (optional)">
        <input
          type="text"
          placeholder="What should they look at first?"
          value={focus}
          onChange={(e) => {
            setFocus(e.target.value);
          }}
        />
      </Field>
      <button type="submit" className="second" disabled={command.busy || reviewers === null}>
        Review the latest snapshot
      </button>
      <span className="muted small">Each model is one run, and may be billed.</span>
      {asked && <span role="status">Review requested.</span>}
      <ErrorNote error={command.error} />
    </form>
  );
}
