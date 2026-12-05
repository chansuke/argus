import { useSyncExternalStore } from "react";
import type { Client } from "@argus/client";
import { ApiContext } from "./api";
import { parseRoute, type Route } from "./route";
import { Assets } from "./screens/Assets";
import { Checks } from "./screens/Checks";
import { Conversation } from "./screens/Conversation";
import { Decide } from "./screens/Decide";
import { Glance } from "./screens/Glance";
import { JobDetail } from "./screens/JobDetail";
import { NewJob } from "./screens/NewJob";
import { Raw } from "./screens/Raw";
import { Review } from "./screens/Review";
import { Timeline } from "./screens/Timeline";

function onHashChange(changed: () => void): () => void {
  window.addEventListener("hashchange", changed);
  return () => {
    window.removeEventListener("hashchange", changed);
  };
}

export function App({ api }: { api: Client }) {
  const hash = useSyncExternalStore(onHashChange, () => window.location.hash);
  return (
    <ApiContext value={api}>
      {/* A new address is a new screen: what was typed for one job never moves to another. */}
      <Screen key={hash} route={parseRoute(hash)} />
    </ApiContext>
  );
}

function Screen({ route }: { route: Route }) {
  switch (route.screen) {
    case "glance":
      return <Glance />;
    case "new":
      return <NewJob />;
    case "assets":
      return <Assets />;
    case "job":
      return <JobDetail job={route.job} />;
    case "conversation":
      return <Conversation job={route.job} />;
    case "review":
      return <Review job={route.job} />;
    case "decide":
      return <Decide job={route.job} tree={route.tree} />;
    case "checks":
      return <Checks job={route.job} />;
    case "timeline":
      return <Timeline job={route.job} />;
    case "raw":
      return <Raw job={route.job} fact={route.fact} source={route.source} />;
  }
}
