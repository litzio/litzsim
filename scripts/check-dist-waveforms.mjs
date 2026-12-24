import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { globSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const { version } = JSON.parse(readFileSync('plugin/litzio-plugin.json', 'utf8'));
const zip = `target/plugin/litzsim-${version}-win32-x64.zip`;
const examples = globSync('examples/**/*.litzsim').sort();
assert.ok(examples.length, 'No example circuits found');

mkdirSync('tmp', { recursive: true });
const dir = mkdtempSync('tmp/dist-waveforms-');
try {
  execFileSync('tar.exe', ['-xf', zip, '-C', dir, 'bin/litzsim.exe']);
  for (const circuit of examples) {
    console.log(`Comparing ${circuit}`);
    const run = (exe, profile) => {
      const wave = join(dir, `${profile}.litzwave`);
      const result = JSON.parse(execFileSync(exe, ['run', circuit, wave], {
        encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'],
      }));
      assert.ok(result.ok && Array.isArray(result.warnings) && Object.hasOwn(result, 'limits'),
        `Incomplete result for ${circuit} (${profile})`);
      const bytes = readFileSync(wave);
      rmSync(wave);
      return { sha: createHash('sha256').update(bytes).digest('hex'), bytes, warnings: result.warnings, limits: result.limits };
    };
    const reference = run('target/release/litzsim.exe', 'release');
    const packaged = run(join(dir, 'bin/litzsim.exe'), 'dist');
    if (!reference.bytes.length || !reference.bytes.equals(packaged.bytes)) {
      throw new Error(`Empty or different waveforms for ${circuit}`);
    }
    assert.equal(packaged.sha, reference.sha);
    console.log(reference.sha);
    assert.deepEqual(packaged.warnings, reference.warnings, `Different warnings for ${circuit}`);
    assert.deepEqual(packaged.limits, reference.limits, `Different limits for ${circuit}`);
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
