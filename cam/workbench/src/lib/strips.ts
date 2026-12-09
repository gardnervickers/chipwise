// Horizontal strips (the tool racks) scroll with a plain mouse wheel and by
// dragging, as well as with a trackpad's sideways swipe. A drag that moved
// swallows the click that ends it, so it never picks the tool under the
// cursor.
import { useEffect } from 'preact/hooks';
import type { RefObject } from 'preact';

export function useStrips(root: RefObject<HTMLElement | null>, selector: string) {
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const strip = (e: Event) => (e.target as HTMLElement).closest?.(selector) as HTMLElement | null;
    const wide = (s: HTMLElement) => s.scrollWidth > s.clientWidth;
    const wheel = (e: WheelEvent) => {
      const s = strip(e);
      if (!s || !wide(s) || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return;
      e.preventDefault();
      s.scrollLeft += e.deltaY;
    };
    let drag: {s: HTMLElement, x: number, left: number, moved: boolean} | null = null;
    const down = (e: PointerEvent) => {
      const s = e.button === 0 ? strip(e) : null;
      if (!s || (e.target as HTMLElement).closest('input, select, textarea') || !wide(s)) return;
      drag = {s, x:e.clientX, left:s.scrollLeft, moved:false};
    };
    const move = (e: PointerEvent) => {
      if (!drag) return;
      const dx = e.clientX - drag.x;
      if (!drag.moved && Math.abs(dx) < 6) return;
      drag.moved = true;
      drag.s.scrollLeft = drag.left - dx;
    };
    const swallow = (e: Event) => { e.stopPropagation(); e.preventDefault(); };
    const up = () => {
      if (drag?.moved) {
        el.addEventListener('click', swallow, {capture:true, once:true});
        setTimeout(() => el.removeEventListener('click', swallow, {capture:true}), 0);
      }
      drag = null;
    };
    const cancel = () => { drag = null; };
    el.addEventListener('wheel', wheel, {passive:false});
    el.addEventListener('pointerdown', down);
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', cancel);
    return () => {
      el.removeEventListener('wheel', wheel);
      el.removeEventListener('pointerdown', down);
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', cancel);
    };
  }, [root.current, selector]);
}
