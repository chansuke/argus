// Phone transport: one WebSocket to the desktop host carrying ClientFrame/ServerFrame
// (crates/argus-api/src/lib.rs). `Hello { token }` is sent on open.
//
// On a lost connection it reconnects, opens every live subscription again, and asks
// unanswered queries again. A command is never queued and never sent again on its own: a
// human's "Allow" or "Approve" must not arrive minutes later, when it may mean something
// else. It fails, and the human decides whether to try again (the request id makes that
// safe, see `RequestIds`).
import { OPS, type ApiError } from "./gen/api";
import type { Transport } from "./index";

/** `refused`: the host closed the connection before saying anything, which is what it
 * does with a token it does not know. */
export type Connection = "connecting" | "connected" | "offline" | "refused";

/** The parts of `WebSocket` used here, so tests can stand in for the network. */
export interface Socket {
  onopen: (() => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onclose: (() => void) | null;
  send(text: string): void;
  close(): void;
}

export interface WsOptions {
  onConnection?: (c: Connection) => void;
  open?: (url: string) => Socket;
  /** Runs `f` after `ms`; returns a cancel. */
  after?: (ms: number, f: () => void) => () => void;
}

export interface WsTransport extends Transport {
  /** Closes the connection for good; everything unanswered fails. */
  close(): void;
}

interface Call {
  op: string;
  input: unknown;
  resolve: (value: unknown) => void;
  /** With the host's `ApiError`, or an `Error` when the connection failed. */
  reject: (error: ApiError | Error) => void;
}

interface Subscription {
  op: string;
  input: unknown;
  onValue: (value: unknown) => void;
  onError: ((error: unknown) => void) | undefined;
}

type ServerFrame =
  | { kind: "Reply"; id: number; ok?: unknown; err?: ApiError | null }
  | { kind: "Push"; id: number; value: unknown };

const FIRST_RETRY_MS = 500;
const MAX_RETRY_MS = 15_000;

function isCommand(op: string): boolean {
  return new Map<string, { kind: string }>(Object.entries(OPS)).get(op)?.kind === "command";
}

/** Whether `host` is this machine or a tailnet address: the only places argus listens
 * (`PhoneListen` in crates/argus-host), and where WireGuard encrypts what we send. Only
 * literal addresses count, as a name may lead anywhere. */
function isPrivate(host: string): boolean {
  if (host.startsWith("[")) return host === "[::1]" || /^\[fd7a:115c:a1e0:[0-9a-f:]*\]$/i.test(host);
  const parts = host.split(".");
  if (parts.length !== 4 || !parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255)) return false;
  const [a = 0, b = 0] = parts.map(Number);
  return a === 127 || (a === 100 && b >= 64 && b <= 127);
}

/** The address without a trailing slash. Throws unless the token is safe to send there:
 * over https, or to a private address. Not `URL`: React Native's does not check it. */
function checkedAddress(baseUrl: string): string {
  const base = baseUrl.trim().replace(/\/+$/, "");
  const parts = /^(https?):\/\/(\[[0-9a-f:]+\]|[a-z0-9.-]+)(:\d{1,5})?$/i.exec(base);
  const [, scheme = "", host = ""] = parts ?? [];
  if (parts === null) throw new Error("The host address must look like http://100.101.102.103:7420");
  if (scheme.toLowerCase() === "http" && !isPrivate(host)) {
    throw new Error("An http address must be the host's Tailscale IP address (100.64.0.0 to 100.127.255.255). Use https for any other address.");
  }
  return base;
}

/** `baseUrl` is the host's phone address, e.g. `http://100.101.102.103:7420`. */
export function websocketTransport(baseUrl: string, pairingToken: string, options: WsOptions = {}): WsTransport {
  const base = checkedAddress(baseUrl);
  const open = options.open ?? ((url: string): Socket => new WebSocket(url) as Socket);
  const after =
    options.after ??
    ((ms: number, f: () => void) => {
      const timer = setTimeout(f, ms);
      return () => {
        clearTimeout(timer);
      };
    });
  const calls = new Map<number, Call>();
  const subs = new Map<number, Subscription>();
  let nextId = 1;
  let socket: Socket | null = null;
  let ready = false;
  let closed = false;
  let retryMs = FIRST_RETRY_MS;
  let cancelRetry = () => {};

  const send = (frame: Record<string, unknown>) => {
    if (ready) socket?.send(JSON.stringify(frame));
  };
  const sendCall = (id: number, call: Call) => {
    send({ kind: "Call", id, op: call.op, input: call.input });
  };

  const receive = (frame: ServerFrame) => {
    if (frame.kind === "Push") {
      subs.get(frame.id)?.onValue(frame.value);
      return;
    }
    const failure = frame.err ?? null;
    const call = calls.get(frame.id);
    if (call !== undefined) {
      calls.delete(frame.id);
      if (failure === null) call.resolve(frame.ok);
      else call.reject(failure);
      return;
    }
    // Only a subscription that could not open is replied to.
    const sub = subs.get(frame.id);
    if (sub !== undefined && failure !== null) {
      subs.delete(frame.id);
      sub.onError?.(failure);
    }
  };

  const connect = () => {
    options.onConnection?.("connecting");
    let opened = false;
    let heard = false;
    const current = open(`${base.replace(/^http/i, "ws")}/ws`);
    socket = current;
    current.onopen = () => {
      opened = true;
      ready = true;
      send({ kind: "Hello", token: pairingToken, run: null });
      for (const [id, s] of subs) send({ kind: "Subscribe", id, op: s.op, input: s.input });
      for (const [id, c] of calls) sendCall(id, c);
    };
    current.onmessage = (event) => {
      if (closed || typeof event.data !== "string") return;
      if (!heard) {
        heard = true;
        retryMs = FIRST_RETRY_MS;
        options.onConnection?.("connected");
      }
      receive(JSON.parse(event.data) as ServerFrame);
    };
    current.onclose = () => {
      if (closed || socket !== current) return;
      socket = null;
      ready = false;
      for (const [id, call] of calls) {
        if (isCommand(call.op)) {
          calls.delete(id);
          call.reject(new Error("The connection was lost before the host answered. It may or may not have been done: check, then try again."));
        }
      }
      options.onConnection?.(opened && !heard ? "refused" : "offline");
      cancelRetry = after(retryMs, connect);
      retryMs = Math.min(retryMs * 2, MAX_RETRY_MS);
    };
  };
  connect();

  return {
    call(op, input) {
      return new Promise<unknown>((resolve, reject: (error: ApiError | Error) => void) => {
        if (closed || (isCommand(op) && !ready)) {
          reject(new Error("Not connected to the host. Nothing was sent."));
          return;
        }
        const id = nextId++;
        const call: Call = { op, input, resolve, reject };
        calls.set(id, call);
        if (ready) sendCall(id, call);
      });
    },
    subscribe(op, input, onValue, onError) {
      const id = nextId++;
      subs.set(id, { op, input, onValue, onError });
      send({ kind: "Subscribe", id, op, input });
      return () => {
        if (subs.delete(id)) send({ kind: "Unsubscribe", id });
      };
    },
    blobUrl: (job, blob) => `${base}/blob/${job}/${blob}`,
    close() {
      closed = true;
      ready = false;
      cancelRetry();
      socket?.close();
      for (const call of calls.values()) call.reject(new Error("The connection was closed."));
      calls.clear();
      subs.clear();
    },
  };
}
