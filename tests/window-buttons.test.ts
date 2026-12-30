import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import '$lib/i18n';
import { compactState } from '$lib/layout/compact.svelte';
import { dragArea, hasOwnFrame, markOwnFrame } from '$lib/window/own-frame';
import WindowButtons from '$lib/window/WindowButtons.svelte';

const { win, ready, resized } = vi.hoisted(() => {
  const resized: { cb: (() => void) | null; stopped: boolean } = { cb: null, stopped: false };
  return {
    resized,
    ready: vi.fn(async () => null),
    win: {
      isMaximized: vi.fn(async () => false),
      onResized: vi.fn(async (cb: () => void) => {
        resized.cb = cb;
        return () => {
          resized.stopped = true;
        };
      }),
      minimize: vi.fn(async () => {}),
      toggleMaximize: vi.fn(async () => {}),
      close: vi.fn(async () => {}),
    },
  };
});
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => win }));
vi.mock('$lib/ipc/bindings', () => ({ commands: { windowButtonsReady: ready } }));

beforeEach(() => {
  vi.clearAllMocks();
  resized.cb = null;
  resized.stopped = false;
  win.isMaximized.mockResolvedValue(false);
});
afterEach(() => {
  compactState.value = false;
  window.__LUCERNA_OWN_FRAME__ = undefined;
  delete document.documentElement.dataset.ownFrame;
});

const button = (name: string) => screen.getByRole('button', { name });

describe('the window buttons', () => {
  it('report that they are on screen', () => {
    let shownAtReport = false;
    ready.mockImplementationOnce(async () => {
      shownAtReport = screen.queryByTestId('window-buttons') !== null;
      return null;
    });
    render(WindowButtons);
    expect(ready).toHaveBeenCalledOnce();
    expect(shownAtReport).toBe(true);
  });

  it('minimise, maximise and close the window', async () => {
    render(WindowButtons);
    await fireEvent.click(button('Minimize'));
    await fireEvent.click(button('Maximize'));
    await fireEvent.click(button('Close'));
    expect(win.minimize).toHaveBeenCalledOnce();
    expect(win.toggleMaximize).toHaveBeenCalledOnce();
    expect(win.close).toHaveBeenCalledOnce();
  });

  it('name the middle one after what the window is now', async () => {
    render(WindowButtons);
    await waitFor(() => expect(resized.cb).not.toBeNull());
    win.isMaximized.mockResolvedValue(true);
    resized.cb?.();
    await screen.findByRole('button', { name: 'Restore down' });
    win.isMaximized.mockResolvedValue(false);
    resized.cb?.();
    await screen.findByRole('button', { name: 'Maximize' });
  });

  it('stop following the window when they go', async () => {
    const { unmount } = render(WindowButtons);
    await waitFor(() => expect(resized.cb).not.toBeNull());
    unmount();
    await waitFor(() => expect(resized.stopped).toBe(true));
  });

  it('have no maximise in mini mode', () => {
    compactState.value = true;
    render(WindowButtons);
    expect(screen.queryByRole('button', { name: 'Maximize' })).toBeNull();
    // getByRole throws when it is not there.
    button('Minimize');
    button('Close');
  });

  it('leave the focus where it is when pressed', () => {
    render(WindowButtons);
    for (const name of ['Minimize', 'Maximize', 'Close']) {
      // fireEvent returns false when the default (moving the focus) was prevented.
      const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
      expect(button(name).dispatchEvent(press)).toBe(false);
    }
  });
});

describe('the own frame', () => {
  it('is off, with nothing marked, unless the backend says so', () => {
    markOwnFrame();
    expect(hasOwnFrame()).toBe(false);
    expect(dragArea()).toBeUndefined();
    expect(document.documentElement.hasAttribute('data-own-frame')).toBe(false);
  });

  it('marks the page and its drag areas when it does', () => {
    window.__LUCERNA_OWN_FRAME__ = true;
    markOwnFrame();
    expect(dragArea()).toBe('');
    expect(document.documentElement.hasAttribute('data-own-frame')).toBe(true);
  });
});
