// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  callState,
  callSummary,
  clipNote,
  entryLine,
  keysText,
  saidLabel,
  span,
  UNSAID_THOUGHT,
  type CallState,
  type ConversationEntry,
  type ConversationPage,
  type ConversationQuery,
  type Said,
} from "../src/index";
import { useConversation } from "../src/react";

afterEach(cleanup);

const clip = (text: string, more = 0) => ({ text, more });
const reply = (text: string): Said => ({ kind: "Reply", text: clip(text), model: null });
const entry = (n: number, said: Said = reply(`r${String(n)}`)): ConversationEntry => ({
  fact: `f${String(n)}`,
  // Zero-padded, so cursors sort as the host's do.
  cursor: `${String(n).padStart(4, "0")}/f${String(n)}`,
  run: "r",
  at_ms: n,
  sidechain: false,
  said,
});
const done = (ok: boolean): CallState => ({ kind: "Done", output: { fact: "x", at_ms: 1400, ok, output: clip("") } });

describe("conversation words", () => {
  it("names every key sent to a terminal and drops nothing", () => {
    expect(keysText("try again\r")).toBe("try again ⏎");
    expect(keysText("\x1b[B\r")).toBe("↓ ⏎");
    expect(keysText("\x1b")).toBe("Esc");
    expect(keysText("1")).toBe("1");
    expect(keysText("a\x03b")).toBe("a ^C b");
    expect(entryLine({ kind: "Typed", by: "Human", text: clip("a�"), utf8: false })).toBe("a� (some bytes were not text; the raw log has them)");
  });

  it("says how much of a long text is in the raw log", () => {
    expect(clipNote(clip("x"))).toBeNull();
    expect(clipNote(clip("x", 1))).toBe("1 more character is in the raw log.");
    expect(clipNote(clip("x", 12345))).toBe("12,345 more characters are in the raw log.");
  });

  it("says how a call ended, and never calls one running that is not", () => {
    expect(callState(1000, { kind: "Running" }, 13_500)).toEqual({ text: "running · 12s", tone: "busy" });
    expect(callState(1000, done(true), 0)).toEqual({ text: "done · 0.4s", tone: "good" });
    expect(callState(1000, done(false), 0).tone).toBe("bad");
    expect(callState(1000, { kind: "NoResult", at_ms: 9000 }, 99_999)).toEqual({ text: "no result · its run ended", tone: "note" });
    expect(callState(1000, { kind: "Unreadable", fact: "x", what: "pruned" }, 0)).toEqual({ text: "result unreadable", tone: "bad" });
    expect(saidLabel({ kind: "ToolCall", call: "t", name: "Bash", input: clip("{}"), state: done(false) }).tone).toBe("bad");
    expect(span(185_000)).toBe("3m 05s");
    expect(span(7_800_000)).toBe("2h 10m");
  });

  it("leads with the command or file a call is about, exactly as written", () => {
    expect(callSummary(`{"command":"printf '%s' 'a  b'"}`)).toBe("printf '%s' 'a  b'");
    expect(callSummary('{"command":"git push\\n--force","description":"push"}')).toBe("git push …");
    expect(callSummary('{"file_path":"/w/src/a.rs","old_string":"x"}')).toBe("/w/src/a.rs");
    expect(callSummary('{"cmd":["git","commit","-m","a b"]}')).toBe('["git","commit","-m","a b"]');
    expect(callSummary('{"n":1}')).toBe('{"n":1}');
    expect(callSummary("not json")).toBe("not json");
  });

  it("writes one line for each kind of entry", () => {
    expect(entryLine(reply("\n\nfirst\nsecond"))).toBe("first");
    expect(entryLine({ kind: "Permission", tool: null, input: null })).toBe("Asked for permission without saying for what");
    expect(entryLine({ kind: "Permission", tool: "Bash", input: clip('{"command":"ls"}') })).toBe("Asked to use Bash: ls");
    expect(entryLine({ kind: "Interrupted" })).toBe("Interrupted in the middle of its turn");
    // Claude Code 2.1.329 records a thinking block with its signature and an empty text.
    expect(entryLine({ kind: "Thinking", text: clip("") })).toBe(UNSAID_THOUGHT);
    expect(entryLine({ kind: "Thinking", text: clip(" \n") })).toBe(UNSAID_THOUGHT);
    expect(entryLine({ kind: "Thinking", text: clip("plan") })).toBe("plan");
    expect(entryLine({ kind: "Typed", by: "Host", text: clip("\x1b[B"), utf8: true })).toBe("↓");
    expect(saidLabel({ kind: "Typed", by: "Host", text: clip(""), utf8: true }).text).toBe("argus pressed");
  });
});

