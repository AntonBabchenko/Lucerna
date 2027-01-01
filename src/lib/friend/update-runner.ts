// The call behind updating from a friend's newer file, with its two progress
// channels. Mirror of `$lib/modpacks/update-runner`.

import { Channel } from '@tauri-apps/api/core';
import type {
  InertLoaderJar,
  InstanceWithStatus,
  ModpackProgress,
  ProgressTick,
  TaskDetail,
} from '$lib/ipc/bindings';
import { commands } from '$lib/ipc/bindings';
import { formatError } from '$lib/ipc/format-error';
import type { UpdateProgressCb } from '$lib/modpacks/update-runner';

export type FriendUpdateResult =
  | {
      status: 'ok';
      inst: InstanceWithStatus;
      inertLoaderJars: InertLoaderJar[];
      details: TaskDetail[];
      /** The folder with the user's own replaced files, when the Recycle Bin did not take them. */
      leftIn: string | null;
    }
  | { status: 'error'; message: string };

export async function runFriendUpdate(
  instanceId: string,
  path: string,
  sha256: string,
  opts: { backupWorlds: boolean; takeSenderSettings: boolean },
  onProgress: UpdateProgressCb,
): Promise<FriendUpdateResult> {
  let phase: ModpackProgress | null = null;
  let bytes: ProgressTick | null = null;
  onProgress(null, null);
  const phases = new Channel<ModpackProgress>();
  phases.onmessage = (m) => {
    phase = m;
    onProgress(phase, bytes);
  };
  const ticks = new Channel<ProgressTick>();
  ticks.onmessage = (m) => {
    bytes = m;
    onProgress(phase, bytes);
  };
  const r = await commands.friendApplyUpdate(
    instanceId,
    path,
    sha256,
    opts.backupWorlds,
    opts.takeSenderSettings,
    phases,
    ticks,
  );
  if (r.status === 'error') return { status: 'error', message: formatError(r.error) };
  return {
    status: 'ok',
    inst: r.data.instance,
    inertLoaderJars: r.data.inert_loader_jars,
    details: r.data.details,
    leftIn: r.data.left_in,
  };
}
