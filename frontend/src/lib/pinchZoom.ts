/**
 * Pinch to zoom a card image (Svelte action), used by the card inspector.
 *
 * Put it on a wrapper around the image: `<div use:pinchZoom><img …></div>`.
 * - Two fingers: pinch to zoom (1× to 4×), around the point between them.
 * - One finger while zoomed: drag to look around.
 * - Double-tap (or double-click): jump to 2.5× there, or back to 1×.
 * - Desktop: trackpad pinch or Ctrl + scroll wheel.
 * At 1× the page scrolls normally (touch-action: pan-y); zoomed in, the
 * wrapper takes over touches so panning doesn't scroll the sheet.
 */
export function pinchZoom(node: HTMLElement) {
  const MIN = 1;
  const MAX = 4;
  let scale = 1;
  let x = 0;
  let y = 0;
  const pointers = new Map<number, { x: number; y: number }>();
  let pinch: { dist: number; scale: number; cx: number; cy: number; x: number; y: number } | null = null;
  let drag: { px: number; py: number; x: number; y: number } | null = null;
  let lastTap = 0;
  /** Last pointer type: phones also fire dblclick after a double-tap,
   *  which the touch handler has already done. */
  let lastPointerType = 'mouse';
  /** The current touch, to tell a tap from a pinch or a drag. */
  let gesture: { x: number; y: number; t: number; pinched: boolean; moved: boolean } | null = null;

  const target = () => node.firstElementChild as HTMLElement | null;

  function clamp() {
    scale = Math.min(MAX, Math.max(MIN, scale));
    // Keep the image covering the frame: no panning past its edges.
    const w = node.clientWidth;
    const h = node.clientHeight;
    const maxX = ((scale - 1) * w) / 2;
    const maxY = ((scale - 1) * h) / 2;
    x = Math.min(maxX, Math.max(-maxX, x));
    y = Math.min(maxY, Math.max(-maxY, y));
    if (scale === 1) x = y = 0;
  }

  function apply(animate = false) {
    clamp();
    const el = target();
    if (!el) return;
    el.style.transition = animate ? 'transform 0.18s ease-out' : 'none';
    el.style.transform = scale === 1 ? '' : `translate(${x}px, ${y}px) scale(${scale})`;
    el.style.transformOrigin = 'center center';
    node.style.touchAction = scale > 1 ? 'none' : 'pan-y';
    node.classList.toggle('zoomed', scale > 1);
  }

  /** Zoom to `next`, keeping the point (px, py) (relative to the frame's
   *  centre) under the same spot. */
  function zoomAt(next: number, px: number, py: number, from = { scale, x, y }) {
    const ratio = Math.min(MAX, Math.max(MIN, next)) / from.scale;
    x = px - (px - from.x) * ratio;
    y = py - (py - from.y) * ratio;
    scale = from.scale * ratio;
  }

  function local(e: { clientX: number; clientY: number }) {
    const r = node.getBoundingClientRect();
    return { x: e.clientX - r.left - r.width / 2, y: e.clientY - r.top - r.height / 2 };
  }

  function onDown(e: PointerEvent) {
    lastPointerType = e.pointerType;
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (pointers.size === 1) gesture = { x: e.clientX, y: e.clientY, t: Date.now(), pinched: false, moved: false };
    node.setPointerCapture?.(e.pointerId);
    if (pointers.size === 2) {
      const [a, b] = [...pointers.values()];
      const mid = local({ clientX: (a.x + b.x) / 2, clientY: (a.y + b.y) / 2 });
      pinch = { dist: Math.hypot(a.x - b.x, a.y - b.y) || 1, scale, cx: mid.x, cy: mid.y, x, y };
      drag = null;
      if (gesture) gesture.pinched = true;
    } else if (pointers.size === 1 && scale > 1) {
      drag = { px: e.clientX, py: e.clientY, x, y };
    }
  }

  function onMove(e: PointerEvent) {
    if (!pointers.has(e.pointerId)) return;
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (gesture && Math.hypot(e.clientX - gesture.x, e.clientY - gesture.y) > 10) gesture.moved = true;
    if (pinch && pointers.size >= 2) {
      const [a, b] = [...pointers.values()];
      const dist = Math.hypot(a.x - b.x, a.y - b.y) || 1;
      const mid = local({ clientX: (a.x + b.x) / 2, clientY: (a.y + b.y) / 2 });
      zoomAt(pinch.scale * (dist / pinch.dist), pinch.cx, pinch.cy, { scale: pinch.scale, x: pinch.x, y: pinch.y });
      // Moving both fingers together pans.
      x += mid.x - pinch.cx;
      y += mid.y - pinch.cy;
      apply();
      e.preventDefault();
    } else if (drag) {
      x = drag.x + (e.clientX - drag.px);
      y = drag.y + (e.clientY - drag.py);
      apply();
      e.preventDefault();
    }
  }

  function onUp(e: PointerEvent) {
    pointers.delete(e.pointerId);
    // A tap: one finger, no pinch, barely moved, quick.
    const wasTap =
      pointers.size === 0 && !!gesture && !gesture.pinched && !gesture.moved && Date.now() - gesture.t < 250;
    if (pointers.size === 0) gesture = null;
    if (pointers.size < 2) pinch = null;
    if (pointers.size === 0) drag = null;
    if (pointers.size === 1 && scale > 1) {
      const [p] = [...pointers.values()];
      drag = { px: p.x, py: p.y, x, y };
    }
    // Double-tap / double-click: zoom in there, or back out.
    if (wasTap && e.pointerType !== 'mouse') {
      const now = Date.now();
      if (now - lastTap < 300) {
        toggleAt(e);
        lastTap = 0;
      } else {
        lastTap = now;
      }
    }
  }

  function toggleAt(e: { clientX: number; clientY: number }) {
    if (scale > 1) {
      scale = 1;
      x = y = 0;
    } else {
      const p = local(e);
      zoomAt(2.5, p.x, p.y);
    }
    apply(true);
  }

  function onDblClick(e: MouseEvent) {
    if (lastPointerType !== 'mouse') return;
    toggleAt(e);
  }

  // Trackpad pinch arrives as a wheel event with ctrlKey; so does Ctrl+wheel.
  function onWheel(e: WheelEvent) {
    if (!e.ctrlKey) return;
    e.preventDefault();
    const p = local(e);
    zoomAt(scale * Math.exp(-e.deltaY * 0.01), p.x, p.y);
    apply();
  }

  node.style.touchAction = 'pan-y';
  node.style.overflow = 'hidden';
  node.addEventListener('pointerdown', onDown);
  node.addEventListener('pointermove', onMove);
  node.addEventListener('pointerup', onUp);
  node.addEventListener('pointercancel', onUp);
  node.addEventListener('dblclick', onDblClick);
  node.addEventListener('wheel', onWheel, { passive: false });

  return {
    destroy() {
      node.removeEventListener('pointerdown', onDown);
      node.removeEventListener('pointermove', onMove);
      node.removeEventListener('pointerup', onUp);
      node.removeEventListener('pointercancel', onUp);
      node.removeEventListener('dblclick', onDblClick);
      node.removeEventListener('wheel', onWheel);
    },
  };
}
