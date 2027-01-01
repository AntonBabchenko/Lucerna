// Write the "packed by NSIS" marker into the built program, before it is signed.
//
// Tauri's bundler does this itself while packing: it replaces
// `__TAURI_BUNDLE_TYPE_VAR_UNK` in lucerna.exe with `..._NSS`. That is an edit
// of the program, so if it happened after Authenticode signing it would break
// the signature, and nothing would say so. Done here first, the bundler finds no
// UNK marker, logs a warning and leaves the signed file alone. release.yml then
// compares the packed program with the signed one byte for byte.
//
//   node tools/mark-nsis-bundle.mjs <path to lucerna.exe>
import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const UNKNOWN = Buffer.from('__TAURI_BUNDLE_TYPE_VAR_UNK');
const NSIS = Buffer.from('__TAURI_BUNDLE_TYPE_VAR_NSS');

/**
 * Return a copy of `program` with its one unknown marker set to NSIS.
 * Exactly one marker is required: with none the Tauri version has changed how it
 * works, and with two the bundler would still patch the second one.
 *
 * @param {Buffer} program
 * @returns {Buffer}
 */
export function markNsisBundle(program) {
  const found = [];
  for (let at = program.indexOf(UNKNOWN); at !== -1; at = program.indexOf(UNKNOWN, at + 1)) {
    found.push(at);
  }
  if (found.length !== 1) {
    throw new Error(`expected exactly one ${UNKNOWN} marker, found ${found.length}`);
  }
  const marked = Buffer.from(program);
  NSIS.copy(marked, found[0]);
  return marked;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const path = process.argv[2];
  if (!path) {
    console.error('usage: node tools/mark-nsis-bundle.mjs <program>');
    process.exit(2);
  }
  writeFileSync(path, markNsisBundle(readFileSync(path)));
  console.log(`Marked ${path} as an NSIS bundle.`);
}
