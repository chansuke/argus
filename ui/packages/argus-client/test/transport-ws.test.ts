import { describe, expect, it } from "vitest";
import { websocketTransport, type Connection, type Socket } from "../src/transport-ws";

class FakeSocket implements Socket {
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  readonly sent: unknown[] = [];
  closed = false;
  constructor(readonly url: string) {}
  send(text: string) {
    this.sent.push(JSON.parse(text));
  }
  close() {
    this.closed = true;
  }
  push(frame: unknown) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
}

function setup() {
  const sockets: FakeSocket[] = [];
  const states: Connection[] = [];
  const retries: { ms: number; run: () => void }[] = [];
  const transport = websocketTransport("http://100.64.0.1:7420/", "t0ken", {
    onConnection: (c) => states.push(c),
    open: (url) => {
      const socket = new FakeSocket(url);
      sockets.push(socket);
      return socket;
    },
    after: (ms, run) => {
      retries.push({ ms, run });
      return () => {
        retries.length = 0;
      };
    },
  });
  const last = () => {
    const socket = sockets.at(-1);
    if (socket === undefined) throw new Error("no socket was opened");
    return socket;
  };
  const retry = () => {
    const next = retries.pop();
    if (next === undefined) throw new Error("no retry is waiting");
    next.run();
    return next.ms;
  };
  return { transport, states, last, retry, retries };
}

describe("websocketTransport", () => {
  it("says hello first, then asks, and matches replies by id", async () => {
    const { transport, states, last } = setup();
    const a = transport.call("presets", { n: 1 });
    const b = transport.call("raw", { n: 2 });
    expect(last().url).toBe("ws://100.64.0.1:7420/ws");
    expect(last().sent).toEqual([]);
    last().onopen?.();
    expect(last().sent).toEqual([
      { kind: "Hello", token: "t0ken", run: null },
      { kind: "Call", id: 1, op: "presets", input: { n: 1 } },
      { kind: "Call", id: 2, op: "raw", input: { n: 2 } },
    ]);
    last().push({ kind: "Reply", id: 2, ok: null, err: { kind: "NotFound", what: "job" } });
    last().push({ kind: "Reply", id: 1, ok: "yes", err: null });
    await expect(a).resolves.toBe("yes");
    await expect(b).rejects.toEqual({ kind: "NotFound", what: "job" });
    expect(states).toEqual(["connecting", "connected"]);
  });

  it("never sends a command later: not one made offline, nor one that lost its answer", async () => {
    const { transport, last, retry } = setup();
    await expect(transport.call("answer_permission", {})).rejects.toThrow("Nothing was sent");
    last().onopen?.();
    const decide = transport.call("decide", { request_id: "r" });
    const query = transport.call("raw", {});
    last().onclose?.();
    await expect(decide).rejects.toThrow("may or may not");
    retry();
    last().onopen?.();
    expect(last().sent.slice(1)).toEqual([{ kind: "Call", id: 2, op: "raw", input: {} }]);
    last().push({ kind: "Reply", id: 2, ok: 7, err: null });
    await expect(query).resolves.toBe(7);
  });

  it("opens live subscriptions again after a reconnect, and only those", () => {
    const { transport, last, retry } = setup();
    const values: unknown[] = [];
    transport.subscribe("overview", {}, (v) => values.push(v));
    const close = transport.subscribe("job", { job: "j" }, (v) => values.push(v));
    last().onopen?.();
    last().push({ kind: "Push", id: 1, value: "first" });
    close();
    expect(last().sent.at(-1)).toEqual({ kind: "Unsubscribe", id: 2 });
    last().push({ kind: "Push", id: 2, value: "late" });
    last().onclose?.();
    retry();
    last().onopen?.();
    expect(last().sent.slice(1)).toEqual([{ kind: "Subscribe", id: 1, op: "overview", input: {} }]);
    last().push({ kind: "Push", id: 1, value: "second" });
    expect(values).toEqual(["first", "second"]);
  });

  it("reports a refused subscription and does not open it again", () => {
    const { transport, last, retry } = setup();
    const errors: unknown[] = [];
    transport.subscribe("job", { job: "?" }, () => {}, (e) => errors.push(e));
    last().onopen?.();
    last().push({ kind: "Reply", id: 1, ok: null, err: { kind: "NotFound", what: "job ?" } });
    expect(errors).toEqual([{ kind: "NotFound", what: "job ?" }]);
    last().onclose?.();
    retry();
    last().onopen?.();
    expect(last().sent).toHaveLength(1);
  });

  it("tells a refused token from a lost network, and waits longer each time", () => {
    const { states, last, retry, transport, retries } = setup();
    last().onopen?.();
    last().onclose?.();
    expect(states.at(-1)).toBe("refused");
    expect(retry()).toBe(500);
    last().onclose?.();
    expect(states.at(-1)).toBe("offline");
    const waits: number[] = [];
    for (let i = 0; i < 6; i++) {
      waits.push(retry());
      last().onclose?.();
    }
    expect(waits).toEqual([1000, 2000, 4000, 8000, 15_000, 15_000]);
    retry();
    last().onopen?.();
    last().push({ kind: "Push", id: 9, value: null });
    last().onclose?.();
    expect(retry()).toBe(500);
    transport.close();
    expect(last().closed).toBe(true);
    expect(retries).toEqual([]);
  });

  it("sends the token unencrypted only to this machine or the tailnet", () => {
    const opened: string[] = [];
    const open = (url: string) => {
      opened.push(url);
      return new FakeSocket(url);
    };
    const bad = [
      "",
      "100.64.0.1:7420",
      "ftp://100.64.0.1",
      "http://100.64.0.1/path",
      "http://192.168.0.2:7420",
      "http://100.63.255.255:7420",
      "http://100.128.0.1:7420",
      "http://100.64.0.1.example.com:7420",
      "http://100.64.0.999:7420",
      "http://100.64.0.1@example.com",
      "http://example.com",
      "http://[fd7a:115c:a1e1::1]:7420",
      "https://token@example.com",
    ];
    for (const url of bad) {
      expect(() => websocketTransport(url, "t", { open }), url).toThrow("address");
    }
    expect(opened).toEqual([]);
    for (const url of ["http://100.64.0.1:7420", "http://100.127.255.255", "http://127.0.0.1:7420", "http://[fd7a:115c:a1e0::1]:7420", "https://carbon.example.ts.net"]) {
      websocketTransport(url, "t", { open }).close();
    }
    expect(opened).toHaveLength(5);
    expect(opened.at(-1)).toBe("wss://carbon.example.ts.net/ws");
  });
});
