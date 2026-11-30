import { activityText, age, agentName, attentionLabel, gateLabel, percent, stateLabel, type JobCard, type QueueEntry } from "@argus/client";
import { useNow, useSubscription } from "@argus/client/react";
import { useApi } from "../api";
import { Loaded, Pill, Status } from "../parts";
import { href } from "../route";

const NO_INPUT = {};

export function Glance() {
  const live = useSubscription(useApi().overview, NO_INPUT);
  const now = useNow();
  const waiting = live.kind === "ready" ? live.value.queue.length : 0;
  return (
    <div className="shell">
      <nav aria-label="Main" className="nav">
        <span className="brand">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="#F2B544" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" />
            <circle cx="12" cy="12" r="3" />
          </svg>
          argus
        </span>
        <a href={href({ screen: "glance" })} aria-current="page">
          Glance {waiting > 0 && <span className="count">{waiting}</span>}
        </a>
        <a href={href({ screen: "assets" })}>Assets</a>
        <a href={href({ screen: "new" })}>New job or import</a>
      </nav>
      <main className="page">
        <header className="row">
          <h1 className="grow">Glance</h1>
          <a className="button" href={href({ screen: "new" })}>
            New job
          </a>
        </header>
        <Loaded live={live}>
          {({ queue, jobs }) => (
            <>
              <section aria-labelledby="needs" className="stack">
                <h2 id="needs">Needs you, most urgent first</h2>
                {queue.length === 0 && <p className="muted">Nothing needs you.</p>}
                <ol className="stack" aria-labelledby="needs">
                  {queue.map((entry) => (
                    <NeedsYou key={`${entry.job}:${JSON.stringify(entry.attention)}`} entry={entry} now={now} />
                  ))}
                </ol>
              </section>
              <section aria-labelledby="jobs" className="stack">
                <h2 id="jobs">Jobs</h2>
                {jobs.length === 0 && (
                  <p className="muted">
                    No jobs yet. <a href={href({ screen: "new" })}>Start one, or import a session.</a>
                  </p>
                )}
                <div className="grid">
                  {jobs.map((card) => (
                    <Card key={card.job} card={card} now={now} />
                  ))}
                </div>
              </section>
            </>
          )}
        </Loaded>
      </main>
    </div>
  );
}

function NeedsYou({ entry, now }: { entry: QueueEntry; now: number }) {
  const label = attentionLabel(entry.attention);
  return (
    <li className="panel">
      <div className="row">
        <Pill tone={label.tone}>{label.text}</Pill>
        <div className="stack tight grow">
          <span className="strong">{entry.title}</span>
          <span className="muted small">{label.detail}</span>
        </div>
        <span className="mono muted">{age(entry.attention.since_ms, now)}</span>
        <a className="button main" href={href({ screen: label.place, job: entry.job })} aria-label={`Open ${entry.title}: ${label.text}`}>
          Open
        </a>
      </div>
    </li>
  );
}

function Card({ card, now }: { card: JobCard; now: number }) {
  return (
    <a className="card" href={href({ screen: "job", job: card.job })}>
      <span className="strong">{card.title}</span>
      <span className="row small">
        <span className="muted grow">{stateLabel(card.state).text}</span>
        <span className="mono">{card.share === null ? "No plan yet" : percent(card.share)}</span>
      </span>
      {card.share !== null && (
        <div className="bar" aria-hidden="true">
          <div style={{ width: percent(card.share) }} />
        </div>
      )}
      {card.agents.map((a) => (
        <span key={a.run} className="now stack tight">
          <span className="mono muted">{agentName(a)}</span>
          <span>{activityText(a.activity, now)}</span>
        </span>
      ))}
      <span className="row">
        <Status name="Review" label={gateLabel(card.review)} />
        <Status name="Checks" label={gateLabel(card.checks)} />
        {card.open_leases > 0 && <span className="status">Open device sessions: {card.open_leases}</span>}
      </span>
    </a>
  );
}
