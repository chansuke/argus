// React hooks shared by react-dom (desktop) and react-native (phone): no DOM APIs here.
import { useCallback, useEffect, useRef, useState } from "react";
import type { ApiError, Attention, ConversationEntry, ConversationPage, ReviewScreen } from "./gen/api";
import { joinPages } from "./conversation";
import type { Client } from "./index";
import { toApiError } from "./labels";
import { RequestIds } from "./request-ids";

/** A value from the host. A screen can only reach `value` once it has arrived. */
export type Live<O> = { kind: "loading" } | { kind: "ready"; value: O } | { kind: "failed"; error: ApiError };

const LOADING = { kind: "loading" } as const;

/**
 * Latest value of a subscription op, e.g. useSubscription(api.job, { job }). The value is
 * kept with the op and input it answers, so after a change of job the old job's value is
 * never shown (or decided on) as the new one's.
 */
export function useSubscription<I, O>(
  op: (input: I, onValue: (v: O) => void, onError?: (e: unknown) => void) => () => void,
  input: I,
): Live<O> {
  const key = JSON.stringify(input);
  const [state, setState] = useState<{ op: unknown; key: string; live: Live<O> }>();
  useEffect(() => {
    let open = true;
    const set = (live: Live<O>) => {
      if (open) setState({ op, key, live });
    };
    const close = op(
      JSON.parse(key) as I,
      (value) => {
        set({ kind: "ready", value });
      },
      (e) => {
        set({ kind: "failed", error: toApiError(e) });
      },
    );
    return () => {
      open = false;
      close();
    };
  }, [op, key]);
  return state !== undefined && state.op === op && state.key === key ? state.live : LOADING;
}

export interface PinnedReview {
  live: Live<ReviewScreen>;
  /** A newer snapshot arrived. It is not shown until `showNewer`. */
  newer: boolean;
  showNewer: () => void;
}

/**
 * The review screen of one snapshot. It keeps updating (findings, checks, threads), but a
 * new snapshot never replaces the one being read: the human would give a verdict on code
 * they have not seen.
 */
export function useReview(api: Pick<Client, "review">, job: string): PinnedReview {
  const latest = useSubscription(api.review, { job });
  const [pinned, setPinned] = useState<{ job: string; screen: ReviewScreen }>();
  const shown = pinned?.job === job ? pinned.screen : undefined;
  const incoming = latest.kind === "ready" ? latest.value : undefined;
  const sameHead = shown?.head == null || shown.head.tree === incoming?.head?.tree;
  if (incoming !== undefined && incoming !== shown && (shown === undefined || sameHead)) {
    setPinned({ job, screen: incoming });
  }
  const showNewer = useCallback(() => {
    if (incoming !== undefined) setPinned({ job, screen: incoming });
  }, [job, incoming]);
  if (incoming === undefined || shown === undefined || sameHead) return { live: latest, newer: false, showNewer };
  return { live: { kind: "ready", value: shown }, newer: true, showNewer };
}

/** One answer of a query op, asked again when the input changes or `reload` is called.
 * `null` asks nothing. Like `useSubscription`, it never shows another input's answer. */
export function useQuery<I, O>(op: (input: I) => Promise<O>, input: I | null): { live: Live<O>; reload: () => void } {
  const key = JSON.stringify(input);
  const [turn, setTurn] = useState(0);
  const [state, setState] = useState<{ op: unknown; key: string; live: Live<O> }>();
  useEffect(() => {
    const parsed = JSON.parse(key) as I | null;
    if (parsed === null) return;
    let open = true;
    const set = (live: Live<O>) => {
      if (open) setState({ op, key, live });
    };
    op(parsed).then(
      (value) => {
        set({ kind: "ready", value });
      },
      (e: unknown) => {
        set({ kind: "failed", error: toApiError(e) });
      },
    );
    return () => {
      open = false;
    };
  }, [op, key, turn]);
  const reload = useCallback(() => {
    setTurn((t) => t + 1);
  }, []);
  return { live: state !== undefined && state.op === op && state.key === key ? state.live : LOADING, reload };
}

