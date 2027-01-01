// The mod search of each instance, and the window it is shown in. A module store: a search is
// opened from the Overview, the logs and the mod list, goes on while its window is closed, and is
// shown by `BisectHost` (DESIGN §8, app-level dialogs).
//
// The search itself lives in the backend. Here is only what was read last, what is under way
// (a copy takes minutes and outlives the window), and the last refusal.
import { Channel } from '@tauri-apps/api/core';
import { SvelteMap } from 'svelte/reactivity';
import { get } from 'svelte/store';
import { t } from '$lib/i18n';
import {
  type BisectProgress,
  type BisectState,
  commands,
  type Error as IpcError,
  type Said,
  type Symptom,
} from '$lib/ipc/bindings';
import { formatError } from '$lib/ipc/format-error';
import { pushWarning } from '$lib/toasts/toasts.svelte';

/** `copying`: a search is being started, or a test launch is being prepared. `changing`: an answer
 *  is being written down, or the search is being ended. */
export type Work = { kind: 'copying' | 'changing'; progress: BisectProgress | null };

export type StartChoice = { symptom: Symptom; world: string | null };

const states = new SvelteMap<string, BisectState>();
const works = new SvelteMap<string, Work>();
const errors = new SvelteMap<string, string>();
/** The launch waits for «Is the game closed?». */
const asks = new SvelteMap<string, true>();
const reads = new Map<string, number>();
/** What a start that has not succeeded was asked for. Copying replaces the start screen: a refusal
 *  brings it back, and it must ask for the same search again. */
const choices = new Map<string, StartChoice>();
const dialog = $state<{ instanceId: string | null }>({ instanceId: null });

export const bisectDialog = {
  get instanceId(): string | null {
    return dialog.instanceId;
  },
};

/** What was read last; null = not read yet, or it could not be read (`bisectError` says why). */
export const bisectState = (id: string): BisectState | null => states.get(id) ?? null;
export const bisectWork = (id: string): Work | null => works.get(id) ?? null;
export const bisectError = (id: string): string | null => errors.get(id) ?? null;
export const refusedStart = (id: string): StartChoice | null => choices.get(id) ?? null;
export const asksGameClosed = (id: string): boolean => asks.has(id);

export function openBisect(instanceId: string): void {
  errors.delete(instanceId);
  dialog.instanceId = instanceId;
  void refreshBisect(instanceId);
}

/** The search stays as it is: «Continue later». */
export function closeBisect(): void {
  dialog.instanceId = null;
}

const thrown = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** Reads the search again. A later read wins over an earlier one that answers late. */
export async function refreshBisect(instanceId: string): Promise<void> {
  const mine = (reads.get(instanceId) ?? 0) + 1;
  reads.set(instanceId, mine);
  let failure: string;
  try {
    const r = await commands.bisectState(instanceId);
    if (reads.get(instanceId) !== mine) return;
    if (r.status === 'ok') {
      states.set(instanceId, r.data);
      return;
    }
    failure = formatError(r.error);
  } catch (e) {
    if (reads.get(instanceId) !== mine) return;
    failure = thrown(e);
  }
  // What was shown before is no longer known to be true.
  states.delete(instanceId);
  errors.set(instanceId, failure);
}

function put(instanceId: string, state: BisectState): void {
  // A read that started before this change must not land over it.
  reads.set(instanceId, (reads.get(instanceId) ?? 0) + 1);
  states.set(instanceId, state);
}

/** Runs one change; a second one meanwhile is ignored. Returns whether it was done. */
async function work(
  instanceId: string,
  kind: Work['kind'],
  run: () => Promise<IpcError | null>,
): Promise<boolean> {
  if (works.has(instanceId)) return false;
  works.set(instanceId, { kind, progress: null });
  errors.delete(instanceId);
  try {
    const error = await run();
    if (error === null) return true;
    errors.set(instanceId, formatError(error));
  } catch (e) {
    errors.set(instanceId, thrown(e));
  } finally {
    works.delete(instanceId);
  }
  // Refused: the search may not be where the window thinks it is.
  const said = errors.get(instanceId);
  await refreshBisect(instanceId);
  if (said !== undefined) errors.set(instanceId, said);
  return false;
}

function progressChannel(instanceId: string): Channel<BisectProgress> {
  const channel = new Channel<BisectProgress>();
  channel.onmessage = (progress) => {
    // A message that arrives after the copy ended has nothing to show.
    if (works.get(instanceId)?.kind === 'copying') {
      works.set(instanceId, { kind: 'copying', progress });
    }
  };
  return channel;
}

export function beginBisect(
  instanceId: string,
  symptom: Symptom,
  world: string | null,
): Promise<boolean> {
  choices.set(instanceId, { symptom, world });
  return work(instanceId, 'copying', async () => {
    const r = await commands.bisectBegin(instanceId, symptom, world, progressChannel(instanceId));
    if (r.status === 'error') return r.error;
    choices.delete(instanceId);
    put(instanceId, r.data);
    return null;
  });
}

/** Starts the game with the next set of mods. `gameClosed`: the user said that the game of the last
 *  launch is closed, when Lucerna could not tell. */
export async function launchBisect(instanceId: string, gameClosed = false): Promise<boolean> {
  asks.delete(instanceId);
  let asked = false;
  const started = await work(instanceId, 'copying', async () => {
    const r = await commands.bisectLaunch(instanceId, gameClosed, progressChannel(instanceId));
    if (r.status === 'ok') {
      // Still under «preparing»: the screen goes straight on to the running game.
      await refreshBisect(instanceId);
      return null;
    }
    if (r.error.kind === 'bisect_ask_game_closed' && !gameClosed) {
      asked = true;
      return null;
    }
    return r.error;
  });
  if (asked) {
    asks.set(instanceId, true);
    return false;
  }
  return started;
}

export function cancelGameClosed(instanceId: string): void {
  asks.delete(instanceId);
}

type Change = (id: string) => ReturnType<typeof commands.bisectUndo>;

function change(instanceId: string, run: Change): Promise<boolean> {
  return work(instanceId, 'changing', async () => {
    const r = await run(instanceId);
    if (r.status === 'error') return r.error;
    put(instanceId, r.data);
    return null;
  });
}

export const answerBisect = (instanceId: string, said: Said): Promise<boolean> =>
  change(instanceId, (id) => commands.bisectAnswer(id, said));

export const undoBisect = (instanceId: string): Promise<boolean> =>
  change(instanceId, commands.bisectUndo);

export const askPartner = (instanceId: string): Promise<boolean> =>
  change(instanceId, commands.bisectAskPartner);

/** Ends the search and deletes the copy. A copy that could not be deleted is named: it takes as
 *  much room as the instance. */
export function finishBisect(instanceId: string): Promise<boolean> {
  return work(instanceId, 'changing', async () => {
    const r = await commands.bisectFinish(instanceId);
    if (r.status === 'error') return r.error;
    put(instanceId, { kind: 'none' });
    if (r.data !== null) {
      pushWarning(get(t)('bisect.finish.leftTitle'), [
        get(t)('bisect.finish.left', { path: r.data }),
      ]);
    }
    return null;
  });
}

export async function stopTestGame(instanceId: string): Promise<void> {
  await work(instanceId, 'changing', async () => {
    const r = await commands.stopInstance(instanceId);
    return r.status === 'error' ? r.error : null;
  });
}

export function __resetBisectForTests(): void {
  states.clear();
  works.clear();
  errors.clear();
  asks.clear();
  reads.clear();
  choices.clear();
  dialog.instanceId = null;
}
