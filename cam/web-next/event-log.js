const batchSize = 32;
const bufferSize = 4 * batchSize;
const flushDelayMs = 100;
const seekTimeoutMs = 3000;

export class ClientEventLog {
  queue = [];

  constructor(send) {
    this.send = send;
  }

  record(revision, event, fields) {
    if (this.queue.length === bufferSize) this.queue.shift();
    this.queue.push({event,revision,...fields});
    if (!this.timer && !this.sending) this.timer = setTimeout(() => this.flush(),flushDelayMs);
  }

  flush(unloading = false) {
    clearTimeout(this.timer);
    this.timer = undefined;
    if (unloading) {
      while (this.queue.length) void this.send(this.queue.splice(0,batchSize)).catch(() => {});
      return;
    }
    if (this.sending || !this.queue.length) return;
    this.sending = true;
    void this.send(this.queue.splice(0,batchSize)).catch(() => {}).finally(() => {
      this.sending = false;
      this.flush();
    });
  }
}

export function errorFields(stage, error) {
  const status = error?.status;
  return {stage,status:Number.isInteger(status) && (status === 0 || status >= 100 && status <= 599) ? status : undefined};
}

export class SeekLog {
  nextId = 0;

  begin(log, revision, head, total, origin) {
    if (this.pending) this.finish('seek_superseded');
    if (!log || head.index < 0) return;
    const fields = {seek_id:++this.nextId,target_time:head.time,move_index:head.index,move_total:total,origin};
    const started = performance.now();
    const timer = setTimeout(() => this.finish('seek_timeout'),seekTimeoutMs);
    this.pending = {log,revision,head,fields,started,timer};
    log.record(revision,'seek_requested',{...fields,elapsed_ms:0});
  }

  drawn(head) {
    if (!this.pending) return;
    this.finish(this.pending.head === head ? 'seek_completed' : 'seek_superseded');
  }

  finish(event) {
    if (!this.pending) return;
    const {log,revision,fields,started,timer} = this.pending;
    this.pending = undefined;
    clearTimeout(timer);
    const elapsed_ms = Math.round(performance.now() - started);
    log.record(revision,event === 'seek_completed' && elapsed_ms >= seekTimeoutMs ? 'seek_timeout' : event,
      {...fields,elapsed_ms});
  }
}
