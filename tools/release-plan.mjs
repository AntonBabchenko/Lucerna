// Decide, before anything is built, which version a release tag is for and how
// its Windows files are signed. Anything unclear stops the release here: after
// this point a certificate may be used.
//
// release.yml passes TAG, SIGNING (the repository variable SIGNPATH_SIGNING),
// ORGANIZATION and HAS_TOKEN, and appends the output to $GITHUB_OUTPUT.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

/**
 * @param {{ tag: string, version: string, signing: string, organization: string, hasToken: boolean }} input
 *   `version` is the one in tauri.conf.json.
 * @returns {{ version: string, signing: 'none' | 'test-signing' | 'release-signing' }}
 */
export function planRelease({ tag, version, signing, organization, hasToken }) {
  const parsed = /^v(\d+\.\d+\.\d+)(-rc\.\d+)?$/.exec(tag);
  if (!parsed) throw new Error(`tag '${tag}' is neither vX.Y.Z nor vX.Y.Z-rc.N`);
  const [, base, candidate] = parsed;
  if (base !== version) {
    throw new Error(`tag '${tag}' does not match version '${version}' in tauri.conf.json`);
  }

  if (signing === '' || signing === 'false') return { version, signing: 'none' };
  if (signing !== 'true') {
    throw new Error(`SIGNPATH_SIGNING is '${signing}'; expected true, false or nothing`);
  }
  if (!organization) throw new Error('SIGNPATH_ORGANIZATION_ID is not set');
  if (!hasToken) throw new Error('the SIGNPATH_API_TOKEN secret is not set');
  // A candidate takes the test certificate, so the whole path is rehearsed
  // before a final tag needs the real one. Both values are SignPath policy slugs.
  return { version, signing: candidate ? 'test-signing' : 'release-signing' };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const config = new URL('../src-tauri/tauri.conf.json', import.meta.url);
  const plan = planRelease({
    tag: process.env.TAG ?? '',
    version: JSON.parse(readFileSync(config, 'utf8')).version,
    signing: process.env.SIGNING ?? '',
    organization: process.env.ORGANIZATION ?? '',
    hasToken: process.env.HAS_TOKEN === 'true',
  });
  process.stdout.write(`version=${plan.version}\nsigning=${plan.signing}\n`);
}
