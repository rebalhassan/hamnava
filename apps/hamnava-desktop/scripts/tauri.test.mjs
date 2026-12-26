import assert from 'node:assert/strict';
import { delimiter, join } from 'node:path';
import { test } from 'vitest';
import { buildEnv } from './tauri.mjs';

const windows = process.platform === 'win32';

test.runIf(windows)('puts the official CMake ahead of Strawberry Perl and pins CMAKE', () => {
  const env = buildEnv({ ProgramFiles: 'P:', SystemDrive: 'S:', PATH: 'orig' }, () => true);
  const cmakeBin = join('P:', 'CMake', 'bin');
  assert.equal(env.PATH.split(delimiter)[0], cmakeBin);
  assert.equal(env.PATH.split(delimiter).at(-1), 'orig');
  assert.equal(env.CMAKE, join(cmakeBin, 'cmake.exe'));
});

test.runIf(windows)('keeps a caller-provided CMAKE and skips missing tools', () => {
  const env = buildEnv({ PATH: 'orig', CMAKE: 'mine.exe' }, () => false);
  assert.equal(env.PATH, 'orig');
  assert.equal(env.CMAKE, 'mine.exe');
});
