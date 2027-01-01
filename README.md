# Lucerna

[![CI](https://github.com/AntonBabchenko/Lucerna/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AntonBabchenko/Lucerna/actions/workflows/ci.yml?query=branch%3Amain)

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

**Lucerna** — a clean, transparent open-source Minecraft launcher for
Windows. No telemetry, no ad injection, no hidden processes, no bundled adware.
The launcher itself is open-source under GPL-3.0-or-later; the Java runtime and Minecraft
files come straight from Mojang and are never modified.

> **Lucerna** /luˈkɛr.na/ — Latin for "lamp / light-bearer".

Lucerna integrates the official Modrinth, CurseForge, FTB, ATLauncher, Hangar,
and Vanilla Tweaks APIs for browsing mods, resource packs, shaders, datapacks,
modpacks, and server plugins.
It supports Fabric / Quilt / Forge / NeoForge, isolates every Minecraft install
into its own instance, runs several instances at once, hosts your own servers,
and ships Microsoft / Xbox Live sign-in and offline play as equal first-class
options.

The principles that constrain every decision live in
[`docs/PRINCIPLES.md`](docs/PRINCIPLES.md). The release and supply-chain stance
lives in [`docs/SECURITY.md`](docs/SECURITY.md).

## What works today

**Accounts** — sign in with a Microsoft / Xbox Live account (the full PKCE
OAuth → Xbox Live → XSTS → Minecraft Services chain runs in-process), or use
an offline account for LAN and single-player. Multiple accounts coexist in a
switcher.

**Instances** — multiple isolated `.minecraft` directories side-by-side. Each
instance has its own MC version, mod loader, mods, configs, worlds, JVM args,
and custom icon. Switching instance switches Minecraft install
with one click, and several instances can run **concurrently** — the launcher
tracks each running game separately and surfaces them in a running-instances
popover. Instances share nothing unless you ask: one can copy mod data (maps,
schematics, replays) from another, and instances that opt in share their
server list, command history and hotbars. An instance can be cloned (choosing what comes along), and existing
installs can be imported from the official Mojang launcher, Prism, the
CurseForge and Modrinth apps, ATLauncher, X Minecraft Launcher, Legacy
Launcher, TLauncher, or a plain `.minecraft` folder. The same mod jar is stored
once and hard-linked into every instance that uses it, so ten instances sharing
a mod cost the space of one.

**Launching** — per-instance memory and JVM tuning, a GPU preference
(automatic / high-performance / power-saving; one setting for all instances),
and Quick Play: jump straight
into a specific world or server from the launcher on MC 1.20+.

**Mod loaders** — Fabric (Quilt as a Fabric superset), Forge (every era,
1.7.10 through current), NeoForge. Installer logic runs in-process; no
external Forge installer wizard required.

**Add-ons** — search Modrinth + CurseForge inside the launcher for mods,
resource packs, shaders, and datapacks. Filter by MC version + loader
(defaulted to the active instance), live MC version combobox. Install resolves
required dependencies automatically; optional deps are surfaced as checkboxes
in the dependency dialog. The "Installed" sub-tab manages what is on disk, with
bulk actions and a one-click update check across the whole instance.
Resource packs, shaders, and datapacks can also be installed manually from a
file.

**Datapacks** (Beta) — a per-instance datapack library: install once, then
choose which worlds each pack goes into. A pack is stored once and linked into
every world that uses it, updates propagate to all of them while keeping each
world's own on/off setting, and removal offers to clear the pack out of those
worlds in the same step. A **Vanilla Tweaks** builder opens the same tick-list
the site has and installs the result as ordinary, updatable datapacks. Needs
Minecraft 1.13+.

**Translations** (Beta) — a coverage report for the mods in an instance, plus
an editor for writing your own text for any string a mod shows. Your writing is
collected into a resource pack that sits alongside the mods — nothing is ever
patched into a jar. Only the strings you changed go into the pack, so a mod
author's later fix still reaches you. Optionally, a model can draft the
translations first: bring your own API key for Anthropic, Gemini or Groq, or
point it at a model running on your own machine. Translations are stored per
mod, so one fix applies to every instance with that mod, and they can be
exported as a file to hand to someone else. Applying needs Minecraft 1.13+
(below that a mod's own translations outrank any resource pack, so an override
would have no effect); the coverage report works on any version.

**Optimise** — one button on an instance's Overview installs a curated,
loader- and version-aware set of performance mods, previewing exactly what it
will install and skipping what you already have.

**Modpacks** — a browser across four sources — Modrinth, CurseForge, FTB, and
ATLauncher — as a sidebar-level view (not per-instance, since installing a pack
creates a new instance). Browse, drag-drop a `.mrpack` or CurseForge `.zip`, or
paste a pack page link. The install button names the pack version, Minecraft
version and loader it will use before you commit. Pack updates carry their
version provenance forward and show a cumulative changelog of what changed, and
an installed pack can be switched to **any** published version — older
included — after a review screen listing the added / updated / removed files
and the risks of that direction. Missing-mod and distribution-disabled cases
are surfaced to the user instead of silently failing. Capabilities differ
by source — Modrinth and CurseForge support export and server-side filtering,
FTB and ATLauncher do not.

**Worlds** — per-instance world list with size + recency, zip-backed
backups (Replace / As-copy restore modes), import of an existing world
folder or archive, a per-world datapack tab, and a delete-with-confirmation
flow.

**Skins and capes** — pick any cape your Microsoft account owns and upload a
skin, with a 3D preview of the result. A built-in skin editor paints directly
on the 3D model or on the flat 2D atlas, with symmetry, poses, an editable
colour palette, and full undo history. Saved skins live in a thumbnail library
with one-click switching and a cape remembered per skin. The editor works
without a Microsoft account, so an offline player can author a skin and export
it.

**Screenshots** — per-instance gallery of the game's screenshots with
thumbnails, a lightbox viewer, and a simple annotator. Group by day or month,
sort either direction, and page through a collection of any size.

**Logs** — four-source viewer (game log / game console / crash reports /
launcher) with severity colour stripes, search-and-navigate (next/prev +
N-of-M), line-wrap and stack-trace folding toggles, structured crash-report
view with collapsible sections, inline hints on known errors, and one-click
"Share to mclo.gs" with client-side anonymisation of user paths, session
tokens, and LAN IPs. The game-console source captures the process's raw
stdout/stderr, so JVM-level failures that never reach `latest.log` are still
visible. A fifth **History** view lists what the launcher did to that instance
— installs, updates, removals, repairs, launch outcomes — and a crash report
or diagnosed log shows what changed in the 24 hours before it.

**Operations** — every long-running job (game install, mod install or update,
modpack import or update, integrity verify) reports into one operations strip
that says what is running and what it belongs to, no matter which screen
started it. A finished import or update carries a per-file report of where
each file came from and whether it was downloaded or reused from cache.

**Diagnosis and repair** — when a run fails, the launcher reads the logs and
offers the concrete fix rather than just showing the stack trace: raise the
heap, reinstall the loader, disable or reinstall an offending mod, restore
mods a pack is missing. Instances can also be verified against their manifests
and repaired on demand.

**Servers** — a full second mode alongside the client, reached from the
Client / Servers switcher. Run your own Minecraft server from the launcher:
create one on any of seven cores (Vanilla / Fabric / Quilt / Forge / NeoForge /
Paper / Purpur) and switch cores later, start and stop it with a live console,
save and join servers from a servers.dat-backed list, and diagnose start-up
failures. Manage mods or plugins per core (Modrinth + CurseForge for mods,
Modrinth + Hangar for plugins, with update checks), datapacks, the whitelist,
and every vanilla `server.properties` key through a documented editor. Take
scheduled or manual backups. Build a server from an existing instance (or an
instance from a server), then export the assembled server as a `.zip` or upload
it over SFTP to a host you provide.

**Playtime** — per-instance session-time tracking shown on the Overview
tab (total / sessions / last session).

**Updates** — an in-app update check against GitHub Releases with a
one-click self-update: the installer is downloaded, verified against its
`SHA256SUMS` and cosign signature, and launched (Windows NSIS installer;
Linux AppImage in-app, with an honest deb/rpm fallback). No auto-updates
run without you asking.

**Themes** — change how the launcher looks with a theme: one small `.json` file
with colours and shape, and no code in it. Import one under Settings →
Appearance → Style, or make your own with the guide:
[`docs/THEMES.md`](docs/THEMES.md)
([по-русски](docs/THEMES.ru.md)).

**System integration** — a choice of what the launcher does when a game
starts (stay open, minimise, or hide to the tray) with auto-restore on game
exit, a compact mini-window mode,
light/dark/system theme picker, an English / Russian interface language
switch, a relocatable data root, and a guided tour the first time you visit
an instance's Settings tab / Add-ons / Logs / Modpacks / Worlds / Servers /
server management.
Desktop shortcuts can be created for an instance — or straight into a world
or onto a saved server — carrying the instance's own picture as their icon.
Showing player counts for your saved servers is a separate permission, off by
default: leave it off and the launcher sends nothing to those hosts.

**Transparency** — every outbound HTTP request goes through a single
chokepoint with a static host allowlist. Every subprocess the launcher
runs is built in one Rust module, and the only other thing it ever
starts — your default browser or file manager, when you click a link or
an "open folder" button — comes from a fixed, test-enforced set of call
sites. Adding a network destination or a process is a deliberate code
change, not an emergent capability.

## Known limitations

- **Windows is the primary target.** Linux (`.AppImage` / `.deb` / `.rpm`)
  and macOS (Universal2 `.dmg`) are **beta** — built, signed, and published
  by CI, but not yet verified end-to-end on those desktops.
- **Not code-signed / notarized.** Windows SmartScreen warns on first run;
  click "More info" → "Run anyway". The macOS `.dmg` is only ad-hoc signed,
  so Gatekeeper quarantines a downloaded copy — clear it with
  `xattr -dr com.apple.quarantine /Applications/Lucerna.app`, or
  right-click → Open on first launch. OS-level signing/notarization is a
  v1.0 concern.

## System requirements

Lucerna itself is a lightweight desktop app — the real hardware demands
come from Minecraft, which the launcher downloads and runs.

To run the launcher:

- Windows 10 (64-bit) or Windows 11 (primary). Beta builds also exist for
  Linux (x86_64) and macOS (Apple Silicon + Intel, via Universal2).
- WebView2 runtime. Preinstalled on Windows 11; on Windows 10 the installer
  downloads and installs it automatically if it is missing.
- An internet connection for the first download of each Minecraft version.
  Once a version is installed, offline play works without one.
- Java is **not** a prerequisite — the launcher downloads the correct Java
  runtime straight from Mojang for each Minecraft version. If you prefer your
  own (GraalVM, a tuned JDK), point an instance at it under its Settings tab → Advanced.

To actually play Minecraft (these are Minecraft's own requirements, not the
launcher's):

- 4 GB RAM minimum; 8 GB or more recommended, especially with mods.
- A GPU with modern OpenGL support.
- Disk space scales with use. Each instance is an isolated `.minecraft`
  directory — from a few hundred MB for a vanilla instance to several GB
  for a heavy modpack. Plan for 10+ GB free if you keep multiple instances.

## Install

Download the latest installer from the [Releases page](https://github.com/AntonBabchenko/Lucerna/releases).

- `Lucerna_<version>_x64-setup.exe` — NSIS installer, in English and Russian.

Or install it with [winget](https://learn.microsoft.com/windows/package-manager/winget/):

```powershell
winget install --id Lucerna.Lucerna --exact
```

winget downloads the same installer from the Releases page and checks its
SHA-256 before running it. A new version can reach winget a little later than
the Releases page.

Lucerna installs to `%LOCALAPPDATA%\Lucerna\` by default, per-user, with no UAC
prompt. Launcher data (instances, worlds, mods, caches, Java runtimes, logs)
lives in a `LucernaData` folder **next to the executable**, so uninstalling
while keeping your data and later reinstalling into the same folder reattaches
everything with no configuration. If that location isn't writable it falls back
to `%APPDATA%\com.lucerna.app\`, which is also where installs predating this
scheme keep their data. Either way, the whole data root can be moved elsewhere
from Settings → Storage, which migrates the existing data with it.

The Windows uninstaller lists every folder it found — game data, launcher
settings and logs, browser cache, leftovers of older installers — with its path
and size, plus how many saved sign-ins sit in Windows Credential Manager, and
asks once whether to erase it all. Keeping your data is the default answer.

Beta builds for other platforms are published to the same Release:

- **Linux** (beta) — `.AppImage` (portable), `.deb`, or `.rpm`, for x86_64
  systems with glibc 2.39 or newer: Ubuntu 24.04, Linux Mint 22, Debian 13,
  Fedora 40, SteamOS 3.7 and later. Install the packages with
  `sudo apt install ./Lucerna_<version>_amd64.deb` or
  `sudo dnf install ./Lucerna-<version>-1.x86_64.rpm`; plain `rpm` refuses the
  file on Fedora 45 and later, because it carries no GPG signature. See
  [Linux: if the window is empty](#linux-if-the-window-is-empty) when Lucerna
  starts but shows nothing.
- **macOS** (beta) — `Lucerna_<version>_universal.dmg` (Universal2, Apple
  Silicon + Intel). The app is ad-hoc signed, not notarized, so clear the
  Gatekeeper quarantine after dragging **Lucerna** to `/Applications`:
  `xattr -dr com.apple.quarantine /Applications/Lucerna.app`.

Prefer to compile it yourself? See [Build from source](#build-from-source).

### Linux: if the window is empty

WebKitGTK, which draws Lucerna's window on Linux, can show an empty window or
close at once with NVIDIA's own driver. When that driver is loaded, Lucerna sets
`__NV_DISABLE_EXPLICIT_SYNC=1` on Wayland, or `WEBKIT_DISABLE_DMABUF_RENDERER=1`
on X11 if the NVIDIA card runs the screen. Only Lucerna's own window gets them,
the game does not. If the window is still empty, start Lucerna from a terminal
with the stronger switch:

```bash
WEBKIT_DISABLE_DMABUF_RENDERER=1 lucerna
```

With the AppImage, put the path of the file in place of `lucerna`. A value you
set yourself always wins: Lucerna then adds nothing.

## Build from source

You need Git, Rust, Node.js with pnpm, and your platform's native build tools.
[`docs/BUILDING.md`](docs/BUILDING.md) lists the prerequisites for Windows,
Linux and macOS, and covers release bundles and build-time options. With them
installed:

```sh
git clone https://github.com/AntonBabchenko/Lucerna.git
cd Lucerna
corepack enable     # runs the pnpm version package.json pins
pnpm install
pnpm tauri dev      # run in development
pnpm tauri build    # build this platform's bundles into src-tauri/target/release/bundle/
```

Run the test suite:

```sh
cargo test --manifest-path src-tauri/Cargo.toml
pnpm test
pnpm typecheck
pnpm lint
```

See [`docs/TESTING.md`](docs/TESTING.md) for the full test layout, including
when a single-threaded run is required.

## Code signing policy

Lucerna's Windows releases are not code-signed yet. Once SignPath Foundation
accepts the project, they will be signed like this:

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)

[`docs/CODE-SIGNING.md`](docs/CODE-SIGNING.md) says what is signed, who approves
it and how to check a signature. What Lucerna sends over the network, and where,
is in [`PRIVACY.md`](PRIVACY.md).

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE).

    Lucerna — a clean, transparent open-source Minecraft launcher.
    Copyright (C) 2026 Anton Babchenko

    This program is free software: you can redistribute it and/or modify
    it under the terms of the GNU General Public License as published by
    the Free Software Foundation, either version 3 of the License, or
    (at your option) any later version.

    This program is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
    GNU General Public License for more details.

    You should have received a copy of the GNU General Public License
    along with this program.  If not, see <https://www.gnu.org/licenses/>.

If you fork this project you must license your fork under GPL-3.0 or a later
version. This is intentional: it prevents the kind of re-skinned-with-telemetry
fork that motivated Lucerna in the first place.

## Translations

Lucerna ships in English and Russian, and is open for community translation on
[Hosted Weblate](https://hosted.weblate.org/engage/lucerna/) — no coding
required, everything happens in the browser. See
[`docs/TRANSLATING.md`](docs/TRANSLATING.md) to add or improve a language.

## Contributing

Contributions are welcome. The codebase is built in vertical slices with a
spec → plan → TDD implementation → code review → squash-merge cadence.

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for branch, commit, and PR
conventions plus the build and test commands, and [`CLAUDE.md`](CLAUDE.md)
for the working agreement, repo layout, and forbidden patterns.
