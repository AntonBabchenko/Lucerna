import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { moveWindowByEmptySpace } from '$lib/window/move-by-empty-space';

const win = vi.hoisted(() => ({
  isMaximized: vi.fn(async () => false),
  startDragging: vi.fn(async () => {}),
}));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => win }));

let stop: () => void;

beforeEach(() => {
  vi.clearAllMocks();
  win.isMaximized.mockResolvedValue(false);
  document.body.innerHTML = `
    <main id="empty">
      <p id="label">Memory</p>
      <button><span id="in-button">Play</span></button>
      <div role="option" id="option">1.21</div>
      <div style="cursor: pointer"><span id="card">Card</span></div>
      <canvas id="canvas"></canvas>
      <div data-tauri-drag-region id="row"><span id="in-row">Lucerna</span></div>
      <div role="tabpanel" tabindex="0" id="panel"></div>
      <div role="region" tabindex="0"><p id="in-region">Problem</p></div>
      <div data-window-still id="scrim"><div id="dialog"></div></div>
    </main>`;
  stop = moveWindowByEmptySpace();
});
afterEach(() => {
  stop();
  document.body.innerHTML = '';
});

const el = (id: string) => document.getElementById(id) as HTMLElement;

function send(type: string, target: HTMLElement, x: number, init: PointerEventInit = {}) {
  const e = new PointerEvent(type, {
    bubbles: true,
    cancelable: true,
    isPrimary: true,
    pointerType: 'mouse',
    button: 0,
    buttons: 1,
    clientX: x,
    clientY: 100,
    ...init,
  });
  target.dispatchEvent(e);
  return e;
}

/** A press the window has answered: its state comes back asynchronously. */
async function press(target: HTMLElement, init: PointerEventInit = {}) {
  const e = send('pointerdown', target, 100, init);
  await Promise.resolve();
  await Promise.resolve();
  return e;
}

describe('a press on an empty place', () => {
  it('moves the window once the mouse has moved 5 px, and only once', async () => {
    await press(el('empty'));
    send('pointermove', el('empty'), 104);
    expect(win.startDragging).not.toHaveBeenCalled();
    send('pointermove', el('empty'), 105);
    send('pointermove', el('empty'), 120);
    expect(win.startDragging).toHaveBeenCalledTimes(1);
  });

  it('stays a click when it is released first', async () => {
    await press(el('empty'));
    send('pointerup', el('empty'), 102, { buttons: 0 });
    send('pointermove', el('empty'), 150);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('is forgotten when the release never reached the page', async () => {
    await press(el('empty'));
    send('pointermove', el('empty'), 150, { buttons: 0 });
    send('pointermove', el('empty'), 200);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('is left to everything else that listens', async () => {
    const heard = vi.fn();
    el('empty').addEventListener('pointerdown', heard);
    const e = await press(el('empty'));
    expect(heard).toHaveBeenCalledTimes(1);
    expect(e.defaultPrevented).toBe(false);
  });

  it.each(['label', 'in-row', 'panel', 'in-region', 'dialog'])('works on #%s', async (id) => {
    await press(el(id));
    send('pointermove', el(id), 120);
    expect(win.startDragging).toHaveBeenCalledTimes(1);
  });
});

describe('the window stays', () => {
  it.each([
    'in-button',
    'option',
    'card',
    'canvas',
    'scrim',
  ])('under a press on #%s', async (id) => {
    await press(el(id));
    send('pointermove', el(id), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('for a row Tauri itself moves it by', async () => {
    await press(el('row'));
    send('pointermove', el('row'), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('for another mouse button or a finger', async () => {
    for (const init of [{ button: 2, buttons: 3 }, { pointerType: 'touch' }]) {
      await press(el('empty'), init);
      send('pointermove', el('empty'), 120, init);
    }
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('while it is maximised', async () => {
    win.isMaximized.mockResolvedValue(true);
    await press(el('empty'));
    send('pointermove', el('empty'), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('when its state could not be read, and says why', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    win.isMaximized.mockRejectedValue(new Error('denied'));
    await press(el('empty'));
    await Promise.resolve();
    send('pointermove', el('empty'), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
    expect(error).toHaveBeenCalledTimes(1);
    error.mockRestore();
  });

  it('for an answer that belongs to an earlier press', async () => {
    let answer: (maximized: boolean) => void = () => {};
    win.isMaximized.mockReturnValueOnce(new Promise((r) => (answer = r)));
    win.isMaximized.mockReturnValueOnce(new Promise(() => {}));
    await press(el('empty'));
    send('pointerup', el('empty'), 100, { buttons: 0 });
    await press(el('empty'));
    answer(false);
    await Promise.resolve();
    await Promise.resolve();
    send('pointermove', el('empty'), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it('after the listeners are gone', async () => {
    stop();
    await press(el('empty'));
    send('pointermove', el('empty'), 120);
    expect(win.startDragging).not.toHaveBeenCalled();
  });
});
