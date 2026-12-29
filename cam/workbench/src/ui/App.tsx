// The workbench's shell: the top bar, the job browser, the 3D view with the
// timeline under it, and the properties of what is open, with a preview's
// Discard and Apply at their foot. Every pane draws
// from the state in app/state.ts; `version` changes when it does.
import { useRef, useState } from 'preact/hooks';
import { S, editingOp, startSig, toast, version } from '../app/state.ts';
import { compareModel, create } from '../app/session.ts';
import { TopBar } from './TopBar.tsx';
import { Browser } from './Browser.tsx';
import { Properties, propertiesOpen } from './Properties.tsx';
import { PreviewFoot } from './PreviewFoot.tsx';
import { OperationEditor } from './OperationEditor.tsx';
import { Timeline } from './Timeline.tsx';
import { Toast, ViewOverlays } from './ViewOverlays.tsx';
import { Menus } from './Menus.tsx';
import { KindCard } from './panes/AdderPane.tsx';
import { Start } from './Start.tsx';
import { Shop } from './Shop.tsx';
import { cx } from './kit.tsx';

const isStep = (f: File | undefined) => /\.(step|stp)$/i.test(f?.name ?? '');

export function App() {
  version.value;
  const [dropping, setDropping] = useState(false);
  const scene = useRef<HTMLElement>(null);
  const editor = editingOp();
  const open = propertiesOpen();
  // A job preview keeps its controls available even after its editor closes.
  const right = !editor && (open || Boolean(S.preview));
  const left = S.leftOpen !== false;
  // A STEP dropped on an open job is a newer version of its model; with no
  // job open, it opens.
  const drop = {
    onDragOver:(e: DragEvent) => {
      if (!e.dataTransfer?.types.includes('Files')) return;
      e.preventDefault();
      if (S.job && !startSig.value.open) setDropping(true);
    },
    onDragLeave:(e: DragEvent) => { if (!e.relatedTarget || !(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)) setDropping(false); },
    onDrop:(e: DragEvent) => {
      setDropping(false);
      const f = e.dataTransfer?.files?.[0];
      if (!f) return;
      e.preventDefault();
      if (!S.job || startSig.value.open) { void create(f); return; }
      if (isStep(f)) void compareModel(f);
      else toast('Drop a .step file to bring in a new version of the model');
    },
  };
  return <div id="app" class={cx(!right && 'no-right', editor && 'editing-operation', right && !open && 'foot-only', !left && !S.drawer?.open && 'no-left', S.drawer?.open && 'drawing', dropping && 'dropping')} {...drop}>
    <TopBar />
    <aside class="left" aria-label="Job: machine, setups and toolpaths"><Browser /></aside>
    <main class="view" ref={scene}>
      <canvas id="gl" tabIndex={0} aria-label="3D view of the part, stock and workholding. Drag to rotate, right-drag to pan, scroll to zoom, click a feature to machine it." />
      <ViewOverlays />
    </main>
    <footer class="timeline"><Timeline /></footer>
    {editor ? <OperationEditor key={editor.id} op={editor} scene={scene} /> :
      right && <aside class="right" aria-label="Properties">{open && <Properties />}<PreviewFoot /></aside>}
    <KindCard />
    <Menus />
    <Shop />
    <Start />
    <Toast />
  </div>;
}
