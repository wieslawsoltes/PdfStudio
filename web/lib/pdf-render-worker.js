/** One PDF.js worker for the lifetime of the renderer module.
 *
 * Passing this worker explicitly to getDocument leaves ownership here: each
 * loading task still terminates its own document transport when destroyed, but
 * does not terminate the shared worker. The owner retains no document objects.
 * A caller cancelling a load must never destroy this shared worker.
 */
export class SharedPdfWorker {
  #create;
  #entry = null;
  #starts = 0;
  #failures = 0;

  constructor(create) {
    this.#create = create;
  }

  get() {
    if (this.#entry && !this.#entry.worker?.destroyed) return this.#entry.promise;
    const entry = { worker: null, ready: false, promise: null };
    this.#entry = entry;
    this.#starts++;
    entry.promise = Promise.resolve()
      .then(this.#create)
      .then(async (worker) => {
        entry.worker = worker;
        await worker.promise;
        if (worker.destroyed) throw new Error('PDF renderer worker was destroyed.');
        entry.ready = true;
        return worker;
      })
      .catch((error) => {
        if (this.#entry === entry) this.#entry = null;
        this.#failures++;
        try {
          entry.worker?.destroy();
        } catch {
          // Keep the initialization error; the failed instance is never reused.
        }
        throw error;
      });
    return entry.promise;
  }

  snapshot() {
    return {
      workerStarts: this.#starts,
      workerFailures: this.#failures,
      workerReady: !!(this.#entry?.ready && !this.#entry.worker.destroyed),
    };
  }
}
