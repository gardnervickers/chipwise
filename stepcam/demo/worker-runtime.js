import { requireStepImportAdmission } from "./step-unit-policy.js";
import { validateProfileSnapshot } from "./profile-store.js";

// Serialized worker requests share one immutable extraction. A new load revokes
// it synchronously, even if initialization or a prior digest is still pending.
export function createPipelineRuntime({ ready, IntentEngine, process, extractionIdentity, digest }) {
  let part = null, epoch = 0, queue = Promise.resolve();
  return function dispatch(message) {
    const { id, name, bytes, overrides, plan, source } = message;
    const requestedProfile = message.profileSnapshot == null ? null : structuredClone(message.profileSnapshot);
    const loading = bytes != null;
    if (loading) { epoch += 1; part = null; }
    const requestEpoch = epoch;
    const run = async () => {
      try {
        const toolsText = await ready();
        if (requestEpoch !== epoch) throw new Error("A newer STEP load superseded this request");
        if (plan != null && (typeof plan!=="object" || Array.isArray(plan))) throw new Error("Planning options must be an object");
        if (overrides != null && (typeof overrides!=="object" || Array.isArray(overrides))) throw new Error("Operation overrides must be an object");
        const profile = requestedProfile == null ? null : await validateProfileSnapshot(requestedProfile);
        if (requestEpoch !== epoch) throw new Error("A newer STEP load superseded this request");
        const tools = profile?.library ?? JSON.parse(toolsText);
        if (loading) {
          const input = new Uint8Array(bytes);
          const sha256 = await digest(input);
          if (requestEpoch !== epoch) throw new Error("A newer STEP load superseded this request");
          const parts = JSON.parse(IntentEngine.parts(name, input));
          if (!parts.length) throw new Error("STEP file contains no parts");
          const largest = parts.reduce((a,b) => b.faces > a.faces ? b : a);
          const engine = IntentEngine.openPart(name,input,largest.part);
          let snapshot;
          try { snapshot = JSON.parse(engine.snapshot()); } finally { engine.free(); }
          const { analysis, mesh, provenance } = snapshot;
          if (JSON.stringify(analysis?.binding) !== JSON.stringify(mesh?.binding)) {
            throw new Error("Native mesh and analysis belong to different sources or selected parts");
          }
          const boundSource = Object.freeze({ sha256, part: largest.part });
          requireStepImportAdmission({ detection:{ analysis, provenance, extractionIdentity },
            source:{ contentHash:sha256,selectedPart:largest.part } });
          part = Object.freeze({ name, source:boundSource, epoch:requestEpoch, analysis, mesh,
            analysisText:JSON.stringify(analysis),meshText:JSON.stringify(mesh),
            notice:parts.length>1 ? `This file has ${parts.length} parts: showing its largest, ${largest.name}.` : null });
        } else {
          if (!part || part.epoch !== requestEpoch) throw new Error("No qualified STEP part is open; load a file before replanning");
          if (!source || source.sha256 !== part.source.sha256 || String(source.part) !== String(part.source.part)) {
            throw new Error("Replan source differs from the currently loaded STEP bytes or selected part");
          }
        }
        if (!part || part.epoch !== epoch) throw new Error("The STEP source is no longer current");
        const active = part, started = performance.now();
        const library = JSON.stringify({ ...tools, ...(profile ? { setup_profiles:profile.setupProfiles } : {}),
          plan:{ ...(tools.plan||{}),...(plan||{}) },overrides:overrides??{} });
        const out = JSON.parse(process(active.analysisText,active.meshText,library));
        return { id,data:{ name:active.name,notice:active.notice,source:active.source,analysis:active.analysis,mesh:active.mesh,
          tools:[...new Map([tools,...Object.values(profile?.setupProfiles??{})].flatMap(library=>library.tools).map(tool=>[tool.id,tool])).values()],
          machine:tools.machine,toolLibrary:{...tools,tools:undefined},
          profileSnapshotId:profile?.id??null,profileBindings:profile?.bindings??null,ms:performance.now()-started,...out } };
      } catch (error) {
        // A failed new load cannot leave a previous part available to replan.
        if (loading && requestEpoch === epoch) part = null;
        return { id,error:String(error?.message ?? error) };
      }
    };
    const result = queue.then(run,run);
    queue = result.then(() => undefined,() => undefined);
    return result;
  };
}
