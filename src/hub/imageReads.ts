/** Paces reading each session's images: one read at a time and at most one
 * every `every` ms. A change meanwhile leads to one more read afterwards, so
 * the last change is always read and an older reply never lands on a newer. */
export class ImageReads {
  private sessions = new Map<string, { running: boolean; again: boolean; waiting: boolean; ended: number }>();

  constructor(
    private read: (key: string) => Promise<unknown>,
    private every = 3000,
  ) {}

  /** A session was selected, or its transcript grew. */
  changed(key: string) {
    let session = this.sessions.get(key);
    if (!session) this.sessions.set(key, (session = { running: false, again: false, waiting: false, ended: 0 }));
    const s = session;
    if (s.running) {
      s.again = true;
      return;
    }
    if (s.waiting) return;
    s.waiting = true;
    setTimeout(
      async () => {
        s.waiting = false;
        s.running = true;
        await this.read(key).catch(console.error);
        s.running = false;
        s.ended = Date.now();
        if (s.again) {
          s.again = false;
          this.changed(key);
        }
      },
      Math.max(0, s.ended + this.every - Date.now()),
    );
  }
}
