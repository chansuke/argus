// A browser has no encrypted storage, so a pairing there lasts until the page closes. The
// browser build is only for checking the screens without a device.
import type { Pairing } from "./pairing";

let current: Pairing | null = null;

export function loadPairing(): Promise<Pairing | null> {
  return Promise.resolve(current);
}

export function savePairing(pairing: Pairing): Promise<void> {
  current = pairing;
  return Promise.resolve();
}

export function clearPairing(): Promise<void> {
  current = null;
  return Promise.resolve();
}
