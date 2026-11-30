import { Channel, invoke } from "@tauri-apps/api/core";
import type { Transport } from "./index";

export function tauriTransport(): Transport {
  return {
    call: (op, input) => invoke("argus_call", { op, input }),
    subscribe(op, input, onValue, onError) {
      let open = true;
      const ch = new Channel<unknown>();
      ch.onmessage = (value) => {
        if (open) onValue(value);
      };
      const opened = invoke<number>("argus_subscribe", { op, input, onValue: ch }).catch((e: unknown) => {
        if (open) onError?.(e);
        return null;
      });
      return () => {
        open = false;
        void opened.then((id) => (id === null ? undefined : invoke("argus_unsubscribe", { id })));
      };
    },
    blobUrl: (job, blob) => `argus-blob://${job}/${blob}`,
  };
}
