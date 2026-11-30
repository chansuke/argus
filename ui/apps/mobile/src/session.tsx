// The connection to the host, and the pairing it uses.
import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { createClient, errorText, toApiError, type Client } from "@argus/client";
import { websocketTransport, type Connection, type WsTransport } from "@argus/client/ws";
import { PairScreen } from "./PairScreen";
import type { Pairing } from "./pairing";
import { clearPairing, loadPairing, savePairing } from "./pairing-store";
import { Note, Screen } from "./parts";

interface Session {
  api: Client;
  connection: Connection;
  unpair: () => Promise<void>;
}

const SessionContext = createContext<Session | null>(null);

export function useSession(): Session {
  const session = useContext(SessionContext);
  if (session === null) throw new Error("no session above this component");
  return session;
}

type State = { kind: "loading" } | { kind: "unpaired" } | { kind: "paired"; transport: WsTransport; api: Client };

/** Shows `children` only to a paired phone. */
export function SessionProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<State>({ kind: "loading" });
  const [connection, setConnection] = useState<Connection>("connecting");
  const [error, setError] = useState<string | null>(null);

  const connect = useCallback((pairing: Pairing) => {
    const transport = websocketTransport(pairing.url, pairing.token, { onConnection: setConnection });
    setState({ kind: "paired", transport, api: createClient(transport) });
  }, []);

  useEffect(() => {
    loadPairing()
      .then((pairing) => {
        if (pairing === null) setState({ kind: "unpaired" });
        else connect(pairing);
      })
      .catch((e: unknown) => {
        setError(errorText(toApiError(e)));
        setState({ kind: "unpaired" });
      });
  }, [connect]);

  if (state.kind === "loading") {
    return (
      <Screen title="argus">
        <Note>Loading…</Note>
      </Screen>
    );
  }
  if (state.kind === "unpaired") {
    return (
      <PairScreen
        error={error}
        onPair={async (pairing) => {
          setError(null);
          try {
            // Checks the address first, so a bad one is never stored.
            connect(pairing);
            await savePairing(pairing);
          } catch (e) {
            setError(errorText(toApiError(e)));
          }
        }}
      />
    );
  }
  const unpair = async () => {
    await clearPairing();
    state.transport.close();
    setState({ kind: "unpaired" });
  };
  return <SessionContext value={{ api: state.api, connection, unpair }}>{children}</SessionContext>;
}
