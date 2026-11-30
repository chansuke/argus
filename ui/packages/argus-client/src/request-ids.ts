/**
 * Client-minted request ids. The host does a command with a known id nothing more, so the
 * id of a command that may or may not have arrived must be reused when it is sent again.
 */
export class RequestIds {
  readonly #pending = new Map<string, string>();
  readonly #mint: () => string;

  constructor(mint: () => string = requestId) {
    this.#mint = mint;
  }

  /** The id for `what`: the same one until `done`. */
  of(what: unknown): string {
    const key = JSON.stringify(what);
    const id = this.#pending.get(key) ?? this.#mint();
    this.#pending.set(key, id);
    return id;
  }

  /** The host answered: the same words sent again are a new command. */
  done(what: unknown): void {
    this.#pending.delete(JSON.stringify(what));
  }
}

/** Not `crypto.randomUUID`: React Native has no `crypto`. Only uniqueness matters here;
 * an id is not a secret. */
export function requestId(): string {
  const part = () => Math.floor(Math.random() * 0x1_0000_0000).toString(16).padStart(8, "0");
  return `ui-${Date.now().toString(16)}-${part()}${part()}${part()}${part()}`;
}
