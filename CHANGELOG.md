# Changelog

All notable changes to Lucerna are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Translations: [Русский](src/lib/changelog/locales/ru.md). The launcher shows
this changelog in its interface language and falls back to English, saying so,
for anything not translated yet. See [`docs/TRANSLATING.md`](docs/TRANSLATING.md)
to add a language.

Development happens continuously on `main`. Versions between `0.1.0` and the first
published release were untagged feature milestones; the first packaged public
release is **0.9.0**.

Each section describes the difference from the previous release, not the
sequence of commits that produced it. A defect introduced and fixed between two
releases never reached anyone, so it does not belong under **Fixed** — where the
behaviour is worth knowing, it is stated as a property of the feature under
**Added** instead.

## [Unreleased]

### Added

- **Find the mod that breaks the game.** Lucerna starts the game a few times with
  different mods on, each time in a temporary copy, and names the mod, or the two
  that only break together. Your instance and worlds stay untouched; start it after
  a crash on the Overview or in the logs, or from the ⋯ menu of the mod list.
- **Move the window by any empty place (Windows).** Hold the background, a gap
  between cards or a plain label and pull, in a dialog too. A maximised window
  still moves only by its top row.
- **Play with a friend.** A new window on Overview helps you choose a mod that lets
  a friend into your world without a server of your own, and saves your mods and
  settings as one file. When your set changes, the next file updates the instance
  your friend already has: their worlds and the mods they added stay.
- **Shared game options on Minecraft 26.4 and 26.4.1.** They were refused there as
  too new. The new "Improved Fog" setting is shared too, and the key for the Social
  Interactions screen carries over to its new name, Other Players.
- **Vulkan crashes explained (Minecraft 26.2 and newer).** Lucerna now recognises a
  mod that needs OpenGL, a graphics card that stopped responding, and a game that
  found no working graphics. Where OpenGL can help, one button switches the instance
  to it in the game's own settings.
- **Limit file access (Windows, beta).** With it on, mods can't read browser passwords
  or other personal files in your user folder; they still see the Minecraft session and
  the screen. Turn it on per instance under Settings → Security; an older Lucerna
  ignores it.
- **Groups in the list of mods.** The "Groups" button splits the list into the
  pack's mods, the ones you added and the libraries, and you can make groups of
  your own. A group of yours turns on or off as a whole, and Lucerna asks first
  when other mods need it.
- **See which mods don't match the server.** When a server refuses you over mods,
  the Logs window lists them with a button for each: install, switch the version,
  enable or disable. For your own server Lucerna compares both sides and copies
  what is missing from it; "Compare with a profile…" on the server's Overview does
  that before you join.
- **Minecraft's own Java settings on 26.1 and newer.** On a computer with 16 GB of
  memory or more, an instance now starts with the Java settings Mojang ships for its
  version, unless you gave it another Java version. The memory and Java arguments you
  set still come first.

### Fixed

- **A server's Overview no longer offers your router's address.** Among the
  addresses for friends on your network it listed the router too, and nobody could
  join through that one.
- **Turning a mod on or off never replaces another file.** If the folder already
  held a different jar under the name the mod was about to get, that jar was lost.
  Lucerna now refuses and names the file.
- **Forge and NeoForge mods added from a file keep their own name.** The list showed
  the name of the file instead, such as `lootr-neoforge-1.21.1`. Mods added before
  keep the name they have.
- **Offline accounts no longer ask Mojang for a skin.** The launcher sent the
  account's UUID on startup to look for a picture that could not exist. The
  lookup for Microsoft accounts is now described in `PRIVACY.md`.
- **The AppImage starts on Ubuntu 24.04 again.** Those of 0.29.0 and 0.30.0 asked
  for a newer system library and closed at once there and on other systems of
  that age.
- **The AppImage starts on Wayland without X11.** It used to insist on X11 and
  close with an error when there was none.
- **Links and folders open from the AppImage.** On some distributions nothing
  happened, and signing in with Microsoft was impossible because its page never
  appeared.
- **The AppImage no longer passes its own libraries to the game, Java and
  servers.** They now get the settings of your session.
- **Desktop shortcuts made from the AppImage keep working after you close
  Lucerna.** Delete the old ones and create them again. A `%` or a quote in a
  world's name no longer breaks a shortcut either.
- **An empty window with an NVIDIA card on Linux is less likely.** Lucerna sets
  the switch WebKitGTK needs there, unless you set one yourself.
- **Updated game files reach versions you already installed.** Mojang re-issued
  282 versions on 2026-12-28; Lucerna now fetches such changes before the game
  starts, without touching mods or worlds.
- **CurseForge downloads follow the new key rule.** Lucerna sends the CurseForge
  key with each download, and says so when a download needs a key and there is
  none.
- **Java is no longer lost to an interrupted update.** A new build replaces the
  old one only once it is complete, and never while a game or server uses it.
- **Your own server starts while Mojang is down,** if the Java it needs is already
  there.

### Security

- **A crafted modpack can no longer delete a `.jar` outside its instance.** A
  `.mrpack` with a path in place of a file's checksum could lead the cleanup of
  the download cache to another file. Anything that is not a checksum is now
  refused.
- **Lucerna's Java stays up to date (CVE-2026-114938, "Java4Shell").** Before a
  game or your own server starts, Lucerna installs the newer Java if Mojang has
  one. A game can be started on the old one instead, and offline play still works.
- **A vulnerable Java runs with the affected part switched off.** If you chose
  that Java yourself, Lucerna also warns you, at launch and under the Java
  choice, because only you can update it.
- Bumped `zbus` 5.19.2 → 5.19.3 for RUSTSEC-2026-0752, a deadlock in Linux
  programs that add or remove D-Bus objects while they answer calls. Lucerna
  adds its only one at startup, so it was not affected.

## [0.30.0] — 2026-12-31

### Added

- **A new look, in four styles.** Lucerna now opens in Day and Night, with a pixel
  landscape that follows light and dark mode. Forged Lantern, Workbench, Cartridge
  and the previous look, Classic, are in Settings → Appearance → Style.
- **Themes you can make and share.** Settings → Appearance → Style imports a small
  `.json` file with colours, corners, buttons and a heading font of its own.
  Lucerna says which text would be hard to read, and goes back to the previous look
  if you do not confirm such a theme within 15 seconds.

### Changed

- **The Windows title bar is gone.** Minimize, maximize and close now sit in the tab
  row in the colours of your theme, and the launcher opens a little wider to make
  room for them. Linux and macOS keep the system title bar.
- **Simplified Chinese is almost complete.** Only a few of the newest texts are
  still in English. If your system is in Simplified Chinese and the language is set
  to System, Lucerna now opens in Chinese.

### Fixed

- **A modpack moved off its Minecraft version can be put back from the migration
  plan.** If an instance was switched to another Minecraft version or loader with
  its modpack kept, the plan sent the pack's mods to "the modpack update flow",
  where the pack read as up to date. It now says what the pack is built for and
  offers to restore that, with the same "Back up worlds first" choice as a pack
  update, or to pick a pack version made for the instance's Minecraft when there
  is one.

### Security

- Bumped `rusqlite` 0.32.1 → 0.41.1, which bundles SQLite 3.54.1, for
  RUSTSEC-2026-0459. Modrinth App import reads that launcher's `app.db`, and a
  crafted `app.db` and `-wal` pair, such as in a copied Modrinth App folder
  picked for import, could make the older SQLite return stale bytes of the
  launcher's memory as profile data.
- Bumped `serde_json` 1.0.149 → 1.0.157 for RUSTSEC-2026-0649,
  RUSTSEC-2026-0650 and RUSTSEC-2026-0659. A mod or data pack with a crafted
  description file could crash the launcher when it read that file.
- Bumped `russh` 0.61.2 → 0.65.4 for RUSTSEC-2026-0492 and RUSTSEC-2026-0495.
  Uploading a server over SFTP now ignores channel messages the host had no
  right to send; the second advisory is about an SSH agent, which Lucerna does
  not run. Host keys you already trusted stay trusted.
- Bumped `zbus` 5.15.0 → 5.19.2 for RUSTSEC-2026-0724. On Linux, another
  program could cut the launcher off from D-Bus, which it uses to bring its open
  window forward when it is started again.
- Bumped `ammonia`, `cookie`, `curve25519-dalek`, `url` and `zip` for
  RUSTSEC-2026-0533, RUSTSEC-2026-0716, RUSTSEC-2026-0594, RUSTSEC-2026-0620,
  RUSTSEC-2026-0592 and RUSTSEC-2026-0548. Lucerna's own code does not use the
  affected features.

## [0.29.0] — 2026-11-07

### Added

- **Finish a pack whose files Lucerna can't download.** When a mod's author
  forbids other launchers from downloading it, the pack now offers Finish
  install: open the files' download pages, then drop them in, pick them, or let
  Lucerna find them in your Downloads folder. Each file is checked against its
  published checksum, where one exists, before it's added; a pack update keeps
  it while the new version still uses it and removes it once that version drops
  it.
- **Lucerna opens where you left it.** The window comes back at the position and
  size it had when it closed (on Wayland, without the position), maximized if it
  was maximized, and in compact mode the strip where you last left it. A window
  last seen on a screen that is gone opens where a first start would put it.
- **Simplified Chinese, partly.** Translation is under way on Weblate. System
  doesn't switch to it yet: choose 简体中文 in Settings → Appearance → Language, and
  anything not translated yet stays in English.

### Fixed

- **A launch that couldn't renew your Microsoft sign-in says so.** The game
  still starts on the saved sign-in; a notice now says single-player works and
  online servers may not let you in, with "Sign in again" when only signing in
  again can help.
- **A damaged Forge installer no longer breaks Install and Repair.** If Lucerna
  was interrupted while saving a Forge or NeoForge installer, every Install and
  Repair of that version failed until the file was deleted by hand. Now the
  damaged file is downloaded again.
- **A requirement met by a coremod in the same jar no longer counts as
  missing.** On 1.12.2 and older, TNTUtils in RLCraft needs
  `tnt_utilities_core`, which its own jar registers; the instance read as unable
  to start, and the pre-launch check listed `tnt_utilities_core` as missing.
- **A long data folder path no longer makes the launch command too long.**
  Recent loader versions, such as Forge for Minecraft 26.2, could fail to start
  because the command ran past Windows' limit of 32 767 characters. On Windows
  with Java 9 or newer, the version's JVM arguments now go in a file.
- **A modpack imports on a long data folder path, and a failed import cleans up
  after itself.** On Windows, once a folder in the instance had a path longer
  than 256 characters, a pack with deep config folders such as RLCraft was
  refused as if a file tried to escape the instance. A failed import now removes
  the instance it started; if that removal fails too, the message names the
  folder left behind.
- **A pack file Lucerna couldn't download counts as installed only when its
  bytes match.** A different file with the same name no longer passes for it.
- **The Settings tab shows an instance's versions without internet.** Offline,
  the Minecraft version field was empty and the loader version field was gone.
  An instance on a snapshot had an empty version field online too, while "Show
  snapshots" was off.
- **Resource packs and shaders are listed under their own name.** A pack whose
  author numbers its versions, such as Fast Better Grass, showed as "26.2" in
  the Installed list and in its messages; packs installed earlier are renamed
  when the list next opens. Opened from that list, a pack's window now offers
  its versions instead of asking for a mod loader or showing none.
- **A folder linked to a missing place gets a clear message.** When an
  instance's mods folder, or another folder Lucerna copies, is a link to a drive
  or folder that is gone, the mods list, export, clone and import reported a
  failed write or an I/O error. The message now names the link and where it
  points, and says how to fix it.
- **Checking a server's port no longer makes Windows Firewall ask about
  Lucerna.** The check listened on the port, so Windows asked whether to let
  Lucerna accept connections, and an unanswered prompt left block rules behind.
  On Windows it also now catches a port another program holds on one address,
  such as 127.0.0.1.
- **An enlarged window no longer shrinks on its own.** After F5, or after going
  to mini mode and back, the window's height could snap down to the sidebar's.

### Security

- Bumped `tokio` 1.52.3 → 1.53.3 for RUSTSEC-2026-0386.
- Bumped `rustls-webpki` 0.103.15 → 0.103.16 for RUSTSEC-2026-0382 and
  `webpki-root-certs` 1.0.7 → 1.0.11 for RUSTSEC-2026-0383.
- Bumped `crypto-bigint` 0.7.5 → 0.7.9 and `ctutils` 0.4.2 → 0.4.5 for
  RUSTSEC-2026-0387 and RUSTSEC-2026-0385.
- Bumped `clipboard-win` off a yanked release (5.4.1 to 5.4.3).
- Bumped `async-executor` off a yanked release (1.14.0 to 1.14.1).

## [0.28.0] — 2026-10-18

### Added

- **Copy maps, schematics, replays and other mod data from another instance.**
  Shared data, on an instance's Settings tab, copies Xaero's and JourneyMap's
  multiplayer maps, Litematica and Create schematics, Flashback and ReplayMod
  replays, Distant Horizons and Voxy multiplayer data, Bobby data, or another
  folder a mod keeps in the game folder; files with the same name are replaced
  (the old ones go to the recycle bin) or kept, your choice. Clone gained a
  "Mod data" option.
- **Share the server list, command history, hotbars and game options between
  instances.** Turn each on in an instance's Settings tab, under Shared data,
  or for every new instance, modpack import and client made from a server with
  a checkbox in the launcher's Settings → Game, off by default: a launch brings
  in what the other instances changed, and closing the game shares what changed
  here. Game options are key bindings, mouse, chat, sound, accessibility,
  language and how the game looks, on Minecraft releases 1.13 to 26.3, while
  render distance and other performance settings stay per instance; command
  history needs 1.20.2 or newer, and hotbars a release from 1.14 on.
- **A damaged settings file has a way out.** The launch dialog and the
  instance's Shared data section offer to replace whichever file is damaged,
  the shared copy with this instance's file or this instance's file with the
  shared copy; the damaged file is kept in a backup or the recycle bin.
- **A folder button for every kind of add-on.** Add-ons shows "Mods folder",
  "Resource packs folder", "Shaders folder" or "Data packs folder" above the
  list, beside the source picker while browsing; the data packs one opens the
  instance's data pack library. That library takes zip files only, and the
  Installed list names any folder put there.
- **Packs you put in a folder yourself show up.** Resource packs and shaders
  dropped into their folder, zipped or unpacked, are listed and can be removed
  (an unpacked one, or a zip that didn't come from Modrinth or CurseForge, goes
  to the recycle bin; the others are deleted), and an Installed list re-reads
  itself when you come back to the launcher.
- **Run an instance on your own Java.** Advanced → Java on the instance's
  Settings tab lists the Javas found on this computer and has a Browse button.
  Lucerna checks the chosen Java before every launch and, if it can't run the
  game, refuses to start, says why and offers to choose another, instead of
  switching to Lucerna's Java.
- **One Java for every instance on a Java version, and a Java for servers.**
  Settings → Game → Java picks the Java that instances and own servers needing
  each Java version run on, and a server's settings can pick its own. When
  Lucerna can't get its Java to run the game, it offers a Java found on this
  computer that can run it (for Minecraft 1.16 and older only a Java 8, the one
  they were made for), for that instance or, if it follows Settings, for every
  instance on that Java version that follows Settings.

### Changed

- **Instance settings are a tab.** An instance's version, loader, memory and
  the rest moved from the Manage window to a Settings tab next to Screenshots;
  New instance in the sidebar creates one, and right-clicking an instance in
  the sidebar list now offers Rename, Clone, Delete and its other actions.
  With more than eight instances, typing filters that list by name, and Add-ons
  keeps the Browse search and sort when you switch tabs.
- **Deleting an instance asks once.** No more typing Delete: as when deleting a
  world or a server, one confirmation warns that it cannot be undone.
