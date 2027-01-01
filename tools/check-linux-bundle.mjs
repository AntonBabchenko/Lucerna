#!/usr/bin/env node
// Reads the packed AppImage and fails when it could not start elsewhere:
//
//   node tools/check-linux-bundle.mjs <Lucerna.AppImage>
//
// 1. Every binary in it, ours and the libraries it carries, may ask for a glibc
//    no newer than GLIBC_MAX. A newer one means the build machine changed: in
//    v0.29.0 and v0.30.0 `ubuntu-latest` had become 26.04 and the AppImage did
//    not start on Ubuntu 24.04 ("version `GLIBC_2.43' not found").
// 2. Libraries that must come from the user's system are not in it. An old
//    libwayland-client under a new Mesa fails with EGL_BAD_PARAMETER.
// 3. The menu entry is complete.
//
// The .deb and .rpm hold the same binary and take their libraries from the
// system, so the first check covers them too. Needs Linux and `readelf`.

import { execFileSync } from 'node:child_process';
import { mkdtempSync, openSync, readdirSync, readFileSync, readSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

/** Ubuntu 24.04's, the machine the packages are built on. */
export const GLIBC_MAX = '2.39';

/**
 * Tied to the graphics driver of the user's system. The graphics part of the
 * AppImage project's own list (pkg2appimage/excludelist); the other
 * libwayland-* may be carried.
 */
const FROM_THE_SYSTEM =
  /^lib(wayland-client|EGL|GL|GLX|GLdispatch|GLESv2|gbm|drm|glapi|vulkan)\.so/;

/** @param {string} version */
const parts = (version) => version.split('.').map(Number);

/**
 * Negative, zero or positive, like a sort callback; "2.5" is older than "2.39".
 * @param {string} a
 * @param {string} b
 */
export function compareVersions(a, b) {
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/**
 * The newest glibc named in `readelf --version-info` output, or null.
 * @param {string} readelfOutput
 */
export function newestGlibc(readelfOutput) {
  const found = [...readelfOutput.matchAll(/\bGLIBC_(\d+(?:\.\d+)+)/g)].map((m) => m[1]);
  return found.sort(compareVersions).at(-1) ?? null;
}

/** @param {string} path */
export function mustComeFromTheSystem(path) {
  return FROM_THE_SYSTEM.test(basename(path));
}

/**
 * What is wrong with the text of the .desktop entry.
 * @param {string} text
 */
export function desktopEntryProblems(text) {
  /** @param {string} key */
  const value = (key) => text.match(new RegExp(`^${key}=(.*)$`, 'm'))?.[1].trim() ?? '';
  const problems = [];
  if (!value('Categories').split(';').includes('Game')) problems.push('Categories has no Game');
  if (!value('Exec')) problems.push('Exec is empty');
  if (!value('Comment') || /windows/i.test(value('Comment'))) {
    problems.push(`Comment is empty or about Windows: "${value('Comment')}"`);
  }
  return problems;
}

/** @param {string} dir */
function files(dir) {
  return readdirSync(dir, { withFileTypes: true, recursive: true })
    .filter((e) => e.isFile())
    .map((e) => join(e.parentPath, e.name));
}

/** @param {string} path */
function isElf(path) {
  const head = Buffer.alloc(4);
  const fd = openSync(path, 'r');
  readSync(fd, head, 0, 4, 0);
  return head.equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46]));
}

/** @param {string} appImage */
function main(appImage) {
  const work = mkdtempSync(join(tmpdir(), 'lucerna-bundle-'));
  const problems = [];
  let binaries = 0;
  let menuEntries = 0;
  try {
    execFileSync(resolve(appImage), ['--appimage-extract'], { cwd: work, stdio: 'ignore' });
    const root = join(work, 'squashfs-root');
    for (const path of files(root)) {
      const name = relative(root, path);
      if (mustComeFromTheSystem(path)) problems.push(`${name}: must come from the user's system`);
      if (name.startsWith('usr/share/applications/') && name.endsWith('.desktop')) {
        menuEntries += 1;
        for (const p of desktopEntryProblems(readFileSync(path, 'utf8')))
          problems.push(`${name}: ${p}`);
      }
      if (!isElf(path)) continue;
      binaries += 1;
      const info = execFileSync('readelf', ['--version-info', '--wide', path], {
        encoding: 'utf8',
        maxBuffer: 64 * 1024 * 1024,
      });
      const glibc = newestGlibc(info);
      if (glibc && compareVersions(glibc, GLIBC_MAX) > 0) {
        problems.push(`${name}: needs glibc ${glibc}, the limit is ${GLIBC_MAX}`);
      }
    }
    // A layout this script does not know must not pass as "nothing wrong".
    if (binaries < 50) problems.push(`only ${binaries} binaries found, expected WebKitGTK and GTK`);
    if (menuEntries === 0) problems.push('no menu entry in usr/share/applications');
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  if (problems.length > 0) {
    console.error(`${basename(appImage)} would not start everywhere:\n${problems.join('\n')}`);
    process.exit(1);
  }
  console.log(`${basename(appImage)}: ${binaries} binaries, none needs glibc above ${GLIBC_MAX}.`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  if (!process.argv[2]) {
    console.error('usage: node tools/check-linux-bundle.mjs <Lucerna.AppImage>');
    process.exit(2);
  }
  main(process.argv[2]);
}
