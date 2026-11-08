// Prints archive retention status and the realm's simulation reservation across live sessions.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview node apps/web/tools/debug-live.mjs
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inProcessClientFactory, load, site } from "../tests/site.mjs";

const { openLiveSession } = await load("src/session.js");
const { simulationMemoryUsage } = await load("compute/simulation-session.js");
const fetchImpl = async (url) => {
  try { return new Response(readFileSync(join(site, new URL(url).pathname))); } catch { return new Response("missing", { status: 404 }); }
};
for (let i = 0; i < 4; i++) {
  const s = await openLiveSession({ base: new URL("http://site.test/"), fetchImpl, storage: null, createClient: await inProcessClientFactory() });
  const run = await s.generate();
  const sim = s.outcome?.simulation;
  console.log(i, run.status, sim?.status, sim?.reason ?? "", JSON.stringify(simulationMemoryUsage()));
  s.dispose();
  console.log("  after dispose", JSON.stringify(simulationMemoryUsage()));
}