- **Import, clone and export say when a folder is a link.** A content folder
  that is really a symbolic link or junction (XMCL's shared resource packs, or
  one made with `mklink`) is marked with where it points; the files it points
  to are copied, or packed into the modpack, as before.
- **Lucerna builds Forge installs the way Forge's own installer does.** A Forge
  1.13 or newer instance installed by an earlier version may note some files as
  built differently from Forge's installer: a game that ran with them still
  does, so you can leave them, and Repair rebuilds them the official way if you
  want.

### Fixed

- **OptiFine works on Forge 1.20.1.** It used to load but stay inactive. Forge
  and NeoForge games now start with the game's own jar loaded the way the
  official Minecraft launcher loads it.
- **Verify no longer reports a Forge 1.20.6+ problem Repair couldn't fix.** It
  flagged one of Forge's files after every check, and Repair left it as it was.
- **A Forge installer with no published checksum is no longer called
  corrupted.** The launcher says it can't verify the installer and still won't
  install it; when the checksum can't be fetched, it shows that network error
  instead.
- **The game no longer receives `${clientid}` and `${auth_xuid}` as text.** On
  Minecraft 1.18 and newer Lucerna passes neither a client id nor an Xbox id,
  so the game gets empty values.
- **Network errors say which site failed and why.** They used to say little
  more than "check your internet connection", whatever went wrong, or show a
  technical dump in the loader version lists; now the message names the site
  and the cause, such as no connection, no answer in time, a secure connection
  that couldn't be set up (often an antivirus checking HTTPS) or an error on
  the site's side. A Minecraft, loader or server core version list that
  couldn't be fetched says so and offers Reload; Logs now keep the full cause,
  and the message points there when the cause isn't recognised.
- **A failed mod search no longer also says nothing was found.** When Modrinth
  or CurseForge didn't answer, Add-ons showed the error and "No results." under
  it; now it shows the error and Reload.
- **An instance list that can't be read no longer looks empty.** The sidebar
  says it couldn't read your instances and offers Try again, instead of "No
  instances yet" and Create.
- **A content folder that can't be read is shown instead of quietly skipped.**
  Import, clone and export list such a folder, or a link whose folder is gone,
  with the reason, and don't copy it. Making a server from an instance, or an
  instance from a server, now stops with an error when the mods folder is a
  broken link, instead of producing a copy with no mods.
- **A broken link to the mods folder no longer erases the mod list.** If the
  mods folder linked to a place that was missing, such as an unplugged drive,
  the launcher forgot where every mod came from; it now stops with an error
  naming the missing place and keeps the list.
- **A modpack with every mod inside it imports.** A CurseForge .zip or .mrpack
  that lists no mods to download, only bundled ones, could not be imported: the
  CurseForge pack stopped at an error from CurseForge before its preview opened,
  and Install stayed disabled for both.
- **The pack lists follow the folder.** A resource pack or shader you deleted
  by hand no longer lingers in Installed, and packs a modpack update installs
  are listed too. Removing or updating one the running game holds open keeps
  its row and says what went wrong, instead of hiding a file that is still
  there.
- **A cloned instance's resource packs and shaders show in Installed, with
  their update checks.** The clone got the pack files but not their list, so
  packs installed from Add-ons were missing from its Installed tab.
- **The text fields in four dialogs look like fields.** The name in Clone and in
  Create a desktop shortcut, the instance name in Import from launcher and the
  link in Import from URL had no border and read as plain text.
- **Deleting a screenshot on macOS no longer asks to control Finder.** The
  launcher asked Finder to delete it, which could bring up a permission prompt,
  froze the window while that prompt was open, and kept failing if you said no;
  the file now goes to the Trash directly. On some macOS versions the Trash then
  offers no "Put Back" for it, so drag it out instead.
- **The shader-loader hint offers only loaders that have a version for your
  profile.** It used to suggest Oculus on NeoForge 1.21 and OptiFine on a
  profile without a mod loader, where neither works; now it checks the
  profile's Minecraft version and says so when nothing fits.

### Security

- Bumped `ammonia` 4.1.4 → 4.1.8 for RUSTSEC-2021-0157, RUSTSEC-2021-0158 and
  RUSTSEC-2026-0373.
- Bumped `rustls` 0.23.45 → 0.23.46 for RUSTSEC-2026-0346, RUSTSEC-2026-0347,
  RUSTSEC-2026-0348 and RUSTSEC-2026-0349.

## [0.27.0] — 2026-10-09

### Added

- **Minecraft places behind the skin editor's model.** Instead of three flat
  colours, Background offers a neutral grey and pixel-art panoramas of the
  plains, the Nether and a stronghold that turn with the camera, like the game's
  title screen. The editor remembers the last one.
- **A tour for mod dependencies.** The first time a profile's Installed list
  shows a mod that requires other mods, a short tour explains the numbers in its
  dependency cell, the panel they open, and what red in it warns about.

### Changed

- **The update notice says "Don't remind me" instead of "Skip this version"**,
  which only ever stopped the startup reminder: the version stays available in
  Settings → Updates. The notice after an update no longer says "what's new"
  twice.
- **Notices stay at the top right, above everything**, an open dialog included;
  they used to move to the bottom centre while a dialog was open.
- **A mod's dependency panel works like the mod list.** Its rows light up under
  the pointer, open the mod on a click and keep their switch and add-or-remove
  buttons under the mod's own, and "Show in the list" flashes the row it lands
  on. "Requires", "Optional" and "Required by" each have a stripe of their own,
  a mod met again says "this mod" or "expanded above" instead of "cycle", and
  every hint the panel shows under the mouse reaches the keyboard too.
- **The skin editor's controls look and work like the rest of the launcher.**
  Pose, model, brush, paint layer and background are picked the way Settings
  picks a theme, and loading, downloading and the library are icon buttons with
  tooltips. The chosen tool is now highlighted, as is the line thickness in the
  screenshot annotator.
- **Page buttons under a list are arrows with tooltips** at any window
  width: the double arrows go to the first and the last page, the single ones
  a page back or forward. A wide window used to show labels beside them, and
  in Russian the first page icon next to its label read as the letter «К».

### Fixed

- **A mod installed from Modrinth counts as installed when a CurseForge mod asks
  for it, and the other way round.** The dependency panel called it missing and
  offered to add a second copy, the mod browser could offer to install it again,
  and Optimise offered it once more; the launcher now recognises the same file on
  both platforms, also when you undo a removal. Recognising a Modrinth file on
  CurseForge needs a CurseForge key.
- **A mod is not installed twice from the two sites.** When Modrinth and
  CurseForge hold different files of the same mod, installing it from the other
  site — or a mod that needs it — added a second copy that stopped the game from
  starting. The launcher now recognises the mod by the mod id inside its file,
  refuses or skips the copy (the install report lists the skip), and after such
  an attempt the dependency panel shows the mod as installed.
- **Installing a mod on your server no longer adds a second copy of a library it
  already has** from the same site under another file name: the launcher now
  checks the server's mods by project, not only by file name, and remembers every
  dependency it puts there, not only the mod you picked.
- **"Show in the list" in a dependency panel always gets you there**: when a
  search or a filter hid the mod's row, it did nothing; now it clears them and
  scrolls to the row.
- **Icon buttons that can be disabled show their tooltip to the keyboard too.**
  Tabbing to one, such as a page arrow, showed nothing: the tooltip appeared
  only under the mouse.
- **Forge profiles on Minecraft 1.12.2 and older no longer call a mod too old
  when it is not.** "What stops the game" said an installed dependency was older
  than required, and the game stopped to ask before starting a profile that runs
  fine. Requirements it used to miss are now checked as well.
- **Grey hints and red text stay readable on a row under the pointer.** On such
  a row they fell short of the WCAG AA contrast minimum in both themes, as did red
  text inside an error box and, in the dark theme, a row's delete icon. Grey text
  is a shade stronger now, and red is darker in the light theme and lighter in
  the dark one.
- **Tour cards stay inside the window.** A tall card no longer hides its buttons
  below the window's edge, and scrolling the list during a tour no longer carries
  the card off the top.

## [0.26.0] — 2026-10-07

### Added

- **Several items at once, in every installed list.** Resource packs, shaders,
  data packs and a server's mods and plugins now have the checkboxes the mods
  list had: select some or all, then run that list's actions on them together,
  such as update, remove, enable or disable. Removing several asks first, and
  one notice says how many succeeded and why the rest did not.
- **Removing a mod can be undone.** The notice after a removal keeps an undo
  button for ten seconds. It brings back the mods removed together and, if it
  brings all of them back, switches back on the mods the removal switched off; a
  mod installed again in the meantime is skipped, never overwritten.
- **Disabling or removing a mod that others need asks first.** The launcher
  names the mods that would stop loading and offers to switch them off too.
  Switching on a mod whose required mods are off offers to switch them on
  together.
- **Updates can be reviewed and held.** Updating all mods first lists each
  update with its old and new version and, where the platform publishes it,
  what's new; untick what should stay. A mod can be held from its menu until you
  allow updates again. The last check is remembered for each profile, so update
  badges survive a restart.
- **Two filters for libraries:** mods that other mods need, and libraries
  nothing uses any more. The second hides while any mod's dependencies are
  unknown, so nothing is called unused on a guess.
- **The mod menu shows the file in its folder and opens the mod's page** on
  Modrinth or CurseForge, and search finds a mod by its file name or project
  slug as well as by its name.
- **The Add-ons tab explains each kind of add-on.** An (i) beside the switch
  between mods, resource packs, shaders and data packs says what the kind is,
  what it needs, where it takes effect and when another kind fits better.
- **Forge servers for Minecraft before 1.17 can be started.** Such a server used
  to install and then fail at its first start; it now starts, and a missing file
  it needs is named.
- **Worlds can be backed up before a modpack update.** Updating a modpack or
  changing its version offers to zip the profile's worlds first, ticked when
  Minecraft or the loader changes or mods are removed. The copies show among the
  Worlds tab's backups.

### Changed

