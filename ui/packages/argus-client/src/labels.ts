// What the screens say about view models, shared by the desktop and the phone so both
// word the same state the same way. Pure: no DOM, no clock (callers pass `now`).
import type {
  Ack,
  Activity,
  Attention,
  CheckCard,
  CheckVerdict,
  Gate,
  JobState,
  ModelPick,
  AgentNow,
  ApiError,
  Headline,
  HunkView,
  Provenance,
  ReviewRunState,
  Severity,
  Signal,
  TaskStatus,
  ThreadView,
  Wait,
} from "./gen/api";

/** How much a label should stand out. Each app maps it to its own colors. */
export type Tone = "bad" | "note" | "good" | "busy" | "plain";

export interface Label {
  text: string;
  tone: Tone;
}

function count(n: number, one: string, many = `${one}s`): string {
  return `${String(n)} ${n === 1 ? one : many}`;
}

/** Time since `since`, in its largest whole unit: `41s`, `6m`, `3h`, `2d`. */
export function age(since: number, now: number): string {
  const s = Math.max(0, Math.floor((now - since) / 1000));
  if (s < 60) return `${String(s)}s`;
  if (s < 3600) return `${String(Math.floor(s / 60))}m`;
  if (s < 86_400) return `${String(Math.floor(s / 3600))}h`;
  return `${String(Math.floor(s / 86_400))}d`;
}

/** The screen that answers an attention item. */
export type Place = "job" | "checks" | "review";

export function attentionLabel(a: Attention): Label & { detail: string; place: Place } {
  switch (a.kind) {
    case "AwaitingPermission":
      return { text: "Permission", tone: "bad", detail: "The agent waits for your answer", place: "job" };
    case "Counterexample":
      return { text: "Counterexample", tone: "bad", detail: "A check refuted the head snapshot, or a proof has holes", place: "checks" };
    case "ChecksFailing":
      return { text: "Checks failing", tone: "bad", detail: "A check of the head snapshot failed", place: "checks" };
    case "DeliveryFailed":
      return { text: "Not delivered", tone: "bad", detail: "Your feedback did not reach the agent, and was not sent again", place: "job" };
    case "AwaitingDecision":
      return { text: "Awaiting decision", tone: "note", detail: "The head snapshot has no verdict", place: "review" };
    case "AgentWaiting":
      return { text: "Agent waiting", tone: "note", detail: "The agent is waiting for you", place: "job" };
    case "Stalled":
      return { text: "Stalled", tone: "note", detail: "A running agent has gone quiet", place: "job" };
    case "RunFailed":
      return { text: "Run failed", tone: "bad", detail: "The last agent run failed", place: "job" };
  }
}

export function stateLabel(s: JobState): Label {
  switch (s.kind) {
    case "Working":
      return { text: "Working", tone: "busy" };
    case "AwaitingDecision":
      return { text: "Awaiting decision", tone: "note" };
    case "ChangesRequested":
      return s.delivered
        ? { text: "Changes requested, delivery started", tone: "busy" }
        : { text: "Changes requested, not delivered yet", tone: "note" };
    case "Approved":
      return { text: "Approved, not merged", tone: "good" };
    case "Merging":
      return { text: "Merging", tone: "busy" };
    case "Merged":
      return { text: "Merged", tone: "good" };
    case "Abandoned":
      return { text: "Abandoned", tone: "plain" };
  }
}

export function gateLabel(g: Gate): Label {
  switch (g.kind) {
    case "NotConfigured":
      return { text: "none", tone: "plain" };
    case "Pending":
      return { text: "running", tone: "busy" };
    case "Green":
      return { text: "passed", tone: "good" };
    case "Red":
      return { text: g.open === 0 ? "failed" : `${String(g.open)} open`, tone: "bad" };
    case "Stale":
      return { text: "out of date", tone: "note" };
  }
}

export function activityText(a: Activity, now: number): string {
  switch (a.kind) {
    case "Starting":
      return `Starting · ${age(a.since_ms, now)}`;
    case "Thinking":
      return `Thinking · ${age(a.since_ms, now)}`;
    case "Writing":
      return `Writing · ${age(a.since_ms, now)}`;
    case "Tool":
      return `Tool: ${a.name} · ${age(a.since_ms, now)}`;
    case "AwaitingHuman":
      return `${waitText(a.wait)} · ${age(a.since_ms, now)}`;
    case "Exited":
      return `${a.ok ? "Exited" : "Exited with an error"} · ${age(a.at_ms, now)} ago`;
  }
}

function waitText(w: Wait): string {
  switch (w.kind) {
    case "Permission":
      if (w.prompts > 1) return `Needs permission (${String(w.prompts)} prompts)`;
      return w.tool === null ? "Needs permission" : `Needs permission: ${w.tool}`;
    case "TurnEnded":
      return "Turn ended";
    case "Interrupted":
      return "Stopped, waiting for you";
  }
}

