import { describe, expect, it } from "vitest";
import {
  activityText,
  age,
  errorText,
  gateLabel,
  hunkLines,
  laneRows,
  modelName,
  openItems,
  permissionNote,
  permissionWait,
  parseModel,
  percent,
  provenanceLink,
  readable,
  RequestIds,
  requestId,
  threadLabel,
  toApiError,
  verdictLabel,
  type AgentNow,
  type Headline,
  type Lane,
  type PermissionWait,
  type ThreadView,
  type TimelineItem,
} from "../src/index";

const item = (fact: string, lane: Lane, at_ms: number, rest: Partial<TimelineItem> = {}): TimelineItem => ({
  fact,
  lane,
  kind: "ToolCall",
  title: fact,
  at_ms,
  end_ms: null,
  ok: null,
  ...rest,
});

describe("labels", () => {
  it("writes ages in their largest unit", () => {
    const at = (s: number) => age(0, s * 1000);
    expect([at(-5), at(59), at(60), at(3599), at(3600), at(86_399), at(86_400)]).toEqual(["0s", "59s", "1m", "59m", "1h", "23h", "1d"]);
  });

  it("never rounds an unfinished plan up to 100%", () => {
    expect([percent(0), percent(0.619), percent(0.999), percent(1)]).toEqual(["0%", "61%", "99%", "100%"]);
  });

  it("reads back the model names it writes, and nothing else", () => {
    for (const name of ["claude:opus", "codex:gpt-5:high"]) {
      const pick = parseModel(name);
      expect(pick && modelName(pick)).toBe(name);
    }
    for (const bad of ["", "opus", "claude:", "gemini:pro", "toString:x", "claude:opus:huge", "claude:opus:high:x"]) {
      expect(parseModel(bad), bad).toBeNull();
    }
  });

  it("does not show a failed gate with nothing open as fine", () => {
    expect(gateLabel({ kind: "Red", open: 0 })).toEqual({ text: "failed", tone: "bad" });
    expect(gateLabel({ kind: "Red", open: 2 })).toEqual({ text: "2 open", tone: "bad" });
  });

  it("shows a hole in a proof and a tool error as bad, not as passes", () => {
    expect(verdictLabel({ kind: "Holes", sorries: 1 })).toMatchObject({ tone: "bad", detail: "1 use of sorry. This is not a proof yet." });
    expect(verdictLabel({ kind: "ToolError", summary: "no java" }).tone).toBe("bad");
    expect(verdictLabel(null).text).toBe("Running");
  });

  it("links a hunk to its record only when there is one", () => {
    expect(provenanceLink({ kind: "Unexplained" })).toBeNull();
    expect(provenanceLink({ kind: "Direct", facts: ["f"], coverage_permille: 999 })).toEqual({ text: "Edit in the transcript (99% of lines)", fact: "f" });
    expect(provenanceLink({ kind: "ViaShell", facts: ["s"] })).toEqual({ text: "Possibly written by a shell command", fact: "s" });
  });

  it("labels a thread by what is left to do on it", () => {
    const thread: ThreadView = {
      id: "t",
      at: null,
      outdated: false,
      resolved: false,
      unaddressed: true,
      from_finding: null,
      comments: [{ id: "c", at_ms: 0, body: "b", draft: true }],
    };
    expect(threadLabel(thread).text).toBe("Sent, not addressed");
    expect(threadLabel({ ...thread, unaddressed: false }).text).toBe("Draft");
    expect(threadLabel({ ...thread, resolved: true }).text).toBe("Resolved");
  });

  it("lists everything an approval would leave open", () => {
    const clean: Headline = {
      round: 1,
      files: 1,
      added: 1,
      removed: 0,
      checks: { kind: "Green" },
      ai: [],
      pending_reviews: 0,
      unaddressed: 0,
      unexplained: 0,
      withheld: [],
    };
    expect(openItems(clean)).toEqual([]);
    const model = { agent: "Claude", model: "opus", effort: null } as const;
    expect(
      openItems({
        ...clean,
        checks: { kind: "Stale" },
        ai: [{ model, high: 1, medium: 4, low: 0, nit: 0, unstructured: true }],
        pending_reviews: 2,
        unaddressed: 1,
        unexplained: 2,
      }),
    ).toEqual([
      "Checks: out of date",
      "1 comment not addressed",
      "2 unexplained hunks",
      "claude:opus: 1 high finding",
      "claude:opus: an answer only you can judge",
      "2 reviews still running",
    ]);
  });

  it("numbers a hunk's lines as the new file has them", () => {
    const text = "@@ -9,3 +10,3 @@ fn f\n a\n-b\n+\n \n+c\n\\ No newline at end of file\n";
    expect(hunkLines({ text, new_start: 10 })).toEqual([
      { kind: "context", text: " a", line: 10 },
      { kind: "remove", text: "-b", line: null },
      { kind: "add", text: "+", line: 11 },
      { kind: "context", text: " ", line: 12 },
      { kind: "add", text: "+c", line: 13 },
      { kind: "context", text: "\\ No newline at end of file", line: null },
    ]);
  });

  it("says why a prompt can't be allowed, and only then", () => {
    const one: PermissionWait = { kind: "Permission", tool: "Bash", input: "{}", prompts: 1, can_allow: true };
    expect(permissionNote(one)).toBeNull();
    expect(permissionNote({ ...one, tool: "Edit", can_allow: false })).toContain("Edit");
    expect(permissionNote({ ...one, tool: null, input: null, can_allow: false })).toContain("did not say");
    expect(permissionNote({ ...one, tool: null, input: null, prompts: 2, can_allow: false })).toContain("2 prompts");
  });

  it("takes a prompt's details only from the same prompt", () => {
    const wait: PermissionWait = { kind: "Permission", tool: "Bash", input: "{}", prompts: 1, can_allow: true };
    const agent: AgentNow = { run: "r", agent: "Claude", model: null, activity: { kind: "AwaitingHuman", since_ms: 7, wait }, calls_since_plan_change: 0 };
    expect(permissionWait(agent, 7)).toEqual(wait);
    expect(permissionWait(agent, 6)).toBeNull();
    expect(permissionWait(undefined, 7)).toBeNull();
    const activity = { kind: "AwaitingHuman", since_ms: 7, wait: { kind: "Interrupted" } } as const;
    expect(permissionWait({ ...agent, activity }, 7)).toBeNull();
    expect(activityText(activity, 7)).toContain("waiting for you");
  });

  it("lays out a whole record and leaves other text alone", () => {
    expect(readable('{"input":{"command":"git push --force"}}\n')).toBe('{\n  "input": {\n    "command": "git push --force"\n  }\n}');
    expect(readable("not json {")).toBe("not json {");
  });

  it("keeps the host's errors and wraps any other", () => {
    expect(toApiError({ kind: "StaleHead", head: null })).toEqual({ kind: "StaleHead", head: null });
    expect(toApiError(new Error("socket"))).toEqual({ kind: "Internal", what: "socket" });
    expect(toApiError({ kind: "Other" }).kind).toBe("Internal");
    expect(errorText({ kind: "StaleHead", head: null })).toContain("Nothing was recorded");
  });
});

