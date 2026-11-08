import { createFixture } from "./index.js";

/**
 * Validate/copy the supplied scene for rendering or authoring. The sample JSON's
 * setup.fixtures is the single source of dimensions and poses; no second visual
 * model or baked-in clearance scene is generated here.
 */
export function fixturesForSetup(setup) {
  if (!Array.isArray(setup?.fixtures)) throw new Error("Sample setup requires explicit fixtures");
  return setup.fixtures.map((fixture) => {
    if (fixture.shape?.kind !== "box") throw new Error("Only modeled box fixtures are supported");
    return createFixture({ ...fixture, size: fixture.shape.size });
  });
}
