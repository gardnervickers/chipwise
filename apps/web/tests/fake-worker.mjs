// A scripted stand-in for packages/browser-compute/worker.js, for driving the REAL compute
// client (client.js, pool.js, scheduler.js) in Node. It speaks the worker message protocol and
// echoes the engine stamps; its "NC" is a deterministic text derived from the plan it was
// given. It proves nothing about the engine; it lets the session's gating and cancellation be
// exercised against the actual client.
export function createFakeEngine({ detection, delayMs = 5 } = {}) {
  const engine = { delayMs, workers: 0, next: [], requests: [] };
  // engine.next: one-shot overrides for the next generation, e.g. { fail: "message" },
  // { ineligible: true }, { status: "incomplete" } (an emitted prefix, not exportable),
  // { noPrograms: true } or { hold: promise } (the finish task waits for it).
  engine.factory = () => {
    engine.workers++;
    const target = new EventTarget();
    const timers = new Set();
    let terminated = false;
    const reply = (msg, payload, error) => {
      const data = { protocolVersion: msg.protocolVersion, requestId: msg.requestId, projectRevision: msg.projectRevision,
        projectFingerprint: msg.projectFingerprint, projectId: msg.projectId, sourceHash: msg.sourceHash, generationId: msg.generationId,
        taskId: msg.taskId, ...(error ? { type: "error", error: { name: "Error", message: error, code: "ENGINE_REFUSED" } } : { type: "result", payload }) };
      if (!terminated) target.dispatchEvent(Object.assign(new Event("message"), { data }));
    };
    return Object.assign(target, {
      terminate() { terminated = true; for (const t of timers) clearTimeout(t); },
      postMessage(msg) {
        const run = async () => {
          const { action, payload } = msg;
          if (action === "detect") return reply(msg, { name: payload.name, analysis: structuredClone(detection.analysis), mesh: structuredClone(detection.mesh), notice: null });
          if (action === "prepare") {
            const stamp = payload.context.stamp;
            engine.requests.push({ stamp, plan: payload.context.plan, project: payload.context.project });
            return reply(msg, { job: { stamp, tasks: [{ id: "task-1", stamp, taskFingerprint: "fp-1", independentStock: false }], plan: payload.context.plan ?? null }, tools: [], machine: {} });
          }
          if (action === "run") return reply(msg, { id: payload.task.id, stamp: payload.task.stamp, taskFingerprint: payload.task.taskFingerprint, status: "complete" });
          if (action === "finish") {
            const { stamp, plan } = payload.job;
            if (!plan) return reply(msg, { stamp, plan: structuredClone(detection.plan) });
            const override = engine.next.shift() || {};
            if (override.hold) await override.hold;
            if (override.fail) return reply(msg, null, override.fail);
            // A tiny program in the restricted posted form the path decoder reads: two posted motions
            // per operation (a rapid above it and a feed down), one tool, explicit operation ranges.
            // The F word encodes the operation's tool so a tool change changes the NC.
            const programs = plan.setups.map((s) => {
              const ops = s.operations.map((o) => ({ id: o.id, kind: o.kind, toolId: o.toolId ?? "engine-default" }));
              const feed = (o) => 100 + [...o.toolId].reduce((n, c) => n + c.charCodeAt(0), 0);
              const nc = [..."G21 G90 G91.1 G94 G97 G40 G80 G92.1 G61.1 G17 T1 M6".split(" "), "G43 H1", "G54", "M3 S1000",
                ...ops.flatMap((o, i) => [`G0 X${i} Y${i} Z10`, `G1 X${i} Y${i} Z-1 F${feed(o)}`]), "M5", "M2", ""].join("\n");
              return { setup: s.id, nc, motions: 2 * ops.length, stamp, uncertain: 0, uncertainMaterialReports: 0, taskFingerprint: "fp-1",
                operations: ops.map((o, i) => ({ id: o.id, start: 2 * i, end: 2 * i + 2 })),
                checks: { controller_execution: "not_checked", general_whole_program_intent: "unavailable_python_decoder", motion_readback: "passed", restricted_linuxcnc_modal_readback: "passed" },
                verification: { clearMotions: 2 * ops.length, fixtureBodies: s.fixtures.length, remainingMaterial: "not_configured", uncertainMotions: 0, uncertainMaterialReports: 0, scope: "fake engine" } };
            });
            const ops = plan.setups.flatMap((s) => s.operations.map((o) => ({ id: o.id, toolId: o.toolId ?? "engine-default" })));
            return reply(msg, { stamp, status: override.status ?? "complete", post_error: null, plan: structuredClone(plan),
              tools: [{ id: "fake-tool", number: 1, name: "fake tool" }], machine: { tolerance_mm: 0.01 },
              cuttingData: ops.map((o) => ({ operationId: o.id, toolId: o.toolId, feed_mm_min: 100, spindle_rpm: 1000 })),
              export: { eligible: !override.ineligible && !override.status, dialect: "linuxcnc", units: "mm" },
              operationOutcomes: ops.map((o) => ({ id: o.id, status: "generated" })), programs: override.noPrograms ? [] : programs });
          }
          return reply(msg, null, `unknown action ${action}`);
        };
        const t = setTimeout(() => { timers.delete(t); run(); }, engine.delayMs);
        timers.add(t);
      },
    });
  };
  return engine;
}
