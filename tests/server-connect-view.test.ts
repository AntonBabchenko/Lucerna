import { fireEvent, render, screen } from '@testing-library/svelte';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { locale } from '$lib/i18n';

const { connectivity, running, firewallStatus, publicAddress, list } = vi.hoisted(() => ({
  list: [] as { id: string; name: string; loader: string; mc_version: string }[],
  connectivity: vi.fn(),
  running: vi.fn(),
  firewallStatus: vi.fn(),
  publicAddress: vi.fn(),
}));
vi.mock('$lib/servers/server-state.svelte', () => ({
  serverState: { connectivity, running, firewallStatus, publicAddress, list },
}));

// Mock navigator.clipboard so copy-invite doesn't throw in jsdom
Object.defineProperty(globalThis.navigator, 'clipboard', {
  value: { writeText: vi.fn().mockResolvedValue(undefined) },
  configurable: true,
});

import ServerConnectCard from '$lib/servers/overview/ServerConnectCard.svelte';

describe('ServerConnectCard', () => {
  beforeAll(() => locale.set('en'));
  beforeEach(() => {
    list.length = 0;
    connectivity.mockReset();
    running.mockReset();
    firewallStatus.mockReset();
    publicAddress.mockReset();
    // Default: not_applicable so the firewall banner never appears in these tests.
    firewallStatus.mockResolvedValue('not_applicable');
    // Default: no public IP detected (internet section shows the generic hint).
    publicAddress.mockResolvedValue(null);
  });

  it('shows a start hint when the server is stopped', async () => {
    running.mockReturnValue(false);
    connectivity.mockResolvedValue({ lan_addresses: [], port: null, online_mode: true });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(await screen.findByText('Start the server to get a join address.')).toBeTruthy();
  });

  it('shows the LAN address and copy-invite when running', async () => {
    running.mockReturnValue(true);
    connectivity.mockResolvedValue({
      lan_addresses: ['192.168.1.5'],
      port: 25565,
      online_mode: true,
    });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(await screen.findByText('192.168.1.5:25565')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Copy invite' })).toBeTruthy();
  });

  it('surfaces a manual-copy fallback when the clipboard write fails (#32)', async () => {
    running.mockReturnValue(true);
    connectivity.mockResolvedValue({
      lan_addresses: ['192.168.1.5'],
      port: 25565,
      online_mode: true,
    });
    (navigator.clipboard.writeText as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
      new Error('clipboard blocked'),
    );
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    const btn = await screen.findByRole('button', { name: 'Copy invite' });
    await fireEvent.click(btn);
    // No false "Copied!" — instead the manual-select hint appears.
    expect(await screen.findByTestId('copy-invite-failed')).toBeTruthy();
  });

  it('shows the detected public IP + port-forward guidance over the internet (#6)', async () => {
    running.mockReturnValue(true);
    connectivity.mockResolvedValue({
      lan_addresses: ['192.168.1.5'],
      port: 25565,
      online_mode: true,
    });
    publicAddress.mockResolvedValue({
      lan: '192.168.1.5',
      public_ip: '203.0.113.7',
      port: 25565,
      online_mode: true,
    });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(await screen.findByText('203.0.113.7:25565')).toBeTruthy();
    // Port-forward guidance carries the port.
    expect(screen.getByText(/Forward TCP port 25565/i)).toBeTruthy();
  });

  it('falls back to a generic port-forward hint when the public IP is unknown (#6)', async () => {
    running.mockReturnValue(true);
    connectivity.mockResolvedValue({
      lan_addresses: ['192.168.1.5'],
      port: 25565,
      online_mode: true,
    });
    publicAddress.mockResolvedValue({
      lan: '192.168.1.5',
      public_ip: null,
      port: 25565,
      online_mode: true,
    });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(await screen.findByText(/Couldn't detect your public IP/i)).toBeTruthy();
  });

  it('explains online-mode ON', async () => {
    running.mockReturnValue(true);
    connectivity.mockResolvedValue({
      lan_addresses: ['192.168.1.5'],
      port: 25565,
      online_mode: true,
    });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(await screen.findByText(/only friends signed in with a Microsoft/i)).toBeTruthy();
  });

  it('offers to compare a profile with a modded server, also a stopped one', async () => {
    running.mockReturnValue(false);
    connectivity.mockResolvedValue({ lan_addresses: [], port: null, online_mode: true });
    list.push({ id: 'srv-1', name: 'Dacha', loader: 'neoforge', mc_version: '1.21.1' });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    await fireEvent.click(screen.getByTestId('server-compare-open'));
    expect((await screen.findByTestId('compare-no-profile')).textContent).toContain('1.21.1');
  });

  it.each([
    ['a plugin server', 'paper', '1.21.1'],
    ['a server whose version is not recorded', 'neoforge', ' '],
  ])('has nothing to compare for %s', (_what, loader, mc_version) => {
    running.mockReturnValue(false);
    connectivity.mockResolvedValue({ lan_addresses: [], port: null, online_mode: true });
    list.push({ id: 'srv-1', name: 'Dacha', loader, mc_version });
    render(ServerConnectCard, { serverId: 'srv-1', instances: [] });
    expect(screen.queryByTestId('server-compare-open')).toBeNull();
  });
});
