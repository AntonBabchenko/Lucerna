// The launcher's own window buttons instead of the system title bar. The backend
// decides (src-tauri/src/window/frame.rs — Windows only) and says so before any
// page code runs; everything here follows that one answer.
//
// `<html data-own-frame>` turns on the sizes in app.css (`--window-*`): without
// the mark they are 0, or what they always were, so nothing moves elsewhere.

declare global {
  interface Window {
    __LUCERNA_OWN_FRAME__?: boolean;
  }
}

export function hasOwnFrame(): boolean {
  return typeof window !== 'undefined' && window.__LUCERNA_OWN_FRAME__ === true;
}

/** Marks the document. Before the first render: the sizes must not jump. */
export function markOwnFrame(): void {
  if (hasOwnFrame()) document.documentElement.dataset.ownFrame = '';
}

/** The value of `data-tauri-drag-region` for an area that moves the window:
 *  a press on the element itself drags, one on a child (a tab, a button) does
 *  not. Undefined, so no attribute, where the system title bar does this. */
export function dragArea(): '' | undefined {
  return hasOwnFrame() ? '' : undefined;
}
