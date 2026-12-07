// How the screens word a conversation: what the agents said, thought, called, and were
// told. Pure, like `labels`: the desktop and the phone say the same thing the same way.
import type { CallState, Clip, Said } from "./gen/api";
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
      return { text: said.name, tone: callTone(said.state) };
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

function callTone(state: CallState): Label["tone"] {
  switch (state.kind) {
    case "Running":
      return "busy";
    case "Done":
      return state.output.ok ? "plain" : "bad";
    case "NoResult":
      return "note";
    case "Unreadable":
      return "bad";
  }
}

/** The state of a tool call: running for how long, how it ended and how long it took, or
 * that it got no result. */
export function callState(at_ms: number, state: CallState, now: number): Label {
  switch (state.kind) {
    case "Running":
      return { text: `running · ${span(now - at_ms)}`, tone: "busy" };
    case "Done":
      return { text: `${state.output.ok ? "done" : "failed"} · ${span(state.output.at_ms - at_ms)}`, tone: state.output.ok ? "good" : "bad" };
    case "NoResult":
      return { text: "no result · its run ended", tone: "note" };
    case "Unreadable":
      return { text: "result unreadable", tone: "bad" };
  }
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

/** Text sent into a terminal, with each key that is not a letter named: `try again ⏎`,
 * `↓ ⏎`, `Esc`. Every character is shown; none is dropped. */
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

/** What a thinking entry says when the agent kept none of its words: Claude Code records
 * a thinking block's signature with an empty text. */
export const UNSAID_THOUGHT = "Thought here; the agent's log keeps none of the words.";

/** Whether a thinking entry has words to show. */
export function thoughtShown(said: Said): boolean {
  return said.kind !== "Thinking" || said.text.text.trim() !== "";
}

/** The main text of an entry, as one line for a short list. */
export function entryLine(said: Said): string {
  const line = (text: string) => text.split("\n").find((l) => l.trim() !== "")?.trim() ?? "";
  switch (said.kind) {
    case "Thinking":
      return thoughtShown(said) ? line(said.text.text) : UNSAID_THOUGHT;
    case "Prompt":
    case "Reply":
    case "Result":
      return line(said.text.text);
    case "ToolCall":
      return callSummary(said.input.text);
    case "ToolResult":
      return line(said.output.output.text);
    case "Permission":
      return said.tool === null ? "Asked for permission without saying for what" : `Asked to use ${said.tool}: ${callSummary(said.input?.text ?? "")}`;
    case "Interrupted":
      return "Interrupted in the middle of its turn";
    case "TurnEnded":
      return said.stop_reason === null ? "Ended its turn" : `Ended its turn (${said.stop_reason})`;
    case "Typed":
      return said.utf8 ? keysText(said.text.text) : `${keysText(said.text.text)} (some bytes were not text; the raw log has them)`;
    case "Unreadable":
      return said.what;
  }
}

/** The part of a tool's input a person looks for first: the command, the file, the
 * pattern, exactly as written (a command's first line, marked when there are more). A
 * list is shown as the JSON it is. Falls back to the whole input. The full input is shown
 * beside it. */
export function callSummary(input: string): string {
  let value: unknown;
  try {
    value = JSON.parse(input) as unknown;
  } catch {
    return firstLine(input);
  }
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    const fields = new Map<string, unknown>(Object.entries(value as Record<string, unknown>));
    for (const name of ["command", "cmd", "file_path", "path", "pattern", "url", "query", "description", "prompt"]) {
      const v = fields.get(name);
      if (typeof v === "string" && v.trim() !== "") return firstLine(v);
      if (Array.isArray(v) && v.length > 0) return JSON.stringify(v);
    }
  }
  return firstLine(JSON.stringify(value));
}

function firstLine(text: string): string {
  const cut = text.indexOf("\n");
  return cut === -1 ? text : `${text.slice(0, cut)} …`;
}
