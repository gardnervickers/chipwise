// Native extraction owns units. The host pins one qualified JS/WASM pair.
import initSpecify, { IntentEngine } from "./specify/specify_core_wasm.js";
import initCam, { process } from "./step2cam/step2cam.js";
import { SPECIFY_ARTIFACT_IDENTITY } from "./specify/artifact-identity.js";
import { createPipelineRuntime } from "./worker-runtime.js";

const ready = Promise.all([initSpecify(), initCam(), fetch("tools.json").then((r) => {
  if (!r.ok) throw new Error(`Tool library: HTTP ${r.status}`);
  return r.text();
})]);
const dispatch = createPipelineRuntime({
  ready: async () => (await ready)[2], IntentEngine, process,
  extractionIdentity: SPECIFY_ARTIFACT_IDENTITY,
  digest: async (bytes) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))]
    .map((byte) => byte.toString(16).padStart(2,"0")).join(""),
});
self.onmessage = ({ data }) => { dispatch(data).then((result) => self.postMessage(result)); };
