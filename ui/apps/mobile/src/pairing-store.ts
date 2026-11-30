// Where the phone keeps its pairing: the device's encrypted storage, readable only while
// the phone is unlocked and never moved to another device by a backup.
import * as SecureStore from "expo-secure-store";
import { parsePairing, type Pairing } from "./pairing";

const KEY = "argus.pairing";
const OPTIONS = { keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY };

export async function loadPairing(): Promise<Pairing | null> {
  return parsePairing(await SecureStore.getItemAsync(KEY, OPTIONS));
}

export async function savePairing(pairing: Pairing): Promise<void> {
  await SecureStore.setItemAsync(KEY, JSON.stringify(pairing), OPTIONS);
}

export async function clearPairing(): Promise<void> {
  await SecureStore.deleteItemAsync(KEY, OPTIONS);
}
