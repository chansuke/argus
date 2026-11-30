import { useState } from "react";
import type { Pairing } from "./pairing";
import { Body, Button, Field, Note, Screen } from "./parts";

export function PairScreen({ error, onPair }: { error: string | null; onPair: (p: Pairing) => Promise<void> }) {
  const [url, setUrl] = useState("");
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <Screen title="Pair with your computer" detail="Both devices must be on your tailnet.">
      <Field label="Host address" placeholder="http://100.101.102.103:7420" value={url} onChangeText={setUrl} autoCapitalize="none" autoCorrect={false} keyboardType="url" />
      <Field label="Pairing token" value={token} onChangeText={setToken} autoCapitalize="none" autoCorrect={false} secureTextEntry />
      <Note>Both are in the host&apos;s settings file, under “phone”. A paired phone can approve, merge, and answer permission prompts.</Note>
      {error !== null && <Body tone="bad">{error}</Body>}
      <Button
        main
        text="Pair"
        disabled={busy || url.trim() === "" || token.trim() === ""}
        onPress={() => {
          setBusy(true);
          void onPair({ url: url.trim(), token: token.trim() }).finally(() => {
            setBusy(false);
          });
        }}
      />
    </Screen>
  );
}