export interface ConversationView {
  /** The newest page, live. */
  live: Live<ConversationPage>;
  /** Everything loaded, oldest first. */
  entries: ConversationEntry[];
  /** There is more before the first entry. */
  earlier: boolean;
  /** More than a page came while older pages were read, so some entries between the
   * older pages and the newest one are not loaded. */
  gap: boolean;
  loadEarlier: () => void;
  /** Drops the older pages: back to the newest one alone. */
  newestOnly: () => void;
  loadingEarlier: boolean;
  error: ApiError | null;
}

/**
 * A job's conversation: the newest `size` entries live, and older pages on request. Older
 * pages are read once (they are history; the newest page carries what still changes).
 */
export function useConversation(api: Pick<Client, "conversation">, job: string, size = 60): ConversationView {
  const live = useSubscription(api.conversation, { job, before: null, limit: size });
  const [older, setOlder] = useState<{ job: string; entries: ConversationEntry[]; earlier: boolean; anchor: string }>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const newest = live.kind === "ready" ? live.value : undefined;
  const mine = older?.job === job ? older : undefined;
  const first = mine?.entries[0] ?? newest?.entries[0];
  const loadEarlier = useCallback(() => {
    if (first === undefined || loading) return;
    setLoading(true);
    setError(null);
    // The first value may come before `api.conversation` returns.
    const sub: { done: boolean; close?: () => void } = { done: false };
    const finish = () => {
      sub.done = true;
      setLoading(false);
      sub.close?.();
    };
    const close = api.conversation(
      { job, before: first.cursor, limit: 100 },
      (page) => {
        if (sub.done) return;
        setOlder((o) => {
          const kept = o?.job === job ? o : undefined;
          return { job, entries: [...page.entries, ...(kept?.entries ?? [])], earlier: page.earlier, anchor: kept?.anchor ?? first.fact };
        });
        finish();
      },
      (e) => {
        if (sub.done) return;
        setError(toApiError(e));
        finish();
      },
    );
    if (sub.done) close();
    else sub.close = close;
  }, [api, job, first, loading]);
  const newestOnly = useCallback(() => {
    setOlder(undefined);
  }, []);
  const entries = joinPages(mine?.entries ?? [], newest?.entries ?? []);
  const gap = mine !== undefined && newest !== undefined && newest.earlier && !newest.entries.some((e) => e.fact === mine.anchor);
  return {
    live,
    entries,
    earlier: mine !== undefined ? mine.earlier : (newest?.earlier ?? false),
    gap,
    loadEarlier,
    newestOnly,
    loadingEarlier: loading,
    error,
  };
}

export type PermissionAsk = Extract<Attention, { kind: "AwaitingPermission" }>;

export interface Command {
  /**
   * Sends one command, unless one is still being sent. `what` is everything it says: a
   * retry after a failure reuses the request id of the same `what`, so a command that did
   * arrive is not done twice. Resolves to `undefined` on failure (see `error`).
   */
  run: <O>(what: unknown, send: (requestId: string) => Promise<O>) => Promise<O | undefined>;
  busy: boolean;
  error: ApiError | null;
}

export function useCommand(): Command {
  const ids = useRef(new RequestIds());
  const sending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const run = useCallback(async <O>(what: unknown, send: (requestId: string) => Promise<O>) => {
    if (sending.current) return undefined;
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      const out = await send(ids.current.of(what));
      ids.current.done(what);
      return out;
    } catch (e) {
      setError(toApiError(e));
      return undefined;
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }, []);
  return { run, busy, error };
}

/** The time, updated every `everyMs`, for ages such as `6m`. */
export function useNow(everyMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Date.now());
    }, everyMs);
    return () => {
      clearInterval(timer);
    };
  }, [everyMs]);
  return now;
}
