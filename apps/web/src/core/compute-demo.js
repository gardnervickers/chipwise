// FIXTURE-BACKED DEMO ADAPTER. Runs the demo rules (checks.js) and the illustrative sketches
// (preview.js) as asynchronous, cancellable jobs, so the UI's job handling can be exercised
// before the real engine (./compute/client.js, packages/browser-compute) is connected.
//
// What it does not do: read STEP files, run specify-core, step2cam or camlib, compute or post
// toolpaths, or check anything against a real machine. Every result says so in provenance.
//
// The job contract the UI relies on, and which a production adapter would have to meet:
//   submit({ kind: "check" | "preview", document, stamp?, opId?, inputKey? }) -> job
//   job: { id, kind, opId, stamp, inputKey, state, result: Promise<Result>, cancel(reason) }
//   Result: { jobId, kind, status: "ok" | "failed" | "cancelled", stamp, inputKey, opId,
//             provenance: { adapter, computed: false, illustrative: true, rules },
//             issues?, coverage?, preview?, error?, elapsedMs }
// A job computes from the document it was given, which is immutable, and echoes its stamp or
// input key untouched. Acceptance is the caller's decision: the project store's generation gate
// for checks, the operation's current input key for previews. Jobs are independent: cancelling
// or rejecting one never affects another.
import { context } from "./model.js";
import { runDemoChecks, RULES_VERSION } from "./checks.js";
import { illustrativePreview } from "./preview.js";

export const DEMO_ADAPTER = Object.freeze({
  id: "fixture-demo",
  label: "Demo adapter (sample data)",
  computed: false,
  illustrative: true,
  engine: "Demo rules and illustrative sketches in JavaScript",
  note: "Not step2cam, specify-core or camlib. No toolpaths are computed and nothing is posted.",
});

export function createDemoCompute({ part, delays = { check: 650, preview: 380 }, timers = globalThis, now = () => Date.now() } = {}) {
  let sequence = 0;
  let failNext = null;

  return {
    info: DEMO_ADAPTER,

    // The next job of this kind fails, to show how failures are handled. Demo only.
    simulateFailure(kind) { failNext = kind; },
    get pendingFailure() { return failNext; },

    submit({ kind, document, stamp = null, opId = null, inputKey = null }) {
      const id = `${kind}-${++sequence}`;
      const started = now();
      let state = "running", timer = null, settle;
      const base = { jobId: id, kind, stamp, inputKey, opId, provenance: { adapter: DEMO_ADAPTER.id, computed: false, illustrative: true, rules: RULES_VERSION } };
      const result = new Promise((resolve) => {
        settle = (value) => { resolve({ ...base, elapsedMs: now() - started, ...value }); };
        timer = timers.setTimeout(() => {
          if (state !== "running") return;
          state = "done";
          if (failNext === kind) {
            failNext = null;
            settle({ status: "failed", error: "Simulated adapter failure (demo control)." });
            return;
          }
          try {
            const ctx = context(document, part);
            if (kind === "check") {
              const { issues, coverage, rules } = runDemoChecks(document, part);
              settle({ status: "ok", issues, coverage, rules });
            } else {
              const op = ctx.operations.get(opId);
              settle(op ? { status: "ok", preview: illustrativePreview(ctx, op) } : { status: "failed", error: "Operation not in the submitted document." });
            }
          } catch (error) {
            settle({ status: "failed", error: String(error?.message ?? error) });
          }
        }, kind === "check" ? delays.check : delays.preview);
      });
      return {
        id, kind, opId, stamp, inputKey, result,
        get state() { return state; },
        cancel(reason = "Cancelled") {
          if (state !== "running") return false;
          state = "cancelled";
          timers.clearTimeout(timer);
          settle({ status: "cancelled", error: reason });
          return true;
        },
      };
    },
  };
}
