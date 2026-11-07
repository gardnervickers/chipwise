// Everything happens here, in the visitor's browser: specify-core recognises the features,
// step2cam plans them and camlib makes and checks the toolpaths. Nothing is uploaded.
//
// A message with `bytes` opens a STEP file; one without re-plans the open file with new
// `overrides` (the changes made on the page, by operation id) and `plan` (stock and setup
// choices over the library's), skipping feature recognition.
import initSpecify, { IntentEngine } from "./specify/specify_core_wasm.js";
import initCam, { process } from "./step2cam/step2cam.js";

const ready = Promise.all([initSpecify(), initCam(), fetch("tools.json").then((r) => r.text())]);
let part = null;  // the open file: its name, notice, analysis and mesh, and their JSON

self.onmessage = async ({ data: { id, name, bytes, overrides, plan } }) => {
  try {
    const [, , toolsText] = await ready;
    const tools = JSON.parse(toolsText);
    if (bytes) {
      const input = new Uint8Array(bytes);
      // An assembly opens at its largest part.
      const parts = JSON.parse(IntentEngine.parts(name, input));
      const largest = parts.reduce((a, b) => (b.faces > a.faces ? b : a));
      const notice = parts.length > 1 ? `This file has ${parts.length} parts: showing its largest, ${largest.name}.` : null;
      const engine = IntentEngine.openPart(name, input, largest.part);
      let snapshot;
      try {
        snapshot = JSON.parse(engine.snapshot());
      } finally {
        engine.free();
      }
      const { analysis, mesh } = snapshot;
      part = { name, notice, analysis, mesh, analysisText: JSON.stringify(analysis), meshText: JSON.stringify(mesh) };
    }
    if (!part) throw new Error("no part is open");
    const started = performance.now();
    const library = JSON.stringify({ ...tools, plan: { ...(tools.plan || {}), ...(plan || {}) }, overrides: overrides || {} });
    const out = JSON.parse(process(part.analysisText, part.meshText, library));
    const { name: partName, notice, analysis, mesh } = part;
    self.postMessage({
      id,
      data: {
        name: partName, notice, analysis, mesh, tools: tools.tools, machine: tools.machine,
        toolLibrary: { ...tools, tools: undefined }, ms: performance.now() - started, ...out,
      },
    });
  } catch (error) {
    self.postMessage({ id, error: String(error?.message ?? error) });
  }
};