/** `claude:opus`, or `claude` when the agent picks its own model. */
export function agentName(a: Pick<AgentNow, "agent" | "model">): string {
  const agent = a.agent.toLowerCase();
  return a.model === null ? agent : `${agent}:${a.model}`;
}

export function modelName(m: ModelPick): string {
  const base = agentName(m);
  return m.effort === null ? base : `${base}:${m.effort.toLowerCase()}`;
}

/** Reads `claude:opus` or `codex:gpt-5:high`, the form `modelName` writes. */
export function parseModel(text: string): ModelPick | null {
  const [cli = "", model = "", effort, ...rest] = text.trim().split(":");
  const agent = (["Claude", "Codex"] as const).find((a) => a.toLowerCase() === cli);
  if (agent === undefined || model === "" || rest.length > 0) return null;
  if (effort === undefined) return { agent, model, effort: null };
  const known = (["Low", "Medium", "High", "Max"] as const).find((e) => e.toLowerCase() === effort);
  return known === undefined ? null : { agent, model, effort: known };
}

/** A plan's share as a whole percent. It says 100% only when the plan is done. */
export function percent(share: number): string {
  return `${String(Math.floor(share * 100))}%`;
}

export function taskLabel(t: TaskStatus): Label {
  switch (t.kind) {
    case "Pending":
      return { text: "Pending", tone: "plain" };
    case "InProgress":
      return { text: "In progress", tone: "busy" };
    case "Blocked":
      return { text: "Blocked", tone: "bad" };
    case "Done":
      return { text: "Done", tone: "good" };
    case "Dropped":
      return { text: "Dropped", tone: "plain" };
  }
}

export function severityTone(s: Severity): Tone {
  return s === "High" ? "bad" : s === "Medium" ? "note" : "plain";
}

export function signalText(s: Signal): string {
  switch (s.kind) {
    case "CheckFailed":
      return "A check failed here";
    case "Finding":
      return s.agreeing_models > 1
        ? `${s.severity} finding · ${String(s.agreeing_models)} models agree`
        : `${s.severity} finding · 1 model`;
    case "Unaddressed":
      return "Unaddressed comment";
    case "Unexplained":
      return "Unexplained: no edit in the transcript wrote this";
    case "SensitivePath":
      return "Sensitive path";
  }
}

/** The link from a hunk to the agent's own record of writing it; `null` when there is none. */
export function provenanceLink(p: Provenance): { text: string; fact: string } | null {
  if (p.kind === "Unexplained") return null;
  const fact = p.facts[0];
  if (fact === undefined) return null;
  if (p.kind === "ViaShell") return { text: "Possibly written by a shell command", fact };
  const part = p.coverage_permille < 1000 ? ` (${String(Math.floor(p.coverage_permille / 10))}% of lines)` : "";
  return { text: `Edit in the transcript${part}`, fact };
}

export function threadLabel(t: ThreadView): Label {
  if (t.resolved) return { text: "Resolved", tone: "good" };
  if (t.unaddressed) return { text: "Sent, not addressed", tone: "bad" };
  if (t.comments.some((c) => c.draft)) return { text: "Draft", tone: "note" };
  return { text: "Sent", tone: "plain" };
}

export function reviewRunText(s: ReviewRunState): string {
  switch (s.kind) {
    case "Running":
      return "Running";
    case "Findings":
      return s.count === 0 ? "No findings" : count(s.count, "finding");
    case "Unstructured":
      return "Answer is not in the expected form: read it";
    case "Failed":
      return `Failed: ${s.reason}`;
  }
}

/** `null` is a check still running. */
export function verdictLabel(v: CheckVerdict | null): Label & { detail: string } {
  if (v === null) return { text: "Running", tone: "busy", detail: "" };
  switch (v.kind) {
    case "Proved":
      return { text: "Proved", tone: "good", detail: "The build finished with no sorry." };
    case "Passed":
      return { text: "Passed", tone: "good", detail: "" };
    case "Holes":
      return { text: "Holes", tone: "bad", detail: `${count(v.sorries, "use")} of sorry. This is not a proof yet.` };
    case "Refuted":
      return { text: "Refuted", tone: "bad", detail: v.summary };
    case "ToolError":
      return { text: "Tool error", tone: "bad", detail: `No verdict: nothing was proved or refuted. ${v.summary}` };
    case "Cancelled":
      return { text: "Cancelled", tone: "plain", detail: "The check stopped before it gave a verdict." };
  }
}

export function checkName(c: Pick<CheckCard, "target">): string {
  switch (c.target.kind) {
    case "Tla":
      return c.target.config === null ? c.target.spec : `${c.target.spec} (${c.target.config})`;
    case "Lean":
      return c.target.root;
    case "Device":
      return `${c.target.project} (${c.target.platform === "Ios" ? "iOS" : "Android"})`;
  }
}

