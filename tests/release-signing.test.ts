// Windows code signing in the release workflow. Two kinds of check: the small
// tools the workflow calls, and the wiring rules whose violation no build would
// report — an unsigned file published by accident, or a signature broken by a
// later edit of the program.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { markNsisBundle } from '../tools/mark-nsis-bundle.mjs';
import { composeReleaseNotes } from '../tools/release-notes.mjs';
import { planRelease } from '../tools/release-plan.mjs';

const read = (path: string) => readFileSync(resolve(process.cwd(), path), 'utf8');

describe('mark-nsis-bundle', () => {
  const unknown = '__TAURI_BUNDLE_TYPE_VAR_UNK';
  const nsis = '__TAURI_BUNDLE_TYPE_VAR_NSS';

  it('replaces the one unknown marker and nothing else', () => {
    const before = Buffer.from(`\x00\xffhead${unknown}tail\x00`, 'latin1');
    const after = markNsisBundle(before);
    expect(after.toString('latin1')).toBe(`\x00\xffhead${nsis}tail\x00`);
    expect(after.length).toBe(before.length);
    // The input is left alone, so a failed write cannot half-patch it.
    expect(before.includes(unknown)).toBe(true);
  });

  it('refuses a program without the marker', () => {
    expect(() => markNsisBundle(Buffer.from('no marker here'))).toThrow(/found 0/);
  });

  it('refuses a program that is already marked', () => {
    expect(() => markNsisBundle(Buffer.from(nsis))).toThrow(/found 0/);
  });

  it('refuses an ambiguous program: the bundler would patch the second marker', () => {
    expect(() => markNsisBundle(Buffer.from(`${unknown}..${unknown}`))).toThrow(/found 2/);
  });
});

describe('release plan', () => {
  const plan = (over: object = {}) =>
    planRelease({
      tag: 'v1.2.3',
      version: '1.2.3',
      signing: 'true',
      organization: 'org',
      hasToken: true,
      ...over,
    });

  it('leaves signing off until the variable says true', () => {
    for (const signing of ['', 'false']) {
      expect(plan({ signing, organization: '', hasToken: false })).toEqual({
        version: '1.2.3',
        signing: 'none',
      });
    }
  });

  it('gives a candidate the test certificate and a final release the real one', () => {
    expect(plan({ tag: 'v1.2.3-rc.1' }).signing).toBe('test-signing');
    expect(plan().signing).toBe('release-signing');
  });

  it('stops on a typo or missing access instead of releasing unsigned files', () => {
    for (const signing of ['TRUE', 'yes', '1', ' true']) {
      expect(() => plan({ signing })).toThrow(/SIGNPATH_SIGNING/);
    }
    expect(() => plan({ organization: '' })).toThrow(/SIGNPATH_ORGANIZATION_ID/);
    expect(() => plan({ hasToken: false })).toThrow(/SIGNPATH_API_TOKEN/);
  });

  it('refuses a tag that is not this version, signed or not', () => {
    for (const signing of ['', 'true']) {
      expect(() => plan({ signing, tag: 'v1.2.4' })).toThrow(/1\.2\.3/);
      // Without the dot it is not a candidate tag, and must not pass for a final one.
      expect(() => plan({ signing, tag: 'v1.2.3-rc1' })).toThrow(/tag/);
      expect(() => plan({ signing, tag: 'v1.2.3-RC.1' })).toThrow(/tag/);
    }
  });
});

describe('release notes', () => {
  const notes = (signing: string) => composeReleaseNotes({ version: '1.2.3', signing });

  it('say that Windows is unsigned when it is', () => {
    const text = notes('none');
    expect(text).toContain('Lucerna 1.2.3.');
    expect(text).toContain('lucerna-1.2.3.cdx.json');
    expect(text).toContain('## Note on unsigned binaries');
    expect(text).toContain('Authenticode');
    expect(text).not.toContain('SignPath');
  });

  it('carry the policy and the attribution SignPath requires when signed', () => {
    const text = notes('release-signing');
    expect(text).toContain('## Code signing policy');
    expect(text).toContain(
      'Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)',
    );
    expect(text).toContain('docs/CODE-SIGNING.md');
    // Signed is not the same as free of warnings, and macOS is still unsigned.
    expect(text).toContain('SmartScreen may still warn');
    expect(text).toContain('ad-hoc');
    expect(text).not.toContain('no\nAuthenticode');
  });

  it('do not pass a test certificate off as a real one', () => {
    const text = notes('test-signing');
    expect(text).toContain('test certificate');
    expect(text).not.toContain('Free code signing provided by');
  });

  it('keep the cosign instructions in every mode', () => {
    for (const mode of ['none', 'test-signing', 'release-signing']) {
      expect(notes(mode)).toContain('cosign verify-blob');
      expect(notes(mode)).not.toContain('undefined');
    }
  });

  it('refuse an unknown mode and a missing version', () => {
    expect(() => notes('on')).toThrow(/signing mode/);
    expect(() => composeReleaseNotes({ version: '', signing: 'none' })).toThrow(/version/);
  });
});

