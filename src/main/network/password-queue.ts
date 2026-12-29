type Check = {
  verify: () => Promise<boolean>;
  cancelled: () => boolean;
  done: (result: boolean | 'busy') => void;
  fail: (error: unknown) => void;
};

// Bounded global FIFO; at most two memory-expensive scrypt calls and six
// failed attempts per minute, including reservations for checks in flight.
export class PasswordQueue {
  private queue: Check[] = [];
  private checking = 0;
  private failures: number[] = [];
  private closed = false;

  check(verify: () => Promise<boolean>, cancelled: () => boolean): Promise<boolean | 'busy'> {
    if (this.closed || cancelled() || this.queue.length >= 12) return Promise.resolve('busy');
    return new Promise((done, fail) => {
      this.queue.push({ verify, cancelled, done, fail });
      this.pump();
    });
  }

  private pump() {
    this.failures = this.failures.filter((t) => t > Date.now() - 60000);
    while (this.queue.length) {
      const first = this.queue[0];
      if (this.closed || first.cancelled() || this.failures.length >= 6) {
        this.queue.shift()!.done('busy');
        continue;
      }
      if (this.checking >= 2 || this.failures.length + this.checking >= 6) return;
      this.queue.shift();
      this.checking++;
      void Promise.resolve()
        .then(first.verify)
        .then((ok) => {
          if (!ok) this.failures.push(Date.now());
          first.done(ok);
        }, first.fail)
        .finally(() => {
          this.checking--;
          this.pump();
        });
    }
  }

  close() {
    this.closed = true;
    this.pump();
  }
}
