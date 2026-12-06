// A bounded concurrency queue: at most `concurrency` jobs in flight, the rest
// waiting. It says what happens as Node's EventEmitter would ('enqueue' and
// 'complete' with the job, 'error' with `{ error, job }`, 'empty'), through
// an emitter of its own: modules built as WebAssembly components use the
// queue too, and a component has no Node.

type Worker<Response, T extends () => Promise<Response>> = {
  job: T;
  resolve?: (value: Response) => unknown;
  reject?: (error: Error) => unknown;
};

// Declared as a method so a listener may name the arguments its event
// carries (`(job) => ...`), as EventEmitter's listeners do.
type Listener = { listen(...args: unknown[]): void }['listen'];

/** The part of Node's EventEmitter a queue's callers use. Unlike Node's, an
 *  'error' with no listener is not thrown. */
class QueueEvents {
  #listeners = new Map<string | symbol, Array<{ listener: Listener; once: boolean }>>();

  on(event: string | symbol, listener: Listener): this {
    return this.#add(event, listener, false);
  }

  addListener(event: string | symbol, listener: Listener): this {
    return this.#add(event, listener, false);
  }

  once(event: string | symbol, listener: Listener): this {
    return this.#add(event, listener, true);
  }

  off(event: string | symbol, listener: Listener): this {
    const listening = this.#listeners.get(event) ?? [];
    // The latest added goes first, as with EventEmitter.
    const at = listening.map((each) => each.listener).lastIndexOf(listener);
    if (at >= 0) listening.splice(at, 1);
    return this;
  }

  removeListener(event: string | symbol, listener: Listener): this {
    return this.off(event, listener);
  }

  removeAllListeners(event?: string | symbol): this {
    if (event === undefined) this.#listeners.clear();
    else this.#listeners.delete(event);
    return this;
  }

  listenerCount(event: string | symbol): number {
    return this.#listeners.get(event)?.length ?? 0;
  }

  emit(event: string | symbol, ...args: unknown[]): boolean {
    const listening = this.#listeners.get(event);
    if (listening === undefined || listening.length === 0) return false;
    for (const each of [...listening]) {
      if (each.once) this.off(event, each.listener);
      Reflect.apply(each.listener, this, args);
    }
    return true;
  }

  #add(event: string | symbol, listener: Listener, once: boolean): this {
    const listening = this.#listeners.get(event) ?? [];
    listening.push({ listener, once });
    this.#listeners.set(event, listening);
    return this;
  }
}

class Queue<
  Response,
  Job extends () => Promise<Response> = () => Promise<Response>,
> extends QueueEvents {
  concurrency: number;
  currentWorkers: Map<Worker<Response, Job>, true> = new Map();
  queuedWorkers: Worker<Response, Job>[] = [];

  constructor({ concurrency }: { concurrency: number }) {
    super();
    this.concurrency = concurrency;
    // Kept from when the queue was an EventEmitter, which throws an 'error'
    // no one listens to: a caller still counts one listener for it.
    this.on('error', () => {});
  }

  clear() {
    this.currentWorkers.clear();
    this.queuedWorkers = [];
    this.emit('empty');
  }

  async enqueue(job: Job) {
    return new Promise<Response>((resolve, reject) => {
      this.queuedWorkers.push({ job, resolve, reject });
      this.emit('enqueue', job);
      this.tryRun();
    });
  }

  complete(worker: Worker<Response, Job>) {
    this.currentWorkers.delete(worker);
    this.emit('complete', worker.job);
    this.tryRun();
  }

  tryRun() {
    if (!this.queuedWorkers.length && !this.currentWorkers.size) {
      this.emit('empty');
    }

    if (this.currentWorkers.size < this.concurrency) {
      const worker = this.queuedWorkers.shift();
      if (worker) {
        this.currentWorkers.set(worker, true);
        worker
          .job()
          .then((response) => {
            worker.resolve?.(response);
          })
          .catch((error) => {
            this.emit('error', { error, job: worker.job });
            worker.reject?.(error);
          })
          .finally(() => this.complete(worker));
      }
    }
  }

  waitUntilEmpty() {
    return new Promise<void>((resolve) => {
      if (!this.queuedWorkers.length && !this.currentWorkers.size) {
        resolve();
      } else {
        this.once('empty', () => {
          resolve();
        });
      }
    });
  }
}

export { Queue };
