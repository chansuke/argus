// A host the tests script: what each op answers, and every call it got.
import { createClient, type Client, type JobCard, type JobPulse, type Overview, type ReviewScreen, type Transport } from "@argus/client";

export interface FakeHost {
  api: Client;
  calls: { op: string; input: unknown }[];
  /** The inputs of every call of `op`. */
  inputs: (op: string) => unknown[];
  answer: (op: string, reply: (input: unknown) => unknown) => void;
  push: (op: string, value: unknown) => void;
  /** Each open subscription of `op` gets its answer for its own input again. */
  again: (op: string) => void;
}

export function fakeHost(): FakeHost {
  const calls: FakeHost["calls"] = [];
  const answers = new Map<string, (input: unknown) => unknown>();
  const latest = new Map<string, unknown>();
  const open = new Map<string, Set<(v: unknown) => void>>();
  const inputs = new Map<(v: unknown) => void, unknown>();
  const transport: Transport = {
    call(op, input) {
      calls.push({ op, input });
      const reply = answers.get(op);
      return reply === undefined ? new Promise(() => {}) : Promise.resolve().then(() => reply(input));
    },
    subscribe(op, input, onValue) {
      calls.push({ op, input });
      const sinks = open.get(op) ?? new Set();
      open.set(op, sinks.add(onValue));
      inputs.set(onValue, input);
      // An answer set for a subscription depends on its input (a page before a cursor).
      const reply = answers.get(op);
      if (reply !== undefined) onValue(reply(input));
      else if (latest.has(op)) onValue(latest.get(op));
      return () => {
        sinks.delete(onValue);
        inputs.delete(onValue);
      };
    },
    blobUrl: (job, blob) => `fake://${job}/${blob}`,
  };
  return {
    api: createClient(transport),
    calls,
    inputs: (op) => calls.filter((c) => c.op === op).map((c) => c.input),
    answer: (op, reply) => {
      answers.set(op, reply);
    },
    push: (op, value) => {
      latest.set(op, value);
      for (const sink of open.get(op) ?? []) sink(value);
    },
    again: (op) => {
      const reply = answers.get(op);
      if (reply === undefined) return;
      for (const sink of open.get(op) ?? []) sink(reply(inputs.get(sink)));
    },
  };
}

export const ACK = () => ({ duplicate: false });

export function card(over: Partial<JobCard> = {}): JobCard {
  return {
    job: "j1",
    title: "uploader retry",
    group: null,
    state: { kind: "Working" },
    share: 0.5,
    agents: [],
    review: { kind: "NotConfigured" },
    checks: { kind: "NotConfigured" },
    open_leases: 0,
    attention: [],
    updated_ms: 1_000_000,
    ...over,
  };
}

export function pulse(over: Partial<JobCard> = {}, detail: Partial<JobPulse["detail"]> = {}): JobPulse {
  return { cursor: "1", detail: { card: card(over), plan: [], worktree: "/w", base: "abc", head: null, ...detail } };
}

export function overview(over: Partial<Overview> = {}): Overview {
  return { queue: [], jobs: [card()], ...over };
}

export function review(tree: string | null, over: Partial<ReviewScreen> = {}): ReviewScreen {
  return {
    job: "j1",
    state: { kind: "AwaitingDecision" },
    base: "abc",
    head: tree === null ? null : { tree, seq: 4 },
    headline: {
      round: 2,
      files: 1,
      added: 2,
      removed: 1,
      checks: { kind: "Red", open: 1 },
      ai: [],
      pending_reviews: 0,
      unaddressed: 1,
      unexplained: 0,
      withheld: [".env.local"],
    },
    agenda: [
      {
        hunk: { path: "src/lease.rs", old_start: 48, old_len: 2, new_start: 48, new_len: 2, text: "@@ -48,2 +48,2 @@\n let id = start()?;\n-bind(id)?;\n+bind(id);\n" },
        tier: "Blocking",
        signals: [{ kind: "Finding", severity: "High", agreeing_models: 2 }],
        provenance: { kind: "Direct", facts: ["src-1:7.0"], coverage_permille: 1000 },
        findings: [],
        threads: [],
      },
    ],
    unattached: [],
    threads: [],
    reviews: [],
    checks: [],
    window: [],
    drafts: 0,
    can_merge: false,
    ...over,
  };
}
