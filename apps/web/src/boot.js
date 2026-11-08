// Loads the app and turns any failure to load (three.js from its CDN, ./project, ./compute, the
// WASM build, the sample assets) into a visible explanation instead of a blank page. The
// illustrative demo shell opens only when asked for with ?demo; a real-engine failure never
// falls back to it silently.
const text = document.getElementById("boot-text");
const demo = new URLSearchParams(location.search).has("demo");

try {
  const { start } = await import("./main.js");
  await start({ base: new URL("../", import.meta.url), demo, onProgress: (t) => { text.textContent = t; } });
  document.getElementById("boot").remove();
} catch (error) {
  console.error(error);
  const box = document.getElementById("boot");
  box.classList.add("failed");
  box.innerHTML = "";
  const panel = document.createElement("div");
  panel.innerHTML = `<h1>${error?.realEngine ? "The real engine could not start" : "Chipwise could not start"}</h1>
    <p class="why"></p>
    <p>This page needs, beside <code>index.html</code>: <code>project/</code> (packages/project), <code>compute/</code>
    (packages/browser-compute) with its worker and <code>step2cam/</code> WASM, <code>build-info.json</code> with
    <code>compute_artifacts: true</code>, <code>tools.json</code>, <code>plate.step</code>, <code>samples/vise-plate.json</code>,
    <code>plate.analysis.json</code> and <code>plate.mesh.json</code>, and three.js from cdn.jsdelivr.net.</p>
    ${error?.realEngine && !demo ? `<p>Nothing was generated and nothing can be exported. You can instead open the
    <a href="?demo">illustrative demo shell</a>: fixture-backed rules and sketches only, no engine, no export.</p>` : ""}`;
  panel.querySelector(".why").textContent = String(error?.message ?? error);
  box.append(panel);
}
