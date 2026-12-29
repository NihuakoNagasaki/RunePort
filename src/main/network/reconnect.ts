export const RECOVERY_MS = 5 * 60 * 1000;
const DELAYS = [1000, 2000, 5000, 10000, 15000];

// A definitive refusal must not be retried as a network error.
export class SessionEnded extends Error {}

export class Recovery {
  private timer?: NodeJS.Timeout;
  private limit?: NodeJS.Timeout;
  private current?: RecoveryState;
  constructor(
    private readonly attempt: () => Promise<boolean>,
    private readonly end: (reason: string) => void,
    private readonly changed: () => void = () => {},
  ) {}

  get state() {
    return this.current && { ...this.current };
  }
  start() {
    if (this.current) return;
    this.current = { attempt: 0, nextAt: 0, expiresAt: Date.now() + RECOVERY_MS };
    this.limit = setTimeout(() => this.expire(), RECOVERY_MS);
    this.schedule();
  }
  private schedule() {
    const current = this.current!;
    const delay = DELAYS[Math.min(current.attempt, DELAYS.length - 1)];
    current.nextAt = Date.now() + delay;
    this.timer = setTimeout(() => this.retryNow(), delay);
    this.changed();
  }
  retryNow() {
    const current = this.current;
    if (!current || !current.nextAt) return;
    if (Date.now() >= current.expiresAt) return this.expire();
    clearTimeout(this.timer);
    current.nextAt = 0;
    current.attempt++;
    this.changed();
    void this.run(current);
  }
  private async run(current: RecoveryState) {
    let ok = false;
    try {
      ok = await this.attempt();
    } catch (e) {
      if (current !== this.current) return;
      if (e instanceof SessionEnded) {
        this.stop();
        this.end(e.message);
        return;
      }
    }
    if (current !== this.current) return;
    if (Date.now() >= current.expiresAt) return this.expire();
    if (ok) this.stop();
    else this.schedule();
  }
  private expire() {
    if (!this.current) return;
    this.stop();
    this.end('За пять минут восстановить связь не удалось.');
  }
  stop() {
    if (!this.current) return;
    clearTimeout(this.timer);
    clearTimeout(this.limit);
    this.current = undefined;
    this.changed();
  }
}
