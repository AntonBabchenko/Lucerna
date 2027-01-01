// Compose the GitHub Release notes. The part about Windows signatures depends on
// how this release was built, and it must describe what was actually shipped.
//
//   node tools/release-notes.mjs <version> <none|test-signing|release-signing>
import { pathToFileURL } from 'node:url';

const MACOS_NOTE = `The macOS \`.dmg\` is Universal2 and only **ad-hoc**-signed,
so Gatekeeper quarantines a freshly downloaded copy — clear it with
\`xattr -dr com.apple.quarantine /Applications/Lucerna.app\`, or
right-click → Open on first launch. Verify any artifact with cosign
and SHA256SUMS above. See docs/SECURITY.md.`;

/** @type {Record<string, string>} */
const SIGNING_SECTIONS = {
  none: `## Note on unsigned binaries

Artifacts are **not** OS-level notarized/code-signed (no
Authenticode, no Apple Developer ID + notarization). Windows
SmartScreen may warn on first run; click "More info" → "Run
anyway". ${MACOS_NOTE}`,

  'test-signing': `## Note on signatures

This is a release candidate. Its Windows files are signed with a
**test certificate** that Windows does not trust, to rehearse the
signing of the final release. Treat them as unsigned. ${MACOS_NOTE}`,

  // The attribution line is required word for word by https://signpath.org/terms.
  'release-signing': `## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

The Windows installer and the program inside it carry that signature, so
Windows names SignPath Foundation as the publisher. SmartScreen may still warn
until the certificate has built up reputation. Who approves a release, and how
to check a signature: [docs/CODE-SIGNING.md](https://github.com/AntonBabchenko/Lucerna/blob/main/docs/CODE-SIGNING.md).

## Note on macOS

${MACOS_NOTE}`,
};

/**
 * @param {{ version: string, signing: string }} release
 * @returns {string}
 */
export function composeReleaseNotes({ version, signing }) {
  if (!version) throw new Error('the release version is missing');
  if (!Object.hasOwn(SIGNING_SECTIONS, signing)) {
    throw new Error(`unknown signing mode: ${JSON.stringify(signing)}`);
  }
  return `Lucerna ${version}.

See CHANGELOG.md for the full feature list (in Russian:
src/lib/changelog/locales/ru.md). This release ships
Windows (NSIS \`-setup.exe\`), Linux (\`.AppImage\`, \`.deb\`, \`.rpm\`),
and macOS (Universal2 \`.dmg\`, unsigned) artifacts.

## Verifying this release

Every artifact is signed with cosign (keyless, sigstore) by this
repo's GitHub Actions OIDC identity. To verify any artifact:

\`\`\`
cosign verify-blob \\
  --bundle <artifact>.cosign.bundle \\
  --certificate-identity-regexp 'https://github.com/AntonBabchenko/Lucerna/.github/workflows/release.yml@.*' \\
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \\
  <artifact>
\`\`\`

Checksums are in \`SHA256SUMS\`. A CycloneDX SBOM is attached as
\`lucerna-${version}.cdx.json\`.

${SIGNING_SECTIONS[signing]}
`;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [version, signing] = process.argv.slice(2);
  process.stdout.write(composeReleaseNotes({ version, signing }));
}
