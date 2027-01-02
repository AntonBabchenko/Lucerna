import { describe, expect, it } from 'vitest';
import {
  compareVersions,
  desktopEntryProblems,
  mustComeFromTheSystem,
  newestGlibc,
} from '../tools/check-linux-bundle.mjs';

describe('tools/check-linux-bundle.mjs', () => {
  it('compares versions by number, not by text', () => {
    expect(compareVersions('2.5', '2.39')).toBeLessThan(0);
    expect(compareVersions('2.43', '2.39')).toBeGreaterThan(0);
    expect(compareVersions('2.39', '2.39')).toBe(0);
    expect(compareVersions('2.2.5', '2.2')).toBeGreaterThan(0);
  });

  it('finds the newest glibc a binary asks for', () => {
    const readelf = `
Version needs section '.gnu.version_r' contains 2 entries:
  000000: Version: 1  File: libc.so.6  Cnt: 3
  0x0010:   Name: GLIBC_2.9  Flags: none  Version: 7
  0x0020:   Name: GLIBC_2.43  Flags: none  Version: 6
  0x0030:   Name: GLIBC_2.2.5  Flags: none  Version: 5
  000040: Version: 1  File: libstdc++.so.6  Cnt: 1
  0x0050:   Name: GLIBCXX_3.4.99  Flags: none  Version: 4`;
    expect(newestGlibc(readelf)).toBe('2.43');
    expect(newestGlibc('No version information found in this file.')).toBeNull();
    expect(newestGlibc('Name: GLIBC_PRIVATE  Flags: none')).toBeNull();
  });

  it('knows the libraries that belong to the system', () => {
    for (const lib of ['libwayland-client.so.0', 'libEGL.so.1', 'libgbm.so.1', 'libGL.so.1.7.0']) {
      expect(mustComeFromTheSystem(`usr/lib/${lib}`), lib).toBe(true);
    }
    for (const lib of [
      'libwebkit2gtk-4.1.so.0',
      'libwayland-egl.so.1',
      'libGLU.so.1',
      'libgtk-3.so.0',
      'libglib-2.0.so.0',
    ]) {
      expect(mustComeFromTheSystem(`usr/lib/${lib}`), lib).toBe(false);
    }
  });

  it('wants a menu entry with a category and a comment that is not about Windows', () => {
    const entry = (categories: string, comment: string) =>
      `[Desktop Entry]\nCategories=${categories}\nComment=${comment}\nExec=lucerna\n`;
    expect(desktopEntryProblems(entry('Game;', 'Launcher for Minecraft'))).toEqual([]);
    expect(desktopEntryProblems(entry('', 'Launcher for Windows'))).toHaveLength(2);
  });
});