- **One list of problems.** The Installed tab has one problems filter with two
  levels (the game won't start; the mod may not work), and a panel above the
  list names what stops the game, each with its fix. Red means the game won't
  start, everywhere.
- **Fixing before launch checks its own work.** The pre-launch dialog fixes what
  it can, checks again and starts the game only if nothing that stops it is left
  (or, when that check cannot run, as a plain launch would); otherwise it stays
  open and says what it could not fix and why.
- **A version conflict can be fixed from either side:** a newer build of the
  mod, or another version of the dependency. The fix says whether it is an
  update or a rollback when the numbers tell, and names any mod it would break;
  such a change is never the default. The platforms are asked only when you ask
  for a fix.
- **Installing a missing dependency brings its own dependencies**, and when the
  mod that needed it is later removed with the checkboxes, the launcher offers
  to remove the dependency too if nothing else needs it.
- **The dependency tree tells what the game needs.** Each missing dependency
  says, when the launcher can tell, whether the game starts without it, a
  disabled one can be switched on from the tree, and a version conflict offers
  the same fix as the problems panel. The tree works from the keyboard and with
  a screen reader, and the author-claim badge is gone.
- **Pointing at a mod no longer highlights it everywhere it appears**; the arrow
  beside a dependency or a dependent still takes you to its row.
- **The Overview shows the active profile's problems and pending updates**: the
  Mods card counts both, and a problem leads to the Installed tab's problem
  list.
- **The Installed tab is denser.** The toolbar and filters stay on screen while
  you scroll, rare actions moved into a menu beside them, and each row counts
  its dependencies and dependents in a column before its icon. Pointing at a
  version shows the file name, and the update badge opens what's new.
- **Add-ons remembers Browse or Installed for each content type** until the
  launcher closes, and the first visit to mods opens the installed list when the
  profile has any.
- **One drop area rule everywhere.** A thin strip sits above every list and
  catalog and grows into a large target while a file is dragged over the window,
  saying where the file will go or what the area takes instead.
- **The Russian interface uses one word for each thing.** Profile, loader and
  modpack no longer alternate with slang, a profile that won't launch, or its
  folder, is no longer called a modpack, and the sidebar's folder buttons say
  that they open a folder.
- **Every version in Settings → Updates opens and closes on its own.** The
  installed version starts open; the others are one line each until you open
  them.

### Fixed

- **Quilt profiles install mods whose Fabric build their authors mark for
  Quilt**, such as Sodium, Lithium, Jade and recent Iris builds. Such mods used
  to show no versions on Quilt, or only an outdated Quilt-only build.
- **NeoForge is offered for Minecraft 1.21 and every 26.x release.** The loader
  picker no longer calls these versions unsupported, changing a NeoForge profile
  to one of them no longer resets it to Vanilla, and a NeoForge server for 26.x
  imports with the right Minecraft version.
- **Mod version requirements are read correctly for Minecraft 26.** For mods
  whose version starts with the Minecraft one, like `26.1.2-5.1.3`, the
  dependency check could call a new enough version too old, or a too new one
  fine.
- **Updating a mod no longer installs a second copy of a library you already
  have.** The second copy kept the game from starting, and a library you had
  switched off came back on; a library you have is now left as it is.
- **An update that cannot finish changes nothing.** A modpack or mod update that
  fails partway, or is cut off by a crash, puts every file back as it was
  instead of leaving the old files deleted and the new ones half installed. A
  world backup that fails no longer leaves a broken archive behind.
- **Downloaded modpacks, often tens or hundreds of MB each, no longer pile up in
  the temporary folder.** A download is deleted once the import or update it was
  fetched for ends, and one left behind is cleared after a day.
- **Quilt servers can be created.** Creating one always failed with a download
  error; Lucerna now assembles the Quilt server itself, as Quilt's installer
  does, and does the same when it downloads a Quilt server's files again or
  reinstalls an imported one's loader. An imported Quilt server that would start
  without Quilt and its mods says so instead of starting.
- **Server import reads what a server actually runs.** An older Forge server and
  a Fabric server that was never started no longer come in as Vanilla, and a
  server updated in place comes in with its current Minecraft and loader
  version, not an older one left in its folder. When the version cannot be read,
  import waits until you fill it in and refuses one Mojang does not list. A
  server imported earlier without one explains, when started, how to import it
  again with its version.
- **A server with several Forge or NeoForge versions installed starts the one
  its start script names**, not whichever folder came first; when nothing names
  one, it does not start and lists the folders so you can remove the extra ones.
- **A server that cannot start says why.** When Lucerna refused to start a
  server, starting it seemed to do nothing; the reason now shows at the top of
  the server's page. The fixes in a server's problem notice that promise a retry
  now start the server again, and the EULA notice no longer advises re-creating
  the server.
- **The server console no longer goes quiet.** A line the server printed in the
  system's own encoding, as on a Russian Windows, stopped the console and the
  server's log for the rest of the session, and a backup of the running server
  could not tell that the world was saved.
- **Dependencies are reported as they are.** A disabled dependency is no longer
  called missing, and fixing it switches it on instead of installing a second
  copy. A version conflict shows only under the mod that has it, the tree no
  longer says the loader doesn't need what a mod's own file requires, and a
  switched-off copy of a mod no longer looks needed by others.
- **A mod's dependencies read as unknown when the platform can't tell, not as
  none**, with the reason, and the launcher asks again on the next visit. One
  old file in a modpack no longer hides the dependencies of every Modrinth mod.
- **The launch check and the Overview tell the truth.** The launch check names
  mods, not their internal ids, and the Overview no longer calls a profile ready
  to play while its mods stop the game, or says it has no mods while they are
  still being counted. Problems read more clearly: a version range reads as one
  range, and an optional dependency at the wrong version is reported as a
  problem.
- **A refused change says why.** A mod change refused because a modpack update,
  a migration or a clone is using the profile says so instead of suggesting the
  game is running. In profile management, a refused change's red message goes
  once the next change works.
- **A dropped file goes where you dropped it, or says why not.** A modpack
  dropped on the Modpacks window is imported once instead of also landing in the
  tab behind it, a file dropped while a dialog is open goes nowhere and says so,
  and a file the launcher can't take is named with the reason. The drop area's
  outline is easier to see in the light theme.
- **Import from another launcher takes only a real Minecraft version.** It no
  longer fills in a Minecraft version or Forge build from text that only looks
  like one, which made profiles that could not start, and it refuses a version
  Mojang doesn't list, such as a typo. When the version cannot be told, the
  field stays empty for you to fill in. A disabled Import button says what it is
  waiting for.
- **Nothing overflows or gets squeezed any more.** Menus fit their longest item,
  tooltips keep their width, the sort and Minecraft version lists show in full,
  and the page switcher and long profile names fit; a mod's version no longer
  runs under its update badge, a filter's list opens over the page switcher, and
  the mod and modpack browsers no longer jump sideways while results load.
- **Escape closes only the topmost thing.** Closing a list or an explanation no
  longer closes the dialog or ends the tour behind it, and in a search field
  Escape first clears the search. A modpack's version change now closes with
  Escape or a click outside on its confirmation step, as any other dialog does,
  and an update is no longer shown as running while only its confirmation is
  open.
- **Keyboard focus stays where you can use it.** It no longer lands on a mod
  hidden under the filters or the page switcher. After a removal it moves to the
  next mod, and it stays in a dialog after a press outside it, after the
  dialog's tour, or when the dialog moves to its next step. Tab moves on from
  the Minecraft version field instead of stepping through its list, and the list
  closes when the focus leaves.
- **Tours step aside for what you open.** An explanation, a menu or a dialog
  opened during a short tour no longer sits under its dimming, and the tour
  comes back on the same step. The modpack browser's tour describes the filters
  as they are now.
- **A version is no longer shown with a stray "v".** A modpack or data pack
  version that already has one is not given a second, and a mod version that
  starts with a letter is given none.
- **Notices that confirm an import, a copy or a new shortcut go away by
  themselves** after seven seconds instead of piling up over the buttons under
  them, and wait while you point at them. One that lists files an import skipped
  or that won't load stays until closed.
- **A tooltip with no room above or below its control no longer breaks the
  window**, which could stop parts of it from updating.
- **While the game runs, the data pack library asks to quit Minecraft to change
  this profile's data packs**, where it said "this world's".

## [0.25.0] — 2026-09-27

### Added

- **A Privacy & network page shows the connections you control.** Settings lists the
  connections that are yours to allow — saved-server status, AI translation and
  the update check at startup — with what each one sends, where, and whether it
  is on. Change takes you to the setting itself, with the keyboard focus on it,
  and the page names what it does not cover and links the privacy policy for
  it. About points to the page from its data section.
- **Choose what the launcher does when a game starts: stay open, minimise, or
  hide to the tray.** The old checkbox becomes three choices under Settings →
  Game, shown on the same grey-track picker as the grid/list switch, and an
  existing setting carries over. The note about a missing system tray is visible
  before you pick it. On Linux the page warns that some desktops can't bring a
  minimised launcher back by themselves. On macOS a click on the Dock icon now
  brings back a minimised or hidden launcher.
- **Storage opens the data folder and shows how much space its drive has
  left.** The data-folder block gains a button that opens the folder in your
  file manager and a line with the free space on its drive, in terabytes where
  that fits. Both first check that the folder is really there and still holds
  your data: an unplugged drive or an empty mount point is said as such, never
  answered with another drive's figures, and a missing or unreadable folder no
  longer reads as a total size of zero. On macOS the default data folder is
  shown in Finder instead of being mistaken for an application.
- **Help can report a bug, and About says which build you have.** The Help
  page links straight to GitHub's bug form, opens the launcher's own log
  folder, and says where to send a security problem privately. About shows the
  build under the version — the release tag and commit, or that it is a local
  or development build — and copies a ready-to-paste version block for a bug
  report. It also links the privacy policy and the licence, names the
  copyright holder and that there is no warranty, and says plainly that mod
  loaders such as Forge apply their own changes next to the untouched Mojang
  files. Replaying the tour now shows which explanation level is current
  instead of steering you back to the simpler one.
- **A right-click menu on the profile list in the Manage window.** Every action
  for a profile is one right-click away, without first selecting it — including
  making it the active profile, which the window could not do before and which
  a double-click on the profile now does too. An action that is unavailable says
  why, under its name, and exporting a profile with no mods says there is
  nothing to export.

### Changed

- **The grid/list switch and the screenshot grouping and sorting show the chosen
  option as a state, not as a button.** They now sit on a grey track, with the
  chosen option as a raised tile marked by a small blue line — instead of a
  solid blue block that looked like a button to press. The track no longer
  stretches past its last option, and the keyboard focus ring shows in full.
- **The Updates page remembers an update and makes skipping it a choice.** An
  update found at startup is waiting on the Updates page without a second
  check, next to the version you have, a link to its release notes and a line
  on what is verified before it installs. Skipping a version is now a labelled
  button on the notice and on the page, and the page shows a skip in force with
  a way to undo it. Closing the notice with its × no longer skips the version,
  and the notice waits while you read it. Older versions in the history are
  folded under the one you have.
- **AI translation settings say what it costs and what each choice needs.** A
  sentence about billing next to the permission, the provider's default model
  named in the field, a link to get a key for each hosted provider, what the
  local option expects, and a connection test that names the provider and
  tells a bad key from a rate limit or a wrong model name.
- **Settings pages share one vocabulary.** Every block opens with a heading,
  every error and result is announced the same way, an idle status or error line
  takes no room until there is something to say, number fields refuse a value
  they would have to change and say what is accepted, the theme and
  explanation-level choices use the same grey-track picker and carry a hint, the
  Storage page leads with the data folder, a cache size that could not be
  measured says so instead of showing the one measured before, and links open
  through one helper that says when a link was refused or the browser could not
  be opened. Links from mod, modpack and server pages go through the same
  helper: a project link that is not https:// is no longer opened, and a note
  says why.
- **The highlight on the field you were sent to fades in and out.** When an
  Overview card or a Settings search result takes you to a setting, its
  highlight now fades in quickly, blinks once and fades out slowly instead of
  switching on and off. With reduced motion turned on in the system, it stays
  a steady highlight.
- **Checking a large instance's mods takes seconds, not half a minute.** The
  compatibility check, the dialog that fixes incompatible mods and the update
  check now ask Modrinth about all installed mods at once instead of one mod at
  a time, and a check started while another is running waits for it instead of
  asking again. Mods from CurseForge are still checked one by one. While the
  fix dialog loads, it names the step it is on and how far along it is.

### Fixed

- **Updating a data pack on a server that has never been started no longer
  stops it from starting.** The update used to write a stand-in world file
  holding nothing but the data pack list, and the server then refused to load
  the world. A server's world is now left for the server to create, and it
  picks up the new version of the pack when it does.
- **Re-importing a modpack's files no longer overwrites worlds you have
  played.** When a pack ships worlds of its own, re-importing its files used to
  write the pack's copies over yours and revert parts of them. A world you
  already have is now left exactly as it is; only a shipped world that is
  missing is restored.
- **Data pack compatibility now matches what Minecraft itself reports.** A pack
  made for another version shows the range it was made for and says the game
  still loads it, where Lucerna used to warn that it might stop the world from
  loading. Compatibility is no longer "unknown" on 1.17–1.21.8 or for packs
  that declare a range of versions. Library packs that this version of the game
  skips entirely are marked as such and aren't offered for adding to a world.
- **A data pack listed as both enabled and disabled now shows as enabled.** That
  is how Minecraft loads it. A pack disabled under a differently capitalised
  name also shows as enabled, and its switch works again. On case-sensitive
  file systems, two packs whose names differ only in capitalisation are listed
  separately, and changing one no longer touches the other.
- **Entries that Minecraft ignores are labelled with the reason.** The
  labelled entries are a folder without a `pack.mcmeta` directly inside it, a
  file ending in `.ZIP`, and a zip without `pack.mcmeta` at its top level.
  They used to show as enabled packs; the library no longer lists them among
  packs found only in worlds. A data pack file ending in `.ZIP` is saved as
  `.zip` on install.
- **Lucerna no longer writes a `level.dat` into a folder that has none, or
  into a world that only has `level.dat_old` left.** Minecraft does not treat
  the first as a world. It offers to restore the second from the backup when
  you open it, and a server restores it on its next start. Lucerna used to
  write its own `level.dat` into both, which could stop that restore. Data
  packs there can no longer be added or switched on or off, and the page says
  what to do. A server that has never started shows why its packs can't be
  switched on or off yet. After a server restores `level.dat` that way, its
  log no longer makes Lucerna report the world's data as corrupted.
- **Enabling a pack in a world with no data pack list no longer puts vanilla
  above the pack.** Lucerna used to write a list holding only the pack, and the
  game then placed vanilla above it. Now it writes nothing, and the game places
  the pack itself, after vanilla and any mod data.
- **Removing a data pack from a world asks first and says what happens to the
  file.** The trash button in a world's data pack list, and beside each world
  in the instance's library, removed the pack at once. For a pack that wasn't
  the library's copy, that deleted the only copy, folders included. Both now
  ask first. A library pack leaves this world and stays in the library;
  anything else is named as deleted permanently.
- **Data pack dialogs close when you switch instance.** The removal dialog and
  the world picker used to stay open across a switch, and confirming one then
  acted on the instance you had switched to: it removed a pack with the same
  file name there, or added one to that instance's worlds. Both now close on a
  switch, and a removal or an add that is already running finishes on the
  instance it started on. A world's data pack tab also shows its list loading
  instead of saying the world has no packs.
- **Updating or removing a library data pack no longer skips worlds it couldn't
  check.** A world whose data pack folder or world file couldn't be read used
  to count as not holding the pack. An update then deleted the old library
  copy while the world still used it, and removing a pack from the library
  could leave a world naming a pack that no longer existed. Such a world is now
  reported as not updated, the removal dialog lists it separately, and the
  library keeps its copy for another try. The library row no longer counts it
  as a world where the pack is off; it says how many worlds couldn't be
  checked. An update whose new file can't be read keeps the old copy too. If
  the new version keeps the old file name, the
  library copy is replaced at once and there is nothing to retry: the update
  names each world that may still have the old version. Installing a pack
  from a file or from Vanilla Tweaks over one the library already holds now
  names each world that didn't get the new version, as an install from the
  catalog does. The reason given for a world an update, install or removal
  left behind is now in the interface language; it used to be in English.
- **If an instance's data pack library can't be read, the world picker no
  longer opens as if the pack were in no world.** It used to show every world
  without the pack. A warning now says the library couldn't be read, and the
  picker stays closed.
- **Worlds in an instance running Minecraft older than 1.13 no longer show a
  data pack tab.** A pack added there showed as enabled, although the game read
  none of it. Lucerna no longer adds data packs to such worlds.
- **A data pack whose file is gone is no longer shown as a problem.** Lucerna,
  and the notes for 0.22.0, said Minecraft would ask about such a pack. It
  doesn't: the game skips the pack and forgets it the next time the world is
  saved. The entry is now marked as a missing file, and clearing it only tidies
  the list sooner. A disabled entry whose file is gone now offers to clear it,
  instead of an add that always failed.
- **The server's data pack list no longer claims to match `/datapack list`.** It
  shows the packs in the world's folder. The game's list also includes built-in
  packs and packs provided by mods.
- **The log hint for a world whose data packs fail to load now appears.** It
  used to look for the text of the game's error screen, which never reaches the
  log. It now recognises the lines the game writes, on clients and servers. Its
  advice is corrected too. A pack's format number never blocks a world. The
  broken file is named in the error lines just above. A world saved in Safe
  Mode forgets which packs were switched off.
- **Data pack names come from the pack's own description, even when it is
  formatted text.** Colour codes are stripped. Names of packs already installed
  update the next time the library is opened.
- **No stray gap under the server wizard's core and loader pickers.** An empty
  line reserved for a status message took up room even when there was nothing to
  say.
- **Closing the window while a game or server runs asks first.** The window's
  close button, Alt+F4 and the taskbar's close used to end Lucerna and
  force-close every running game and server with it, without a word. Now
  Lucerna names what would stop — a game, servers, an operation in progress —
  and closes only if you confirm; with nothing running it closes as before. A
  minimized or hidden launcher comes forward to ask, and if the window cannot
  show the question, the system asks instead.
- **Quitting from the tray no longer closes your game.** Quit used to exit
  Lucerna and force-close any running game or server along with it; it now
  refuses and says what is still running. The tray menu follows the interface
  language; a theme or language set to follow the system shows what it resolves
  to; Settings explains why the Add account button stays visible without an
  account; a failed update check gives its reason once instead of twice; and the
  sidebar-button list warns which buttons are the only way into their feature
  before you hide them.
- **Settings say one thing one way.** The Help page stopped calling the tour
  four different names, the saved-server and log-retention descriptions now say
  what they actually cover, the About page's legal lines lost the developer
  jargon, the tray description admits it needs a system tray, and the startup
  update check says that it also looks at your imported modpacks.
- **Settings are heard as well as seen.** Checkbox groups and helper texts are
  announced with their controls, the GitHub button's spoken name is its visible
  label, native checkboxes follow the accent colour, info and success text meets
  contrast in both themes, toasts move out of a dialog's way while one is open,
  and the changelog's versions are headings.
- **Settings search finds the words on the page.** Plurals, Russian word forms
  and the labels printed next to a control now match; result labels use the
  page's own words; a short query such as "ai" no longer matches inside other
  words; the language setting is findable by its name in any interface
  language; "version" lands on About's version, with the changelog next.
- **Links into Settings now land on the setting they name, and a jump flashes
  it once.** The CurseForge banners and the server-status permission link open
  Settings at the control itself — the key field takes focus as soon as it is
  ready — instead of at the top of a page; returning to that page later no
  longer scrolls away to flash it again, and closing Settings from Help clears
  the jump too. A jump to a long block starts at its top, so release notes open
  at the newest entry, and Settings opens with the search box focused.
- **The CurseForge key form now says whose key is in use.** On a release build
  it claimed a key was set and offered a Clear that removed nothing; a
  rejected key relabelled the whole form as if one were stored, and a block by
  CurseForge's edge could delete a working personal key. It now names the
  built-in key or your own, offers Clear only for your own key, shows what
  happened to a key you just pasted separately from what is stored, and keeps
  your key when CurseForge merely could not be reached.
- **On macOS and Linux, sign-ins and keys now really stay in the system
  keyring — and a keyring that fails says so.** The keyring library was built
  for Windows only, so the macOS and Linux betas kept Microsoft sign-ins, a
  personal CurseForge key, SFTP passwords and AI keys in memory and lost them
  at exit while reporting them as saved. They now use the macOS Keychain and the
  Linux Secret Service. Every keyring failure is reported as one: a CurseForge
  key the keyring refused to keep is no longer called invalid; a key status the
  keyring could not answer says it couldn't check, with a way to check again,
  instead of waiting forever or reporting no key; and removing an account or
  deleting a server tells you when a token or password could not be deleted,
  with the reason, instead of leaving it behind in silence.
- **A setting that couldn't be saved now says so, next to the control — and a
  page never shows a value that isn't really saved.** Theme, language, sidebar
  buttons and the tips level used to snap back in silence; the Game, Storage
  and AI pages kept showing the unsaved value; and the saved-server status
  permission could show *off* while it stayed on. Before your settings were
  read — or after they couldn't be — pages showed made-up defaults, and one
  click could write those defaults over your real values. Two quick changes
  could also undo each other. Every setting now goes through one path: it is
  shown only once read, a change saves just that one field, a refused save
  puts the control back and explains itself right there, and a permission that
  couldn't be revoked says plainly that it is still on.
- **Setting the number of newest logs to keep to 0 no longer deletes every old
  log.** The field now refuses 0 and says what is accepted.
- **"Automatic" GPU no longer erases a graphics preference you set yourself.** On
  Windows, Lucerna used to delete the per-app GPU entry for its own Java on every
  launch and on every settings save — including a theme change — whenever its
  own setting was "Automatic", which wiped a choice made in Windows Settings →
  Graphics. Now "Automatic" writes nothing; choosing High performance or Power
  saving sets only Lucerna's field of that entry (Windows 11's "Optimizations
  for windowed games" toggle stays) and remembers what it replaced, and
  switching back to Automatic puts that back. Settings → Game says why the
  choice is unavailable on this system instead of one sentence for every
  reason, keeps a stored choice visible with a Reset, and the helper text names
  the exact entry it writes.
- **The Manage window locked the wrong profile while a game was running.** The
  lock followed the active profile rather than the one being edited: an idle
  profile could not be changed or deleted while another one ran, and a running
  one could — only for the launcher to refuse afterwards.
- **Escape in a right-click menu also closed the window behind it**, for
  example the Logs window.
- **The loader picker no longer shows a loader the instance does not have.**
  Switching the loader of a modpack instance asks whether to keep its link to
  the pack; backing out of that question left the picker on the loader you had
  clicked, although nothing had been changed — and clicking the real loader to
  put it right raised the question again. A loader change that failed to save
  behaved the same way. The picker now returns to the saved loader and version
  whenever a change is declined or fails. A loader change is also written once,
  with a version of the loader you picked; it used to be written first with the
  previous loader's version, which stayed saved if the new loader's version
  list could not be loaded. The question itself now names the change and says
  what keeping the link and detaching each do — detaching cannot be undone —
  and it is only ever asked after you change something: a saved loader version
  that is no longer on offer used to raise it the moment the instance was
  opened.
- **Mods that load fine were reported as incompatible.** Several separate causes:
  a loader's name inside a mod's own name made the launcher throw away every
  build of that mod, so it also could not be installed or updated on such an
  instance; a mod whose page is tagged for a neighbouring Minecraft version was
  flagged even though its own file says it supports the one in use; and Fabric
  mods running through Sinytra Connector were checked against the wrong loader.
  The compatibility count and the fix window now always judge the same mods the
  same way. A mod whose page simply lists nothing for this version is shown as
  exactly that, in a section of its own, instead of among the mods the game
  will refuse. Mods that could not be verified are now listed by name, each
  with the reason.
- **Installing a build made for another Minecraft version failed with a false
  reason.** Picking such a build from a mod's full version list ended in a
  message claiming the mod had been removed from the platform. The list now
  marks the builds the platform does not offer for the profile, and installing
  one asks first, naming what differs, and then installs it. Switching an
  installed mod to another version also no longer removes the old version
  before the new one has been downloaded, so a failed download leaves the mod
  as it was; and updating a mod no longer forgets which libraries were
  installed for it.
- **A server could be started while it was being uploaded to a host.** Starting
  it within a moment of beginning the upload let both through, and an upload
  begun while the server was still starting up was simply allowed. Either way
  the host received a copy of a world the game was writing to at that moment,
  and the upload reported success. The launcher now refuses whichever of the
  two came second. An upload or an AI translation run that crashed part-way
  also left its server or instance marked busy until the launcher was
  restarted — a server in that state could not be started at all; both now
  free themselves however they end. And two uploads of one server, or two AI
  translation runs on one instance, begun at the same instant can no longer
  both go ahead — writing the same files on the host twice over, or paying
  twice for the same strings.
- **Moving the data folder could leave it half-deleted and still say your data
  was intact.** The old folder was emptied before Lucerna had switched to the
  new one, so a file it could not remove — on Windows, usually one the launcher
  itself keeps open — stopped the move with part of the old data gone and
  nothing pointing at the finished copy; after the next start the profiles
  looked lost. Lucerna now switches to the verified copy first and only then
  cleans up. Anything it cannot remove is listed by name, with a way to retry,
  open the folder and restart. A failed copy is cleared away instead of being
  offered later as existing data. The move can be cancelled while files are
  being copied; it warns when the target drive looks too small; it is switched
  off — with the reason shown — while a game, a server or another operation is
  running; and its window comes back after the page is reloaded.
- **Restoring a backup could start on top of an upload, an export, a backup or
  another copy of the same server that was still being made.** It replaced the
  server's files underneath them, and what came out was a copy made half of
  the old files and half of the new — reported as a success. A backup was the
  worst case: the damaged snapshot went into the set and could push a good one
  out of it. The restore is now refused until such an operation finishes, and
  says what it is actually waiting for. The same goes for scheduled automatic
  backups, which used to coordinate with nothing at all.
- **A data folder that could not be used was sometimes treated as if there
  were none.** When the file that names the data folder could not be read or
  parsed, Lucerna used the default folder as if nothing had been configured,
  with playing and creating enabled, and new data went into the wrong place.
  That now counts as unavailable, like a missing drive. While the data folder
  is unavailable, Lucerna runs a temporary session on a throwaway folder
  instead of the default one, so a single start with the drive unplugged no
  longer leaves files that later block resetting to the default location. It
  says why the folder cannot be used — a missing drive, a folder it cannot
  write to, a setting it cannot read — instead of always asking to reconnect
  it; the banner leads to the storage settings and offers a restart; a folder
  that already holds Lucerna data can be pointed at again without detaching
  first; settings changed in that session are kept for the session only, and
  the window says so; and nothing starts on its own there: no first-run tour,
  no update check, no changelog prompt. The uninstaller keeps the data-folder
  setting when it cannot read it, instead of deleting it.
- **Updating no longer closes a running game or server without warning.**
  Lucerna closes to install an update, and until now the update button and the
  update notification did that with Minecraft or one of your servers still
  running — whatever was unsaved was lost. Updating now refuses while a game
  or a server is running, an operation is in progress, or Lucerna cannot tell,
  and says what to close first; it checks once more right before starting the
  installer, so a game started during the download is safe too. The page says
  what the button does before you press it, shows the real stage (download,
  verification, installer) instead of Installing… during a download, and
  headlines a failed download as a failed install rather than a failed
  verification. The startup-check toggle no longer shows a value it could not
  read, and says when a change was not saved. A release that is still being
  uploaded no longer makes the check report an error to people already on it.

### Removed

- **The setting that let web links open Lucerna.** Nothing ever offered such
  links, so the switch in the Integrations settings asked for a change to your
  Windows registry in exchange for nothing. If you had turned it on, the
  registry entry is removed by itself the next time Lucerna starts. Importing a
  modpack by link is unaffected: paste the pack's page address into the import
  dialog on the Modpacks screen, exactly as before.

## [0.24.0] — 2026-09-19

### Added

- **Move or copy a world to another instance.** A world's detail dialog has a
  new footer action that takes the world to any other instance — as a copy,
  which leaves the original where it is, or as a move. Before anything is
  written the dialog says what will change: whether Minecraft will upgrade the
  world the first time it opens there (decided by the world's data version, not
  by comparing version names), which of the world's datapacks the target's
  library already holds, and how many of the mods the world was played with are
  missing in the target. The world's datapacks arrive connected to the target's
  library rather than as loose files — a pack the library already has under the
  same name becomes a link to it, a new one is adopted; a pack whose name is
  taken by a different pack is left as a plain copy and the launcher says so,
  rather than overwriting the library and every other world linked to it. A
  move takes the world's backups along; between instances on the same drive it
  is a rename, so it is instant and needs no second copy on disk. While a
  migration runs, neither instance can be launched, deleted, re-versioned or
  edited, and the toast at the end names where the world landed and anything
  that could not be moved — the original is never removed until the copy is
  complete, and nothing after that point is reported as an error to retry.

- **The changelog in your language.** The **What's new** panel in Settings →
  Updates and the dialog shown after an update now follow the interface
  language. Russian ships complete, and a test keeps it in step with the
  English file, so the Russian interface never lags behind a release. Other
  languages have a place to land (`src/lib/changelog/locales/`, see
  `docs/TRANSLATING.md`); until a version is translated, the launcher shows it
  in English and says so, rather than hiding it or guessing.

### Changed

- **Play, the Installed tab and the compatibility check stop re-reading every
  jar.** The dependency check that runs before every Play, and the
  compatibility scan behind the Installed tab and its banner, opened and hashed
  every enabled jar each time they ran — gigabytes on a large modpack, on every
  instance switch and every press of Play. Both now read a jar once and keep
  what they learned, keyed on the bytes actually on disk, so a jar replaced
  under the same name is read again and one that has not changed is not. The
  Installed list's own hashes survive a restart too, so a cold start is one
  stat per file rather than a re-read of every jar. Verifying an instance
  streams each file through the hash instead of loading it whole, so a verify
  no longer holds several artefacts in memory at once.

### Fixed

- **Mods installed at the same time no longer lose their origin.** Installing
  several mods into one instance at once, or while the mod list was being
  refreshed, could drop a mod's record from the instance's registry. The jar
  stayed in place and reappeared as a manually added mod — with no platform
  link, no update checks and no dependency information. The same could erase a
  resource pack or shader installed at the same time as another one, or a
  replacement chosen for a pack's blocked mod when two were chosen back to back.
  Every change to these registries now waits for the previous one to finish.

- **Updating a modpack, migrating mods to a new Minecraft version and cloning
  an instance no longer race the installs started meanwhile.** All three
  rewrite an instance for seconds to minutes, yet the pack update checked
  nothing before starting, not even whether the game was running, and a mod
  installed, toggled or removed while one of them ran could land in the middle
  of it, unseen by either side. Each now holds the instance for its whole run
  and refuses while the game is running or starting, and a single install,
  update, toggle or removal still in flight makes the long operation refuse
  rather than start over it. A bulk enable, disable or remove that is refused
  this way says why, once, instead of "N failed".

- **Mods that NeoForge and Forge actually load are no longer called
  incompatible.** The loader does not measure a dependency range against the
  running version alone: a mod declaring `minecraft [1.21,1.21.1)` loads on
  NeoForge 1.21.1 because the loader's own version-support table says it may.
  Lucerna's verdict ignored that table, so on a NeoForge 1.21.1 pack seven mods
  the game runs were flagged in the Installed chips and banner, offered for
  removal by the migration plan, and blocked Play in the pre-launch check. The
  verdict now consults the same table, per loader build; where the build is
  unknown a violation softens to "unknown", never to "fits". A Forge build
  written as `1.20.1-47.4.10` is read as build 47.4.10, not as older than
  everything.

- **Restoring a backup no longer fails when the world was renamed after the
  backup was made.** A backup archive carries the world's folder name from the
  time it was taken; if the folder was renamed since — in the file manager, or
  because a migration had to give the world a suffixed name — both restore modes
  rejected the archive as corrupt. They now accept an archive with a single
  top-level folder under any name and restore it under the world's current one.
  An archive with no folder, or several, is still refused.

- **Server mods, plugins and datapacks installed at the same time keep their
  origin.** Installing several of them into one server at once, or while its
  content list was being refreshed, could drop an item's record from the
  server's registry. The file stayed in place and came back as manually added —
  with no platform link and no update checks; a datapack lost its catalog
  provenance the same way. Updating a server mod or plugin also recorded the
  swap as two separate changes, leaving a moment where the new file had no
  record. Every change to these registries now waits for the previous one to
  finish, and an update's swap is recorded as one change.
  A registry that cannot be read is no longer taken for an empty one, so a
  transient read failure no longer strips every record either.

- **Why a server jar was set aside is no longer lost.** The reason a client-only
  mod was disabled on a server — the badge on its row — lived in a file that two
  operations could rewrite at once, so setting several jars aside while
  re-enabling another dropped reasons. When that file could not be read it was
  taken for an empty one and written back that way, erasing every reason in one
  go. A jar is now never disabled without its reason recorded first, an
  unreadable file is an error rather than an empty list, and concurrent changes
  wait for each other.

- **A server's restore or import no longer races its own add-ons.** Restoring a
  backup or committing an import rewrites the whole server folder, minutes on a
  large server, and nothing stopped Start, an install or the Add-ons tab's
  automatic provenance lookup from writing into the tree being replaced — nor a
  restore from starting while an install was still downloading into it. Start
  and Restart now refuse during a restore or import, every add-on writer waits
  for it to finish, and a restore refuses while an install is in flight, naming
  the operation it is waiting for rather than blaming a restore that is not
  running.

- **A read that fails no longer passes for a file that is absent, on the paths
  that go on to write.** Six places treated any failure to read or stat as
  "nothing there" and wrote accordingly: a transient failure reading
  `server.properties` while changing the port replaced the whole file with a
  single line; a world import whose name probe failed merged the import into
  the existing world of that name and could roll that world back; deleting an
  instance reported success when its folder could not be checked; a datapack
  could be placed over one the launcher could not read, and a library install
  could replace a pack it could not read in every world linked to it; and one
  unreadable skin-library index followed by any change dropped every saved
  skin. Each now tells "not found" from "could not tell" and stops on the
  latter. The skin library still lists as empty when its index is corrupt, but
  refuses to save over it.

- **A cleanup that fails now says so, and names what it left behind.** A world
  import whose copy failed removed the partial copy without checking that the
  removal worked, so a half-copied world could sit in `saves/` looking playable
  while the message said only that the import failed; an instance import did
  the same with a half-built instance, and silently dropped the JVM arguments
  it promised to carry over. A modpack update that could not remove an old jar
  reported it removed, and the next listing re-adopted the jar as a manual mod.
  Microsoft sign-in that could not open the browser waited out its five-minute
  window and then reported a cancellation, for a page you were never shown.
  Each now reports what happened: the leftover folder is named, a jar that
  would not go is a failed row, and a browser that will not open fails sign-in
  at once. The notice that a GPU preference was applied appears only when it
  actually was.

- **The window no longer freezes while the launcher does heavy work.** Sixteen
  operations ran on the thread that draws the window: inspecting and committing
  a server import (a full archive extraction, then multi-gigabyte copies),
  exporting a server, deleting a server, an instance or a world, listing worlds
  (two full walks of every world), annotating a log, saving or annotating a
  screenshot, checking or adding a firewall rule and probing connectivity (each
  a wait on a spawned `netsh` or `ipconfig`), changing a server port, validating
  a new data location, and listing a server's datapacks. All of them now run off
  that thread, so the window stays responsive for their whole duration. Listing
  worlds also walks each world once instead of twice.

- **Numbers, dates and units follow the interface language, not the operating
  system's.** Download counts, the integrity "last checked" line, log file
  times, modpack version dates, the journal clock, transfer rates, the
  pre-launch RAM warning, heap labels on the memory slider (which a screen
  reader announced with an English unit) and the storage panel's sizes each
  formatted themselves from the OS locale or from hardcoded English, so an
  English interface on a Russian Windows printed "12 345" and switching the
  language moved nothing. All of them now take the app language, and the
  Russian modpack warning that read "1 мод(ов)" uses a form correct for every
  count.

- **The reason a button is disabled reaches keyboard users, and a tour is not
  painted over.** Why Import from URL is off while the data folder is
  unavailable, why Optimise is off on a vanilla instance: each sat in a native
  tooltip that a disabled button never shows and a keyboard never reaches, and
  the (?) help trigger and the journal's truncated names used the same native
  tooltip. They now use the launcher's own tooltip layer, which works on hover,
  focus and touch. A dialog opened during the welcome tour no longer covers the
  tour that was explaining it, and the tour's spotlight no longer re-animates
  its geometry on every step.

- **A failure the launcher knew about is no longer shown as nothing, or as
  "{}".** A failed one-click repair in the server diagnosis banner rendered its
  error as two braces. A failed read of the settings at startup silently brought
  the launcher up on defaults — light theme, OS language, every hidden sidebar
  button back — indistinguishable from wiped settings; it now says nothing on
  disk was changed and offers Try again. A failed account switch left the
  picker where it was and the next launch on the old account; it now warns. A
  saved-servers file that could not be parsed was shown as "No saved servers
  yet"; it now shows the error. A language change whose save failed kept
  speaking that language until the next launch; it now rolls back. A failed
  read of the hosting settings left Save enabled with guessed defaults it would
  have written over the real ones; Save now waits for a read that succeeded.

### Security

- **A tampered Forge or NeoForge installer can no longer write outside the
  libraries folder.** Entries in the installer's `maven/` tree, and the legacy
  era's `install.path` coordinate — which could expand to a rooted path that
  discards the folder it is joined onto — are screened before anything is
  extracted, and the whole archive is refused as corrupt.

- **Links that come from mod and pack listings open only over https.** A pack's
  manual-download link, a plugin's external page and the links inside a
  description all reached the system opener with `http:` and `mailto:` still
  permitted. Every such site now goes through one opener that opens https and
  nothing else, and the description renderer no longer opens cleartext links.

- **An export cannot be pointed at the launcher's own files.** The five commands
  that write to a path you pick — modpack export, server export, translation
  export and the two screenshot saves — accepted any path, including a relative
  one resolved against the working directory or one inside the installation or
  the data folder, under any file name. They now require an absolute path
  outside both, with the extension the command actually writes; the screenshot
  dialogs declare the `.png` filter so a name typed without it still saves.

- Bumped `h2` 0.4.14 → 0.4.19 for RUSTSEC-2026-0258.

- Bumped `rustls` 0.23.40 → 0.23.45 for RUSTSEC-2026-0285.

## [0.23.0] — 2026-08-13

### Added

- **Search your settings.** Settings has grown to seven sections, and finding a
  particular control meant knowing which one owned it. There is now a search box
  above the section list: type part of a setting's name — `gpu`, `theme`, `ключ` —
  and Lucerna switches to the section that owns it, scrolls the control into view
  and flashes it, so you can see which one it meant. Results are grouped by
  section and ranked, so the setting actually *named* what you typed comes before
  one that merely mentions the word somewhere. Where a control cannot apply to
  your machine — GPU selection on a system that exposes no such preference — the
  search still takes you there and says so, rather than landing on nothing.

- **The launcher offers you the release notes after it updates itself.** When it
  comes back up on a new version, a toast says which one; clicking it opens a
  **What's new** panel covering exactly the versions you have not read yet. The
  notes are built into the launcher, so this works with no network at all, and it
  appears whether or not you have startup update checks switched on. Shown once
  per version, never again for the same one.

- **Fix an instance whose mods no longer match its Minecraft version.** The
  compatibility panel can now migrate them for you, and it shows you the plan
  first: every mod it would replace, and every one it cannot, listed before
  anything is written. A mod with no published build for the target Minecraft
  version is named as stranded rather than retried in a loop, and its row says
  which version the jar *was* built for, so reinstalling is not offered where it
  cannot possibly help. Mods you have disabled are left out of the count, the
  badges and the plan — a disabled jar is not loaded and cannot break anything.
  The panel's count and the plan behind its button come from one source, so the
  button can never open an empty plan while the badge insists there is work.

- **Recover a world an interrupted restore left behind.** Two things could
  outlive a failed restore and were reachable only through the file manager: a
  world the rollback could not put back, and a set of backups whose world is
  gone. The Worlds tab now lists both. *Put the world back* is a single move, and
  it refuses when a world of that name already exists — losing a live world to
  recover an older copy of it would be worse than the failure being repaired.
  *View backups* opens the usual backup list for an orphaned set.

- **Onboarding explains datapacks and mod translations.** Both features shipped
  without being taught anywhere: opening the Datapacks tab required already
  knowing what a datapack is. There are now short tours of the server add-ons and
  translation screens and a one-step tour of the Overview, plus concept help on
  all three datapack surfaces — instance, world and server — and in the
  translation window.

### Changed

- The two **Open backups folder** buttons now use the launcher's standard
  secondary button with a leading icon, like every other button of their kind.

### Fixed

- **Changing an instance's Minecraft version no longer strands its mods in
  silence.** Mods built for the old version stayed in place, the game died during
  pre-load, and every launcher surface said nothing — the one banner shown blamed
  a missing dependency, which was itself a symptom of one of the stale jars. The
  pre-launch check now refuses with an explanation, the Installed list and the
  Overview count the mods that cannot load, and the summary shown after a version
  change reports them. The check reads what a mod declares about its *loader* as
  well as about Minecraft, because most mods declare only the former: on the
  instance this was reported from, a Minecraft-only check caught two of the six
  broken jars, and the loader axis caught all six.

- **The compatibility badge no longer counts mods you disabled, and no longer
  carries a verdict across a version change.** A disabled mod still showed a
  badge and still counted. A manual compatibility check's result was wiped by
  navigating to the Overview and back, and a verdict worked out under one
  Minecraft version was still displayed after switching the instance to another.

- **A failed restore no longer moves your world before knowing the backup is
  good.** Restore renamed the live world aside and *then* extracted, so the world
  was absent for the whole extraction — minutes on a large world — and any
  failure inside that window ran a rollback whose own failure was discarded. When
  that rollback failed, the world stayed under a name nothing in the launcher
  would list, while the message told you the backup was corrupt. Restore now
  extracts and verifies first and swaps at the end, so the most likely failure by
  far — a corrupt or foreign backup — never touches the world at all. If the
  final swap does fail, the message names the directory that holds your world.

- **Restoring the same world twice within a second no longer destroys the first
  safety snapshot.** The snapshot's filename came from a second-resolution
  timestamp, and writing it truncates whatever is already there — so the second
  restore overwrote the very artefact the first one made in case it went wrong.

- **"This world is currently in use — quit Minecraft and try again" is no longer
  shown with Minecraft closed.** A name collision when moving the world aside
  raises the same Windows error code as a live file lock; the launcher now checks
  which of the two it is actually looking at.

- **The dependency panel names the mod, and its Install button finds it.** The
  panel read like *"b0.25.8 requires forgeconfigapiport"* — a version string
  where the mod's name belongs — and Install dead-ended in an empty search.
  Names now come from the requiring mod's own declaration of what it depends on
  rather than from guessing at the id, existing entries are repaired in place,
  and the search resolves ids written without separators
  (`forgeconfigapiport` → Forge Config API Port). Where a name cannot be
  confirmed to be the right project, the raw id is shown rather than a plausible
  wrong one.

- **A tour no longer fires on top of another tour, or marks itself as seen
  without ever being shown.** Contextual tours could start over the main
  onboarding tour, two could start in the same frame, and one could be recorded
  as seen while it was being deferred — after which it never appeared again.

- **A dialog opened while a tour is running is no longer left with no focus at
  all.** The focus trap deliberately steps aside while a tour owns the screen,
  but never took focus back when the tour ended, leaving the dialog unannounced
  to screen readers and its keyboard handling inert.

- **Open backups folder** is now reachable before the first backup exists — it
  used to render only next to a non-empty list, which is precisely the case it
  does not help with.

## [0.22.0] — 2026-08-05

### Added

- **Translate the mods you play with.** The Translation screen now lets you write
  your own text for any string a mod shows — the ones nobody has translated, and
  the ones translated badly. Lucerna collects what you write into a resource pack
  and switches it on for you. Your mods are never modified; the pack sits
  alongside them and can be removed at any time.

  Only the strings you change go into the pack, so when a mod author later
  improves their own translation, you get their fix and keep your edits. If a mod
  updates and the original English text behind one of your strings changed,
  that string is flagged as needing another look rather than silently drifting
  out of date.

  Translations are stored per mod rather than per instance, so a string you fix
  once applies to every instance with that mod in it. Applying requires
  Minecraft 1.13 or newer — on older versions a mod's own translations take
  priority over any resource pack, so an override there would have no effect.
  The coverage report still works on those instances, and it counts what you
  wrote as well as what the mod ships.

  If the game is already running when you apply, press F3+T to reload
  resources — switching Minecraft's own language is not enough, because it
  re-reads its language files without re-resolving which resource packs are
  active. The success message says so.

- **Let a model draft those translations for you.** Off until you switch it on
  in Settings and supply your own API key. Pick Anthropic, Gemini or Groq —
  or point it at a model running on your own machine, in which case nothing
  leaves the computer at all. "Translate with AI" sends the English strings
  of the mods you asked about and nothing else, and every answer lands as a
  draft you can edit or throw away, never as a silent overwrite. A batch the
  model answers unusably is dropped on its own and reported at the end rather
  than killing the run — a run that quietly loses work while the coverage
  number refuses to move is worse than one that says what it lost.

  The permission is the gate for the whole section: while it is off, the
  provider, model, port and key fields are inactive rather than merely
  unsaved, so a key is never filed in the OS keyring for a feature you have
  not agreed to. The **Translate with AI** buttons stay on screen either
  way — disabled, carrying the reason they cannot run (permission off, no
  key stored, coverage still loading, or a Minecraft version that cannot
  load packs) — because a button that simply isn't there is
  indistinguishable from a launcher that cannot do this at all.

- **Share what you translated.** Export your own strings as a file and hand it
  to someone else, or apply one set across several instances at once. The
  export dialog now says what it is offering — the mods you have overrides
  for — and what a tick means, and a long list gets a count, select-all and a
  search box instead of ten visible rows.

- **Find a line you saw in the game without knowing which mod it came from.**
  Search the whole instance for the text as the game *rendered* it: colour
  codes and spacing are ignored, and a placeholder in the file (`Invalid
  language: %s`) matches what you actually read on screen (`Invalid language:
  ru_ru`). Hits rank exact before prefix before substring, because on a
  hundred-mod pack an unranked list is barely better than the mod list it
  replaces. Narrowing that mod list by name keeps the filter box on screen
  when nothing matches, and says nothing matched, instead of replacing the
  whole pane — filter included — with "this instance has no translatable
  text yet".

- **Datapacks, from the catalogue into your worlds.** Instances get a new
  **Data packs** option in Add-ons, alongside mods, resource packs and
  shaders: search Modrinth and CurseForge, install a pack, then choose which
  worlds it goes into. A pack is stored once in the instance's library and
  linked into every world that uses it, so the same pack in five worlds costs
  the space of one. Every library row shows where that pack actually is —
  enabled in some worlds, disabled in others, or in none yet — and expands to
  the per-world detail.

  Updating a pack carries the new version into every world that has it and
  keeps each world's own enabled or disabled setting. Removing one offers to
  clear it out of those worlds in the same step, and reports any world it left
  untouched because the file sitting there isn't the one Lucerna installed. A
  world that loses a pack loses its record of it too, so Minecraft no longer
  asks about a missing data pack the next time that world loads. A world's
  detail view still has its own **Datapacks** tab for working on one world at
  a time, and either place accepts a pack that is a folder rather than a
  `.zip`, or one that was put there outside the launcher.

  Cloning an instance carries its datapack library along with it.

  Datapacks need Minecraft 1.13 or newer — below that the option isn't
  offered. Every datapack entry point is labelled **(Beta)**: the feature is
  new and touches your worlds, so it says so before anyone's world depends
  on it.

- **Vanilla Tweaks, built from inside the launcher.** The datapack views —
  both the instance's and the server's — gain a **Vanilla Tweaks** button that
  opens the same tick-list the site has: every pack in its category, with its
  description and version. Choose what you want, press once, and the packs
  arrive as ordinary datapacks. Packs you already have are marked and their
  boxes are ticked, and when two packs are known not to work together the pair
  is flagged — a warning, not a veto, the same as on the site itself.

  From then on they behave like anything else installed from a catalogue: the
  usual **Check for updates** notices a new version and the usual update button
  applies it. Vanilla Tweaks publishes per Minecraft version, so a version it
  hasn't caught up with yet is reported as exactly that rather than as an empty
  list.

- **Datapacks on your own server.** The server's Add-ons tab gets the same
  **Datapacks** option — install from Modrinth or CurseForge, check for
  updates, and switch packs on and off. On and off are written into the world
  itself rather than faked by renaming files, so the list matches what
  `/datapack list` shows in the server console. Packs you put in the world
  folder by hand — folders as well as `.zip` files — are listed next to the
  ones Lucerna installed. An entry whose file has since gone missing is shown
  as exactly that; clearing it is what stops the server asking about a pack
  that no longer exists. Datapacks are changed while the server is stopped,
  the same rule as its mods and plugins. Servers older than Minecraft 1.13
  don't offer it at all.

  Building a client instance from a server brings that server's datapacks
  across. They land in the new instance's datapack library keeping the
  identity that lets Lucerna offer updates for them later, and you place them
  into a world once you have one.

- **One place that shows every long-running job.** Installing a game version,
  installing or updating mods, importing or updating a modpack, verifying an
  instance — each used to report progress on its own surface, and work
  started somewhere you had since navigated away from was simply invisible.
  All of it now runs through one operations centre: a strip that says what is
  running, how far along it is, and what it belongs to, with the surfaces
  keeping their own inline bars as well. Finished imports and updates carry a
  **Details** report listing every file, where it came from, and whether it
  was downloaded or already in the cache. Installing a game version reports
  the same way, down to each library, asset bundle and the client jar. The
  strip opens from a click anywhere on it, a finished row opens its report
  the same way, and an imported pack is named in the strip rather than
  identified by its project id.

- **Navigate a thousand screenshots.** The gallery and the per-instance
  screenshots tab now group shots by day or month, sort newest- or
  oldest-first, and page through the result instead of rendering everything
  at once. The lightbox steps across the whole collection rather than
  stopping at the edge of one group.

- **Copy, Cut and Paste on the launcher's own text fields.** Right-click a
  text field and you get the launcher's own menu, in the launcher's language,
  offering only the entries that apply to what is selected — instead of the
  webview's default menu. The field keeps its selection and gets its focus
  back afterwards.

- **A server's mod browser can hide client-only mods.** Browsing mods for
  your own server now offers to leave out the ones that only do anything on
  a client. Modrinth supports this directly; CurseForge's search has no such
  filter, so the control is disabled for that source rather than silently
  doing nothing.

### Changed

- **The install button says what it will install.** On a modpack, the button
  and each version row now name the pack version, the Minecraft version and
  the loader they will use, so the choice is visible before you commit to a
  new instance rather than after. CurseForge packs mix loader and
  environment tags into their game-version list; those are now told apart, so
  a row names the Minecraft version and the loader separately instead of
  listing "Forge" as if it were a Minecraft version.

- **Instance folders are readable, ASCII, and renameable.** A new instance
  gets a directory named after it in ASCII (transliterated when the name
  isn't, falling back to the pack's own slug), instead of a name the system
  code page might not be able to express — which is a class of launch
  failure, not a cosmetic issue. An instance's identity now comes from its
  directory, so you can rename the folder, and desktop shortcuts carry a
  stable id that a rename does not break. A rename Windows refuses — almost
  always an Explorer window sitting inside the folder — says that, instead of
  echoing a raw "os error 5".

### Fixed

- World deletion, restore, backup and import are refused while the instance
  is running instead of racing the live game.
- Opening a server's **Add-ons** tab froze the whole window for a couple of
  seconds the first time. The scan that reads and hashes every jar in the
  server's `mods/` folder — 140 jars and 224 MB on a real server — was
  running on the thread that draws the window. It now runs off it, and a jar
  that was just installed is no longer read a second time.
- The Overview's "N incompatible mods" banner and the Installed tab's
  incompatible filter could give different answers on the same instance —
  each kept a private copy of the same scan, refreshed by different events.
  There is now one scan behind both, an install or a loader change actually
  re-runs it, and "Check compatibility" can finally surface a
  wrong-loader jar, which it never could.
- What a mod requires is now read from the jar, not guessed. A dependency
  block that was commented out no longer counts, a version range written the
  Maven way is read the way the loader reads it, and a mod declared
  *incompatible* is no longer treated as a requirement — between them these
  blocked the Play button on packs that ran fine. Where two loader
  descriptors disagree inside one jar, the one the active loader actually
  reads wins.
- The dependency graph no longer shows a mod's dependencies for a loader you
  are not using.
- Changing an instance's `mods` folder outside the launcher is now noticed:
  drop a jar in, delete one, and the launcher's own list agrees with what is
  on disk. A pack that installs its own missing files on first run is
  allowed to finish doing so instead of being reported as broken.
- A desktop shortcut had no icon at all. The `.lnk` was pointed at a path
  that does not exist as a file; shortcuts now carry the instance's own
  picture, rendered at every size Explorer asks for.
- Every modpack card in the Russian interface showed "не число" where the
  download count belongs, and the partial-repair message read "1 файлов".
  Numbers are now handed to the dictionary as numbers, and the Russian
  message carries proper agreement for all four plural forms.
- The own-server tour's first step pointed at the wrong control: Start and
  Stop moved to the sidebar when servers became a mode, and the step was
  still spotlighting the panel header. It also promised a Beta marker that
  no longer exists anywhere — the title it referred to went away when
  servers became a mode, and servers have since gained plugins, backups, the
  `server.properties` editor, datapacks, SFTP export and crash diagnosis.

## [0.21.0] — 2026-07-31

### Added

- **Switch an installed modpack to any published version.** The imported-pack
  drawer has a new **Change version** action, offered whether or not an update
  is available — reaching an older version while already up to date is the
  point. Pick from the pack's full version list (newest first, filterable by
  Minecraft version, with installed / newer / older badges), then review what
  the switch will do before confirming: the risks of that direction, the
  added / updated / removed file list, and the changelog — which swaps its
  ends on a downgrade, so it shows what you lose instead of framing it as
  what's new.
