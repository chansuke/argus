// Places timeline items on lanes. Positions are fractions of the shown window, so the
// desktop and the phone can draw them in their own units.
import type { Lane, TimelineItem } from "./gen/api";

export interface LaneSpan {
  item: TimelineItem;
  /** In 0..=1 of the window. */
  start: number;
  width: number;
}

export interface LaneRow {
  key: string;
  lane: Lane;
  spans: LaneSpan[];
}

const ORDER = ["Agent", "Run", "Human", "Host"] as const satisfies Lane["kind"][];

/** One row per agent run, one for every other run together, then the human and the host.
 * A row with nothing in the window is left out. An item without an end is a point. */
export function laneRows(items: readonly TimelineItem[], from: number, to: number): LaneRow[] {
  const rows = new Map<string, LaneRow>();
  for (const item of items) {
    const { lane } = item;
    const key = lane.kind === "Agent" ? `Agent:${lane.run}` : lane.kind;
    const row = rows.get(key) ?? { key, lane, spans: [] };
    rows.set(key, row);
    const at = (t: number) => Math.min(1, Math.max(0, (t - from) / (to - from)));
    const start = at(item.at_ms);
    row.spans.push({ item, start, width: at(item.end_ms ?? item.at_ms) - start });
  }
  return [...rows.values()].sort((a, b) => ORDER.indexOf(a.lane.kind) - ORDER.indexOf(b.lane.kind));
}
