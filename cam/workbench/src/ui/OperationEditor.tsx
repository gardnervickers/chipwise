import type { RefObject } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { kindChoice } from '../../contracts/features.js';
import { withPending } from '../app/edits.ts';
import { S, viewport } from '../app/state.ts';
import { OpPane } from './OpPane.tsx';
import { PreviewFoot } from './PreviewFoot.tsx';

const margin = 10;
const arrows: Record<string, [number, number]> = {
  ArrowLeft:[-1, 0], ArrowRight:[1, 0], ArrowUp:[0, -1], ArrowDown:[0, 1],
};

export function OperationEditor({op, scene}: {op: any, scene: RefObject<HTMLElement | null>}) {
  const bounds = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const handle = useRef<HTMLButtonElement>(null);
  const drag = useRef<{id: number, x: number, y: number} | null>(null);
  const manifest = S.manifest!;
  const strategy = manifest.kindLabel(kindChoice(manifest, withPending(op)));

  function move(x: number, y: number) {
    const area = bounds.current!, card = panel.current!;
    const clamp = (v: number, limit: number) => Math.max(margin, Math.min(v, limit - margin));
    card.style.left = `${clamp(x, area.clientWidth - card.offsetWidth)}px`;
    card.style.top = `${clamp(y, area.clientHeight - card.offsetHeight)}px`;
    card.style.right = 'auto';
    card.style.bottom = 'auto';
  }

  function dock() {
    const style = panel.current!.style;
    style.left = style.top = style.right = style.bottom = '';
  }

  useLayoutEffect(() => {
    const card = panel.current!, area = bounds.current!, view = scene.current!;
    const trigger = document.activeElement;
    // Keyboard users enter the panel without tabbing through unrelated controls.
    handle.current?.focus({preventScroll:true});
    let previousSide: string | undefined;
    const fit = () => {
      const side = getComputedStyle(area).getPropertyValue('--editor-side').trim();
      if (previousSide && side !== previousSide) dock();
      previousSide = side;
      const bottom = side === 'bottom';
      const width = bottom ? 0 : card.offsetWidth + 2 * margin;
      const height = bottom ? card.offsetHeight + 2 * margin : 0;
      view.style.setProperty('--editor-right', `${width}px`);
      view.style.setProperty('--editor-bottom', `${height}px`);
      viewport?.setEditorInset(width, height);
      if (card.style.left) move(card.offsetLeft, card.offsetTop);
    };
    const observer = new ResizeObserver(fit);
    observer.observe(area);
    observer.observe(card);
    return () => {
      observer.disconnect();
      view.style.removeProperty('--editor-right');
      view.style.removeProperty('--editor-bottom');
      viewport?.setEditorInset(0, 0);
      queueMicrotask(() => {
        if (trigger instanceof HTMLElement && trigger.isConnected &&
            (card.contains(document.activeElement) || document.activeElement === document.body)) {
          trigger.focus({preventScroll:true});
        }
      });
    };
  }, []);

  return <div class="editor-layer" ref={bounds}>
    <aside class="right op-editor" aria-label="Properties" ref={panel}>
      <div class="op-surface" role="dialog" aria-labelledby="operation-editor-title">
        <div class="op-gripbar"
          onPointerDown={(e) => {
            if (e.button !== 0 || drag.current) return;
            const card = panel.current!;
            drag.current = {id:e.pointerId, x:e.clientX - card.offsetLeft, y:e.clientY - card.offsetTop};
            e.currentTarget.setPointerCapture(e.pointerId);
          }}
          onPointerMove={(e) => {
            const active = drag.current;
            if (active?.id === e.pointerId) move(e.clientX - active.x, e.clientY - active.y);
          }}
          onLostPointerCapture={() => { drag.current = null; }}>
          <button class="op-grip" type="button" ref={handle}
            aria-label="Move operation settings" title="Drag or use arrow keys to move. Enter returns the panel to its starting position."
            onKeyDown={(e) => {
              const arrow = arrows[e.key];
              if (e.key === 'Enter' || e.key === 'Home') {
                e.preventDefault();
                dock();
              } else if (arrow) {
                e.preventDefault();
                const card = panel.current!, step = e.shiftKey ? 40 : 12;
                move(card.offsetLeft + arrow[0] * step, card.offsetTop + arrow[1] * step);
              }
            }}>
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M5 3h.01M11 3h.01M5 8h.01M11 8h.01M5 13h.01M11 13h.01" />
            </svg>
          </button>
          <span class="label">Operation {op.n}</span>
          {strategy && !op.name.toLowerCase().includes(strategy.toLowerCase()) &&
            <span class="op-strategy" title={strategy}>{strategy}</span>}
        </div>
        <OpPane key={op.id} op={op} />
        <PreviewFoot />
      </div>
    </aside>
  </div>;
}