- **A per-instance activity journal.** The logs window has a new **History**
  view listing what the launcher did to that instance: mods and packs
  installed, updated, removed, enabled or disabled, integrity repairs, and
  finished launch attempts with their outcome. When a log carries a diagnosis
  or is a crash report, the viewer shows what changed in the 24 hours before
  it — the question a diagnosis alone can't answer ("it started after I
  installed X"). Writing the journal can never break the install, launch or
  repair that produced the entry. Separately, runs of three or more identical
  log lines now collapse into one row with an expandable ×N chip.
- **Skin library.** Saved skins in a thumbnail grid with one-click switching
  and a cape remembered per skin, reachable from both the skin & cape manager
  and the pixel editor.
- **Clone an instance.** From the sidebar right-click menu or the Manage
  window, with per-content choices — worlds, mods, resource packs, shaders,
  configs, screenshots — so a clone can carry the setup without dragging the
  saves along.
- **Import from X Minecraft Launcher and Legacy Launcher.** Both are detected
  next to the launchers already supported, with their own badges in the import
  dialog. Legacy Launcher (llaun.ch) installs used to be mislabelled as the
  official launcher — its profile file differs from TLauncher's only in case
  and spelling, and the two are now told apart even when they share a folder.
- **The same mod jar is now stored once and shared between instances.**
  Installing a mod that ten instances already have costs the space of a link,
  not ten copies. Every write into an instance's content folders goes through
  a single chokepoint that writes a fresh file and renames it into place, so a
  shared jar can never be modified underneath the instances using it. Integrity
  records also survive a jar whose bytes changed instead of quietly demoting a
  known mod to an unknown local file.
