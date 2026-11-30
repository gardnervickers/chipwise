// Each cached program owns one instance of the CLI. Requests for that program
// are answered in pipe order, so a trace and a live seek can share its stock index.
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const maxPrograms = 4;
const maxBody = 32 * 1024 * 1024;
const maxChords = 200_000;
const idleMs = 10 * 60 * 1000;

export function engagementCommand() {
  const binary = process.env.CHIPWISE_ENGAGEMENT_BIN;
  if (binary) return { command: resolve(binary), args: [], cwd: root };
  const target = resolve(root, process.env.CARGO_TARGET_DIR || 'target');
  for (const profile of ['release', 'debug']) {
    const command = join(target, profile, 'chipwise-engagement');
    if (existsSync(command)) return { command, args: [], cwd: root };
  }
  return { command: 'cargo', args: ['run', '--locked', '--release', '--quiet', '-p', 'chipwise-engagement'], cwd: root };
}

class HttpError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}

class Program {
  constructor(onClose) {
    const { command, args, cwd } = engagementCommand();
    this.lastUsed = Date.now();
    this.pending = [];
    this.child = spawn(command, args, { cwd, stdio: ['pipe', 'pipe', 'inherit'] });
    this.onClose = onClose;
    this.child.on('error', (error) => this.close(`Could not start chipwise-engagement: ${error.message}`));
    this.child.on('close', (code) => this.close(`chipwise-engagement exited (code ${code}).`));
    this.child.stdin.on('error', (error) => this.close(`Engagement input closed: ${error.message}`));
    createInterface({ input: this.child.stdout }).on('line', (line) => {
      const pending = this.pending[0];
      if (!pending) return this.close('Unexpected native response.');
      let result;
      try { result = JSON.parse(line); }
      catch { return this.close('The engagement utility returned invalid JSON.'); }
      this.pending.shift();
      clearTimeout(pending.timeout);
      this.lastUsed = Date.now();
      if (result.error) pending.reject(new HttpError(400, result.error));
      else pending.resolve(result);
    });
  }

  run(value) {
    if (this.closed) throw new HttpError(404, 'Engagement program expired.');
    if (this.pending.length >= 16) throw new HttpError(429, 'Too many engagement batches are pending.');
    this.lastUsed = Date.now();
    const line = JSON.stringify(value) + '\n';
    return new Promise((resolve, reject) => {
      // An unusually expensive sample batch cannot keep a worker slot forever.
      // Allow a cold Cargo build more time than an already registered query.
      const timeout = setTimeout(() => this.close('Native engagement request timed out.'),
        value.moves ? 180_000 : 60_000);
      timeout.unref();
      this.pending.push({ resolve, reject, timeout });
      this.child.stdin.write(line);
    });
  }

  close(message = 'Engagement program closed.') {
    if (this.closed) return;
    this.closed = true;
    this.child.kill();
    for (const pending of this.pending.splice(0)) {
      clearTimeout(pending.timeout);
      pending.reject(new HttpError(503, message));
    }
    this.onClose();
  }
}

async function readJson(request, limit) {
  if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
    throw new HttpError(415, 'Expected application/json.');
  }
  if (Number(request.headers['content-length']) > limit) throw new HttpError(413, 'Engagement request exceeds the byte limit.');
  const chunks = [];
  let length = 0;
  for await (const chunk of request.iterator({ destroyOnReturn: false })) {
    length += chunk.length;
    if (length > limit) throw new HttpError(413, 'Engagement request exceeds the byte limit.');
    chunks.push(chunk);
  }
  try { return JSON.parse(Buffer.concat(chunks).toString('utf8')); }
  catch { throw new HttpError(400, 'Expected a JSON request body.'); }
}

export function engagementRoutes() {
  const programs = new Map();
  const timer = setInterval(() => {
    for (const program of programs.values()) {
      if (!program.pending.length && Date.now() - program.lastUsed >= idleMs) program.close();
    }
  }, 60_000);
  timer.unref();
  return async (path, request, response) => {
    const send = (code, value) => {
      response.writeHead(code, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
      response.end(JSON.stringify(value));
    };
    try {
      const host = request.headers.host || '';
      const origin = request.headers.origin;
      if (!/^(localhost|127\.0\.0\.1)(:\d+)?$/i.test(host) || (origin && origin !== `http://${host}`)) {
        throw new HttpError(403, 'Local same-origin requests only.');
      }
      if (request.method === 'DELETE' && path.startsWith('/engagement/program/')) {
        programs.get(path.slice('/engagement/program/'.length))?.close();
        return send(200, { ok: true });
      }
      if (request.method !== 'POST') throw new HttpError(405, 'Expected POST.');
      if (path === '/engagement/program') {
        const object = await readJson(request, maxBody);
        if (!Array.isArray(object?.moves)) throw new HttpError(400, 'Expected a moves array.');
        if (object.moves.length > maxChords || (Array.isArray(object.stock) && object.stock.length > 4096)) {
          throw new HttpError(413, 'An engagement program can contain up to 200,000 chords and 4,096 stock boxes.');
        }
        if (programs.size >= maxPrograms) {
          const available = [...programs.values()].filter((program) => !program.pending.length);
          if (!available.length) throw new HttpError(429, 'All engagement programs are busy.');
          available.sort((a, b) => a.lastUsed - b.lastUsed)[0].close();
        }
        const id = randomUUID();
        const program = new Program(() => programs.delete(id));
        programs.set(id, program);
        try {
          await program.run({ stock: object.stock, moves: object.moves, settings: object.settings, forceModels: object.forceModels });
          program.sectorsPerDetail = 4 * Math.ceil(90 / (object.settings?.angularStepDeg ?? 2));
        } catch (error) { program.close(); throw error; }
        return send(200, { id });
      }
      if (path === '/engagement/sample') {
        const object = await readJson(request, 64 * 1024);
        const program = programs.get(object?.id);
        if (!program) throw new HttpError(404, 'Engagement program expired.');
        if (!Array.isArray(object.samples) || object.samples.length > 256) {
          throw new HttpError(400, 'Supply an array of up to 256 samples per batch.');
        }
        if (object.samples.filter(s => s?.detail === true).length * program.sectorsPerDetail > 65_536) {
          throw new HttpError(413, 'Detailed angular output exceeds the batch size. Split the samples into smaller requests.');
        }
        return send(200, await program.run({ samples: object.samples }));
      }
      throw new HttpError(404, 'Unknown engagement endpoint.');
    } catch (error) {
      request.resume();
      return send(error.status || 500, { error: error.message });
    }
  };
}
