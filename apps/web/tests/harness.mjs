// Assembles the integrated site layout (src/ beside project/ and compute/) in a temporary
// directory, so the tests import exactly the paths the browser will. The canonical project
// model comes from packages/project and the compute client from packages/browser-compute, or
// from CHIPWISE_PROJECT_DIR / CHIPWISE_COMPUTE_DIR when they live elsewhere.
import { cpSync, existsSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const web = fileURLToPath(new URL("..", import.meta.url));
export const projectDir = process.env.CHIPWISE_PROJECT_DIR || fileURLToPath(new URL("../../../packages/project/", import.meta.url));
export const computeDir = process.env.CHIPWISE_COMPUTE_DIR || join(projectDir, "..", "browser-compute");
// The checkout whose tests/fixtures and examples hold the frozen sample inputs.
export const checkoutDir = join(projectDir, "..", "..");

export function assembleSite() {
  if (!existsSync(join(projectDir, "index.js"))) throw new Error(`Canonical project model not found in ${projectDir}. Set CHIPWISE_PROJECT_DIR to the packages/project directory.`);
  if (!existsSync(join(computeDir, "client.js"))) throw new Error(`Compute client not found in ${computeDir}. Set CHIPWISE_COMPUTE_DIR to the packages/browser-compute directory.`);
  const root = mkdtempSync(join(tmpdir(), "chipwise-web-"));
  cpSync(join(web, "src"), join(root, "src"), { recursive: true });
  if (existsSync(join(web, "index.html"))) cpSync(join(web, "index.html"), join(root, "index.html"));
  cpSync(projectDir, join(root, "project"), { recursive: true });
  cpSync(computeDir, join(root, "compute"), { recursive: true });
  return root;
}

const site = assembleSite();
export const load = (path) => import(pathToFileURL(join(site, path)).href);

// Timers the test drives by hand; promise callbacks are flushed after each timer.
export class FakeTimers {
  constructor() { this.t = 0; this.q = []; this.seq = 0; this.now = () => this.t; }
  setTimeout(fn, ms = 0) { const id = ++this.seq; this.q.push({ id, at: this.t + ms, fn }); return id; }
  clearTimeout(id) { this.q = this.q.filter((x) => x.id !== id); }
  async advance(ms) {
    const end = this.t + ms;
    await flush();
    for (;;) {
      this.q.sort((a, b) => a.at - b.at || a.id - b.id);
      const next = this.q[0];
      if (!next || next.at > end) break;
      this.q.shift();
      this.t = next.at;
      next.fn();
      await flush();
    }
    this.t = end;
    await flush();
  }
}

export const flush = () => new Promise((resolve) => setImmediate(resolve));

export class MemoryStorage {
  constructor() { this.map = new Map(); }
  getItem(k) { return this.map.has(k) ? this.map.get(k) : null; }
  setItem(k, v) { this.map.set(k, String(v)); }
  removeItem(k) { this.map.delete(k); }
}
