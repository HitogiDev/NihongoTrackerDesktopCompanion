import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const requireAll = process.argv.includes('--require-all');
const source = fileURLToPath(new URL('../src-tauri/native/game-hook/', import.meta.url));
const tauriRoot = fileURLToPath(new URL('../src-tauri/', import.meta.url));

function run(command, args, cwd) {
  const result = spawnSync(command, args, { cwd, stdio: 'inherit' });
  if (result.error || result.status !== 0) process.exit(result.status ?? 1);
}

if (process.platform === 'win32') {
  const script = path.join(source, 'build.ps1');
  run('powershell.exe', [
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', script,
    ...(requireAll ? ['-RequireAll'] : []),
  ], source);
} else if (process.platform === 'linux') {
  // On Linux the helper is still a Windows program: it runs inside the game's
  // Wine prefix. Cross-compiled with MinGW (mingw-w64 / g++-mingw-w64).
  const targets = [
    { name: 'x64', compiler: 'x86_64-w64-mingw32-g++' },
    { name: 'x86', compiler: 'i686-w64-mingw32-g++' },
  ];
  const has = (tool) => spawnSync(tool, ['--version'], { stdio: 'ignore' }).status === 0;
  const missing = ['cmake', ...targets.map((target) => target.compiler)].filter((tool) => !has(tool));
  if (missing.length) {
    const message = `Skipping the Wine game hook helper: missing ${missing.join(', ')}`;
    if (requireAll) {
      console.error(message);
      process.exit(1);
    }
    console.warn(message);
    process.exit(0);
  }
  for (const target of targets) {
    const build = path.join(tauriRoot, 'target', 'native-game-hook', `${target.name}-mingw-cross`);
    const output = path.join(tauriRoot, 'resources', 'game-hook', target.name);
    run('cmake', [
      '-S', source, '-B', build,
      '-DCMAKE_SYSTEM_NAME=Windows',
      `-DCMAKE_CXX_COMPILER=${target.compiler}`,
      '-DCMAKE_BUILD_TYPE=Release',
      `-DNTDC_OUTPUT_DIR=${output}`,
    ], source);
    run('cmake', ['--build', build, '--config', 'Release'], source);
  }
}
