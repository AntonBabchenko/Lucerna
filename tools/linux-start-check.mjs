#!/usr/bin/env node
// Starts the packed launcher and fails unless its page is drawn and a link
// reaches the system's browser:
//
//   xvfb-run -a dbus-run-session -- node tools/linux-start-check.mjs <Lucerna.AppImage>
//
// CI runs it on the distribution the AppImage was built on and on a newer one.
// The link is half of the check on purpose: from v0.30.0's AppImage no link
// opened on another distribution, the Microsoft sign-in page included, and the
// launcher reported success. A program of ours stands in for the browser.
//
// Needs `WebKitWebDriver` (Debian/Ubuntu: webkit2gtk-driver, from 26.04 webkitgtk-webdriver) and xdg-utils.
// Everything the launcher writes goes to a home directory of its own.

import { spawn } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const binary = process.argv[2] && resolve(process.argv[2]);
if (!binary || !existsSync(binary)) {
  console.error('usage: node tools/linux-start-check.mjs <launcher binary or AppImage>');
  process.exit(2);
}

const PORT = 4488;
const LINK = 'https://example.com/lucerna-start-check';
const home = mkdtempSync(join(tmpdir(), 'lucerna-start-'));
const opened = join(home, 'opened.txt');

function standInBrowser() {
  const apps = join(home, '.local/share/applications');
  const config = join(home, '.config');
  for (const dir of [apps, config]) mkdirSync(dir, { recursive: true });
  const script = join(home, 'browser.sh');
  writeFileSync(
    script,
    `#!/bin/sh\necho "$1" > "${opened}"\nenv > "${opened}.tmp"\nmv "${opened}.tmp" "${opened}.env"\n`,
  );
  chmodSync(script, 0o755);
  const entry = [
    '[Desktop Entry]',
    'Type=Application',
    'Name=Stand-in browser',
    `Exec=${script} %u`,
    'MimeType=x-scheme-handler/https;',
    '',
  ];
  writeFileSync(join(apps, 'stand-in.desktop'), entry.join('\n'));
  writeFileSync(
    join(config, 'mimeapps.list'),
    '[Default Applications]\nx-scheme-handler/https=stand-in.desktop\n',
  );
}

async function request(method, path, body) {
  const response = await fetch(`http://127.0.0.1:${PORT}${path}`, {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(60_000),
  });
  const { value } = await response.json();
  if (!response.ok) throw new Error(`${path}: ${value?.error}: ${value?.message}`);
  return value;
}

/** Repeats `probe` until it returns something truthy. */
async function until(what, seconds, probe) {
  let last;
  for (let i = 0; i < seconds * 2; i++) {
    try {
      const value = await probe();
      if (value) return value;
    } catch (e) {
      last = e;
    }
    await sleep(500);
  }
  throw new Error(`${what}: not within ${seconds} s${last ? ` (${last.message})` : ''}`);
}

standInBrowser();
const driver = spawn('WebKitWebDriver', [`--port=${PORT}`], {
  stdio: 'inherit',
  env: {
    ...process.env,
    HOME: home,
    XDG_CONFIG_HOME: join(home, '.config'),
    XDG_DATA_HOME: join(home, '.local/share'),
    // Selects xdg-open's own lookup through `gio`, the one that failed.
    XDG_CURRENT_DESKTOP: 'GNOME',
    TAURI_WEBVIEW_AUTOMATION: 'true',
  },
});
driver.on('error', (e) => {
  console.error(`WebKitWebDriver: ${e.message}`);
  process.exit(1);
});

let session;
let failure;
try {
  await until('WebKitWebDriver', 10, () => request('GET', '/status'));
  const capabilities = { alwaysMatch: { 'webkitgtk:browserOptions': { binary, args: [] } } };
  session = `/session/${(await request('POST', '/session', { capabilities })).sessionId}`;
  const js = (script) => request('POST', `${session}/execute/sync`, { script, args: [] });

  const buttons = await until('the page', 40, () =>
    js('return [...document.querySelectorAll("button")].filter((b) => b.offsetParent).length'),
  );
  console.log(`page drawn: ${buttons} buttons`);

  await js(
    `window.__TAURI_INTERNALS__.invoke('plugin:opener|open_url', { url: '${LINK}' }); return 1`,
  );
  await until('the link in the browser', 15, () => existsSync(`${opened}.env`));
  const got = readFileSync(opened, 'utf8').trim();
  if (got !== LINK) throw new Error(`the browser got "${got}"`);
  const leaked = readFileSync(`${opened}.env`, 'utf8')
    .split('\n')
    // By value: whatever still points into the mounted or unpacked AppImage.
    .filter((line) => /^(APPDIR|APPIMAGE)=|\/\.mount_|appimage_extracted/.test(line));
  if (leaked.length > 0) throw new Error(`the browser inherited ${leaked.join(', ')}`);
  console.log('link opened with a clean environment');
} catch (e) {
  failure = e;
} finally {
  if (session) await request('DELETE', session).catch((e) => console.error(`close: ${e.message}`));
  driver.kill();
}
if (failure) {
  console.error(`FAIL ${failure.message}`);
  process.exit(1);
}
