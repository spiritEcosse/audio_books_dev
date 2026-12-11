type Job = () => Promise<void>;

/**
 * Delayed saving where only the latest job matters: jobs run one at a time, and `flush` leaves nothing unsaved.
 */
export class Autosave {
  private pending: Job | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private tail: Promise<void> = Promise.resolve();
  private failure: { readonly job: Job; readonly error: unknown } | null = null;

  /** Raised by `forgetFailure`: jobs started before it can no longer block a flush. */
  private epoch = 0;

  constructor(private readonly delayMs: number) {}

  /** For when there is nothing to save any more: a failed save, also one still running, is not kept. */
  forgetFailure(): void {
    this.epoch += 1;
    this.failure = null;
  }

  schedule(job: Job): void {
    this.pending = job;
    this.failure = null;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.start(), this.delayMs);
  }

  /** Saves now what is waiting, retrying a failed save; rejects with its error if it fails. */
  async flush(): Promise<void> {
    this.pending ??= this.failure?.job ?? null;
    do {
      await this.start();
    } while (this.pending);
    if (this.failure) throw this.failure.error;
  }

  /** Starts the waiting job, if any, after those already running. Never rejects. */
  private start(): Promise<void> {
    clearTimeout(this.timer);
    const job = this.pending;
    if (!job) return this.tail;
    this.pending = null;
    const epoch = this.epoch;
    this.tail = this.tail.then(job).then(
      () => {
        this.failure = null;
      },
      (error: unknown) => {
        if (epoch === this.epoch) this.failure = { job, error };
      },
    );
    return this.tail;
  }
}
