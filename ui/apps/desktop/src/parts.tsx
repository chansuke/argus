// Parts every screen uses.
import { useState, type ReactNode } from "react";
import { errorText, type ApiError, type Label, type Tone } from "@argus/client";
import type { Live } from "@argus/client/react";
import { href, type JobScreen } from "./route";

export function Pill({ tone, children }: { tone: Tone; children: ReactNode }) {
  return <span className={`pill ${tone}`}>{children}</span>;
}

export function Status({ label, name }: { label: Label; name?: string }) {
  return <span className={`status ${label.tone}`}>{name === undefined ? label.text : `${name}: ${label.text}`}</span>;
}

export function ErrorNote({ error }: { error: ApiError | null }) {
  return error === null ? null : (
    <p role="alert" className="error">
      {errorText(error)}
    </p>
  );
}

/** Shows `children` only once there is a value to show. */
export function Loaded<T>({ live, children }: { live: Live<T>; children: (value: T) => ReactNode }) {
  if (live.kind === "failed") return <ErrorNote error={live.error} />;
  if (live.kind === "loading") return <p className="muted">Loading…</p>;
  return children(live.value);
}

export function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="field">
      {label}
      {children}
    </label>
  );
}

export function Segments<T extends string>(props: {
  label: string;
  options: readonly (readonly [T, string])[];
  value: T;
  onPick: (value: T) => void;
}) {
  return (
    <div role="group" aria-label={props.label} className="segments">
      {props.options.map(([value, text]) => (
        <button
          key={value}
          type="button"
          aria-pressed={value === props.value}
          onClick={() => {
            props.onPick(value);
          }}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

/** A button for what cannot be undone: the first press asks, the second does it. */
export function ConfirmButton({ text, confirm, disabled, onConfirm }: { text: string; confirm: string; disabled?: boolean; onConfirm: () => void }) {
  const [asked, setAsked] = useState(false);
  if (!asked) {
    return (
      <button
        type="button"
        className="danger"
        disabled={disabled}
        onClick={() => {
          setAsked(true);
        }}
      >
        {text}
      </button>
    );
  }
  return (
    <span className="row">
      <button
        type="button"
        onClick={() => {
          setAsked(false);
        }}
      >
        Keep
      </button>
      <button
        type="button"
        className="danger"
        disabled={disabled}
        onClick={() => {
          setAsked(false);
          onConfirm();
        }}
      >
        {confirm}
      </button>
    </span>
  );
}

/** A comment being written. `onSend` resolves to whether it was saved; the text stays
 * otherwise. */
export function Composer(props: { label: string; send: string; busy: boolean; onSend: (body: string) => Promise<boolean>; onCancel: () => void }) {
  const [body, setBody] = useState("");
  return (
    <form
      className="composer"
      onSubmit={(e) => {
        e.preventDefault();
        void props.onSend(body.trim()).then((saved) => {
          if (saved) setBody("");
        });
      }}
    >
      <Field label={props.label}>
        <textarea
          rows={3}
          value={body}
          onChange={(e) => {
            setBody(e.target.value);
          }}
        />
      </Field>
      <div className="row end">
        <button type="button" onClick={props.onCancel}>
          Cancel
        </button>
        <button type="submit" className="second" disabled={props.busy || body.trim() === ""}>
          {props.send}
        </button>
      </div>
    </form>
  );
}

const TABS: readonly (readonly [Exclude<JobScreen, "decide" | "raw">, string])[] = [
  ["job", "Job"],
  ["conversation", "Conversation"],
  ["review", "Review"],
  ["checks", "Checks"],
  ["timeline", "Timeline"],
];

export function JobPage({ job, screen, children }: { job: string; screen: JobScreen; children: ReactNode }) {
  const current = (tab: JobScreen) => (tab === screen ? "page" : undefined);
  return (
    <main className="page">
      <nav aria-label="Job" className="tabs">
        <a href={href({ screen: "glance" })} className="back">
          ← Glance
        </a>
        {TABS.map(([tab, text]) => (
          <a key={tab} href={href({ screen: tab, job })} aria-current={current(tab)}>
            {text}
          </a>
        ))}
        <a href={href({ screen: "raw", job, fact: null, source: null })} aria-current={current("raw")}>
          Raw log
        </a>
      </nav>
      {children}
    </main>
  );
}

export function RawLink({ job, fact, children }: { job: string; fact: string; children: ReactNode }) {
  return (
    <a className="tap" href={href({ screen: "raw", job, fact, source: null })}>
      {children}
    </a>
  );
}
