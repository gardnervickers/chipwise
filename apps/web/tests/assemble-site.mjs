// Assembles a site like the integration build, for previewing this worktree:
//   node apps/web/tests/assemble-site.mjs <chipwise checkout> <out dir> [<built site with step2cam/>]
// The checkout supplies packages/project, packages/browser-compute and tests/fixtures. The real
// engine also needs a built WASM: pass a site the integration build produced (it supplies
// step2cam/, specify/, build-info.json and tools.json). Without one the page reports that the
// real engine cannot start; ?demo opens the illustrative shell.
// Then serve <out dir> over HTTP (ES modules and workers need it).
import { cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const [repo, out, engine] = process.argv.slice(2);
if (!repo || !out) throw new Error("usage: assemble-site.mjs <checkout> <out dir> [<built site>]");
const web = fileURLToPath(new URL("..", import.meta.url));
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
cpSync(join(web, "index.html"), join(out, "index.html"));
cpSync(join(web, "src"), join(out, "src"), { recursive: true });
cpSync(join(repo, "packages/project"), join(out, "project"), { recursive: true });
cpSync(join(repo, "packages/browser-compute"), join(out, "compute"), { recursive: true });
cpSync(join(repo, "tests/fixtures/browser-cam"), join(out, "samples"), { recursive: true });
for (const name of ["plate.step", "plate.analysis.json", "plate.mesh.json"]) cpSync(join(repo, "tests/fixtures", name), join(out, name));
if (engine) {
  for (const name of ["step2cam", "specify", "build-info.json", "tools.json"]) {
    if (existsSync(join(engine, name))) cpSync(join(engine, name), join(out, name), { recursive: true });
  }
} else if (existsSync(join(repo, "demo/tools.json"))) {
  cpSync(join(repo, "demo/tools.json"), join(out, "tools.json"));
}
console.log(`Assembled ${out}${engine ? ` with the engine from ${engine}` : " without an engine build"}`);
