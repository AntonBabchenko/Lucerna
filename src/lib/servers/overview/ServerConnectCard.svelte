<script lang="ts">
  import { t } from '$lib/i18n';
  import { serverState } from '$lib/servers/server-state.svelte';
  import type {
    FirewallState,
    InstanceWithStatus,
    ServerConnectivity,
    ServerPublicAddress,
  } from '$lib/ipc/bindings';
  import ServerCompareDialog from '$lib/servers/compare/ServerCompareDialog.svelte';
  import { modCapable } from '$lib/servers/core-display';
  import { formatError } from '$lib/ipc/format-error';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import { Icon } from '$lib/ui/icons';

  let { serverId, instances }: { serverId: string; instances: InstanceWithStatus[] } = $props();

  // A profile can be compared only with a server that runs mods and whose
  // Minecraft version is recorded (an old import may lack it).
  const server = $derived(serverState.list.find((s) => s.id === serverId) ?? null);
  const comparable = $derived(
    server !== null && modCapable(server.loader) && server.mc_version.trim() !== '',
  );
  let comparing = $state(false);

  let snapshot = $state<ServerConnectivity | null>(null);
  // Public-address snapshot (#6): public IP + port-forward guidance for the
  // internet section. Null until fetched / on IPC failure (LAN stays useful).
  let pub = $state<ServerPublicAddress | null>(null);
  let copiedAddr = $state<string | null>(null);
  // The address whose copy attempt failed (clipboard blocked/unavailable). We
  // never claim "Copied!" then — the user is told to select + Ctrl+C instead.
  let copyFailedAddr = $state<string | null>(null);
  let firewall = $state<FirewallState | null>(null);
  let addingRule = $state(false);
  let addRuleOutcome = $state<string | null>(null);
  // True when addRuleOutcome holds a FAILURE message (rule couldn't be added).
  // Drives danger styling so the failure isn't mistaken for the success note.
  let addRuleFailed = $state(false);

  // Fetch connectivity and firewall status whenever running state changes.
  // svelte-ignore state_referenced_locally
  let _prevRunning = $state(serverState.running(serverId));
  $effect(() => {
    const isRunning = serverState.running(serverId);
    if (isRunning !== _prevRunning || (isRunning && snapshot === null)) {
      void serverState.connectivity(serverId).then((r) => {
        snapshot = r;
      });
      if (isRunning) {
        void serverState.firewallStatus(serverId).then((s) => {
          firewall = s;
        });
        void serverState.publicAddress(serverId).then((p) => {
          pub = p;
        });
      } else {
        firewall = null;
        addRuleOutcome = null;
        addRuleFailed = false;
        pub = null;
      }
    }
    _prevRunning = isRunning;
  });

  // Port is passed explicitly so each section uses its own authoritative source:
  // LAN uses the connectivity snapshot, the internet section uses the
  // public-address snapshot (`pub.port`) it was actually built against.
  function joinAddress(addr: string, addrPort: number): string {
    return `${addr}:${addrPort}`;
  }

  async function copyInvite(addr: string, addrPort: number): Promise<void> {
    const text = joinAddress(addr, addrPort);
    copyFailedAddr = null;
    try {
      await navigator.clipboard.writeText(text);
      copiedAddr = addr;
      setTimeout(() => {
        copiedAddr = null;
      }, 1500);
    } catch {
      // Clipboard write rejected (permissions / unavailable) — be honest rather
      // than flashing "Copied!"; point the user at the selectable address.
      copyFailedAddr = addr;
    }
  }

  async function handleAddRule(): Promise<void> {
    addingRule = true;
    addRuleOutcome = null;
    addRuleFailed = false;
    try {
      const result = await serverState.firewallAddRule(serverId);
      if (result.ok) {
        addRuleOutcome = $t('servers.connect.firewall.added');
        addRuleFailed = false;
        // Re-fetch firewall status after a short delay to pick up the new rule.
        setTimeout(() => {
          void serverState.firewallStatus(serverId).then((s) => {
            firewall = s;
          });
        }, 1200);
      } else {
        addRuleOutcome = formatError(result.error);
        addRuleFailed = true;
      }
    } finally {
      addingRule = false;
    }
  }

  const running = $derived(serverState.running(serverId));
  const port = $derived(snapshot?.port ?? 25565);
</script>

<div
  class="rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col gap-2"
  data-ui="card"
