// What happens between Play and the game: Lucerna's Java and the version's
// files are brought up to date (`prepare_launch`). An ordinary Play shows
// nothing of it. A check that takes longer than a moment, or a download, is a
// task in the strip; a download can also be skipped from a toast, and the game
// then starts on what is installed.
import { Channel } from '@tauri-apps/api/core';
import type { Translate } from '$lib/i18n';
import {
  commands,
  type LaunchPreparation,
  type PrepareProgress,
  type PrepareStep,
} from '$lib/ipc/bindings';
import { finish, start, upsertProgress } from '$lib/tasks/registry.svelte';
import { dismiss, pushActionToast, updateToast } from '$lib/toasts/toasts.svelte';

/** A check that answers sooner than this is never mentioned. */
export const QUIET_MS = 1000;

const TOAST_TEXT = {
  java: { title: 'launch.prepare.javaTitle', skip: 'launch.prepare.javaSkip' },
  game_files: { title: 'launch.prepare.filesTitle', skip: 'launch.prepare.filesSkip' },
} as const satisfies Record<PrepareStep, unknown>;

// Instances between Play and their launch: a second press starts nothing.
const preparing = new Set<string>();

/**
 * Bring up to date what `instanceId` starts with. `null`: that is already going
 * on for it, and this press is to be dropped. Never rejects and never says "do
 * not launch"; a failure of the command itself is one the launch meets and
 * reports too.
 */
export async function prepareLaunch(
  instanceId: string,
  name: string,
  tr: Translate,
): Promise<LaunchPreparation | null> {
  if (preparing.has(instanceId)) return null;
  preparing.add(instanceId);

  const taskId = `game-prepare-${crypto.randomUUID()}`;
  let shown = false;
  let over = false;
  let toast: { id: number; step: PrepareStep } | null = null;

  const show = () => {
    if (shown) return;
    shown = true;
    void start({
      id: taskId,
      kind: 'game-prepare',
      scope: { instanceId },
      title: name,
      phase: null,
      progress: null,
      lane: 'concurrent',
    });
  };
  const quiet = setTimeout(show, QUIET_MS);

  const offerSkip = (step: PrepareStep) => {
    if (toast?.step === step) return;
    const text = TOAST_TEXT[step];
    const action = {
      label: tr(text.skip),
      // A refused skip leaves the download running, and the toast's task shows it.
      run: () => void commands.skipLaunchPreparation(instanceId).catch(() => {}),
    };
    if (toast === null) {
      toast = { id: pushActionToast('info', tr(text.title), action), step };
    } else {
      // Closed by hand meanwhile: stays closed.
      updateToast(toast.id, { title: tr(text.title), action });
      toast.step = step;
    }
  };

  const channel = new Channel<PrepareProgress>();
  channel.onmessage = (p) => {
    // A number still on its way when the answer came would bring the toast back.
    if (over) return;
    show();
    upsertProgress(taskId, {
      phase: p.step,
      progress: { current: p.files_done, total: p.files_total, unit: 'files' },
    });
    offerSkip(p.step);
  };

  let done: LaunchPreparation = { java: null, skipped: false };
  let failed = false;
  try {
    const r = await commands.prepareLaunch(instanceId, channel);
    if (r.status === 'ok') done = r.data;
    else failed = true;
  } catch {
    failed = true;
  } finally {
    over = true;
    clearTimeout(quiet);
    if (toast !== null) dismiss((toast as { id: number }).id);
    preparing.delete(instanceId);
  }
  if (shown) {
    const notUpdated = done.java?.kind === 'kept' && done.java.java.reason.kind === 'update_failed';
    finish(taskId, {
      state: done.skipped ? 'cancelled' : failed || notUpdated ? 'failed' : 'ok',
    });
  }
  return done;
}
