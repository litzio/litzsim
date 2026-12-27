#!/usr/bin/env node
// Build and test on this PC what main would become if a LitzSim PR were merged now.
// The merge queue does this for every merge; run this by hand to check a risky PR or to reproduce a conflict.
// Creates a temporary detached worktree at the PR head, merges the current origin/main into it
// without committing, verifies the result, then removes the worktree. A docs-only diff skips builds
// and tests. Other changes use cargo and any plugin tests, CMake/CTest, or record no build target.
// On success the last line summarizes the result:
//   로컬 검증: head <sha> on main <sha> — cargo Release 빌드, 린트 통과, 시험 n/n 통과 (…)
// Usage: node pr-verify.mjs --pr <N> [--keep]
// For CMake trees the toolchain bin (default C:\msys64\ucrt64\bin when it exists) can be set with LITZSIM_TOOLCHAIN_BIN.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const REPO = 'litzio/litzsim';
const BASE = 'main';
const run = (command, args, options = {}) => execFileSync(command, args, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();

// Local verification and CI both use this list, including for deleted paths.
const buildInputs = new Set([
  'docs/design-rules.md', // Embedded in layout --help.
  'CHANGELOG.md', // xtask checks the current version's release notes.
]);

export function isDocsOnly(paths) {
  return paths.every(file => !buildInputs.has(file) && (file.startsWith('docs/') || file.endsWith('.md')));
}

export function ctestSummary(output) {
  const match = output.match(/(\d+)% tests passed, (\d+) tests? failed out of (\d+)/);
  if (!match) return null;
  const total = Number(match[3]);
  return { passed: total - Number(match[2]), total };
}

// Sums every "test result:" line (unit, integration and doc tests) of `cargo test`.
export function cargoSummary(output) {
  const results = [...output.matchAll(/test result: \w+\. (\d+) passed; (\d+) failed/g)];
  if (!results.length) return null;
  const passed = results.reduce((sum, match) => sum + Number(match[1]), 0);
  const failed = results.reduce((sum, match) => sum + Number(match[2]), 0);
  return { passed, total: passed + failed };
}

export function nodeTestSummary(output) {
  const count = name => Number(output.match(new RegExp(`^# ${name} (\\d+)$`, 'm'))?.[1]);
  const total = count('tests');
  const passed = count('pass');
  if (total > 0 && passed === total && count('fail') === 0 && count('cancelled') === 0 && count('skipped') === 0) {
    return { passed, total };
  }
  return null;
}

export function nodeTestFailures(output) {
  const failures = output.matchAll(/^([ \t]*)not ok \d+ - (.+)\r?\n\1  ---\r?\n([\s\S]*?)^\1  \.\.\.$/gm);
  return Array.from(failures, ([, indent, name, diagnostic]) => {
    const lines = diagnostic.split(/\r?\n/);
    const field = `${indent}  error: `;
    const error = lines.findIndex(line => line.startsWith(field));
    if (error === -1) return name;
    const value = lines[error].slice(field.length);
    const firstLine = value === '|-' || value === '|' ? lines[error + 1]?.trim() : value;
    return firstLine ? `${name}: ${firstLine}` : name;
  });
}

function step(label, command, args, options, failureDetails) {
  const started = Date.now();
  console.error(`== ${label}`);
  const result = spawnSync(command, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], ...options });
  const seconds = (Date.now() - started) / 1000;
  const output = `${result.stdout ?? ''}${result.stderr ?? ''}`;
  if (result.error || result.status !== 0) {
    console.error(output.split('\n').slice(-60).join('\n'));
    for (const detail of failureDetails?.(result.stdout ?? '') ?? []) {
      console.log(`FAIL ${detail}`);
    }
    throw new Error(`${label} failed${result.error ? `: ${result.error.message}` : ` (exit ${result.status})`}`);
  }
  console.error(`   ${seconds.toFixed(1)} s`);
  return { output, seconds };
}

export function verifyRust(dir, runStep = step) {
  const options = { cwd: dir, env: { ...process.env, CARGO_TARGET_DIR: path.join(dir, 'target') } };
  const compile = runStep('cargo build', 'cargo', ['build', '--release', '--workspace', '--all-targets'], options);
  runStep('lint', process.execPath, ['scripts/lint.mjs'], options);
  const test = runStep('cargo test', 'cargo', ['test', '--release', '--workspace'], options);
  return { compile, test };
}

