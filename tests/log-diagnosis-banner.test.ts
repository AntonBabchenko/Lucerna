import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    diagnoseLatest: vi.fn(),
    buildRepairPlan: vi.fn(),
    readServerRefusal: vi.fn(),
    serverCompareMods: vi.fn(),
    resolveRefusedMods: vi.fn(),
  },
}));

import { commands } from '$lib/ipc/bindings';
import LogDiagnosisBanner from '$lib/logs/LogDiagnosisBanner.svelte';
import { __resetLogDiagnosisForTest, refreshDiagnosis } from '$lib/logs/log-diagnosis.svelte';
import { diagnosisDismiss } from '$lib/ui/diagnosis-dismiss.svelte';

const props = {
  instanceId: 'inst-1',
  instanceName: 'I',
  mcVersion: '1.20.1',
  loader: 'fabric' as const,
  gameRunning: false,
};

// Advisory fixture: a non-actionable diagnosis (banner visible, no fix button).
function mockAdvisory(signature = 's') {
  vi.mocked(commands.diagnoseLatest).mockResolvedValue({
    status: 'ok',
    data: {
      status: 'advisory',
      diagnosis: {
        pattern_id: 'disk-full',
        title: 't',
        explanation: 'e',
        recommendation: 'r',
        matched_excerpt: 'x',
        repair: null,
      },
      path: 'p',
      signature,
    },
    // biome-ignore lint/suspicious/noExplicitAny: test fixture for the mocked command result
  } as any);
}

afterEach(() => {
  __resetLogDiagnosisForTest();
  diagnosisDismiss.reset();
  vi.clearAllMocks();
});

