// Reuses one worker across profile switches; terminates on fatal error or timeout.
export class EngineClient {
  constructor({ createWorker, onProgress = () => {}, onError = () => {}, timeoutMs = 30000 }) {
    Object.assign(this, { createWorker, onProgress, onError, timeoutMs });
    this.worker = null;
    this.pending = new Map();
    this.sequence = 0;
    this.generation = 0;
  }

  cancelPending(reason = new Error('Model changed')) {
    this.generation++;
    for (const request of this.pending.values()) {
      clearTimeout(request.timer);
      request.reject(reason);
    }
    this.pending.clear();
  }

  reset(reason = new Error('Model changed')) {
    this.worker?.terminate();
    this.worker = null;
    this.cancelPending(reason);
  }

  ensureWorker() {
    if (this.worker) return this.worker;
    const worker = this.createWorker();
    this.worker = worker;
    const fail = (error) => {
      if (this.worker !== worker) return;
      this.reset(error);
      this.onError(error);
    };
    worker.onmessage = ({ data }) => {
      if (this.worker !== worker) return;
      if (data.type === 'progress') { this.onProgress(data); return; }
      if (data.type !== 'res') return;
      const request = this.pending.get(data.id);
      if (!request) return;
      this.pending.delete(data.id);
      clearTimeout(request.timer);
      if (data.error) request.reject(new Error(data.error));
      else request.resolve(data.canceled ? null : data.result);
    };
    worker.onerror = (event) => fail(new Error(event.message || 'Engine worker failed'));
    worker.onmessageerror = () => fail(new Error('Engine response could not be read'));
    return worker;
  }

  call(message, { timeoutMs = this.timeoutMs } = {}) {
    return new Promise((resolve, reject) => {
      const worker = this.ensureWorker(), id = ++this.sequence;
      const timer = setTimeout(() => {
        if (!this.pending.has(id)) return;
        const error = new Error('Engine timed out. Select the status button to retry.');
        this.reset(error);
        this.onError(error);
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      try { worker.postMessage({ ...message, id }); }
      catch (error) {
        this.pending.delete(id);
        clearTimeout(timer);
        reject(error);
      }
    });
  }
}