async function main() {
  const argv = process.argv.slice(2);
  const i = argv.indexOf('--pr');
  const pr = Number(i >= 0 ? argv[i + 1] : NaN);
  const keep = argv.includes('--keep');
  if (!Number.isInteger(pr) || pr <= 0) throw new Error('Usage: pr-verify.mjs --pr <N> [--keep]');

  if (!/github\.com[/:]litzio\/litzsim(\.git)?$/.test(run('git', ['remote', 'get-url', 'origin']))) {
    throw new Error('This script only runs inside the litzio/litzsim repository');
  }
  const root = run('git', ['rev-parse', '--show-toplevel']);
  const view = JSON.parse(run('gh', ['pr', 'view', String(pr), '--repo', REPO, '--json', 'headRefOid,baseRefName,state']));
  if (view.baseRefName !== BASE) throw new Error(`PR base is ${view.baseRefName}, not ${BASE}`);
  if (view.state !== 'OPEN') console.error(`note: PR is ${view.state}; verifying anyway`);

  run('git', ['fetch', '-q', '--no-tags', 'origin', BASE, `refs/pull/${pr}/head`], { cwd: root });
  const head = view.headRefOid;
  const main = run('git', ['rev-parse', `refs/remotes/origin/${BASE}`], { cwd: root });
  run('git', ['cat-file', '-e', `${head}^{commit}`], { cwd: root });

  const bin = process.env.LITZSIM_TOOLCHAIN_BIN ?? (existsSync('C:\\msys64\\ucrt64\\bin') ? 'C:\\msys64\\ucrt64\\bin' : null);
  const env = { ...process.env, ...(bin ? { PATH: `${bin}${path.delimiter}${process.env.PATH}` } : {}) };

  const dir = mkdtempSync(path.join(tmpdir(), `litzsim-verify-${pr}-`));
  const build = path.join(dir, 'build');
  let added = false;
  try {
    run('git', ['worktree', 'add', '--detach', '-q', dir, head], { cwd: root });
    added = true;
    const ancestor = spawnSync('git', ['merge-base', '--is-ancestor', main, head], { cwd: root }).status === 0;
    if (!ancestor) {
      const merged = spawnSync('git', ['-c', 'user.name=pr-verify', '-c', 'user.email=pr-verify@invalid',
        'merge', '--no-commit', '--no-ff', '-q', main], { cwd: dir, encoding: 'utf8' });
      if (merged.status !== 0) {
        const conflicts = run('git', ['diff', '--name-only', '--diff-filter=U'], { cwd: dir });
        throw new Error(`merge of origin/${BASE} into PR head conflicts: ${conflicts.split('\n').join(', ') || merged.stderr.trim()}`);
      }
    }
    const merged = ancestor ? '' : ', main 병합 결과';
    const prefix = `로컬 검증: head ${head} on main ${main} —`;
    const mergedTree = ancestor ? head : run('git', ['write-tree'], { cwd: dir });
    // Disable rename detection so both the deleted and added paths are checked.
    const changedPaths = execFileSync('git', ['diff', '--name-only', '-z', '--no-renames',
      '--ignore-submodules=none', main, mergedTree, '--'], { cwd: dir, encoding: 'utf8' })
      .split('\0').filter(Boolean);
    if (isDocsOnly(changedPaths)) {
      console.log(`${prefix} 문서만 변경(${changedPaths.length}개), 빌드·시험 생략`);
      return;
    }
    if (existsSync(path.join(dir, 'Cargo.toml'))) {
      const { compile, test } = verifyRust(dir);
      const summary = cargoSummary(test.output);
      if (!summary || summary.passed !== summary.total || summary.total === 0) {
        console.error(test.output.split('\n').slice(-30).join('\n'));
        throw new Error('cargo test summary missing, no tests ran, or not all tests passed');
      }
      const pluginDir = path.join(dir, 'plugin');
      let pluginCount = '';
      let pluginTime = '';
      if (statSync(pluginDir, { throwIfNoEntry: false })?.isDirectory()) {
        const files = readdirSync(pluginDir, { withFileTypes: true })
          .filter(entry => entry.isFile() && entry.name.endsWith('.test.mjs'))
          .map(entry => path.join('plugin', entry.name))
          .sort();
        if (files.length) {
          const plugin = step('plugin tests', process.execPath, ['--test', '--test-reporter=tap', ...files],
            { cwd: dir }, nodeTestFailures);
          const result = nodeTestSummary(plugin.output);
          if (!result) {
            console.error(plugin.output.split('\n').slice(-30).join('\n'));
            throw new Error('Node test summary missing, no tests ran, or not all tests passed');
          }
          pluginCount = `, 플러그인 시험 ${result.passed}/${result.total} 통과`;
          pluginTime = `, 플러그인 ${plugin.seconds.toFixed(1)} s`;
        }
      }
      console.log(`${prefix} cargo Release 빌드, 린트 통과, 시험 ${summary.passed}/${summary.total} 통과${pluginCount} (빌드 ${(compile.seconds / 60).toFixed(1)}분, 시험 ${test.seconds.toFixed(1)} s${pluginTime}${merged})`);
    } else if (existsSync(path.join(dir, 'CMakeLists.txt'))) {
      const configure = step('configure', 'cmake', ['-S', dir, '-B', build, '-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Release'], { env });
      const compile = step('build', 'cmake', ['--build', build], { env });
      const test = step('ctest', 'ctest', ['--test-dir', build, '--output-on-failure'], { env });
      const summary = ctestSummary(test.output);
      if (!summary || summary.passed !== summary.total || summary.total === 0) {
        console.error(test.output.split('\n').slice(-30).join('\n'));
        throw new Error('CTest summary missing or not all tests passed');
      }
      const minutes = ((configure.seconds + compile.seconds) / 60).toFixed(1);
      console.log(`${prefix} Release 빌드, CTest ${summary.passed}/${summary.total} 통과 (빌드 ${minutes}분, 시험 ${test.seconds.toFixed(1)} s${merged})`);
    } else {
      // A docs-only tree (the start of the rebuild) has nothing to compile; say so instead of passing silently.
      console.log(`${prefix} 빌드 대상 없음 (Cargo.toml·CMakeLists.txt 없음${merged})`);
    }
  } finally {
    if (added && !keep) {
      spawnSync('git', ['worktree', 'remove', '--force', dir], { cwd: root });
      spawnSync('git', ['worktree', 'prune'], { cwd: root });
    } else if (keep) console.error(`kept ${dir}`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { await main(); } catch (error) { console.error(`FAILED: ${error.message}`); process.exitCode = 1; }
}
