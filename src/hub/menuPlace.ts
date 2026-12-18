interface Size {
  width: number;
  height: number;
}

/** Where a fixed menu of size `box` goes so it starts at `at` but stays `margin` inside the viewport. */
export function placeMenu(at: { x: number; y: number }, box: Size, viewport: Size, margin = 4): { left: number; top: number } {
  return {
    left: Math.max(margin, Math.min(at.x, viewport.width - box.width - margin)),
    top: Math.max(margin, Math.min(at.y, viewport.height - box.height - margin)),
  };
}

/** The index `step` places from `at` in a list of `count`, wrapping at both ends. */
export function wrapIndex(at: number, step: number, count: number): number {
  return (((at + step) % count) + count) % count;
}
