import { Body, Panel } from "./parts";
import { useSession } from "./session";

/** Says when what is on screen may be old. Commands fail until the connection is back. */
export function ConnectionNote() {
  const { connection } = useSession();
  if (connection === "connected") return null;
  const text = {
    connecting: "Connecting…",
    offline: "Offline. What you see may be out of date.",
    refused: "The host closed the connection. Check the pairing token, or pair again.",
  }[connection];
  return (
    <Panel tone={connection === "connecting" ? "plain" : "bad"}>
      <Body>{text}</Body>
    </Panel>
  );
}
