import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const { version } = JSON.parse(readFileSync('plugin/litzio-plugin.json', 'utf8'));
const zip = `target/plugin/litzsim-${version}-win32-x64.zip`;
const examples = ['digital-pwm-buck', 'cllc-switch', 'buck-dual-loop', 'pfc'];

mkdirSync('tmp', { recursive: true });
const dir = mkdtempSync('tmp/dist-waveforms-');
try {
  execFileSync('tar.exe', ['-xf', zip, '-C', dir, 'bin/litzsim.exe']);
  for (const name of examples) {
    const circuit = `examples/${name}.litzsim`;
    console.log(`Comparing ${circuit}`);
    const run = (exe, profile) => {
      const wave = join(dir, `${name}-${profile}.litzwave`);
      execFileSync(exe, ['run', circuit, wave], { stdio: ['ignore', 'ignore', 'inherit'] });
      return readFileSync(wave);
    };
    const reference = run('target/release/litzsim.exe', 'release');
    const packaged = run(join(dir, 'bin/litzsim.exe'), 'dist');
    if (!reference.length || !reference.equals(packaged)) {
      throw new Error(`Empty or different waveforms for ${circuit}`);
    }
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
