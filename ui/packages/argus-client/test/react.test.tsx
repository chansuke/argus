// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ReviewScreen } from "../src/index";
import { useCommand, useQuery, useReview, useSubscription } from "../src/react";

afterEach(cleanup);

describe("useSubscription", () => {
  it("never shows one job's value as another's", () => {
    const open = new Map<string, { value: (v: string) => void; error: (e: unknown) => void }>();
    const op = (input: { job: string }, value: (v: string) => void, error: (e: unknown) => void = () => {}) => {
      open.set(input.job, { value, error });
      return () => {};
    };
    const { result, rerender } = renderHook(({ job }) => useSubscription(op, { job }), { initialProps: { job: "a" } });
    expect(result.current).toEqual({ kind: "loading" });
    act(() => open.get("a")?.value("A"));
    expect(result.current).toEqual({ kind: "ready", value: "A" });

    rerender({ job: "b" });
    expect(result.current).toEqual({ kind: "loading" });
    act(() => open.get("a")?.value("late"));
    expect(result.current).toEqual({ kind: "loading" });
    act(() => open.get("b")?.error({ kind: "NotFound", what: "job b" }));
    expect(result.current).toEqual({ kind: "failed", error: { kind: "NotFound", what: "job b" } });
  });
});

describe("useReview", () => {
  it("keeps the snapshot being read until the human asks for the newer one", () => {
    let push: (v: ReviewScreen) => void = () => {};
    const api = {
      review: (_: unknown, value: (v: ReviewScreen) => void) => {
        push = value;
        return () => {};
      },
    };
    const screen = (tree: string | null, drafts: number): ReviewScreen => ({
      job: "j",
      state: { kind: "AwaitingDecision" },
      base: "b",
      head: tree === null ? null : { tree, seq: 1 },
      headline: null,
      agenda: [],
      unattached: [],
      threads: [],
      reviews: [],
      checks: [],
      window: [],
      drafts,
      can_merge: false,
    });
    const { result } = renderHook(() => useReview(api, "j"));
    const shown = () => {
      const { live, newer } = result.current;
      return live.kind === "ready" ? [live.value.head?.tree, live.value.drafts, newer] : live.kind;
    };
    expect(shown()).toBe("loading");
    act(() => {
      push(screen(null, 0));
    });
    act(() => {
      push(screen("one", 0));
    });
    expect(shown()).toEqual(["one", 0, false]);
    act(() => {
      push(screen("one", 1));
    });
    expect(shown()).toEqual(["one", 1, false]);
    act(() => {
      push(screen("two", 2));
    });
    expect(shown()).toEqual(["one", 1, true]);
    act(() => {
      push(screen("three", 3));
    });
    expect(shown()).toEqual(["one", 1, true]);
    act(() => {
      result.current.showNewer();
    });
    expect(shown()).toEqual(["three", 3, false]);
  });
});

describe("useQuery", () => {
  it("drops an answer to an input that is no longer shown", async () => {
    const answer = new Map<string, (v: string) => void>();
    const op = (input: string) => new Promise<string>((resolve) => answer.set(input, resolve));
    const initialProps: { q: string | null } = { q: "a" };
    const { result, rerender } = renderHook(({ q }: { q: string | null }) => useQuery(op, q), { initialProps });
    rerender({ q: "b" });
    await act(async () => {
      answer.get("a")?.("A");
      await Promise.resolve();
    });
    expect(result.current.live).toEqual({ kind: "loading" });
    await act(async () => {
      answer.get("b")?.("B");
      await Promise.resolve();
    });
    expect(result.current.live).toEqual({ kind: "ready", value: "B" });
    rerender({ q: null });
    expect(result.current.live).toEqual({ kind: "loading" });
  });
});

describe("useCommand", () => {
  it("retries with the same id, then mints a new one, and sends one at a time", async () => {
    const { result } = renderHook(() => useCommand());
    const ids: string[] = [];
    let fail = true;
    const send = (id: string) => {
      ids.push(id);
      return fail ? Promise.reject(new Error("lost")) : Promise.resolve("done");
    };
    await act(async () => {
      const first = result.current.run("approve", send);
      await expect(result.current.run("approve", send)).resolves.toBeUndefined();
      await expect(first).resolves.toBeUndefined();
    });
    expect(ids).toHaveLength(1);
    expect(result.current).toMatchObject({ busy: false, error: { kind: "Internal", what: "lost" } });

    fail = false;
    await act(async () => {
      await expect(result.current.run("approve", send)).resolves.toBe("done");
      await result.current.run("approve", send);
    });
    expect(ids[1]).toBe(ids[0]);
    expect(ids[2]).not.toBe(ids[0]);
    expect(result.current.error).toBeNull();
  });
});
