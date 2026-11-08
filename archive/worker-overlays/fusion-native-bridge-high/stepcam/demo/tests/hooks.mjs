// Module hooks for running the page under Node: three.js and sim.js come from ./stubs, and
// app.js loads as the ES module it is in the browser.
const THREE = new URL("./stubs/three.mjs", import.meta.url).href;
const SIM = new URL("./stubs/sim.mjs", import.meta.url).href;
const isApp = (url) => url?.startsWith("file:") && new URL(url).pathname.endsWith("/stepcam/demo/app.js");

export async function resolve(specifier, context, next) {
  if (specifier === "three" || specifier.startsWith("three/addons/")) return { url: THREE, shortCircuit: true };
  if (specifier === "./sim.js" && isApp(context.parentURL)) return { url: SIM, shortCircuit: true };
  return next(specifier, context);
}

export async function load(url, context, next) {
  if (isApp(url)) return { ...(await next(url, { ...context, format: "module" })), format: "module" };
  return next(url, context);
}