>
  <h3 class="text-[10px] uppercase tracking-wider text-muted">
    {$t('servers.overview.connectionCard')}
  </h3>

  <div class="flex flex-col gap-4 text-sm">
    {#if !running}
      <p class="text-muted">{$t('servers.connect.stoppedHint')}</p>
    {:else}
      <div class="flex flex-col gap-3">
        <!-- Firewall banner — only on Windows when a rule is missing -->
        {#if firewall === 'needs_rule'}
          <div
            class="rounded-xl border border-warning-text bg-warning-bg p-3 flex items-start gap-2"
          >
            <Icon name="warning" size={16} class="mt-0.5 shrink-0 text-warning-text" />
            <div class="flex-1 flex flex-col gap-2">
              <p class="font-semibold text-warning-text">
                {$t('servers.connect.firewall.blockedTitle')}
              </p>
              <p class="text-muted text-xs">
                {$t('servers.connect.firewall.blockedHint', { port })}
              </p>

              <div class="flex items-center gap-2">
                <BusyButton
                  busy={addingRule}
                  class="btn-warning btn-sm"
                  onclick={() => void handleAddRule()}
                >
                  {$t('servers.connect.firewall.addRule')}
                </BusyButton>
                {#if addRuleOutcome}
                  <span
                    class={addRuleFailed ? 'text-xs text-danger' : 'text-xs text-muted'}
                    role={addRuleFailed ? 'alert' : undefined}>{addRuleOutcome}</span
                  >
                {/if}
              </div>

              <details class="text-xs">
                <summary
                  class="inline-flex items-center cursor-pointer text-muted hover:text-primary"
                >
                  <span class="disclosure-caret mr-1"><Icon name="caret" size={14} /></span>
                  {$t('servers.connect.firewall.manual')}
                </summary>
                <p class="mt-1 text-muted">{$t('servers.connect.firewall.manualSteps')}</p>
                <code class="mt-1 block rounded bg-subtle px-2 py-1 font-mono break-all">
                  netsh advfirewall firewall add rule name="Lucerna Minecraft Server (TCP {port})"
                  dir=in action=allow protocol=TCP localport={port}
                </code>
              </details>
            </div>
          </div>
        {:else if firewall === 'allowed'}
          <p class="text-xs text-muted">{$t('servers.connect.firewall.allowed')}</p>
        {/if}

        <!-- LAN section -->
        <div>
          <h3 class="font-semibold mb-1">{$t('servers.connect.lanTitle')}</h3>
          <p class="text-muted mb-2">{$t('servers.connect.lanHint')}</p>

          {#if snapshot === null}
            <!-- Waiting for connectivity snapshot — show nothing to avoid a misleading flash -->
          {:else if snapshot.lan_addresses.length > 0}
            <div class="flex flex-col gap-2">
              {#each snapshot.lan_addresses as addr (addr)}
                <div class="flex flex-col gap-1">
                  <div class="flex items-center gap-2">
                    <code class="select-all rounded bg-subtle px-2 py-1 font-mono text-xs"
                      >{joinAddress(addr, port)}</code
                    >
                    <button
                      type="button"
                      class="btn-ghost btn-sm"
                      onclick={() => void copyInvite(addr, port)}
                    >
                      {copiedAddr === addr
                        ? $t('servers.connect.copied')
                        : $t('servers.connect.copyInvite')}
                    </button>
                  </div>
                  {#if copyFailedAddr === addr}
                    <span
                      class="text-xs text-warning-text"
                      role="alert"
                      data-testid="copy-invite-failed"
                    >
                      {$t('servers.connect.copyFailed')}
                    </span>
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <p class="text-muted">{$t('servers.connect.noLan')}</p>
          {/if}
        </div>

        <!-- Local hint -->
        <p class="text-muted text-xs">{$t('servers.connect.localHint')}</p>

        <!-- Over the internet (#6): public IP + port-forward guidance, plus the
             online-mode explainer — behind a disclosure; port-forwarding is the
             advanced path and would otherwise dominate the card. -->
        <details class="mt-1">
          <summary
            class="inline-flex items-center cursor-pointer text-sm text-secondary select-none"
          >
            <span class="disclosure-caret mr-1"><Icon name="caret" size={14} /></span>
            {$t('servers.connect.internetTitle')}
          </summary>
          <div class="mt-2 flex flex-col gap-3">
            <div data-testid="server-connect-internet">
              {#if pub && pub.public_ip}
                {@const publicIp = pub.public_ip}
                {@const pubPort = pub.port}
                <div class="flex items-center gap-2 mb-1">
                  <code class="select-all rounded bg-subtle px-2 py-1 font-mono text-xs"
                    >{joinAddress(publicIp, pubPort)}</code
                  >
                  <button
                    type="button"
                    class="btn-ghost btn-sm"
                    onclick={() => void copyInvite(publicIp, pubPort)}
                  >
                    {copiedAddr === publicIp
                      ? $t('servers.connect.copied')
                      : $t('servers.connect.copyInvite')}
                  </button>
                </div>
                {#if copyFailedAddr === publicIp}
                  <span
                    class="text-xs text-warning-text"
                    role="alert"
                    data-testid="copy-invite-failed"
                  >
                    {$t('servers.connect.copyFailed')}
                  </span>
                {/if}
                <p class="text-muted text-xs">
                  {$t('servers.connect.portForwardGuide', { port: pubPort })}
                </p>
              {:else}
                <p class="text-muted text-xs">{$t('servers.connect.publicIpUnknown')}</p>
                <p class="text-muted text-xs">
                  {$t('servers.connect.portForwardGeneric', { port })}
                </p>
              {/if}
            </div>

            <!-- Online-mode explainer -->
            {#if snapshot}
              <p class={snapshot.online_mode ? 'text-muted text-xs' : 'text-warning-text text-xs'}>
                {snapshot.online_mode
                  ? $t('servers.connect.onlineModeOn')
                  : $t('servers.connect.onlineModeOff')}
              </p>
            {/if}
          </div>
        </details>
      </div>
    {/if}
  </div>

  {#if comparable}
    <div class="mt-1 flex items-center gap-3 border-t border-border-subtle pt-3">
      <div class="min-w-0">
        <p class="text-sm text-primary">{$t('servers.compare.cardTitle')}</p>
        <p class="text-xs text-muted">{$t('servers.compare.cardText')}</p>
      </div>
      <button
        type="button"
        class="btn-secondary btn-sm ml-auto shrink-0 whitespace-nowrap"
        data-testid="server-compare-open"
        onclick={() => (comparing = true)}
      >
        {$t('servers.compare.cardButton')}
      </button>
    </div>
  {/if}
</div>

{#if comparing && server}
  <ServerCompareDialog {server} {instances} onClose={() => (comparing = false)} />
{/if}