- **Pick the memory when creating an instance.** The create form now carries
  the same memory slider as the instance detail editor, seeded from the
  adaptive default for your machine. Previously the heap was only editable
  after the instance already existed.
- **Update all** for resource packs and shaders in the Installed view, with
  per-row updates that replace the old file instead of leaving both versions
  installed.
- **The Minecraft EULA is readable before you accept it.** The agreement's
  name is now a link — in the own-server create wizard, in the server import
  view, and beside the diagnosis banner's one-click accept — so the document
  is no longer reachable only after consenting to it. The text is deliberately
  not bundled: it is Microsoft's document and changes without our involvement,
  so an embedded copy would eventually present a stale revision as the
  agreement in force.
- **Import a modpack from a link, and one-click shortcuts on your desktop.**
  Paste a Modrinth or CurseForge modpack page link into Modpacks → "Import from
  URL…" and you land in the usual import flow — pack details, pick a version,
  choose the files. A website or another app can hand Lucerna a `lucerna://`
  link too, but a link can only ever *open* that dialog: it can never install a
  pack or start the game on its own, and Lucerna says so when a link arrived
  from somewhere else. Handling those links is off until you switch it on in
  Settings → Integrations, which names the exact registry key it writes and
  removes it again when you switch it back off. Separately, you can now create a
  desktop shortcut for an instance — or straight into a specific world or onto a
  saved server (Minecraft 1.20+) — from the instance right-click menu or the
  Manage window. Link handling is Windows-only for now; shortcuts also work on
  Linux.
