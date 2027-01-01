// Install one mod found for a server's refusal, through the same flow as the
// mod browser: resolve the plan → decide → install, or ask about dependencies
// first (the caller renders `DependencyDialog` from `prompt`).

import { SvelteSet } from 'svelte/reactivity';
import { get } from 'svelte/store';
import { t } from '$lib/i18n';
import { displayLoader } from '$lib/instances/loader-display';
import {
  commands,
  type LoaderKind,
  type ModSource,
  type ModVersion,
  type ResolvedCandidate,
  type VersionRef,
} from '$lib/ipc/bindings';
import { formatError } from '$lib/ipc/format-error';
import { decideModInstall, type ModInstallDecision } from '$lib/mods/dep-prompt';
import { buildInstalledDepLines } from '$lib/mods/install-summary';
import { mcVersions } from '$lib/settings/state.svelte';
import { installModWithDeps } from '$lib/tasks/adapters/mod-install';
import { pushSuccess, pushWarning } from '$lib/toasts/toasts.svelte';

type Prompt = Extract<ModInstallDecision, { kind: 'prompt' }>['prompt'];
type Ctx = { instanceId: string; mcVersion: string; loader: LoaderKind };

async function fetchProjectName(source: ModSource, id: string): Promise<string | null> {
  const res = await commands.modsProject(source, id);
  return res.status === 'ok' ? res.data.summary.name : null;
}

async function fetchVersions(source: ModSource, id: string): Promise<ModVersion[] | null> {
  const res = await commands.modsVersions(source, id, null, null);
  return res.status === 'ok' ? res.data : null;
}

const refOf = (v: ModVersion): VersionRef => ({
  source: v.source,
  project_id: v.project_id,
  version_id: v.version_id,
});

/** `ctx` is a getter: the card outlives a profile's loader change. Keys name rows. */
export function createCandidateInstall(ctx: () => Ctx) {
  const busy = new SvelteSet<string>();
  const done = new SvelteSet<string>();
  // One question at a time; the rest wait for their turn.
  let asked = $state.raw<{ key: string; instanceId: string; prompt: Prompt }[]>([]);

  function failed(name: string, error: string): void {
    pushWarning(get(t)('logs.repair.refusedMods.failedToast', { name, error }));
  }

  async function run(
    key: string,
    instanceId: string,
    name: string,
    target: VersionRef,
    extras: VersionRef[],
    lines: string[],
  ): Promise<void> {
    const res = await installModWithDeps(instanceId, name, target, extras);
    if (res.status === 'error') {
      failed(name, formatError(res.error));
      return;
    }
    done.add(key);
    pushSuccess(get(t)('logs.repair.refusedMods.installedToast', { name }), lines);
  }

  async function start(key: string, c: ResolvedCandidate): Promise<void> {
    if (busy.has(key)) return;
    const { instanceId, mcVersion, loader } = ctx();
    const name = c.display.name;
    busy.add(key);
    try {
      const versions = await commands.modsVersions(
        c.target.source,
        c.target.project_id,
        mcVersion,
        loader,
      );
      if (versions.status === 'error') return failed(name, formatError(versions.error));
      // The button named this version: another one must not take its place.
      const primary = versions.data.find((v) => v.version_id === c.target.version_id);
      if (!primary) return failed(name, get(t)('mods.browse.errorNoCompatibleVersion'));

      const plan = await commands.modsResolveInstallPlan(instanceId, primary, mcVersion, loader);
      if (plan.status === 'error') return failed(name, formatError(plan.error));

      const decision = await decideModInstall(plan.data, primary, {
        loader,
        mcVersion,
        manifestOrder: mcVersions.value.map((v) => v.id),
        displayLoader,
        fetchProjectName,
        fetchVersions,
      });
      if (decision.kind === 'install') {
        await run(key, instanceId, decision.primaryProjectName, c.target, [], []);
      } else {
        asked = [...asked, { key, instanceId, prompt: decision.prompt }];
      }
    } finally {
      busy.delete(key);
    }
  }

  async function confirm(optional: ModVersion[]): Promise<void> {
    const [first, ...rest] = asked;
    if (first === undefined) return;
    const { key, instanceId, prompt } = first;
    asked = rest;
    busy.add(key);
    try {
      await run(
        key,
        instanceId,
        prompt.primaryProjectName,
        refOf(prompt.primary),
        optional.map(refOf),
        buildInstalledDepLines(prompt, optional),
      );
    } finally {
      busy.delete(key);
    }
  }

  return {
    get prompt() {
      return asked[0]?.prompt ?? null;
    },
    /** Working, or its question about dependencies is open. */
    isBusy: (key: string) => busy.has(key) || asked.some((a) => a.key === key),
    isDone: (key: string) => done.has(key),
    start,
    confirm,
    cancel: () => {
      asked = asked.slice(1);
    },
    /** The list was read anew: what was installed for the old one says nothing. */
    forget: () => done.clear(),
  };
}
