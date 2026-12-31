// Moving the window by any empty place, not only by its top rows. Only with the
// launcher's own frame (own-frame.ts): elsewhere the system title bar does this.
//
// Not Tauri's own data-tauri-drag-region="deep": it takes the press at once, so
// scrollbars, text selection and clicks on plain elements stop working, and any
// double click maximises. Here a press stays a press until the mouse has moved.

import { getCurrentWindow } from '@tauri-apps/api/window';

/** How far a held press moves (px) before it moves the window. */
const THRESHOLD = 5;

// Things that use a press themselves. The rest is told by computed styles below. A
// scrollbar needs no rule: while it is held, Chromium sends the page no moves.
const CONTROLS = [
  'a, button, input, select, textarea, label, summary, canvas, video, iframe',
  '[contenteditable="true"], [draggable="true"]',
  // A tab panel and a scrolling region take the focus to be scrolled; they are not controls.
  '[tabindex]:not([tabindex="-1"]):not([role="tabpanel"]):not([role="region"])',
  '[role="button"], [role="option"], [role="menuitem"], [role="tab"], [role="treeitem"]',
  '[role="slider"], [role="separator"], [role="combobox"]',
].join(', ');

function isEmptySpace(e: MouseEvent): boolean {
  const el = e.target;
  if (!(el instanceof Element)) return false;
  // Tauri moves the window by these itself, from the first press.
  if (el.hasAttribute('data-tauri-drag-region')) return false;
  // Only the element itself: a scrim closes what is open, the dialog on it moves the window.
  if (el.hasAttribute('data-window-still')) return false;
  if (el.closest(CONTROLS) !== null) return false;
  const style = getComputedStyle(el);
  // A clickable card, a crop area: whatever shows a cursor of its own does something.
  if (style.cursor !== '' && style.cursor !== 'auto' && style.cursor !== 'default') return false;
  return style.userSelect !== 'text' && style.userSelect !== 'all';
}

/** Starts listening; the returned function stops it. */
export function moveWindowByEmptySpace(): () => void {
  // The press being held, or null. `free`: the window may be moved. It starts false
  // and stays so when the state cannot be read: a maximised window moves only by its
  // top rows, because a stray move would shrink it.
  let press: { x: number; y: number; free: boolean } | null = null;

  function down(e: PointerEvent) {
    press = null;
    if (e.button !== 0 || e.pointerType !== 'mouse' || !isEmptySpace(e)) return;
    const mine = { x: e.clientX, y: e.clientY, free: false };
    press = mine;
    getCurrentWindow()
      .isMaximized()
      .then((maximized) => {
        mine.free = !maximized;
      })
      .catch((err: unknown) => console.error('[window] could not read its state:', err));
  }

  function move(e: PointerEvent) {
    if (!press) return;
    // The release can be lost, to another window for one.
    if ((e.buttons & 1) === 0) {
      press = null;
      return;
    }
    if (!press.free || Math.hypot(e.clientX - press.x, e.clientY - press.y) < THRESHOLD) return;
    press = null;
    getCurrentWindow()
      .startDragging()
      .catch((err: unknown) => console.error('[window] could not move the window:', err));
  }

  function forget() {
    press = null;
  }

  // Capturing: a component that stops an event must not leave a press held here.
  const on = { capture: true };
  window.addEventListener('pointerdown', down, on);
  window.addEventListener('pointermove', move, on);
  window.addEventListener('pointerup', forget, on);
  window.addEventListener('pointercancel', forget, on);
  return () => {
    window.removeEventListener('pointerdown', down, on);
    window.removeEventListener('pointermove', move, on);
    window.removeEventListener('pointerup', forget, on);
    window.removeEventListener('pointercancel', forget, on);
  };
}