describe("laneRows", () => {
  it("gives each agent a row, clips to the window, and puts the human and host last", () => {
    const rows = laneRows(
      [
        item("host", { kind: "Host" }, 150),
        item("human", { kind: "Human" }, 150),
        item("run1", { kind: "Run", run: "1" }, 110, { end_ms: 120 }),
        item("run2", { kind: "Run", run: "2" }, 130),
        item("early", { kind: "Agent", run: "a" }, 50, { end_ms: 150 }),
        item("over", { kind: "Agent", run: "b" }, 175, { end_ms: 900 }),
      ],
      100,
      200,
    );
    expect(rows.map((r) => r.key)).toEqual(["Agent:a", "Agent:b", "Run", "Human", "Host"]);
    expect(rows.map((r) => r.spans.map((s) => [s.start, s.width]))).toEqual([[[0, 0.5]], [[0.75, 0.25]], [[0.1, expect.closeTo(0.1)], [0.3, 0]], [[0.5, 0]], [[0.5, 0]]]);
  });
});

describe("RequestIds", () => {
  it("reuses an id until the command is done", () => {
    let n = 0;
    const ids = new RequestIds(() => `id-${String(++n)}`);
    expect([ids.of({ a: 1 }), ids.of({ a: 1 }), ids.of({ a: 2 })]).toEqual(["id-1", "id-1", "id-2"]);
    ids.done({ a: 1 });
    expect([ids.of({ a: 1 }), ids.of({ a: 2 })]).toEqual(["id-3", "id-2"]);
  });

  it("mints different ids", () => {
    expect(new Set(Array.from({ length: 1000 }, requestId)).size).toBe(1000);
  });
});
