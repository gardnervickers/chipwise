// The workbench: the app shell is drawn first, then the 3D viewport is made
// in its canvas and the job is opened.
import { render } from 'preact';
import { App } from './ui/App.tsx';
import { Viewport } from '../view/viewport.js';
import { S, lensSig, redraw, setViewport } from './app/state.ts';
import { boot } from './app/session.ts';
import { onTick } from './app/plan.ts';
import { click, grabAt, hover, onGrab, placeTags } from './app/picking.ts';
import { onKey } from './app/keys.ts';
import { stored } from './lib/format.ts';
import './styles/app.css';
import './styles/operationSettings.css';

const root = document.getElementById('root')!;
render(<App />, root);

// A failed renderer leaves a live import form with no way to display
// the job it creates. Replace the shell before any upload can start.
function createViewport() {
  try {
    return new Viewport(document.getElementById('gl'), document.getElementById('cube'));
  } catch (error) {
    console.error(error);
    render(<div class="start"><div class="card" role="alert">
      <div class="shead"><h2>3D view unavailable</h2></div>
      <p>Chipwise couldn’t start the 3D view. Check that WebGL 2 is available in your browser.</p>
      <button class="btn primary" onClick={() => location.reload()}>Retry</button>
    </div></div>, root);
    return null;
  }
}

const viewport = createViewport();
if (viewport) {
  setViewport(viewport);
  viewport.addEventListener('tick', ({detail:{dt}}: any) => onTick(dt));
  viewport.addEventListener('hover', ({detail}: any) => hover(detail));
  viewport.addEventListener('click', ({detail}: any) => {
    click(detail);
    // What a click does next has changed: say so without waiting for the mouse to move.
    S.hover = null;
    hover(detail);
    // The lens describes the next pick on pointer movement.
    lensSig.value = null;
  });
  viewport.addEventListener('grab', ({detail}: any) => onGrab(detail));
  viewport.addEventListener('render', () => { if (S.planeTags?.length) placeTags(); });
  viewport.grab = grabAt;
  viewport.setHeat(stored('chipwise.workbench.heat') === '1');
  window.addEventListener('keydown', event => { if (!root.inert) onKey(event); });
  (window as any).__workbench = {S, viewport, redraw};
  void boot();
}