/** A host that pages a list of entries as the real one does, and pushes every open
 * subscription again when the list changes. */
function host(initial: ConversationEntry[]) {
  let list = initial;
  const open = new Set<{ input: ConversationQuery; value: (p: ConversationPage) => void }>();
  const page = (q: ConversationQuery): ConversationPage => {
    const inside = list.filter((e) => (q.from === null || e.cursor >= q.from) && (q.before === null || e.cursor < q.before));
    const picked = q.from === null ? inside.slice(-q.limit) : inside.slice(0, q.limit);
    const first = picked[0];
    return {
      entries: picked,
      earlier: first === undefined ? false : list.some((e) => e.cursor < first.cursor),
      later: q.from !== null && inside.length > q.limit,
      total: list.length,
    };
  };
  const api = {
    conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
      const sub = { input, value };
      open.add(sub);
      value(page(input));
      return () => {
        open.delete(sub);
      };
    },
  };
  const set = (next: ConversationEntry[]) => {
    list = next;
    act(() => {
      for (const s of open) s.value(page(s.input));
    });
  };
  return { api, open, set, list: () => list };
}

const ns = (entries: ConversationEntry[]) => entries.map((e) => e.at_ms);
const range = (a: number, b: number) => Array.from({ length: b - a + 1 }, (_, i) => entry(a + i));

