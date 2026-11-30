import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles.css";
import { createRoot } from "react-dom/client";
import { createClient, type Transport } from "@argus/client";
import { tauriTransport } from "@argus/client/tauri";
import { websocketTransport } from "@argus/client/ws";
import { App } from "./App";

/** In the app, Tauri. `pnpm dev` in a browser can use a running argusd instead: set
 * VITE_ARGUS_URL and VITE_ARGUS_TOKEN to its phone listener. */
function transport(): Transport {
  if (import.meta.env.DEV) {
    const env: Record<string, unknown> = import.meta.env;
    const { VITE_ARGUS_URL: url, VITE_ARGUS_TOKEN: token } = env;
    if (typeof url === "string" && typeof token === "string") return websocketTransport(url, token);
  }
  return tauriTransport();
}

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root");
createRoot(root).render(<App api={createClient(transport())} />);