export function checkTool(c: Pick<CheckCard, "target" | "engine">): string {
  if (c.target.kind === "Lean") return "Lean";
  if (c.target.kind === "Device") return "Device";
  return c.engine === "Tlars" ? "tlars" : "Java TLC";
}

/** What an approval would leave open: shown next to the Approve button. */
export function openItems(h: Headline): string[] {
  const out: string[] = [];
  if (h.checks.kind !== "Green" && h.checks.kind !== "NotConfigured") out.push(`Checks: ${gateLabel(h.checks).text}`);
  if (h.unaddressed > 0) out.push(`${count(h.unaddressed, "comment")} not addressed`);
  if (h.unexplained > 0) out.push(count(h.unexplained, "unexplained hunk"));
  for (const t of h.ai) {
    if (t.high > 0) out.push(`${modelName(t.model)}: ${count(t.high, "high finding")}`);
    if (t.unstructured) out.push(`${modelName(t.model)}: an answer only you can judge`);
  }
  if (h.pending_reviews > 0) out.push(`${count(h.pending_reviews, "review")} still running`);
  return out;
}

export interface DiffLine {
  kind: "add" | "remove" | "context";
  text: string;
  /** Its line in the new file; `null` for a removed line or git's `\\ No newline` note. */
  line: number | null;
}

/** A hunk's lines, without the `@@` header its text starts with. */
export function hunkLines(hunk: Pick<HunkView, "text" | "new_start">): DiffLine[] {
  const lines = hunk.text.split("\n");
  if (lines.at(-1) === "") lines.pop();
  if (lines[0]?.startsWith("@@") === true) lines.shift();
  let next = hunk.new_start;
  return lines.map((text) => {
    if (text.startsWith("-")) return { kind: "remove", text, line: null };
    if (text.startsWith("\\")) return { kind: "context", text, line: null };
    return { kind: text.startsWith("+") ? "add" : "context", text, line: next++ };
  });
}

/** An agent at a permission prompt. */
export type PermissionWait = Extract<Wait, { kind: "Permission" }>;

/** What `agent`'s permission prompt that appeared at `since` is about; `null` once it
 * waits at another prompt, or at none. */
export function permissionWait(agent: AgentNow | undefined, since: number): PermissionWait | null {
  const now = agent?.activity;
  return now?.kind === "AwaitingHuman" && now.since_ms === since && now.wait.kind === "Permission" ? now.wait : null;
}

/** Why this prompt can't be allowed from argus; `null` when it can. */
export function permissionNote(w: PermissionWait): string | null {
  if (w.can_allow) return null;
  if (w.prompts > 1) {
    return `${String(w.prompts)} prompts are waiting. argus can't tell which one is on the agent's screen, so none of them can be allowed here.`;
  }
  if (w.tool === null) return "The agent did not say what it wants to do, so it can't be allowed here.";
  return `argus does not know a safe way to allow ${w.tool} yet.`;
}

/** What became of an answer to a permission prompt. A prompt takes one answer, so a second
 * one (another tap, another device, a retry) is acknowledged but not typed. */
export function answeredText(ack: Ack): string {
  return ack.duplicate
    ? "This prompt was already answered, so nothing more was typed. If the agent still waits after a while, cancel the run."
    : "Your answer was sent to the agent. If it still waits after a while, cancel the run.";
}

/** A stored record laid out to be read: all of its JSON, indented. Other text is as stored. */
export function readable(text: string): string {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

const API_ERRORS = new Set<string>(["UnknownOp", "Forbidden", "BadInput", "NotFound", "Rejected", "StaleHead", "Internal"] satisfies ApiError["kind"][]);

function isApiError(e: unknown): e is ApiError {
  return typeof e === "object" && e !== null && "kind" in e && typeof e.kind === "string" && API_ERRORS.has(e.kind);
}

/** Every failure a transport can report, as an `ApiError`. */
export function toApiError(e: unknown): ApiError {
  if (isApiError(e)) return e;
  return { kind: "Internal", what: e instanceof Error ? e.message : String(e) };
}

export function errorText(e: ApiError): string {
  switch (e.kind) {
    case "UnknownOp":
      return `This host does not know ${e.op}. The app and the host may be different versions.`;
    case "Forbidden":
      return `Not allowed: ${e.op}`;
    case "BadInput":
      return `${e.path}: ${e.what}`;
    case "NotFound":
      return `Not found: ${e.what}`;
    case "StaleHead":
      return "The code changed while you were reviewing. Nothing was recorded. Review the new snapshot, then decide again.";
    case "Rejected":
    case "Internal":
      return e.what;
  }
}