describe("useConversation", () => {
  it("reads older parts and keeps everything from them to the newest live, with nothing left out", () => {
    const h = host(range(1, 6));
    const { result } = renderHook(() => useConversation(h.api, "j", 2));
    expect(ns(result.current.entries)).toEqual([5, 6]);
    expect(result.current.earlier).toBe(true);

    act(() => {
      result.current.loadEarlier();
    });
    expect(ns(result.current.entries)).toEqual([1, 2, 3, 4, 5, 6]);
    expect(result.current.earlier).toBe(false);
    expect(result.current.loadingEarlier).toBe(false);

    // One new entry: the newest part grows instead of letting entry 5 fall out.
    h.set(range(1, 7));
    expect(ns(result.current.entries)).toEqual([1, 2, 3, 4, 5, 6, 7]);
    expect(result.current.gap || result.current.newerHidden).toBe(false);
  });

  it("updates a call in an older part when its result comes late", () => {
    const call = (state: CallState): Said => ({ kind: "ToolCall", call: "t", name: "Bash", input: clip("{}"), state });
    const h = host([entry(1, call({ kind: "Running" })), ...range(2, 4)]);
    const { result } = renderHook(() => useConversation(h.api, "j", 2));
    act(() => {
      result.current.loadEarlier();
    });
    expect(result.current.entries[0]?.said).toEqual(call({ kind: "Running" }));
    h.set([entry(1, call(done(true))), ...range(2, 4)]);
    expect(result.current.entries[0]?.said).toEqual(call(done(true)));
    // A result shown alone that later moved under its call is gone from the older part.
    h.set([entry(1, call(done(true))), ...range(3, 4)]);
    expect(ns(result.current.entries)).toEqual([1, 3, 4]);
  });

  it("closes a lookup that is still running when the job changes, and starts the new job clean", () => {
    const h = host(range(1, 6));
    // The lookup for job a never answers.
    const slow = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
        if (input.before === null || input.job !== "a") return h.api.conversation(input, value);
        const sub = { input, value };
        h.open.add(sub);
        return () => {
          h.open.delete(sub);
        };
      },
    };
    const { result, rerender } = renderHook(({ job }) => useConversation(slow, job, 2), { initialProps: { job: "a" } });
    act(() => {
      result.current.loadEarlier();
    });
    expect(result.current.loadingEarlier).toBe(true);
    rerender({ job: "b" });
    expect(result.current.loadingEarlier).toBe(false);
    expect(result.current.error).toBeNull();
    expect([...h.open].some((s) => s.input.job === "a")).toBe(false);
  });

  it("says so when more came than a part holds, and starts over on request", () => {
    const h = host(range(1, 4));
    const { result } = renderHook(() => useConversation(h.api, "j", 2));
    act(() => {
      result.current.loadEarlier();
    });
    h.set(range(1, 300));
    expect(result.current.newerHidden).toBe(true);
    act(() => {
      result.current.newestOnly();
    });
    expect(ns(result.current.entries)).toEqual([299, 300]);
    expect(result.current.newerHidden).toBe(false);
  });

  it("forgets a job's history when the job changes, so going back starts clean", () => {
    const h = host(range(1, 6));
    const hold = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
        if (input.before === null) return h.api.conversation(input, value);
        const sub = { input, value };
        h.open.add(sub);
        return () => {
          h.open.delete(sub);
        };
      },
    };
    const { result, rerender } = renderHook(({ job }) => useConversation(hold, job, 2), { initialProps: { job: "a" } });
    act(() => {
      result.current.loadEarlier();
    });
    rerender({ job: "b" });
    rerender({ job: "a" });
    expect(result.current.loadingEarlier).toBe(false);
    expect([...h.open].filter((s) => s.input.before !== null)).toHaveLength(0);
  });

  it("opens each older part once, and does not reopen the ones it has when another comes", () => {
    const h = host(range(1, 400));
    let opened = 0;
    const counting = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
        if (input.from !== null && input.before !== null) opened += 1;
        return h.api.conversation(input, value);
      },
    };
    const { result } = renderHook(() => useConversation(counting, "j", 2));
    act(() => {
      result.current.loadEarlier();
    });
    act(() => {
      result.current.loadEarlier();
    });
    expect(ns(result.current.entries)).toHaveLength(202);
    expect(opened).toBe(2);
  });

  it("shows no part of the newest page that would leave a hole next to the older parts", () => {
    const h = host(range(1, 6));
    let answerLookup: (() => void) | undefined;
    const late = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void) => {
        if (input.from === null && input.before !== null) {
          answerLookup = () => {
            h.api.conversation(input, value)();
          };
          return () => {};
        }
        // The newest part from the anchor has not answered yet.
        if (input.from !== null && input.before === null) return () => {};
        return h.api.conversation(input, value);
      },
    };
    const { result } = renderHook(() => useConversation(late, "j", 2));
    act(() => {
      result.current.loadEarlier();
    });
    // Meanwhile the newest page moves on past where the older part will end.
    h.set(range(1, 8));
    act(() => {
      answerLookup?.();
    });
    const shown = ns(result.current.entries);
    expect(shown.includes(7) && !shown.includes(5)).toBe(false);
  });

  it("calls a part that failed a gap, so the reader can start over", () => {
    const h = host(range(1, 6));
    const failing = {
      conversation: (input: ConversationQuery, value: (p: ConversationPage) => void, error?: (e: unknown) => void) => {
        if (input.from !== null && input.before !== null) {
          error?.({ kind: "Internal", what: "boom" });
          return () => {};
        }
        return h.api.conversation(input, value);
      },
    };
    const { result } = renderHook(() => useConversation(failing, "j", 2));
    act(() => {
      result.current.loadEarlier();
    });
    expect(result.current.error).toEqual({ kind: "Internal", what: "boom" });
    expect(result.current.gap).toBe(true);
  });
});