describe('LogDiagnosisBanner', () => {
  it('renders nothing when status is none', () => {
    const { queryByTestId } = render(LogDiagnosisBanner, { props });
    expect(queryByTestId('log-diagnosis-banner')).toBeNull();
  });

  it('advisory status shows the banner with guidance but no fix button', async () => {
    // disk-full is an advisory pattern (no repair) — the banner must surface the
    // diagnosis + recommendation, but never a Fix button.
    vi.mocked(commands.diagnoseLatest).mockResolvedValue({
      status: 'ok',
      data: {
        status: 'advisory',
        diagnosis: {
          pattern_id: 'disk-full',
          title: 't',
          explanation: 'e',
          recommendation: 'r',
          matched_excerpt: 'x',
          repair: null,
        },
        path: 'p',
        signature: 's',
      },
      // biome-ignore lint/suspicious/noExplicitAny: test fixture for the mocked command result
    } as any);
    await refreshDiagnosis('inst-1');
    const { queryByTestId } = render(LogDiagnosisBanner, { props });
    expect(queryByTestId('log-diagnosis-banner')).not.toBeNull();
    expect(queryByTestId('diagnosis-fix')).toBeNull();
  });

  it('hides the banner when the dismiss button is clicked', async () => {
    mockAdvisory();
    await refreshDiagnosis('inst-1');
    const { queryByTestId, getByTestId } = render(LogDiagnosisBanner, { props });
    expect(queryByTestId('log-diagnosis-banner')).not.toBeNull();
    await fireEvent.click(getByTestId('log-diagnosis-dismiss'));
    expect(queryByTestId('log-diagnosis-banner')).toBeNull();
  });

  it('stays hidden for the same diagnosis but resurfaces for a different one', async () => {
    mockAdvisory('sig-1');
    await refreshDiagnosis('inst-1');
    const first = render(LogDiagnosisBanner, { props });
    await fireEvent.click(first.getByTestId('log-diagnosis-dismiss'));
    expect(first.queryByTestId('log-diagnosis-banner')).toBeNull();
    first.unmount();

    // Same signature → still hidden on a fresh mount.
    const second = render(LogDiagnosisBanner, { props });
    expect(second.queryByTestId('log-diagnosis-banner')).toBeNull();
    second.unmount();

    // A different problem (different signature) → banner returns.
    mockAdvisory('sig-2');
    await refreshDiagnosis('inst-1');
    const third = render(LogDiagnosisBanner, { props });
    expect(third.queryByTestId('log-diagnosis-banner')).not.toBeNull();
  });

  it('re-shows a dismissed banner once the dismissal is cleared (restore)', async () => {
    mockAdvisory();
    await refreshDiagnosis('inst-1');
    const first = render(LogDiagnosisBanner, { props });
    await fireEvent.click(first.getByTestId('log-diagnosis-dismiss'));
    expect(first.queryByTestId('log-diagnosis-banner')).toBeNull();
    first.unmount();
    // The restore badge lives in LogsPopover; assert the banner returns once the
    // dismissal is cleared (what that badge does on click).
    diagnosisDismiss.restore('log:inst-1');
    const second = render(LogDiagnosisBanner, { props });
    expect(second.queryByTestId('log-diagnosis-banner')).not.toBeNull();
  });

  describe('a server refused the player over mods', () => {
    const nothing = { missing: [], different: [], extra: [], unread: [] };
    const extra = {
      name: 'Jade',
      version: '1',
      sha1: 'j',
      needed_by: [],
      named: true,
      duplicate: false,
    };

    async function refused(data: unknown, status = 'ok') {
      vi.mocked(commands.diagnoseLatest).mockResolvedValue({
        status: 'ok',
        data: {
          status: 'actionable',
          diagnosis: {
            pattern_id: 'server-mod-mismatch',
            title: 't',
            explanation: 'e',
            recommendation: 'r',
            matched_excerpt: 'x',
            repair: 'match_server_mods',
          },
          path: 'p',
          signature: 's',
        },
        // biome-ignore lint/suspicious/noExplicitAny: test fixture for the mocked command result
      } as any);
      vi.mocked(commands.readServerRefusal).mockResolvedValue(
        // biome-ignore lint/suspicious/noExplicitAny: test fixture for the mocked command result
        (status === 'ok' ? { status, data } : { status, error: data }) as any,
      );
      await refreshDiagnosis('inst-1');
      return render(LogDiagnosisBanner, { props });
    }
    const compared = (difference: unknown) =>
      vi.mocked(commands.serverCompareMods).mockResolvedValue({
        status: 'ok',
        data: { server_name: 'Dacha', result: { kind: 'compared', difference } },
        // biome-ignore lint/suspicious/noExplicitAny: test fixture for the mocked command result
      } as any);

    it('lists the named mods by itself, without a button to press first', async () => {
      const { findByTestId, queryByTestId } = await refused({
        own_server: null,
        mods: [
          {
            id: 'jade',
            title: null,
            name: 'Jade',
            installed_version: '1',
            server_version: null,
            fix: { kind: 'disable', sha1: 'j', needed_by: [] },
          },
        ],
      });
      expect(await findByTestId('refused-row-jade')).toBeTruthy();
      expect(queryByTestId('diagnosis-fix')).toBeNull();
      expect(commands.serverCompareMods).not.toHaveBeenCalled();
    });

    it('compares both sides when the server is the user’s own, and names it', async () => {
      compared({ ...nothing, extra: [extra] });
      const { findByTestId, getByTestId } = await refused({
        own_server: { id: 'srv', name: 'Dacha' },
        mods: [],
      });
      expect(await findByTestId('server-compare-list')).toBeTruthy();
      expect(getByTestId('log-diagnosis-banner').textContent).toContain('Dacha');
      expect(commands.serverCompareMods).toHaveBeenCalledWith('inst-1', 'srv', 'p');
    });

    it('does not claim a mismatch once both sides match', async () => {
      compared(nothing);
      const { findByTestId, getByTestId } = await refused({
        own_server: { id: 'srv', name: 'Dacha' },
        mods: [],
      });
      await findByTestId('compare-same');
      expect(getByTestId('log-diagnosis-banner').textContent).not.toContain('Dacha');
    });

    it('says it when the log could not be read, and can try again', async () => {
      const { findByText } = await refused({ kind: 'instance_busy' }, 'error');
      await findByText(/Couldn't check the mods/);
      await fireEvent.click(await findByText('Try again'));
      expect(commands.readServerRefusal).toHaveBeenCalledTimes(2);
    });
  });
});
