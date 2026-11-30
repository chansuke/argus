/** The host's phone listener, and this phone's entry in its settings (`phone.devices`). */
export interface Pairing {
  url: string;
  token: string;
}

/** `null` for anything but a stored pairing. */
export function parsePairing(text: string | null): Pairing | null {
  if (text === null) return null;
  try {
    const v: unknown = JSON.parse(text);
    if (typeof v !== "object" || v === null || !("url" in v) || !("token" in v)) return null;
    return typeof v.url === "string" && typeof v.token === "string" ? { url: v.url, token: v.token } : null;
  } catch {
    return null;
  }
}
