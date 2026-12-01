export function readStoredSize(
  key: string,
  fallback: number,
  min: number,
  max: number,
): number {
  if (typeof localStorage === 'undefined') return fallback;
  const raw = Number(localStorage.getItem(key));
  if (!Number.isFinite(raw) || raw <= 0) return fallback;
  return Math.min(max, Math.max(min, Math.round(raw)));
}

export function saveStoredSize(key: string, value: number): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.setItem(key, String(Math.round(value)));
}

export function startResizeDrag(opts: {
  event: PointerEvent;
  axis: 'x' | 'y';
  direction: 1 | -1;
  initial: number;
  min: number;
  max: number;
  storageKey: string;
  onResize: (next: number) => void;
  onDragging?: (dragging: boolean) => void;
}): void {
  const { event, axis, direction, initial, min, max, storageKey, onResize, onDragging } = opts;
  if (event.button !== 0) return;
  event.preventDefault();

  const startCoord = axis === 'x' ? event.clientX : event.clientY;
  let current = initial;

  const prevCursor = document.body.style.cursor;
  const prevSelect = document.body.style.userSelect;
  document.body.style.cursor = axis === 'x' ? 'col-resize' : 'row-resize';
  document.body.style.userSelect = 'none';
  onDragging?.(true);

  function handleMove(e: PointerEvent) {
    const coord = axis === 'x' ? e.clientX : e.clientY;
    const delta = (coord - startCoord) * direction;
    const clamped = Math.min(max, Math.max(min, Math.round(initial + delta)));
    if (clamped !== current) {
      current = clamped;
      onResize(clamped);
    }
  }

  function handleUp() {
    window.removeEventListener('pointermove', handleMove);
    window.removeEventListener('pointerup', handleUp);
    window.removeEventListener('pointercancel', handleUp);
    document.body.style.cursor = prevCursor;
    document.body.style.userSelect = prevSelect;
    onDragging?.(false);
    saveStoredSize(storageKey, current);
  }

  window.addEventListener('pointermove', handleMove);
  window.addEventListener('pointerup', handleUp);
  window.addEventListener('pointercancel', handleUp);
}