- **Saved-server status, off until you ask for it.** Settings → Game has a new
  "Show status for my saved servers" permission, off by default. Turn it on and
  the servers list shows each saved server's player count, version and response
  time, with its MOTD on hover. Leave it off and Lucerna sends nothing to those
  hosts — and says so in the list instead of showing blanks. The permission is
  enforced by a new single-file network chokepoint that physically cannot dial
  without it (re-read from disk on every check, so switching it off takes effect
  immediately), capped at four connections at a time and bounded by timeouts,
  with a structural test that fails the build if any of that is bypassed. The
  setting spells out the trade-off in plain words: those servers see your IP
  address, the same as when you join them. A server that does not reply is
  reported as "no answer" rather than "offline" — Lucerna does not yet follow
  SRV records, so silence is not proof the server is down.

- **Everything lives in the install folder now.** On a fresh start, Lucerna
  creates its data root (`LucernaData` — instances, worlds, mods, caches,
  Java runtimes, logs, and in release builds the embedded browser profile)
  right next to the executable instead of hiding it in `%APPDATA%`. A
  `LucernaData` folder already sitting next to the executable is adopted
  automatically when it actually looks like Lucerna data (an unrelated folder
  that merely shares the name is left untouched) — so uninstalling while
  keeping your data and later reinstalling into the same folder reattaches
  everything, no configuration involved. Existing installs with data in
  `%APPDATA%` and explicitly
  relocated roots keep working exactly as before; unwritable install
  locations fall back to `%APPDATA%`.
- **The Windows uninstaller now says what stays behind — and can remove it.**
  Uninstalling used to delete only the application: the data root (instances,
  worlds, servers, mods — often gigabytes, and invisible to the uninstaller
  when relocated), saved account sign-ins in Windows Credential Manager, and
  orphaned uninstallers from older versions all survived silently. The
  uninstaller now lists every directory it found — game data, launcher
  settings and logs, browser cache, leftovers of older installers — with its
  path and size, plus how many saved sign-ins sit in Windows Credential
  Manager, in the uninstaller's own language, and asks once whether to erase
  it all (keeping it stays the default answer); agreeing also clears the
  credential-manager entries. Data next to the executable is found even when
  the location pointer is broken or lost. Silent, passive and update runs
  never prompt and never delete data. A data root that is not reachable at
  uninstall time (for example on an unplugged drive) is never deleted, and its
  location pointer is kept so the data stays discoverable.

### Changed

- **The Manage window now uses the whole window.** The instance list and the
  detail pane are split by a handle you can drag — the list may grow until the
  form would lose its comfortable width, instead of stopping at a fixed point
  with a third of a wide window sitting unused. The instance picture is shown
  where you change it (it used to be edited blind, visible only after closing
  the modal), and the same picture control is now used on the Overview header
  and in the Manage window. On a wide pane the form splits into two columns —
  what you *set* on the left (name, version, loader, memory), what you
  *inspect* on the right (advanced heap, JVM arguments, provenance,
  integrity); below that width it stays a single centred column. The action row
  is a pinned footer, so Close never falls below the fold.
- **The Overview cards are click targets.** Clicking the Configuration, Mods or
  Integrity card opens the Manage window on the matching section and briefly
  flashes the field it was opened for, instead of asking you to find a small
  button first.
- **Modpacks: it now says up front what an install will create.** The browser's
  header and the text above the install button state that importing creates a
  new instance, so the scope is visible before you commit. The filter row and
  the pagination footer stay pinned while the results scroll — in all five
  paged browsers — and the modpack browser uses the full window.
- **Installing mods is now all-or-nothing.** A batch that fails partway rolls
  back the jars it already wrote and the registry entries it already added,
  instead of leaving a half-installed set behind. The failure toast names the
  cause and offers **Retry**.

### Fixed

- Ticking the uninstaller's "Delete the application data" checkbox while
  keeping game data no longer orphans a relocated data root: the
  `data-location.json` pointer is restored, so a reinstall finds the data
  again.
- Changing the data location to a folder that already contains Lucerna data no
  longer nests a fresh `LucernaData` folder inside it and silently abandons the
  existing data. The launcher now recognizes an existing data root (picked
  directly or via its parent folder) and offers to switch to it in place —
  nothing is copied or deleted, and the dialog says where the current data
  stays. Picking a folder already named `LucernaData` no longer doubles the
  subfolder, and picking the current data folder now says so plainly instead
  of failing with a confusing error.
- A data location pointing at a folder that will never come back no longer
  locks the launcher out of recovery. While running from the fallback
  location, **Reset to default** stays available: it removes the pointer only —
  nothing is copied and nothing is deleted — and after the restart the
  launcher picks up the data sitting next to the executable again.
- Applying a modpack update no longer wipes the notes recorded at import
  (oversized overrides that were skipped, files that could not be resolved,
  jars that won't load with the pack's loader) while the files those notes
  describe are still on disk.
- Updating a modpack now keeps mods you had disabled disabled, and no longer
  leaves orphaned `.disabled` files behind. Jars a pack ships for the wrong
  loader can be disabled in one click from the import drawer.
- The proactive incompatible-mod scan now also judges the jars a modpack
  brought with it, not only mods you installed yourself.
- The modpack import picker labels the files a pack marks as optional, and the
  FTB browser's Minecraft-version filter now matches any version of a pack
  rather than only its newest one.

## [0.20.0] — 2026-07-27

### Added

