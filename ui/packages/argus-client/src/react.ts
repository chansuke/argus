// React hooks shared by react-dom (desktop) and react-native (phone): no DOM APIs here.
import { useCallback, useEffect, useRef, useState } from "react";
import type { ApiError, Attention, ConversationEntry, ConversationPage, ConversationQuery, ReviewScreen } from "./gen/api";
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

/** Latest values of one subscription op for several inputs at once, in the order given. A
 * subscription opens when its input appears and closes when it goes; the others stay. */
export function useSubscriptions<I, O>(
  op: (input: I, onValue: (v: O) => void, onError?: (e: unknown) => void) => () => void,
  inputs: readonly I[],
): Live<O>[] {
  const keys = inputs.map((i) => JSON.stringify(i));
  const joined = JSON.stringify(keys);
  const [values, setValues] = useState<{ op: unknown; byKey: ReadonlyMap<string, Live<O>> }>({ op, byKey: new Map() });
  const open = useRef<{ op: unknown; subs: Map<string, () => void> }>({ op, subs: new Map() });
  useEffect(() => {
    const wanted = new Set(JSON.parse(joined) as string[]);
    if (open.current.op !== op) {
      for (const close of open.current.subs.values()) close();
      open.current = { op, subs: new Map() };
    }
    const { subs } = open.current;
    const set = (key: string, live: Live<O> | null) => {
      setValues((v) => {
        const byKey = new Map(v.op === op ? v.byKey : []);
        if (live === null) byKey.delete(key);
        else byKey.set(key, live);
        return { op, byKey };
      });
    };
    for (const [key, close] of subs) {
      if (wanted.has(key)) continue;
      close();
      subs.delete(key);
      set(key, null);
    }
    for (const key of wanted) {
      if (subs.has(key)) continue;
      let live = true;
      const close = op(
        JSON.parse(key) as I,
        (value) => {
          if (live) set(key, { kind: "ready", value });
        },
        (e) => {
          if (live) set(key, { kind: "failed", error: toApiError(e) });
        },
      );
      subs.set(key, () => {
        live = false;
        close();
      });
    }
  }, [op, joined]);
  useEffect(
    () => () => {
      for (const close of open.current.subs.values()) close();
      open.current.subs.clear();
    },
    [],
  );
  const byKey = values.op === op ? values.byKey : new Map<string, Live<O>>();
  return keys.map((k) => byKey.get(k) ?? LOADING);
}

export interface ConversationView {
  /** The newest part, live; shown once it has arrived. */
  live: Live<ConversationPage>;
  /** Everything loaded, oldest first, all of it live. */
  entries: ConversationEntry[];
  /** There is more before the first entry. */
  earlier: boolean;
  /** Entries newer than the last one shown exist: more came than one page holds while
   * older ones were being read. `newestOnly` shows them. */
  newerHidden: boolean;
  /** So many entries came in between that a loaded part no longer fits its page, so some
   * entries inside what is shown are missing. `newestOnly` starts over. */
  gap: boolean;
  loadEarlier: () => void;
  /** Drops the older parts: back to the newest page alone. */
  newestOnly: () => void;
  loadingEarlier: boolean;
  error: ApiError | null;
}

/** The most one part of a conversation holds (the host's page limit). */
const PART = 200;
/** How many older entries one "earlier" reads. */
const EARLIER = 100;

interface Parts {
  job: string;
  /** Where the live newest part starts once older parts were read: it then holds every
   * entry from there on, so nothing between it and them is skipped. */
  anchor: string | null;
  /** Older parts as `[from, before)` cursor ranges, oldest first. Each is live, so a call
   * in one still gets its result. */
  ranges: readonly { from: string; before: string }[];
  /** The cursor the next older part ends before, while it is being looked up. */
  pending: string | null;
  error: ApiError | null;
}

/**
 * A job's conversation: the newest `size` entries live, and older parts on request, also
 * live. Every request belongs to this job and this screen: switching jobs or leaving
 * closes it.
 */
