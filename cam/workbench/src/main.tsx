// The workbench: the app shell is drawn first, then the 3D viewport is made
// in its canvas and the job is opened.
import { render } from 'preact';
import { App } from './ui/App.tsx';
import { Viewport } from '../view/viewport.js';
import { S, redraw, setViewport } from './app/state.ts';
import { boot } from './app/session.ts';
import { onTick } from './app/plan.ts';
import { click, grabAt, hover, onGrab, placeTags } from './app/picking.ts';
import { onKey } from './app/keys.ts';
import { dialGrab, onDialGrab } from './app/dial.ts';
import { stored } from './lib/format.ts';
import './styles/app.css';

render(<App />, document.getElementById('root')!);

const viewport = new Viewport(document.getElementById('gl'), document.getElementById('cube'));
setViewport(viewport);
viewport.addEventListener('tick', ({detail:{dt}}: any) => onTick(dt));
viewport.addEventListener('hover', ({detail}: any) => hover(detail));
viewport.addEventListener('click', ({detail}: any) => {
  click(detail);
  // What a click does next has changed: say so without waiting for the mouse to move.
  S.hover = null;
  hover(detail);
});
viewport.addEventListener('grab', ({detail}: any) => detail.grab?.dial ? onDialGrab(detail) : onGrab(detail));
viewport.addEventListener('render', () => { if (S.planeTags?.length) placeTags(); });
viewport.grab = (x: number, y: number) => dialGrab(x, y) ?? grabAt(x, y);
viewport.setHeat(stored('chipwise.workbench.heat') === '1');
window.addEventListener('keydown', onKey);
(window as any).__workbench = {S, viewport, redraw};
void boot();
