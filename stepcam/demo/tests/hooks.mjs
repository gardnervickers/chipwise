// Module hooks for running the page under Node: three.js and sim.js come from ./stubs, and
// app.js loads as the ES module it is in the browser. A page loaded with ?profiles=mock gets the
// contract mocks of the profile store and the two screens instead of the real modules; with
// ?profiles=actual-store, the real store and the mock screens.
const THREE = new URL("./stubs/three.mjs", import.meta.url).href;
const SIM = new URL("./stubs/sim.mjs", import.meta.url).href;
const PROFILE_MOCKS = {
  "./profile-store.js": new URL("./profile-host-store-mock.mjs", import.meta.url).href,
  "./tool-library-manager.js": new URL("./profile-host-components-mock.mjs", import.meta.url).href,
  "./machine-profile-manager.js": new URL("./profile-host-components-mock.mjs", import.meta.url).href,
};
const isApp = (url) => url?.startsWith("file:") && new URL(url).pathname.endsWith("/stepcam/demo/app.js");

export async function resolve(specifier, context, next) {
  if (specifier === "three" || specifier.startsWith("three/addons/")) return { url: THREE, shortCircuit: true };
  if (specifier === "./sim.js" && isApp(context.parentURL)) return { url: SIM, shortCircuit: true };
  const mode = PROFILE_MOCKS[specifier] && isApp(context.parentURL) ? new URL(context.parentURL).searchParams.get("profiles") : null;
  if (mode === "mock" || (mode === "actual-store" && specifier !== "./profile-store.js")) {
    return { url: PROFILE_MOCKS[specifier], shortCircuit: true };
  }
  return next(specifier, context);
}

export async function load(url, context, next) {
  if (isApp(url)) return { ...(await next(url, { ...context, format: "module" })), format: "module" };
  return next(url, context);
}
