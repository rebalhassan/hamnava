import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { delimiter, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

// Native crates (whisper-rs-sys, transcribe-cpp-sys) build ggml with CMake.
// Strawberry Perl ships an older cmake.exe that cannot drive current Visual
// Studio generators, so prefer the official CMake install when it exists.
export function buildEnv(env, exists = existsSync) {
  const next = { ...env };
  if (process.platform !== 'win32') return next;
  const cmakeBin = join(env.ProgramFiles || 'C:\\Program Files', 'CMake', 'bin');
  const perlBin = join(env.SystemDrive || 'C:', '\\Strawberry\\perl\\bin');
  const tools = [cmakeBin, perlBin].filter((dir) => exists(dir));
  next.PATH = [...tools, env.PATH].filter(Boolean).join(delimiter);
  const cmake = join(cmakeBin, 'cmake.exe');
  if (!next.CMAKE && exists(cmake)) next.CMAKE = cmake;
  return next;
}

function launch() {
  const require = createRequire(import.meta.url);
  const tauri = join(dirname(require.resolve('@tauri-apps/cli')), 'tauri.js');
  const child = spawn(process.execPath, [tauri, ...process.argv.slice(2)], {
    env: buildEnv(process.env),
    stdio: 'inherit',
  });
  child.on('error', (error) => { console.error(error.message); process.exitCode = 1; });
  child.on('exit', (code) => { process.exitCode = code ?? 1; });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  launch();
}
