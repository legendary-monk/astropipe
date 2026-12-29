// Typed calls into a worker. An ArrayBuffer moves without a copy; everything else is copied.
import type { Api } from "./worker";

export type Request = { id: number; name: keyof Api; args: unknown[] };
export type Reply = { id: number; value: unknown } | { id: number; error: string; crash: boolean };

export class WorkerError extends Error {
  constructor(message: string, readonly crash: boolean) {
    super(message);
  }
}

export class Remote {
  private worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  private waiting = new Map<number, { resolve: (v: never) => void; reject: (e: Error) => void }>();
  private next = 0;
  private closed: WorkerError | undefined;

  constructor() {
    this.worker.onmessage = ({ data }: MessageEvent<Reply>) => {
      const call = this.waiting.get(data.id);
      this.waiting.delete(data.id);
      if ("error" in data) call?.reject(new WorkerError(data.error, data.crash));
      else call?.resolve(data.value as never);
    };
    // A worker that did not start, or that ended by itself, never answers again.
    this.worker.onerror = (e) => this.end(new WorkerError(e.message || "A worker could not start.", true));
  }

  call<K extends keyof Api>(name: K, ...args: Parameters<Api[K]>): Promise<Awaited<ReturnType<Api[K]>>> {
    return new Promise((resolve, reject) => {
      if (this.closed) return reject(this.closed);
      const id = this.next++;
      this.waiting.set(id, { resolve, reject });
      this.worker.postMessage({ id, name, args } satisfies Request, args.filter((a) => a instanceof ArrayBuffer));
    });
  }

  close(reason = "Stopped") {
    this.end(new WorkerError(reason, false));
  }

  /** All calls fail from now on, also those that come later. The first reason stays. */
  private end(e: WorkerError) {
    this.worker.terminate();
    this.closed ??= e;
    this.waiting.forEach((w) => w.reject(e));
    this.waiting.clear();
  }
}
