// Prints the recorded timeline's band durations and track layout at common widths.
//   nix develop -c node apps/web/tools/inspect-bands.mjs
import { openSession, load } from "../tests/site.mjs";

const T = await load("src/model/timeline.js");
const L = await load("src/model/labels.js");
for (const id of ["sample", "no-parallels"]) {
  const s = await openSession({ scenarioId: id });
  const tl = s.outcome.timeline;
  console.log(id, "total", tl.total.time.toFixed(1), "s", tl.n, "motions");
  for (const b of tl.bands) {
    const op = s.document.operations.find((o) => o.id === b.opId);
    console.log("  ", L.opTitle(s.document, op, s.outcome.result).padEnd(28), "motions", String(b.end - b.start).padStart(5),
      "time", (tl.cum.time[b.end] - tl.cum.time[b.start]).toFixed(1).padStart(7), "s");
  }
  for (const w of [660, 800]) {
    const layout = T.layoutTrack(tl, "time", w - 32);
    console.log("   width", w, layout.bands.map((b) => b.w.toFixed(0)).join(" "), "stubs", layout.stubs.map((x) => x.w).join(" "));
  }
  s.dispose();
}