describe('release.yml signing rules', () => {
  const workflow = read('.github/workflows/release.yml').replace(/\r\n/g, '\n');
  const publishAt = workflow.indexOf('\n  publish:\n');
  const buildAt = workflow.indexOf('\n  build:\n');
  const plan = workflow.slice(0, buildAt);
  const build = workflow.slice(buildAt, publishAt);
  const publish = workflow.slice(publishAt);

  // One step, from its name to the next step.
  const step = (job: string, name: string): string => {
    const at = job.indexOf(`- name: ${name}\n`);
    if (at === -1) throw new Error(`step "${name}" not found`);
    const next = job.indexOf('\n      - name: ', at);
    return job.slice(at, next === -1 ? undefined : next);
  };
  const order = (names: string[]) => names.map((name) => build.indexOf(`- name: ${name}\n`));

  it('decides once, before anything is built, and every job uses that decision', () => {
    // A variable read again in a later job could differ from what was built.
    expect(buildAt).toBeGreaterThan(0);
    expect(plan).toContain('node tools/release-plan.mjs >> "$GITHUB_OUTPUT"');
    expect(build).toContain('\n    needs: plan\n');
    expect(publish).toContain('\n    needs: [plan, build]\n');
    for (const job of [build, publish]) {
      expect(job).toContain('WINDOWS_SIGNING: ${{ needs.plan.outputs.signing }}');
      expect(job).toContain('APP_VERSION: ${{ needs.plan.outputs.version }}');
      expect(job).not.toContain('vars.SIGNPATH_SIGNING');
    }
    expect(step(publish, 'Compose release notes')).toContain(
      'node tools/release-notes.mjs "$APP_VERSION" "$WINDOWS_SIGNING" > notes.md',
    );
  });

  it('publishes only the finished installers, never an unsigned intermediate', () => {
    expect(publishAt).toBeGreaterThan(0);
    expect(publish.match(/actions\/download-artifact@/g)?.length).toBe(1);
    expect(step(publish, 'Download all installer artifacts')).toContain('pattern: installers-*');
    const names = [...build.matchAll(/^ {10}name: (.+)$/gm)].map((m) => m[1]);
    expect(names.filter((n) => n.startsWith('installers-'))).toEqual([
      'installers-${{ matrix.os }}',
    ]);
    expect(names).toContain('unsigned-program');
    expect(names).toContain('unsigned-installer');
  });

  it('marks, signs, checks, packs and checks again, in this order', () => {
    const at = order([
      'Build bundles',
      'Mark the program for NSIS (Windows signing)',
      'Upload the unsigned program (Windows signing)',
      'Sign the program (Windows signing)',
      'Verify the signed program (Windows signing)',
      'Bundle the signed program (Windows signing)',
      'Check the packed program (Windows signing)',
      'Upload the unsigned installer (Windows signing)',
      'Sign the installer (Windows signing)',
      'Replace the unsigned installer (Windows signing)',
      'Stage installers (Windows)',
      'Verify the staged installer (Windows signing)',
      'Upload installers artifact',
    ]);
    expect(at).not.toContain(-1);
    expect([...at].sort((a, b) => a - b)).toEqual(at);
    expect(step(build, 'Check the packed program (Windows signing)')).toMatch(
      /cmp unpacked\/lucerna\.exe signed\/program\/lucerna\.exe/,
    );
    for (const name of ['Verify the signed program', 'Verify the staged installer']) {
      expect(step(build, `${name} (Windows signing)`)).toContain(
        './tools/verify-authenticode.ps1 -Path',
      );
    }
  });

  it('runs every signing step only on Windows with signing on', () => {
    const names = [...build.matchAll(/- name: (.+ \(Windows signing\))\n/g)].map((m) => m[1]);
    expect(names.length).toBe(10);
    for (const name of names) {
      expect(step(build, name)).toContain(
        "if: runner.os == 'Windows' && env.WINDOWS_SIGNING != 'none'",
      );
      expect(step(build, name)).not.toContain('continue-on-error');
    }
  });

  it('pins the signing action and hands the token to nothing else', () => {
    const uses = [...workflow.matchAll(/uses: (signpath\/\S+)/gi)].map((m) => m[1]);
    expect(uses.length).toBe(2);
    for (const use of uses) expect(use).toMatch(/@[0-9a-f]{40}$/);
    // Two signing steps, plus the check that only asks whether it is set.
    expect(workflow.match(/secrets\.SIGNPATH_API_TOKEN/g)?.length).toBe(3);
    expect(plan).toContain("secrets.SIGNPATH_API_TOKEN != ''");
  });
});
