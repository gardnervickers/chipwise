// Boot: open the sample (live engine by default when this build has one; ?recorded for the
// labelled recordings), start the 3D view, mount the app.
import { openLiveSession, openRecordedSession } from "./session.js";
import { createApp } from "./ui/app.js";
import { html, render } from "./ui/dom.js";

const params = new URLSearchParams(location.search);
const $ = (id) => document.getElementById(id);
const base = new URL("../", import.meta.url);

function fail(title, error, action = null) {
  console.error(error);
  render($("view-canvas"), html`<div class="view-error"><div><h3 style="margin:0 0 6px">${title}</h3><div class="muted">${error?.message ?? String(error)}</div>
    ${action ? html`<p><a class="btn" href="${action.href}">${action.label}</a></p>` : ""}</div></div>`);
}
const progress = (message) => render($("view-canvas"), html`<div class="boot"><div><div class="ring"></div><div>${message}</div></div></div>`);

progress("Opening the sample…");
render($("side"), html`<div class="skeleton" style="width:60%;margin-top:18px"></div><div class="skeleton"></div><div class="skeleton" style="width:80%"></div><div class="skeleton" style="width:70%"></div>`);

async function open() {
  if (params.has("recorded") || params.has("scenario")) return openRecordedSession({ base, scenarioId: params.get("scenario") });
  const info = await fetch(new URL("build-info.json", base)).then((r) => (r.ok ? r.json() : null)).catch(() => null);
  if (info?.compute_artifacts !== true) return openRecordedSession({ base });
  return openLiveSession({ base, onProgress: progress });
}

let app = null;
try {
  const session = await open();
  const host = $("view-canvas");
  host.__html = null;
  host.innerHTML = "";
  let viewport = null;
  try {
    const { createViewport } = await import("./ui/viewport.js");
    viewport = await createViewport(host, { onPick: (hit, e) => app?.onPick(hit, e), onHover: (hit, e) => app?.onHover(hit, e) });
    // The drawn part is the engine's own tessellation of the source bytes (MODEL mm).
    viewport.setPart(session.detection.mesh);
  } catch (error) {
    fail("The 3D view couldn't start (three.js could not be loaded)", error);
  }
  app = createApp({ session, viewport, params });
  window.chipwise = { session, app };
} catch (error) {
  fail("Chipwise couldn't open the sample", error, params.has("recorded") ? null : { href: "?recorded", label: "Open the recorded sample instead" });
}
