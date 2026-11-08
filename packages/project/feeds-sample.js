/** Opt-in binding of frozen illustrative feeds inputs. All cutting math stays in Rust. */
import { createDetectedProject, libraryFromProject, resolveDetectedPlan } from "./detector-adapter.js";
import { effectiveValue } from "./index.js";

const PROFILE_ID = "illustrative-feeds-inputs";
const copy = (value) => structuredClone(value);
function require(condition, message) { if (!condition) throw new Error(message); }

function validateAssets(sample, profiles, baseSample) {
  require(sample?.format === "chipwise-feeds-browser-sample" && sample.version === 1 && sample.illustrative === true, "Expected the opt-in illustrative feeds sample");
  require(sample.baseSample === "vise-plate.json" && baseSample?.id === "illustrative-vise-plate", "Feeds sample requires its canonical vise-plate.json geometry");
  require(profiles?.format === "chipwise-illustrative-feeds-profiles" && profiles.version === 1 && profiles.illustrative === true, "Feeds sample requires frozen illustrative profiles");
  require(profiles.library?.machine && Array.isArray(profiles.library.tools) && profiles.machine && profiles.material, "Feeds sample machine, material and tools are missing");
  require(profiles.library.cutting_data_mode === "operation_profiles_required", "Illustrative feeds sample must prohibit static cutting-data fallback");
}

/** The complete profile snapshot and rules persist inside the ordinary project. */
export function createFeedsSampleProject({ sample, profiles, baseSample, ...detection }) {
  validateAssets(sample, profiles, baseSample);
  const result = createDetectedProject({ ...detection, library: profiles.library, sample: baseSample });
  result.store.transact("Activate illustrative Rust feeds", (draft) => {
    draft.snapshots.profiles.push({ id: PROFILE_ID, values: { sample: copy(sample), profiles: copy(profiles) } });
    for (const operation of draft.operations) {
      const kind = effectiveValue(operation, "kind")?.value;
      const diameter = effectiveValue(operation, "diameter")?.value;
      const rules = sample.operationRules.filter((rule) => rule.kind === kind && (rule.diameter === undefined || rule.diameter === diameter));
      require(rules.length === 1, `Operation ${operation.id} has no unique illustrative feeds rule`);
      if (rules[0].enabled === false) {
        operation.enabled = false;
        operation.values.disabledReason = { auto: rules[0].reason };
        continue;
      }
      operation.values.toolId = { auto: rules[0].toolId };
      operation.values.feeds_strategy = { auto: rules[0].strategy };
    }
  });
  return result;
}

/** Resolve the current tool and origin layers afresh; no cached recommendation is saved. */
export function resolveFeedsSamplePlan(document, bindings, inputStamp) {
  const saved = document.snapshots.profiles.filter((profile) => profile.id === PROFILE_ID);
  require(saved.length === 1, "Project has no unique frozen illustrative feeds input snapshot");
  const { sample, profiles } = saved[0].values;
  require(sample?.illustrative === true && profiles?.illustrative === true, "Illustrative feeds provenance is missing");
  const library = libraryFromProject(document);
  require(library.machine.max_spindle_rpm === profiles.machine.max_rpm && library.machine.max_feed_mm_min === profiles.machine.max_feed_mm_min, "Post machine envelope differs from the saved feeds model");
  const plan = resolveDetectedPlan(document, bindings, inputStamp);
  for (const setup of plan.setups) for (const operation of setup.operations) {
    const toolId = operation.toolId ?? operation.tool_id ?? operation.tool;
    const selected = library.tools.find((tool) => tool.id === toolId);
    const frozen = profiles.tools[toolId];
    require(selected && frozen, `Operation ${operation.id} selected tool has no frozen feeds profile; configure it or use explicit manual cutting data`);
    const model = frozen.tool;
    for (const [field, key] of [["diameter", "diameter_mm"], ["stickout", "stickout_mm"], ["flute_length", "flute_length_mm"], ["shank_diameter", "shank_diameter_mm"], ["flutes", "flutes"], ["helix_angle_deg", "helix_angle_deg"], ["tool_material", "tool_material"]]) {
      require(selected[field] !== undefined && selected[field] === model[key], `Selected tool ${toolId} ${field} differs from its frozen feeds profile`);
    }
    if (selected.type === "drill") require(selected.point_angle === model.included_angle_deg, `Selected drill ${toolId} point angle differs from its feeds profile`);
    const family = profiles.families[model.family];
    const strategy = profiles.strategies[operation.feeds_strategy];
    require(family && strategy, `Operation ${operation.id} is missing an explicit feeds family or strategy`);
    operation.feeds = {
      input_reference: "peripheral",
      profiles: { machine: copy(profiles.machine), material: copy(profiles.material), family: copy(family), strategy: copy(strategy), tool: copy(model), provenance: copy(frozen.provenance) },
      options: copy(frozen.options),
      profile_binding: { id: profiles.id, toolId, strategy: strategy.name, illustrative: true },
    };
    if (selected.type === "end_mill" && ["holes", "counterbore"].includes(operation.kind)) operation.feeds.path_feed_reference = "peripheral_contour_xy";
    // Auto means recompute for the CURRENT tool/engagement. User and tool layers
    // are intentional numeric overrides and remain subject to native evaluation.
    for (const field of ["feed_mm_min", "spindle_rpm"]) if (operation.fieldOrigins?.[field] === "auto") delete operation[field];
  }
  return plan;
}
