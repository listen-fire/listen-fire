// A bounded concurrency queue. It imports nothing of Node: modules built as
// WebAssembly components use it too, and a component has no Node.

type Worker<Response, T extends () => Promise<Response>> = {
  job: T;
  resolve?: (value: Response) => unknown;
  reject?: (error: Error) => unknown;
};

class Queue<
  Response,
  Job extends () => Promise<Response> = () => Promise<Response>,
> {
  concurrency: number;
  currentWorkers: Map<Worker<Response, Job>, true> = new Map();
  queuedWorkers: Worker<Response, Job>[] = [];
  #waitingForEmpty: Array<() => void> = [];

  constructor({ concurrency }: { concurrency: number }) {
    this.concurrency = concurrency;
  }

  clear() {
    this.currentWorkers.clear();
    this.queuedWorkers = [];
    this.#emptied();
  }

  async enqueue(job: Job) {
    return new Promise<Response>((resolve, reject) => {
      this.queuedWorkers.push({ job, resolve, reject });
      this.tryRun();
    });
  }

  complete(worker: Worker<Response, Job>) {
    this.currentWorkers.delete(worker);
    this.tryRun();
  }

  tryRun() {
    if (!this.queuedWorkers.length && !this.currentWorkers.size) {
      this.#emptied();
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
        this.#waitingForEmpty.push(resolve);
      }
    });
  }

  #emptied() {
    const waiting = this.#waitingForEmpty;
    this.#waitingForEmpty = [];
    for (const resolve of waiting) resolve();
  }
}

export { Queue };