export function useConversation(api: Pick<Client, "conversation">, job: string, size = 60): ConversationView {
  const [state, setState] = useState<Parts>({ job, anchor: null, ranges: [], pending: null, error: null });
  // Another job: what was read or asked for the last one is gone, so coming back starts clean.
  if (state.job !== job) setState({ job, anchor: null, ranges: [], pending: null, error: null });
  const parts: Parts = state.job === job ? state : { job, anchor: null, ranges: [], pending: null, error: null };
  const tailInput: ConversationQuery =
    parts.anchor === null ? { job, from: null, before: null, limit: size } : { job, from: parts.anchor, before: null, limit: PART };
  const fresh = useSubscription(api.conversation, tailInput);
  // Reading older parts moves where the newest part starts. Until its first value comes,
  // the last one is still true, so the screen keeps it instead of going blank.
  // Only a page that still holds where the newest part now starts: one that moved past it
  // would leave a hole next to the older parts.
  const [kept, setKept] = useState<{ op: unknown; job: string; page: ConversationPage }>();
  if (fresh.kind === "ready" && (kept?.job !== job || kept.op !== api.conversation || kept.page !== fresh.value)) {
    setKept({ op: api.conversation, job, page: fresh.value });
  }
  const from = kept?.job === job && kept.op === api.conversation && fresh.kind === "loading" ? kept.page.entries.findIndex((e) => e.cursor === parts.anchor) : -1;
  const live: Live<ConversationPage> =
    kept !== undefined && from >= 0 ? { kind: "ready", value: { ...kept.page, entries: kept.page.entries.slice(from) } } : fresh;
  const rangeInputs = parts.ranges.map((r): ConversationQuery => ({ job, from: r.from, before: r.before, limit: PART }));
  const older = useSubscriptions(api.conversation, rangeInputs);

  // Looks up where the next older part starts: the oldest of the `EARLIER` entries before it.
  const { pending } = parts;
  useEffect(() => {
    if (pending === null) return;
    let done = false;
    const finish = (change: (p: Parts) => Parts) => {
      if (done) return;
      done = true;
      setState((s) => (s.job === job && s.pending === pending ? change({ ...s, pending: null }) : s));
    };
    const close = api.conversation(
      { job, from: null, before: pending, limit: EARLIER },
      (page) => {
        const first = page.entries[0];
        finish((s) =>
          first === undefined ? s : { ...s, anchor: s.anchor ?? pending, ranges: [{ from: first.cursor, before: pending }, ...s.ranges] },
        );
      },
      (e) => {
        finish((s) => ({ ...s, error: toApiError(e) }));
      },
    );
    return () => {
      done = true;
      close();
    };
  }, [api, job, pending]);

  const tail = live.kind === "ready" ? live.value : undefined;
  const pages = older.map((l) => (l.kind === "ready" ? l.value : undefined));
  const seen = new Set<string>();
  const entries: ConversationEntry[] = [];
  for (const page of [...pages, tail]) {
    for (const e of page?.entries ?? []) {
      if (!seen.has(e.fact)) entries.push(e);
      seen.add(e.fact);
    }
  }
  const oldest = parts.ranges.length > 0 ? pages[0] : tail;
  const firstCursor = parts.ranges[0]?.from ?? tail?.entries[0]?.cursor;
  const loadEarlier = useCallback(() => {
    if (firstCursor === undefined) return;
    setState((s) => {
      const p = s.job === job ? s : { job, anchor: null, ranges: [], pending: null, error: null };
      return p.pending === null ? { ...p, pending: firstCursor, error: null } : p;
    });
  }, [job, firstCursor]);
  const newestOnly = useCallback(() => {
    setState({ job, anchor: null, ranges: [], pending: null, error: null });
  }, [job]);
  return {
    live,
    entries,
    earlier: oldest?.earlier ?? false,
    newerHidden: parts.anchor !== null && tail?.later === true,
    gap: pages.some((p) => p?.later === true) || older.some((l) => l.kind === "failed"),
    loadEarlier,
    newestOnly,
    loadingEarlier: parts.pending !== null || older.some((l) => l.kind === "loading"),
    error: parts.error ?? older.map((l) => (l.kind === "failed" ? l.error : null)).find((e) => e !== null) ?? null,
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
