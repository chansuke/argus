import { describe, expect, it } from "vitest";
import { href, parseRoute, type Route } from "../src/route";

describe("routes", () => {
  it("reads back every address it writes", () => {
    const job = "0f8f/ad%5d #x";
    const routes: Route[] = [
      { screen: "glance" },
      { screen: "new" },
      { screen: "assets" },
      ...(["job", "conversation", "review", "checks", "timeline"] as const).map((screen) => ({ screen, job })),
      { screen: "decide", job, tree: "4e1f" },
      { screen: "decide", job, tree: null },
      { screen: "raw", job, fact: null, source: null },
      { screen: "raw", job, fact: "src-1:7.0", source: null },
      { screen: "raw", job, fact: null, source: "s1" },
    ];
    for (const route of routes) {
      expect(parseRoute(href(route))).toEqual(route);
    }
  });

  it("goes to the first screen for anything else", () => {
    for (const hash of ["", "#", "#/nowhere", "#/jobs", "#/jobs/", "#/%E0%A4%A"]) {
      expect(parseRoute(hash), hash).toEqual({ screen: "glance" });
    }
  });

  it("never opens a verdict without saying which snapshot it is for", () => {
    expect(parseRoute("#/jobs/j/decide")).toEqual({ screen: "review", job: "j" });
  });
});