- **One-click Optimise.** A new **Optimise** button on an instance's Overview
  installs a curated, loader- and version-aware set of performance mods (Sodium,
  Lithium, Embeddium, ImmediatelyFast, Entity Culling, FerriteCore, Dynamic FPS
  — resolved live against the instance's loader and Minecraft version). It
  previews exactly what will install, skips mods you already have, avoids the
  rendering optimizer when OptiFine is present, and installs the rest through the
  normal dependency-aware pipeline. Disabled on vanilla instances (no mod loader).
- **Log file actions where the files are.** In the logs viewer, every file row
  now carries its own actions: **Share** and **Open folder** appear on hover
  next to the delete button, and a right-click (or Shift+F10) menu offers
  Share / Open folder / Delete. Sharing a file you don't have open first opens
  it in the viewer, so you always see exactly what will be uploaded before the
  anonymised mclo.gs confirm step. The header's ⋯ menu is gone — **Clear old**
  is now a direct button in the toolbar, and the logs tour was updated to match.
- The sidebar **Skins button can now be hidden**, like the other secondary
  buttons — right-click it, or toggle "Skins and capes" in Settings →
  Appearance. Both variants (Skin & cape manager and the pixel editor) respect
  the setting.

### Changed

- **Sidebar lower zone regrouped.** Browse modpacks / Import / Gallery / Logs /
  Settings now sit in labelled **Content** and **View** sections (with a
  heading-less Settings footer), with unified button sizing and consistent
  spacing that matches the Account and Profile sections.

### Fixed

- Menus opened with the mouse no longer pre-highlight their first item (a
  one-item right-click menu used to render as a single "selected" row).
  Keyboard opens — Shift+F10, the menu key, or activating a ⋯ trigger with
  Enter — still start with the first item highlighted, per OS convention.
- The log-share anonymiser now also scrubs Linux `/home/<user>/` paths and home
  paths that end exactly at the username (e.g. `HOME=/home/player` at
  end-of-line), on every OS, so those usernames no longer reach a shared
  mclo.gs paste.
- The modpack import picker's "may prevent the pack from launching" warning is
  now scoped to mods only — deselecting resource packs, shaders, or config no
  longer triggers it.
- One press of Escape no longer closes both the screenshot lightbox and the
  gallery behind it — the lightbox now participates in the shared topmost-only
  Escape handling.
- Server hot backups no longer race the save: the backup waits for the server's
  "Saved the game" confirmation (instead of a fixed delay) before zipping, so a
  backup taken while the server runs can't capture a torn world snapshot.

### Security

- Server Forge/NeoForge installer downloads are now SHA-1-verified against the
  Maven checksum sidecar, matching the client-side installer path (they were
  previously fetched without checksum verification).
- Bumped `ammonia` 4.1.3 → 4.1.4 for RUSTSEC-2026-0213.

## [0.19.0] — 2026-07-16

### Added

- **Run several instances at once.** Minecraft is no longer one-at-a-time: you
  can launch different instances concurrently — for example a modded world on
  one account and a vanilla world on another — and each keeps its own playtime.
  The Play/Stop button follows the selected instance, the sidebar shows a
  per-instance running badge with an inline Stop, and the Client / Servers
  switcher carries a running-count badge that opens a popover to stop, restart,
  or jump to any running client or server. Launching warns (without blocking) if
  the combined memory reservation would over-commit your RAM, or if two copies
  would share one account; starting the *same* instance twice is blocked with a
  clear message. English and Russian throughout.
- **Server Add-ons reach client parity.** The Servers → Add-ons → Installed pane
  now renders enriched cards (icon, name, version) for both mods and plugins
  instead of a bare filename list, with enable / disable / delete and a details
  view. It gains **update-checking** — a scan, a per-row **Update**, and **Update
  all** — for server *mods* (Fabric/Quilt/Forge/NeoForge) and server *plugins*
  (Paper/Purpur) alike, plus search / enabled / disabled / sort filters. The
  Browse side now shows what is already installed instead of offering to
  re-install it, with a **Show installed** toggle. Plugins hosted externally on
  Hangar open their project page to download (and are skipped by Update all),
  matching the plugin browser.
- **In-launcher changelog for updates.** Wherever an update is offered — an
  installed mod, a resource pack or shader, or an imported modpack — a 📜
  **Changelog** affordance lets you read what changed before applying it,
  cumulatively across every version between the one you have and the update
  target. Works for Modrinth and CurseForge sources.
- Server Settings: the `server.properties` block is now a full, searchable
  editor covering every vanilla key, each with an inline description and its
  default value.
- **Inline hints in logs.** Well-known errors (mod conflicts, memory, drivers,
  network, world corruption, and more) get a marker in the log viewer and the
  server console; hovering the line shows what the error means and how to fix
  it, in English and Russian.
- **Skin editor: symmetry mirror and viewport upgrades.** The editor gains a
  geometrically-correct left↔right body mirror (paint one arm and the other
  follows), a resizable 2D texture panel, static pose presets (Default / T-pose
  / Walk / Sit), odd-sized brushes centred on the cursor with a live hover
  footprint shown on both the 2D texture and the 3D model, and companion
  zoom / pan. Saving now strips stray pixels outside the UV layout.
- **Skin editor: an editable colour palette.** The fixed palette is replaced by
  one you fully control — add the current colour, edit a swatch in place,
  reorder by drag or keyboard, and delete — with the palette persisted between
  sessions and a reset back to the defaults.
- **Skin editor without a Microsoft account.** Offline and no-account users can
  open the pixel skin editor and export a PNG; only uploading the result to a
  Minecraft profile still requires a Microsoft sign-in.
- **Quick access to a server's add-on folder.** The Servers-mode sidebar gains a
  button that opens the selected server's `mods/` (Fabric/Quilt/Forge/NeoForge)
  or `plugins/` (Paper/Purpur) folder in the OS file manager; it is hidden for
  vanilla servers.
- **Force stop for servers.** When a graceful stop drags on — a still-loading or
  hung server that isn't responding to the shutdown command — a **Force stop now**
  button appears under Stop after a few seconds, ending the server immediately
  instead of waiting out the graceful-shutdown window. A force-stopped server is
  reported as stopped, not crashed.

### Changed

- The skin & cape dialogs now fit smaller, non-maximized windows (a bounded
  height with a scrolling body) and use compact cape tiles.
- Deleting a world now matches deleting a server — a single confirmation dialog,
  without the extra type-"Delete" step. Whole-instance deletion keeps its
  stronger inline confirmation.
- The out-of-place "Allow offline players" button was removed from the server
  Connect card, where it read as a network toggle; online-mode is still toggled
  from Server Settings.

### Fixed

- Stopping a server before it finished loading no longer falsely reports that
  "a client-only mod crashed the server". A server you stop — including one the
  launcher force-kills after the graceful-shutdown window times out — is now
  reported as stopped, not crashed.
- The server Add-ons → Installed pane no longer blanks out and reloads for
  several seconds each time you switch between Browse and Installed: it stays
  mounted, shows a spinner while loading, and caches file hashes between lists.
- In Servers mode the sidebar no longer shows the client-only Account section or
  the instance Logs button, neither of which applies to a dedicated server.
- Screen readers now announce the body text of a confirmation dialog, and the
  Minecraft-version picker reports the committed selection rather than the
  keyboard-highlighted row.

## [0.18.0] — 2026-07-12

### Added

- **Servers are now a first-class mode, not a modal.** A **Client / Servers**
  switcher sits under the sidebar header. In Servers mode the sidebar mirrors
  the client — a server selector with live status icons, a create button, and a
  large Start/Stop — while the right panel hosts the full server management UI.
  The switcher itself carries live status for both sides: the Servers segment
  pulses while a server runs (and flags crashes or pending fixes), and the
  Client segment now pulses green while Minecraft runs and turns red after a
  crash, so a crash that happens while you are in Servers mode no longer goes
  unnoticed. Your last-used mode and selected server are remembered between
  launches.
- **Bukkit-plugin server cores — Paper and Purpur.** Create, provision, and
  launch a Paper or Purpur server; friends join with a plain vanilla client, no
  client-side install required. A new **Plugins** area browses plugins from
  Modrinth and Hangar, installs a chosen version (not just the newest), and
  enables, disables, deletes, or reveals them on disk; local `.jar` files are
  validated before installing. Switching an existing server between Vanilla,
  Paper, and Purpur takes a mandatory fresh backup first and swaps the core
  atomically. English and Russian throughout.
- **Pixel skin editor.** From the Skin & Cape dialog, "Edit skin" opens an
  editor that paints directly on the rotatable 3D player model, with a
  synchronized 2D atlas companion for pixel-precise work and occluded faces.
  Tools include pencil, eraser, eyedropper, face-bounded fill, dodge/burn, and
  noise, with per-stroke undo/redo, mirror-X, a palette and custom colours,
  base/overlay layers, classic/slim models, and PNG import/export. Microsoft
  accounts apply the result straight to their profile; offline accounts export
  it.

### Changed

- **Server management regrouped into five tabs.** The eight flat server tabs
  become **Overview / Settings / Add-ons / Hosting / Backups**, mirroring the
  client layout. Overview gathers server facts, LAN and invite connection
  details with a one-click firewall rule, and the full console; Settings
  collects launch config, `server.properties` (a curated form plus a raw
  editor), the core switch, and the danger zone; Add-ons brings client-parity
  Browse/Installed sub-tabs with sort and grid/list toggles and drag-and-drop
  install. The server content browser also gained an Overview tab with the
  project description and image gallery.
- **3D skin & cape controls.** Both the preview and the editor now support
  right-drag to rotate and middle-drag to pan (left-drag still rotates the
  preview and paints in the editor), and the editor's 3D viewport is resizable
  via a draggable splitter that keeps the model crisp — which also fixes the
  fullscreen toggle.

### Fixed

- The instance list no longer takes several seconds to appear after a restart
  when the data folder is large: the folder-size calculation that used to run
  (and block other startup requests) on every launch now runs only when
  Settings → Storage is opened. While the list is loading, the sidebar shows a
  small spinner instead of a misleading "No instances yet".
- Tooltips triggered by keyboard focus now appear only on real keyboard focus
  (`:focus-visible`), so they no longer flash when a modal opens or closes.
- A custom instance picture now displays correctly in the packaged app: it is
  loaded through a `data:` URL so the production content-security policy no
  longer blocks it.
- The boxed segmented control now shows a clearly visible active state for the
  selected segment.
- The saved-servers list shows the source instance's name in a row's subtitle
  instead of a raw internal id.
- Creating, importing, starting, or restarting a server is now safely rejected
  when the data location has fallen back to its default, so writes never land in
  the wrong place.
- Russian text for "installed with dependencies" now uses correct plural forms.

## [0.17.0] — 2026-07-09

### Added

- **Skin & Cape cosmetics for Microsoft accounts.** From a new "Skin & Cape"
  button under your account, pick from the capes your account owns or hide the
  active one, and upload a new skin (classic or slim) or reset it to the
  default — all through the official Minecraft profile API. A rotatable 3D
  preview shows your skin with the active cape; resetting the skin asks for
  confirmation and offers a one-click restore of the previous one. English and
  Russian.
- **In-app screenshots.** A per-instance Screenshots tab and a global gallery
  reachable from the sidebar show your captures as thumbnails. Open one in a
  lightbox, copy it to the clipboard, save a copy elsewhere, reveal it in its
  folder, or delete it to the recycle bin. A built-in annotator lets you zoom,
  pan, draw markers, erase, and crop, then save the annotated copy.
- **Custom instance pictures.** Upload your own image for an instance and frame
  it with a square pan-and-zoom crop; it then appears as the instance's avatar
  in the sidebar picker, the Overview header, and the manage dialog.
- **Choose where launcher data lives.** A new "Data location" control (Settings
  → Storage) moves your entire data folder to another place — a different drive,
  for example — by copying, verifying, repointing, and restarting, with live
  progress and a "Reset to default". If the chosen location later becomes
  unavailable, the launcher falls back safely instead of losing your data.
- **Hide sidebar buttons you don't use.** Toggle individual secondary sidebar
  buttons in Settings → Appearance, or right-click a button and choose "I don't
  need this" to hide it. You can also open Manage for any profile directly from
  the account dropdown.

### Changed

- **Seamless Windows updates.** Updates now install passively — no UAC prompt —
  and the launcher relaunches itself when they finish, keeping the per-user
  install and leaving your data untouched. The self-update also shows a real,
  determinate download progress bar instead of an indeterminate spinner.
- **Branded, localized Windows installer.** The installer now carries Lucerna's
  lantern artwork and an English / Russian language selector; the unpublished
  MSI target was dropped in favor of the NSIS installer.
- **Readable instance & server folders.** New instances and servers are now
  stored in human-readable folders named after their display name (for example
  `instances/All-The-Mods-10`) instead of an opaque identifier. Existing
  directories are left exactly as they are.

### Fixed

- The Russian "hide this button" confirmation pointed users at a settings
  section name that does not exist ("Внешний вид"); it now names the real one
  ("Оформление").

## [0.16.0] — 2026-07-02

A broad quality, accessibility, and security hardening pass across the launcher.

### Changed

- The improved onboarding tour is shown again to everyone once, and its
  Skip / Back / Next controls now sit consistently on every tour screen.
- Remaining hardcoded English strings (self-update, modpack export, server
  settings, file-dialog filters) are now translated, and several Russian terms
  and plural forms were corrected.
- **Deleting an instance now asks you to type "Delete" to confirm.** Because
  removing an instance destroys all of its worlds, mods, and configs, the
  confirmation is now as strong as the single-world delete dialog.

### Fixed

- Microsoft accounts no longer launch the game with an expired token right after
  opening the launcher, which had caused sporadic "Invalid session" errors when
  joining multiplayer servers.
- Beta Fabric/Quilt loader versions (for example `0.24.0-beta.1`) now install
  and launch instead of failing with a misleading "unsupported Minecraft
  version" error.
- An interrupted download no longer leaves a corrupt file that permanently
  breaks an instance — downloads are now atomic, and a corrupt version cache
  self-heals on the next launch.
- Importing a CurseForge modpack no longer aborts the entire pack when a single
  file has been delisted; that file is reported and the rest still installs.
- Server fixes: restoring a backup at the retention cap no longer deletes the
  snapshot being restored; the "extra JVM args" setting is now actually applied
  to the launched server; and automatic backups resume after a launcher restart.
- Switching instances quickly no longer shows stale data from the previous
  instance (update checks, overview statistics, modpack browsing).
- The onboarding tour can no longer trap the interface behind a dimmed screen.
- Numerous accessibility fixes to the Logs viewer, dialogs, tab panels, memory
  sliders, and tour controls.
- Legacy pre-1.7.3 asset indexes are now materialized, so very old versions
  launch with their sounds and language files.

### Security

- Modpack and world imports now enforce real decompressed-size limits, so a
  malicious archive can no longer exhaust memory or disk (zip-bomb hardening).
- Updated `ammonia` (the HTML sanitizer applied to mod descriptions) and
  `quick-xml` to patched releases that address recently published advisories.

## [0.15.1] — 2026-06-23

### Added

- **In-app self-update on Linux (AppImage).** AppImage builds can now update
  themselves from within the launcher, reusing the same cosign signature
  verification as the Windows updater.
- **Expanded onboarding tours.** New contextual tours for the Servers and
  Add-ons tabs and for log diagnosis, plus main-tour steps covering Quick Play,
  account discovery, and importing a world.

### Changed

- **Honest Linux update fallback for `.deb` / `.rpm` installs.** When an
  in-place update is not possible, the launcher now points to the correct
  package download instead of implying a silent self-update.
- Onboarding copy was reworded for clarity, and the Add-ons and pre-flight
  tooltips were sharpened.

### Fixed

- Orphaned onboarding tour anchors now attach to the correct UI elements.
- The Logs view no longer prints the same crash diagnosis twice: the inline
  per-file diagnosis card no longer repeats the title, explanation, and
  recommendation already shown by the banner above it.
- Corrected the package description shown in Linux software centers.
- Bumped `crypto-bigint` off a yanked release (0.7.4 to 0.7.5).

## [0.15.0] — 2026-06-22

### Added

- **Run your own Minecraft server (Beta).** Create, configure, and launch a
  dedicated server from the launcher across Vanilla, Fabric, Forge, NeoForge,
  and Quilt, with a live console, a one-click "allow offline players", and
  console backfill. Servers can be renamed, edited (memory & JVM args), and
  deleted, and a running server shows an indicator on the sidebar.
- **Server launch-error & crash diagnosis.** Failed starts and silent crashes
  are classified (EULA not accepted, port in use, out-of-memory, corrupt jar,
  missing dependency, world/session lock, and more) with one-click fixes, plus
  dismissible diagnosis banners.
- **Windows Firewall help.** Detects when a server port is blocked and offers a
  one-click allow-rule.
- **Friends can join.** Surfaces the LAN address with copy-invite and clearer
  online-mode messaging.
- **Server backups.** Snapshot, restore, and keep-N backups of your server.
- **Server logs.** Past sessions are rotated, retained, and browsable, with
  one-click share to mclo.gs.
- **Upload your server to a host.** Tracked, cancellable, parallel, and
  resumable SFTP upload with honest byte-based progress and ETA, selective
  upload, a free-space preflight, lock-file exclusions, and a password reveal
  toggle with a save-password opt-out.
- **Import & convert.** Import an existing server from a `.zip` or folder (a
  wizard with drag-and-drop), create a client instance from a server, and have
  client-only mods set aside automatically on create.
- **Import worlds** into an instance from a local `.zip` or folder.
- **Smarter mod dependencies.** Missing dependencies are resolved from the jar
  manifest with one-click install, version incompatibilities are remediated
  inline in the pre-flight panel, and the dependency resolver was reworked to be
  range-aware and to honor author-pinned versions.
- **Wrong-loader jar detection on modpack import.** When a pack bundles a mod
  jar built for a loader family your instance can't load (for example a Fabric
  jar in a Forge instance), the importer now flags it: a completion toast lists
  the affected files, and a "Files that won't load" note in the imported-pack
  drawer keeps them visible after a restart.
- **"Fix available" marker in Logs.** A log file with a diagnosable, fixable
  problem now shows a wrench marker, so you can spot it without opening each
  file in turn.
- **Embedded CurseForge key.** Release builds ship with a CurseForge API key, so
  browsing CurseForge works without entering your own; a curated community fix
  mod can be suggested for known issues (e.g. the Create goggle-overlay spam).
- **Play into a world.** A dropdown on the Play button launches straight into a
  chosen world, with matching green buttons on the Worlds tab.
- **Instance memory controls.** An advanced initial-heap (`-Xms`) setting and a
  shared memory slider with numeric entry, endpoint labels, and a recommended
  marker.
- **Quality of life.** Explicit loading spinners wherever content loads, a
  dismissable "Needs attention" panel with restore, a launcher-wide button
  consistency pass, live progress on modpack updates (with apply from Overview),
  colour-coded server/log status icons on the sidebar, an offline-name dialog,
  and a redesigned app icon.

### Changed

- **One error-display policy** across every surface — no raw URLs or internal
  detail leak into user-facing messages.
- **Accessibility.** WCAG fixes across the manage modal, loader picker, and
  memory slider, plus a live region that announces errors to assistive tech.
- The manage-instances modal was overhauled: list usability, legible auto-save,
  and consistent microcopy.

### Fixed

- Per-host request throttling stops mod-API 429 storms, and installed-mod
  metadata is batched to de-storm the dependency graph.
- Dependency pre-flight is scoped to the instance's loader (no more phantom
  cross-loader requirements) and reads nested Fabric/Quilt jars correctly.
- Non-ASCII offline nicknames that cannot enter Minecraft worlds are now blocked
  at account creation.
- Modals dismiss only on a true click-outside, not a drag-select released on the
  backdrop, and the sidebar no longer scrolls its install footer out of view.
- Various server fixes: CRLF `server.properties` handling, a low-disk advisory,
  and a port-change fix that now takes effect.

## [0.14.0] — 2026-06-17

### Added

- **Real launcher log.** The "Launcher logs" group now captures a genuine
  app-wide launcher log (`lucerna.log`); the game's captured stdout/stderr is
  relabeled "Game console" so the two are no longer confused. Network errors
  (429 / 5xx / unreachable host) are logged centrally at the network chokepoint.
- **Wider import auto-detection.** Importing an existing instance now also
  auto-detects the CurseForge App, ATLauncher, and the Modrinth App, plus a
  Roaming `.minecraft`, with an empty-state when nothing is found.
- **Auto-detect loader on import.** When importing a launcher instance, the mod
  loader is now inferred from the `mods/` folder instead of defaulting to
  Vanilla, with a warning when a Vanilla import still carries mods.
