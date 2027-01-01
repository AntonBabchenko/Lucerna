# Code signing policy

> **Status: not active yet.** Every release so far, v0.30.0 included, has Windows
> files without an Authenticode signature. This page describes how releases are
> signed once [SignPath Foundation](https://signpath.org) accepts the project.
> Until then, verify a download with cosign and `SHA256SUMS`, as the release
> notes explain.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)

## What is signed

Two Windows files of each release:

- `lucerna.exe`, the launcher itself;
- `Lucerna_<version>_x64-setup.exe`, the installer that contains it.

Both must carry the product name `Lucerna` and the version of the release, or
SignPath refuses to sign them. The configuration is in
[`.signpath/`](../.signpath/).

Not signed this way:

- **Third-party files.** Anything we did not build keeps the state its authors
  published it in.
- **The uninstaller.** The installer writes it during installation.
- **Linux packages and the macOS `.dmg`.** They are covered by cosign and
  `SHA256SUMS` like everything else. The macOS app is signed ad hoc and not
  notarized.

## Who can do what

| Role | Who | What it means |
|---|---|---|
| Author | [@AntonBabchenko](https://github.com/AntonBabchenko) | Can change the source code |
| Reviewer | [@AntonBabchenko](https://github.com/AntonBabchenko) | Reviews every change proposed by anyone else before it is merged |
| Approver | [@AntonBabchenko](https://github.com/AntonBabchenko) | Approves each request for the real certificate by hand |

Lucerna has one maintainer, so one person holds all three roles. Access to GitHub
and to SignPath requires multi-factor authentication.

## How a release is signed

1. A version tag starts [`release.yml`](../.github/workflows/release.yml) on
   runners hosted by GitHub. Nothing is built or signed on a personal computer.
2. The workflow builds `lucerna.exe` and submits it to SignPath. SignPath checks
   that the file came from a GitHub Actions build of this repository.
3. The approver approves the request.
4. The signed program is packed into the installer. The workflow unpacks it again
   and stops if it is not the signed file, byte for byte.
5. The installer is submitted and approved the same way.
6. Only then are `SHA256SUMS` and the cosign signatures made, so they cover the
   files people download.

If signing fails or is refused, the release is not published. There is no
unsigned fallback.

Release candidates (`-rc` tags) are signed with a test certificate that Windows
does not trust. Treat them as unsigned.

## How to check a signature

In PowerShell:

```powershell
Get-AuthenticodeSignature .\Lucerna_<version>_x64-setup.exe | Format-List Status, SignerCertificate
```

`Status` must be `Valid`, and the certificate must belong to SignPath Foundation.

A signature says who published a file and that nobody changed it since. It does
not say that the program has no bugs, and Windows SmartScreen may still warn
about a new release. To find out which commit and workflow produced a file, use
the cosign bundle next to it.

## Privacy

Lucerna has no telemetry and no servers of its own. On startup it asks Mojang for
the list of Minecraft versions and GitHub for a new Lucerna version; the second
check can be turned off. It contacts other services when a feature needs them.
[`PRIVACY.md`](../PRIVACY.md) lists the destinations and what is sent there.

## Reporting a problem

If a signed file looks wrong, or you think a release broke this policy, report it
privately as described in [`SECURITY.md`](../SECURITY.md).
