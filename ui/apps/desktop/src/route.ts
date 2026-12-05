// The address of each screen, in the URL hash (the app is one local page). Everything a
// screen shows follows from its route, so back, forward, and reload work.

export type Route =
  | { screen: "glance" }
  | { screen: "new" }
  | { screen: "assets" }
  | { screen: "job" | "conversation" | "review" | "checks" | "timeline"; job: string }
  /** `tree`: the snapshot the human reviewed; `null` when the job has none. */
  | { screen: "decide"; job: string; tree: string | null }
  /** `fact`: the record to start from; `source`: a whole log from its start. */
  | { screen: "raw"; job: string; fact: string | null; source: string | null };

export type JobScreen = Extract<Route, { job: string }>["screen"];

export function href(r: Route): string {
  switch (r.screen) {
    case "glance":
      return "#/";
    case "new":
    case "assets":
      return `#/${r.screen}`;
    case "decide":
      return jobHref(r.job, r.screen, r.tree ?? "none");
    case "raw":
      if (r.fact !== null) return jobHref(r.job, r.screen, "fact", r.fact);
      return r.source !== null ? jobHref(r.job, r.screen, "source", r.source) : jobHref(r.job, r.screen);
    default:
      return jobHref(r.job, r.screen);
  }
}

function jobHref(...parts: string[]): string {
  return `#/jobs/${parts.map(encodeURIComponent).join("/")}`;
}

/** Anything that is not a screen's address is the first screen. */
export function parseRoute(hash: string): Route {
  const [head, job, screen, arg, value] = decode(hash);
  if (head === "new" || head === "assets") return { screen: head };
  if (head !== "jobs" || job === undefined || job === "") return { screen: "glance" };
  switch (screen) {
    case "conversation":
    case "review":
    case "checks":
    case "timeline":
      return { screen, job };
    case "decide":
      return arg === undefined ? { screen: "review", job } : { screen, job, tree: arg === "none" ? null : arg };
    case "raw":
      return { screen, job, fact: arg === "fact" ? (value ?? null) : null, source: arg === "source" ? (value ?? null) : null };
    default:
      return { screen: "job", job };
  }
}

function decode(hash: string): string[] {
  try {
    return hash.replace(/^#\/?/, "").split("/").map(decodeURIComponent);
  } catch {
    return [];
  }
}
