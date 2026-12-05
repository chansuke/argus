// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  callState,
  callSummary,
  clipNote,
  entryLine,
  joinPages,
  keysText,
  saidLabel,
  span,
  type ConversationEntry,
  type ConversationPage,
  type ConversationQuery,
  type Said,
} from "../src/index";
import { useConversation } from "../src/react";

afterEach(cleanup);

const clip = (text: string, more = 0) => ({ text, more });
const entry = (n: number, said: Said = { kind: "Reply", text: clip(`r${String(n)}`), model: null }): ConversationEntry => ({
  fact: `f${String(n)}`,
  cursor: `${String(n)}/f${String(n)}`,
  run: "r",
  at_ms: n,
  sidechain: false,
  said,
});

describe("conversation words", () => {
  it("names every key sent to a terminal and drops no byte", () => {
    expect(keysText("try again\r")).toBe("try again ⏎");
    expect(keysText("\x1b[B\r")).toBe("↓ ⏎");
    expect(keysText("\x1b")).toBe("Esc");
    expect(keysText("1")).toBe("1");
    expect(keysText("a\x03b")).toBe("a ^C b");
  });

  it("says how much of a long text is in the raw log", () => {
    expect(clipNote(clip("x"))).toBeNull();
    expect(clipNote(clip("x", 1))).toBe("1 more character is in the raw log.");
    expect(clipNote(clip("x", 12345))).toBe("12,345 more characters are in the raw log.");
  });

  it("shows a running call as running and a failed one as failed", () => {
    expect(callState(1000, null, 13_500)).toEqual({ text: "running · 12s", tone: "busy" });
    const out = (ok: boolean) => ({ fact: "f", at_ms: 1400, ok, output: clip("") });
    expect(callState(1000, out(true), 0)).toEqual({ text: "done · 0.4s", tone: "good" });
    expect(callState(1000, out(false), 0).tone).toBe("bad");
    expect(saidLabel({ kind: "ToolCall", call: "t", name: "Bash", input: clip("{}"), result: out(false) }).tone).toBe("bad");
    expect(span(185_000)).toBe("3m 05s");
    expect(span(7_800_000)).toBe("2h 10m");
  });

  it("leads with the command or file a call is about", () => {
    expect(callSummary('{"command":"git  push\\n--force","description":"push"}')).toBe("git push --force");
    expect(callSummary('{"file_path":"/w/src/a.rs","old_string":"x"}')).toBe("/w/src/a.rs");
    expect(callSummary('{"cmd":["git","status"]}')).toBe("git status");
    expect(callSummary('{"n":1}')).toBe('{"n":1}');
    expect(callSummary("not json")).toBe("not json");
  });

  it("writes one line for each kind of entry", () => {
    expect(entryLine({ kind: "Reply", text: clip("\n\nfirst\nsecond"), model: null })).toBe("first");
    expect(entryLine({ kind: "Permission", tool: null, input: null })).toBe("Asked for permission without saying for what");
    expect(entryLine({ kind: "Permission", tool: "Bash", input: clip('{"command":"ls"}') })).toBe("Asked to use Bash: ls");
    expect(entryLine({ kind: "Typed", by: "Host", text: "\x1b[B" })).toBe("↓");
    expect(saidLabel({ kind: "Typed", by: "Host", text: "" }).text).toBe("argus pressed");
  });

  it("shows a record on both pages once, as the newest page has it", () => {
    const done: Said = { kind: "ToolCall", call: "t", name: "Bash", input: clip("{}"), result: { fact: "x", at_ms: 3, ok: true, output: clip("") } };
    const running: Said = { ...done, result: null };
    const joined = joinPages([entry(1), entry(2, running)], [entry(2, done), entry(3)]);
    expect(joined.map((e) => e.fact)).toEqual(["f1", "f2", "f3"]);
    expect(joined[1]?.said).toEqual(done);
  });
});

describe("useConversation", () => {
  function host() {
    const subs: { input: ConversationQuery; value: (p: ConversationPage) => void; closed: boolean }[] = [];
    const api = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
        const sub = { input, value, closed: false };
        subs.push(sub);
        return () => {
          sub.closed = true;
        };
      },
    };
    return { api, subs };
  }
  const page = (ns: number[], earlier: boolean): ConversationPage => ({ entries: ns.map((n) => entry(n)), earlier, total: 99 });

  it("reads older pages once, before the first entry it has, and keeps the newest live", () => {
    const { api, subs } = host();
    const { result } = renderHook(() => useConversation(api, "j", 2));
    expect(subs[0]?.input).toEqual({ job: "j", before: null, limit: 2 });
    act(() => subs[0]?.value(page([5, 6], true)));
    expect(result.current.entries.map((e) => e.at_ms)).toEqual([5, 6]);
    expect(result.current.earlier).toBe(true);

    act(() => {
      result.current.loadEarlier();
    });
    expect(subs[1]?.input).toEqual({ job: "j", before: "5/f5", limit: 100 });
    act(() => subs[1]?.value(page([3, 4], true)));
    expect(subs[1]?.closed).toBe(true);
    expect(result.current.entries.map((e) => e.at_ms)).toEqual([3, 4, 5, 6]);

    act(() => {
      result.current.loadEarlier();
    });
    expect(subs[2]?.input.before).toBe("3/f3");
    act(() => subs[2]?.value(page([1, 2], false)));
    expect(result.current.entries.map((e) => e.at_ms)).toEqual([1, 2, 3, 4, 5, 6]);
    expect(result.current.earlier).toBe(false);
    expect(result.current.gap).toBe(false);

    // The newest page moved past what the older pages reach: entries in between are missing.
    act(() => subs[0]?.value(page([8, 9], true)));
    expect(result.current.gap).toBe(true);
    act(() => {
      result.current.newestOnly();
    });
    expect(result.current.entries.map((e) => e.at_ms)).toEqual([8, 9]);
    expect(result.current.gap).toBe(false);
  });
});
