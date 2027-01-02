import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles.css";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { createClient, type Transport } from "@argus/client";
import { tauriTransport } from "@argus/client/tauri";
import { websocketTransport } from "@argus/client/ws";
import { App } from "./App";

/** In the app, Tauri IPC to the embedded host, or a WebSocket to a host named by
 * ARGUS_DESKTOP_URL / ARGUS_DESKTOP_TOKEN. `pnpm dev` in a browser can use a running
 * argusd instead: set VITE_ARGUS_URL and VITE_ARGUS_TOKEN to its phone listener. */
async function transport(): Promise<Transport> {
  if (import.meta.env.DEV) {
    const env: Record<string, unknown> = import.meta.env;
    const { VITE_ARGUS_URL: url, VITE_ARGUS_TOKEN: token } = env;
    if (typeof url === "string" && typeof token === "string") return websocketTransport(url, token);
  }
  try {
    const remote = await invoke<[string, string] | null>("argus_remote");
    if (remote !== null) return websocketTransport(remote[0], remote[1]);
  } catch (error) {
    console.error("cannot read the desktop connection settings", error);
  }
  return tauriTransport();
}

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root");
void transport()
  .then((selected) => createRoot(root).render(<App api={createClient(selected)} />))
  .catch((error: unknown) => {
    root.textContent = `argus: ${error instanceof Error ? error.message : String(error)}`;
  });
