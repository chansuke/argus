import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  agentName,
  callState,
  callSummary,
  clipNote,
  entryLine,
  keysText,
  readable,
  saidLabel,
  thoughtShown,
  type AgentNow,
  type CallState,
  type Clip,
  type ConversationEntry,
  type Said,
} from "@argus/client";
import { useConversation, useNow, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { ErrorNote, JobPage, Loaded, Pill, RawLink, Segments, Status } from "../parts";

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour12: false });

type Show = "all" | "no-thinking" | "words";
const SHOWN: Record<Show, (s: Said) => boolean> = {
  all: () => true,
  "no-thinking": (s) => s.kind !== "Thinking",
  words: (s) => s.kind === "Prompt" || s.kind === "Reply" || s.kind === "Result" || s.kind === "Typed" || s.kind === "Permission" || s.kind === "Interrupted",
};

/** Outputs this long start folded; the rest start open. */
const FOLD_LINES = 12;
/** An input this short is the summary line and little more. */
const BRIEF_LINES = 4;

export function Conversation({ job }: { job: string }) {
  const api = useApi();
  const view = useConversation(api, job);
  const pulse = useSubscription(api.job, { job });
  const agents = pulse.kind === "ready" ? pulse.value.detail.card.agents : [];
  const [show, setShow] = useState<Show>("all");
  const now = useNow();
  const follow = useFollow(view.entries.at(-1)?.fact);
  const runs = new Set(view.entries.map((e) => e.run));
  const newest = view.live.kind === "ready" ? view.live.value : undefined;
  const total = newest?.total ?? 0;
  return (
    <JobPage job={job} screen="conversation">
      <header className="row">
        <div className="stack tight grow">
          <h1>Conversation</h1>
          <span className="muted small">
            What the agents said, thought, and ran, in their own words. Each tool call shows its result. {total > 0 && `${String(total)} entries.`}
          </span>
        </div>
        <Segments
          label="Show"
          options={[
            ["all", "Everything"],
            ["no-thinking", "Without thinking"],
            ["words", "Messages only"],
          ]}
          value={show}
          onPick={setShow}
        />
      </header>
      <Loaded live={view.live}>
        {() => (
          <section aria-label="Entries" className="stack">
            {view.earlier && (
              <button type="button" className="second" disabled={view.loadingEarlier} onClick={view.loadEarlier} style={{ alignSelf: "center" }}>
                {view.loadingEarlier ? "Loading…" : "Show earlier entries"}
              </button>
            )}
            <ErrorNote error={view.error} />
            {view.entries.length === 0 && <p className="muted">Nothing yet. The agent's words appear here as it writes them.</p>}
            {view.gap && (
              <p role="note" className="row panel note">
                <span className="grow">So much came in while you read older entries that some entries in between are not shown.</span>
                <button type="button" onClick={view.newestOnly}>
                  Start over from the newest
                </button>
              </p>
            )}
            {view.entries.map(
              (entry) => SHOWN[show](entry.said) && <Entry key={entry.fact} job={job} entry={entry} now={now} agents={agents} showRun={runs.size > 1} />,
            )}
            {view.newerHidden && (
              <p role="note" className="row panel note">
                <span className="grow">More came in than one page holds, so newer entries are not shown here.</span>
                <button type="button" onClick={view.newestOnly}>
                  Show the newest
                </button>
              </p>
            )}
            {follow.away && (
              <button type="button" className="main jump" onClick={follow.jump}>
                Jump to the newest
              </button>
            )}
            <div ref={follow.end} />
          </section>
        )}
      </Loaded>
    </JobPage>
  );
}

/** Keeps the newest entry in view while the reader is at the end, and stays put while
 * they read further up. `last` is the newest entry: older ones read in above it are not
 * news. */
function useFollow(last: string | undefined): { end: React.RefObject<HTMLDivElement | null>; away: boolean; jump: () => void } {
  const end = useRef<HTMLDivElement | null>(null);
  const atEnd = useRef(true);
  const [away, setAway] = useState(false);
  useEffect(() => {
    const onScroll = () => {
      const bottom = window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 120;
      atEnd.current = bottom;
      if (bottom) setAway(false);
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
    };
  }, []);
  useLayoutEffect(() => {
    if (last === undefined) return;
    if (atEnd.current) end.current?.scrollIntoView({ block: "end" });
    else setAway(true);
  }, [last]);
  return {
    end,
    away,
    jump: () => {
      atEnd.current = true;
      setAway(false);
      end.current?.scrollIntoView({ block: "end" });
    },
  };
}

export function Entry(props: { job: string; entry: ConversationEntry; now: number; agents: AgentNow[]; showRun: boolean; compact?: boolean }) {
  const { job, entry, now, agents, showRun, compact = false } = props;
  const { said } = entry;
  const label = saidLabel(said);
  const agent = agents.find((a) => a.run === entry.run);
  const who = said.kind === "Reply" && agent !== undefined ? agentName(agent) : label.text;
  return (
    <article className={`entry ${said.kind}${entry.sidechain ? " sub" : ""}${compact ? " compact" : ""}`} aria-label={`${who} at ${clock(entry.at_ms)}`}>
      <div className="row head">
        <span className="mono muted small">{clock(entry.at_ms)}</span>
        <Pill tone={label.tone}>{who}</Pill>
        {entry.sidechain && <span className="chip">subagent</span>}
        {showRun && <span className="chip mono">run {entry.run.slice(0, 8)}</span>}
        {said.kind === "ToolCall" && <Status label={callState(entry.at_ms, said.state, now)} />}
        <span className="grow" />
        <RawLink job={job} fact={entry.fact}>
          Raw →
        </RawLink>
      </div>
      {compact ? <p className={`line${said.kind === "Thinking" ? " soft" : ""}`}>{entryLine(said)}</p> : <Body job={job} said={said} />}
    </article>
  );
}

/** How a call ended, with a way to its result's own record. */
function Ended({ job, state }: { job: string; state: CallState }) {
  switch (state.kind) {
    case "Running":
      return null;
    case "NoResult":
      return <p className="soft small">It got no result: its run ended first.</p>;
    case "Unreadable":
      return (
        <p className="error">
          Its result does not read: {state.what}{" "}
          <RawLink job={job} fact={state.fact}>
            Result in the raw log →
          </RawLink>
        </p>
      );
    case "Done":
      return (
        <div className="stack tight">
          <Fold title={state.output.ok ? "Output" : "Output (error)"} clip={state.output.output} bad={!state.output.ok} />
          <RawLink job={job} fact={state.output.fact}>
            Output in the raw log →
          </RawLink>
        </div>
      );
  }
}

function Body({ job, said }: { job: string; said: Said }) {
  switch (said.kind) {
    case "Prompt":
    case "Reply":
    case "Result":
      return <Words clip={said.text} />;
    case "Thinking":
      return thoughtShown(said) ? <Words clip={said.text} className="soft" /> : <p className="soft small">{entryLine(said)}</p>;
    case "ToolCall":
      return (
        <div className="stack tight">
          <p className="mono">{callSummary(said.input.text)}</p>
          <Fold title="Input" clip={said.input} json brief />
          <Ended job={job} state={said.state} />
        </div>
      );
    case "ToolResult":
      return <Fold title="Output of a call argus has not seen" clip={said.output.output} bad={!said.output.ok} />;
    case "Permission":
      return (
        <div className="stack tight">
          <p>{entryLine(said)}</p>
          {said.input !== null && <Fold title="What it asked to do" clip={said.input} json />}
        </div>
      );
    case "Typed":
      return (
        <div className="stack tight">
          <p className="mono">{keysText(said.text.text)}</p>
          {!said.utf8 && <span className="muted small">Some of these bytes were not text, so they show as �. The raw log has them as sent.</span>}
          {clipNote(said.text) !== null && <span className="muted small">{clipNote(said.text)}</span>}
        </div>
      );
    case "Interrupted":
    case "TurnEnded":
      return <p className="soft small">{entryLine(said)}</p>;
    case "Unreadable":
      return <p className="error">{said.what}</p>;
  }
}

function Words({ clip, className = "" }: { clip: Clip; className?: string }) {
  const note = clipNote(clip);
  return (
    <div className="stack tight">
      <div className={`pre ${className}`}>{clip.text}</div>
      {note !== null && <span className="muted small">{note}</span>}
    </div>
  );
}

/** `brief`: the line above already says most of it (a call's input with one or two
 * fields), so it starts folded. */
function Fold({ title, clip, json = false, bad = false, brief = false }: { title: string; clip: Clip; json?: boolean; bad?: boolean; brief?: boolean }) {
  const text = json ? readable(clip.text) : clip.text;
  const lines = text.split("\n").length;
  const note = clipNote(clip);
  const short = brief ? lines > BRIEF_LINES && lines <= FOLD_LINES : lines <= FOLD_LINES;
  return (
    <details open={short && clip.more === 0}>
      <summary>
        {title}
        <span className="muted small">
          &nbsp;· {lines} {lines === 1 ? "line" : "lines"}
        </span>
      </summary>
      <pre className={`code call${bad ? " bad" : ""}`}>{text === "" ? "(empty)" : text}</pre>
      {note !== null && <span className="muted small">{note}</span>}
    </details>
  );
}