- **Latest-bound crash diagnosis.** Log diagnosis now binds to the most recent
  log, the out-of-memory fix is idempotent (no more repeated doubling), and the
  result surfaces consistently in a banner, a sidebar badge, and Overview.
- **Single-instance guard.** Launching Lucerna while it is already running now
  focuses the existing window instead of opening a second copy.

### Changed

- **Honest CurseForge key errors.** A failing CurseForge key check now
  distinguishes an unreachable host and a region block (Cloudflare) from an
  actually invalid key, instead of always reporting "invalid key".

### Fixed

- Dependency pre-flight now reads Fabric/Quilt nested jars and their `provides`,
  fixing a false "not installed" for bundled dependencies.
- The compatibility-check list scrolls instead of overflowing the window.
- Hash-enrichment no longer backfills a loader/MC-mismatched version.
- The expanded window's minimum-height floor holds from a cold start.
- The onboarding tour's Skip button is a real, properly aligned button with the
  full "Пропустить обучение" label and an even footer gap — no more link-style
  or wrapped text.
- Settings shows a proper ". " separator between the CurseForge replace-key
  action and its hint.

## [0.13.0] — 2026-06-16

### Added

- **Quick Play.** Launch straight into a single-player world or connect to a
  multiplayer server by address, skipping the in-game menus.
- **Saved servers.** Read, add, delete, and copy entries from your server list
  directly in the Connect-to-server flow.
- **Import an existing instance.** Bring instances in from another launcher —
  Prism / MultiMC and a generic `.minecraft`, plus TLauncher and the official
  launcher — and open an imported instance's original source folder.
- **GPU selection.** Prefer a specific GPU for Minecraft, on both Windows and
  Linux.
- **Adaptive per-instance memory.** Heap defaults now scale to the machine's
  physical RAM, with a full-RAM slider and a warning band when you push past a
  safe share.
- **Player profile avatar.** The signed-in account's Minecraft skin head now
  appears in the account selector.
- **Manual install for resource packs and shaders.** Install a local `.zip` for
  resource packs and shaders, matching the existing manual mod install.
- **Dependency version pre-flight.** An offline check flags dependencies that
  are missing or whose installed version falls outside a mod's required range
  before you launch.
- **Server-join repair.** When a modded-server join fails, Lucerna diagnoses the
  log and offers to install missing mods, replace mismatched versions, or
  disable client-only mods the server rejects.
- **Log management.** Delete individual log files, clear old logs, and opt in to
  a retention policy that caps file count and total size.
- **Unified action queue.** Long-running operations — integrity verify/repair
  and modpack import — now run through a single serial queue you can cancel and
  reorder.
- **Confirm before removing an account.** Removing an account now asks first,
  with a per-row delete affordance in the account list.
- **Rainbow icon hover.** The Browse-modpacks and Shaders-tab icons animate
  through a rainbow on hover, with an opt-out toggle in Settings → Appearance.
- **Loader-aware shader hint.** The Add-ons → Shaders hint now detects an
  already-installed shader loader (Iris, Oculus, OptiFine) and hides itself once
  one is present, and points Forge / NeoForge instances at Oculus.

### Changed

- **Settings reorganized.** Settings is now a 7-section vertical-sidebar shell
  (Appearance, Game, Integrations, Storage, Updates, Help, About).
- **Modpack browsing.** Browse cards show the pack author and offer one-click
  install of the latest version, and pack updates are now surfaced across the
  launcher for every source.
- **Unified card language.** Mods, resource packs, shaders, and modpacks share
  one compact card design with consistent actions and context menus.
- **Logs toolbar.** The log panel toolbar was redesigned around an icon reload
  button, an overflow menu, and level-filter chips.
- **Unified tooltips.** A single shared tooltip layer replaces scattered native
  `title=` tooltips.
- **Iconography & sidebar.** Consistent icons across the sidebar buttons, and
  the sidebar mods button now reads clearly as "open folder".
- **Import picker.** The modpack import picker selects all files by default, and
  a pack's bundled resource packs and shaders now show up under Add-ons →
  Installed.

### Fixed

- A maximized window stays maximized across an F5 reload, and browse error bars
  gained a Reload retry.
- The Overview's version-manifest fetch now self-heals — no more stale error
  banner after the machine sleeps and resumes.
- CurseForge search is paged in ≤50-item windows, fixing an HTTP 400 when
  "100 / page" was selected.
- The compact window now fits the status row instead of scrolling.
- The modpacks browser stays open after an install completes.

## [0.12.0] — 2026-06-11

### Added

- **Auto-Repair.** The crash-log diagnoser now goes one step further: detected
  problems (out-of-memory, missing loader, corrupt jar, file conflicts) come
  with a one-click preview → confirm → apply fix.
- **Multi-account sign-in.** Sign in to several Microsoft accounts and switch
  between them, with a clearer sign-in flow and a "Buy Minecraft" hint when an
  account has no Minecraft profile.
- **ATLauncher modpacks.** A fourth modpack source alongside Modrinth,
  CurseForge, and Feed The Beast.
- **Compact launcher mode.** A sidebar toggle shrinks the window down to a
  compact strip for a minimal footprint.
- **Find a blocked mod elsewhere.** When a mod is blocked for download, Lucerna
  can now look it up on Modrinth and offer a working substitute.
- **Proactive incompatible-mod tracking.** An offline pre-scan flags mods that
  likely don't match the instance's loader/version, then auto-confirms suspects
  against the live API.
- **What's new in-app.** Settings → About now shows a collapsible changelog.
- **Clearer dependency errors.** When a required dependency can't be resolved,
  the install dialog now explains why — no version for this Minecraft version,
  the wrong loader, or no published versions at all — instead of only naming it.

### Changed

- **Overview tab redesign.** The Overview is now a structured instance dashboard
  with a status pill, an attention panel, and an update check.
- **Imported-pack detail drawer.** Reworked into collapsible, attention-first
  sections with asset fixes.
- **Iconography.** Unicode glyph indicators across the UI replaced with a
  consistent lucide icon set.
- **Accessibility.** A shared modal primitive with focus-trapping and focus
  restore now backs every dialog, plus assorted a11y fixes.
- **Consistent busy states.** Install / update / uninstall buttons share one
  controlled spinner treatment.
- **Faster installs.** Install-time downloads now run in parallel, and the log
  viewer renders large logs via windowing.
- **Units.** Byte and memory sizes are now formatted consistently and localised.

### Fixed

- A user-requested Stop is no longer reported as a crash on the Overview.
- Oversized modpack overrides are skipped instead of aborting the whole import.
- The Settings modal now layers correctly above the modpacks modal.

### Security

- Reject path-traversal in API-supplied mod filenames.
- SHA-1-verify the Forge installer JAR before caching it, and hard-error on a
  missing Mojmaps SHA-1.
- Harden launch-argument handling (`substitute()`, `max_heap_mb`,
  `extra_jvm_args`).

## [0.11.0] — 2026-06-05

### Added

- **Add-ons browser.** A new Add-ons tab with a Mods · Resource packs · Shaders
  switcher lets you search and install resource packs and shader packs from
  Modrinth and CurseForge — with installed-awareness and Browse ↔ Installed
  sync, the same flow mods already use.
- **Instance integrity — Verify & Repair.** Scan an instance for missing or
  corrupted files and re-download what's broken, with a passive status indicator
  on the Overview tab and a background-operation queue so a scan never blocks
  the UI.
- **FTB modpacks.** Feed The Beast joins Modrinth and CurseForge as a third
  modpack source, with collapsible version groups and the same
  import-to-instance flow.
- **Adjustable explanation depth.** Onboarding and contextual help can now show
  Basic or Advanced detail (Settings → General), so newcomers get plain-language
  guidance while experienced users can skip to the specifics.

### Changed

- **Browse & Installed UX overhaul.** A single mutually-exclusive view filter on
  the Installed tab (All / Enabled / Disabled / Updates / Issues), shared
  pagination across the mod, modpack, and add-on browsers, and accurate Feed The
  Beast pagination totals.

### Fixed

- The Add-ons → Shaders hint is now actionable: it opens an Iris install modal
  or links to OptiFine downloads (naming the active instance's Minecraft
  version), instead of being a dead-end note.
- A healthy ("✓ OK") instance-integrity result from a previous launcher session
  now reads as "Not checked" instead of lingering as stale confidence;
  outstanding problems still persist until you re-verify.
- Switching to a modpack-imported instance no longer falsely raises the
  "detach pack" confirmation when nothing changed; keyring-related text is now
  platform-neutral.
- Russian: the instance-integrity subtitle now reads "профиля" instead of
  "инстанса".

## [0.10.0] — 2026-06-03

### Added

- **Localisation.** The entire UI is available in English and Russian with a
  live in-app language switch (Settings → General) — no restart required.
- **Modpack export.** Round-trip a customised instance back to a `.mrpack` or a
  CurseForge `.zip`, in a lightweight (manifest-only) or full (bundled-files)
  variant.
- **Bulk mod actions.** A compact installed-mods list with multi-select and a
  bulk action bar (enable / disable / delete), an inline nested dependency tree,
  and orphan-dependency safety.
- **Cross-platform foundation (beta).** Linux (x86_64) and macOS (Universal2,
  unsigned / ad-hoc) now build, sign, and publish in CI as beta targets.
  End-to-end Minecraft-launch verification on each desktop is still pending.

### Changed

- **Microsoft / Xbox Live sign-in is now live.** Microsoft approved Lucerna's
  Azure app registration, so the Microsoft sign-in flow completes end-to-end and
  signs you into your Minecraft account. No launcher code change was required —
  the previously pending-approval state simply stopped occurring once Microsoft
  began returning a successful response. Offline accounts remain an equal
  first-class option.
- **Installed-mods tab overhaul.** Denser rows, a pinned "needs attention" bar,
  Updates / Issues quick-filter chips, a single priority status badge per row,
  and unified pagination.
- **Mod-browser filtering.** "Show installed" now defaults to hidden for a
  discovery-first view — the page tops up once the installed set is known, so an
  all-installed first page no longer dead-ends on an empty view — plus a "Match
  this instance" button that restores the loader and Minecraft version to the
  active instance's defaults.
- Clicking **Play** with no account now spotlights the account section instead
  of showing a terse banner.
- The modpack browser now opens as a full-screen modal.
- All native `<select>` dropdowns were replaced with a themeable Select
  component — consistent rendering across platforms and a fix for the dark-mode
  dropdown on Linux / WebKitGTK.
- **New app icon.** The placeholder icon was replaced with a custom pixel-art
  lantern matching the Lucerna name, shown in the taskbar, window, and installer.

### Fixed

- Transitive mod dependency resolution now installs dependencies-of-dependencies,
  with a per-mod install toast.
- **Cross-source dependency recognition.** A dependency already installed from
  one platform (for example Balm from Modrinth) is now recognised when a mod on
  the other platform (for example Waystones from CurseForge) requires it, instead
  of attempting a duplicate install that failed with a misleading filename
  conflict. The Installed tab also merges the "has dependencies" and "required
  by" indicators into a single chip with a jump arrow.
- Installing a mod built for the wrong loader is now prevented, and replaying
  onboarding re-arms the contextual tours.
- Native form controls now match the active theme (`color-scheme` set per theme).
- Mod-install failures now explain the cause: "no version for this Minecraft
  version" versus "built for a different loader" (with the latest supported
  version listed per loader), author-disabled distribution names the mod with an
  "Open on &lt;platform&gt;" action, filename conflicts name the already-installed
  file, and SHA-1 checksum failures read in plainer language.
- Long toast messages now wrap instead of being truncated to a single line.
- Lowered the minimum window height so the sidebar's Logs / Settings controls
  sit flush at the bottom instead of leaving empty space below them.
- Orphaned tray icons no longer pile up. With _hide launcher to tray during
  game_ enabled, each game launch used to leave a tray icon that never went
  away; the icon is now properly removed when the game closes.

## [0.9.1] — 2026-06-01

### Added

- **Self-update.** On startup the launcher checks GitHub Releases and, when a newer
  version is available, shows a sticky notification with a one-click **Update** button.
  Clicking it downloads the official installer, verifies it (SHA-256 against
  `SHA256SUMS` **and** cosign keyless against the release's `.cosign.bundle`, pinned to
  the release workflow's signing identity), launches it, and exits. An unverified binary
  is never launched. The install is always an explicit click — there is no silent
  background update. A Settings → General toggle ("Check for updates on startup",
  on by default) controls the check, and dismissing the notification suppresses it for
  that version until a newer release appears.

### Changed

- **Reworked mod & modpack browser filters.** Filtering moved into a compact
  toolbar plus a right-side Filters drawer, with active filters shown as
  removable chips, shared across the mod and modpack browsers.
- **Browser polish.** A configurable page size, a grid / list layout toggle,
  aligned toolbar controls, and loading spinners during searches and detail
  loads bring the mod and modpack browsers to visual and functional parity.

### Fixed

- **Changing an instance's Minecraft version or loader now keeps it consistent.**
  The loader version is re-resolved (self-correcting if it went stale), installed
  mods are checked against the new Minecraft / loader combination with a summary,
  an unsupported Forge build surfaces a clear error instead of failing silently,
  and modpack provenance can be detached from the instance.

## [0.9.0] — 2026-05-31

### Changed

- **Renamed the project `FTlauncher` → `Lucerna`.** Binary/crate, identifiers
  (`com.lucerna.app`), keyring slots, per-instance directories, user-facing
  strings, and docs were updated. A one-shot, idempotent startup migration moves
  existing launcher data and per-instance directories to the new names.

### Added (feature milestones since 0.1.0)

- **Mod loaders:** Fabric (and Quilt as a Fabric superset), Forge (every era,
  1.7.10 through current), and NeoForge — installer logic runs in-process.
- **Mod browser:** search Modrinth + CurseForge in-app, filter by MC version and
  loader, automatic required-dependency resolution, and a standalone mod-update
  check.
- **Modpacks:** Modrinth and CurseForge modpack browser plus drag-and-drop import
  of `.mrpack` and CurseForge `.zip`, with version provenance carried forward and
  missing / distribution-disabled mods surfaced to the user.
- **Worlds:** per-instance world list with size and last-played, zip-backed
  backups (Replace / As-copy restore), and a guarded delete flow.
- **Logs:** three-source viewer (game / crash reports / launcher) with severity
  colouring, search-and-navigate, line-wrap and stack-trace folding, structured
  crash-report view, and one-click share to mclo.gs with client-side anonymisation.
- **Playtime:** per-instance session-time tracking on the Overview tab.
- **System integration:** opt-in hide-to-tray on launch with auto-restore,
  light/dark/system theme picker, and first-visit guided tours.
- **Microsoft / Xbox Live sign-in** wired up end-to-end (final step gated on
  pending Microsoft Azure app approval; offline accounts remain fully usable).
- **Transparency:** single network chokepoint with a static host allowlist and a
  single subprocess module, both enforced by structural tests.

## [0.1.0] — 2026-05-13

### Added

- First release. Vanilla Minecraft launch, offline accounts, and per-instance
  isolated `.minecraft` directories, with the launcher downloading the correct
  Java runtime per Minecraft version.

[Unreleased]: https://github.com/AntonBabchenko/Lucerna/compare/v0.30.0...HEAD
[0.30.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.24.0...v0.25.0
[0.24.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.15.1...v0.16.0
[0.15.1]: https://github.com/AntonBabchenko/Lucerna/compare/v0.15.0...v0.15.1
[0.15.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/AntonBabchenko/Lucerna/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/AntonBabchenko/Lucerna/releases/tag/v0.9.1
[0.9.0]: https://github.com/AntonBabchenko/Lucerna/releases/tag/v0.9.0
[0.1.0]: https://github.com/AntonBabchenko/Lucerna/releases/tag/v0.1.0
