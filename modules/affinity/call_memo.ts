// What one call of the module has already read from Affinity. A record read
// once in a call is read again by the write that follows it; the memo answers
// that second read, and each write forgets the answers it made wrong.
//
// It lives as long as one client, and a client lives for one call of the module
// (`affinityAdapterPerCall`). A call cannot learn which run it belongs to (a
// component's call carries no run scope), so nothing read in one call answers
// another: inside a call the only hand that changed Affinity's records is the
// call's own, and it knows what it wrote.

export class CallMemo {
  private readonly reads = new Map<string, Promise<unknown>>();

  /** Answer `key` from this call's reads, or read it and remember. The promise
   *  is kept, so callers asking at the same moment share one request. */
  read<T>(key: string, load: () => Promise<T>): Promise<T> {
    const hit = this.reads.get(key);
    // Every promise under a key was filed by a read or fill of that key's type.
    if (hit) return hit as Promise<T>;
    // A failed read is not an answer: remembering it would serve the failure
    // to every later caller and never ask again.
    const pending: Promise<T> = load().catch((err) => {
      if (this.reads.get(key) === pending) this.reads.delete(key);
      throw err;
    });
    this.reads.set(key, pending);
    return pending;
  }

  /** File a record Affinity handed back (a write's own answer), so the next read of it sends nothing. */
  fill(key: string, value: unknown): void {
    this.reads.set(key, Promise.resolve(value));
  }

  forget(...keys: string[]): void {
    for (const key of keys) this.reads.delete(key);
  }

  forgetUnder(prefix: string): void {
    for (const key of [...this.reads.keys()]) {
      if (key.startsWith(prefix)) this.reads.delete(key);
    }
  }
}
