// How the screens word a conversation: what the agents said, thought, called, and were
// told. Pure, like `labels`: the desktop and the phone say the same thing the same way.
import type { Clip, ConversationEntry, Said, ToolOutput } from "./gen/api";
import type { Label } from "./labels";

/** Who an entry is from, as a short tag, and how much it stands out. */
export function saidLabel(said: Said): Label {
  switch (said.kind) {
    case "Prompt":
      return { text: "Prompt", tone: "note" };
    case "Reply":
      return { text: "Reply", tone: "plain" };
    case "Thinking":
      return { text: "Thinking", tone: "plain" };
    case "ToolCall":
      return { text: said.name, tone: said.result === null ? "busy" : said.result.ok ? "plain" : "bad" };
    case "ToolResult":
      return { text: "Result", tone: said.output.ok ? "plain" : "bad" };
    case "Permission":
      return { text: "Permission", tone: "bad" };
    case "Interrupted":
      return { text: "Stopped", tone: "bad" };
    case "TurnEnded":
      return { text: "Turn ended", tone: "plain" };
    case "Result":
      return { text: "Result", tone: said.ok ? "good" : "bad" };
    case "Typed":
      return { text: said.by === "Human" ? "You typed" : "argus pressed", tone: said.by === "Human" ? "note" : "plain" };
    case "Unreadable":
      return { text: "Unreadable", tone: "bad" };
  }
}

/** The state of a tool call: running for how long, or how it ended and how long it took. */
export function callState(at_ms: number, result: ToolOutput | null, now: number): Label {
  if (result === null) return { text: `running · ${span(now - at_ms)}`, tone: "busy" };
  return { text: `${result.ok ? "done" : "failed"} · ${span(result.at_ms - at_ms)}`, tone: result.ok ? "good" : "bad" };
}

/** A duration: `0.4s`, `12s`, `3m 05s`, `2h 10m`. */
export function span(ms: number): string {
  const s = Math.max(0, ms) / 1000;
  if (s < 10) return `${s.toFixed(1)}s`;
  if (s < 60) return `${String(Math.floor(s))}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${String(m)}m ${String(Math.floor(s % 60)).padStart(2, "0")}s`;
  return `${String(Math.floor(m / 60))}h ${String(m % 60).padStart(2, "0")}m`;
}

/** What was left out of a long text, and where it is; `null` when nothing was. */
export function clipNote(clip: Clip): string | null {
  if (clip.more === 0) return null;
  const n = clip.more.toLocaleString("en-US");
  return `${n} more ${clip.more === 1 ? "character is" : "characters are"} in the raw log.`;
}

const KEYS: readonly (readonly [string, string])[] = [
  ["\x1b[A", "↑"],
  ["\x1b[B", "↓"],
  ["\x1b[C", "→"],
  ["\x1b[D", "←"],
  ["\r", "⏎"],
  ["\n", "⏎"],
  ["\t", "Tab"],
  ["\x7f", "Backspace"],
  ["\x1b", "Esc"],
];

/** Bytes sent into a terminal, with each key that is not a letter named: `try again ⏎`,
 * `↓ ⏎`, `Esc`. Every byte is shown; none is dropped. */
export function keysText(text: string): string {
  const out: string[] = [];
  let word = "";
  let at = 0;
  const key = (name: string) => {
    if (word !== "") out.push(word);
    word = "";
    out.push(name);
  };
  while (at < text.length) {
    const hit = KEYS.find(([seq]) => text.startsWith(seq, at));
    if (hit !== undefined) {
      key(hit[1]);
      at += hit[0].length;
      continue;
    }
    const code = text.charCodeAt(at);
    if (code < 0x20) key(`^${String.fromCharCode(code + 0x40)}`);
    else word += text.charAt(at);
    at += 1;
  }
  if (word !== "") out.push(word);
  return out.join(" ");
}

/** The main text of an entry, as one line for a short list. */
export function entryLine(said: Said): string {
  const line = (text: string) => text.split("\n").find((l) => l.trim() !== "")?.trim() ?? "";
  switch (said.kind) {
    case "Prompt":
    case "Reply":
    case "Thinking":
    case "Result":
      return line(said.text.text);
    case "ToolCall":
      return callSummary(said.input.text);
    case "ToolResult":
      return line(said.output.output.text);
    case "Permission":
      return said.tool === null ? "Asked for permission without saying for what" : `Asked to use ${said.tool}: ${callSummary(said.input?.text ?? "")}`;
    case "Interrupted":
      return "Stopped in the middle of its turn; it waits to be told what to do instead";
    case "TurnEnded":
      return said.stop_reason === null ? "Ended its turn" : `Ended its turn (${said.stop_reason})`;
    case "Typed":
      return keysText(said.text);
    case "Unreadable":
      return said.what;
  }
}

/** The part of a tool's input a person looks for first: the command, the file, the
 * pattern. Falls back to the whole input on one line. Display only; the full input is
 * shown beside it. */
export function callSummary(input: string): string {
  let value: unknown;
  try {
    value = JSON.parse(input) as unknown;
  } catch {
    return input.replace(/\s+/g, " ").trim();
  }
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    const fields = new Map<string, unknown>(Object.entries(value as Record<string, unknown>));
    for (const name of ["command", "cmd", "file_path", "path", "pattern", "url", "query", "description", "prompt"]) {
      const v = fields.get(name);
      if (typeof v === "string" && v.trim() !== "") return v.replace(/\s+/g, " ").trim();
      if (Array.isArray(v) && v.every((p) => typeof p === "string")) return v.join(" ");
    }
  }
  return JSON.stringify(value);
}

/** Older pages and the newest one as one list, oldest first. A record on both is shown
 * once, as the newest page has it (a call's result may have come since). */
export function joinPages(older: readonly ConversationEntry[], newest: readonly ConversationEntry[]): ConversationEntry[] {
  const fresh = new Set(newest.map((e) => e.fact));
  return [...older.filter((e) => !fresh.has(e.fact)), ...newest];
}
