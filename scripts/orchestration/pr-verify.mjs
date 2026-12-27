#!/usr/bin/env node
// Build and test on this PC what main would become if a LitzSim PR were merged now.
// The merge queue does this for every merge; run this by hand to check a risky PR or to reproduce a conflict.
// Creates a temporary detached worktree at the PR head, merges the current origin/main into it
// without committing, verifies the result, then removes the worktree. Documentation can require
// workspace tests, the plugin with its CLI, landing page checks, or no checks at all.
// On success the last line summarizes the result:
//   로컬 검증: head <sha> on main <sha> — cargo Release 빌드, 린트 통과, 시험 n/n 통과 (…)
// Usage: node pr-verify.mjs --pr <N> [--keep]
// For CMake trees the toolchain bin (default C:\msys64\ucrt64\bin when it exists) can be set with LITZSIM_TOOLCHAIN_BIN.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { PAGES, links, repositoryLink } from '../../tools/site/links.mjs';

const REPO = 'litzio/litzsim';
const BASE = 'main';
const run = (command, args, options = {}) => execFileSync(command, args, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();

const root = path.resolve(import.meta.dirname, '../..');
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const text = value => typeof value === 'string' && value.trim().length > 0;
const relativePath = file => text(file) && !/[\\:\0]/.test(file)
  && file.split('/').every(part => part && part === part.trim() && part !== '.' && part !== '..');

// git diff --name-only -z terminates every path, including the last one.
export function parseDiffPaths(output) {
  if (output === '') return [];
  if (typeof output !== 'string' || !output.endsWith('\0')) throw new Error('Incomplete git diff paths');
  const paths = output.slice(0, -1).split('\0');
  if (paths.includes('')) throw new Error('Empty path in git diff');
  return paths;
}

// A documentation-only diff skips full workspace verification. Links can still require checks.
export function isDocsOnly(paths, dir = root) {
  if (!Array.isArray(paths) || !paths.every(relativePath)) throw new Error('Invalid changed paths');
  const manifest = JSON.parse(readFileSync(path.join(dir, 'plugin/litzio-plugin.json'), 'utf8'));
  if (!Array.isArray(manifest?.skills) || !manifest.skills.length) {
    throw new Error('plugin/litzio-plugin.json: expected a nonempty skills array');
  }
  const workspaceInputs = new Set([
    'docs/design-rules.md', // layout --help
    'CHANGELOG.md', // xtask release notes
  ]);
  for (const skill of manifest.skills) {
    if (!record(skill) || !text(skill.id) || !relativePath(skill.directory)) {
      throw new Error('plugin/litzio-plugin.json: each skill needs an id and a relative directory');
    }
    workspaceInputs.add(`plugin/${skill.directory}/SKILL.md`);
  }
  return paths.every(file => !workspaceInputs.has(file) && (file.startsWith('docs/') || file.endsWith('.md')));
}

function guideInputs(dir) {
  const { PART_HELP } = createRequire(import.meta.url)(path.join(dir, 'plugin/part-help.js'));
  if (!record(PART_HELP)) throw new Error('Expected a PART_HELP map');
  const guides = new Set();
  for (const [part, help] of Object.entries(PART_HELP)) {
    if (!record(help) || !text(help.summary) || !record(help.pins)) throw new Error(`Invalid PART_HELP entry: ${part}`);
    // The guide is optional, but a present link must name a document and a heading.
    if (!Object.hasOwn(help, 'guide')) continue;
    const [file, anchor, extra] = typeof help.guide === 'string' ? help.guide.split('#') : [];
    if (!relativePath(file) || !file.endsWith('.md') || !text(anchor) || extra !== undefined) {
      throw new Error(`Invalid PART_HELP guide: ${part}`);
    }
    guides.add(file);
  }
  if (!guides.size) throw new Error('No guide links found in PART_HELP');
  return guides;
}

function landingInputs(dir) {
  if (!Array.isArray(PAGES) || !PAGES.length || !PAGES.every(relativePath)) throw new Error('Invalid landing page list');
  const inputs = new Set(['.github/workflows/ci.yml']);
  for (const page of PAGES) {
    const html = readFileSync(path.join(dir, 'site', page), 'utf8');
    if (!/<html\b/i.test(html) || !/<\/html>\s*$/i.test(html)) throw new Error(`Incomplete site/${page}`);
    let hasDocument = false;
    for (const href of links(html)) {
      const link = repositoryLink(href);
      if (!link) continue;
      if (!relativePath(link.file)) throw new Error(`Invalid repository link in site/${page}`);
      inputs.add(link.file);
      if (link.file.endsWith('.md')) hasDocument = true;
    }
    if (!hasDocument) throw new Error(`No repository document links found in site/${page}`);
  }
  return inputs;
}

// Resolve references in the tree being checked, not the checkout that launched pr-verify.
export function checksFor(paths, dir = root) {
  const workspace = !isDocsOnly(paths, dir);
  const guides = guideInputs(dir);
  const siteInputs = landingInputs(dir);
  return {
    workspace,
    plugin: workspace || paths.some(file => guides.has(file)),
    site: paths.some(file => siteInputs.has(file) || file.startsWith('site/') || file.startsWith('tools/site/')),
  };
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

export function verifyChanges(dir, changedPaths, runStep = step) {
  let checks;
  try {
    checks = checksFor(changedPaths, dir);
  } catch (error) {
    console.warn(`Cannot determine checks. Running all checks. ${error.message}`);
    checks = { workspace: true, plugin: true, site: true };
  }
  const { workspace, plugin, site } = checks;
  if (site) runStep('landing page', process.execPath, ['tools/site/check.mjs'], { cwd: dir });
  if (workspace) return existsSync(path.join(dir, 'Cargo.toml')) ? verifyRust(dir, runStep) : null;
  if (plugin) {
    runStep('cargo build', 'cargo', ['build', '--release', '-p', 'litzsim'],
      { cwd: dir, env: { ...process.env, CARGO_TARGET_DIR: path.join(dir, 'target') } });
    runStep('part help', process.execPath, ['--test', path.join('plugin', 'part-help.test.mjs')], { cwd: dir });
    return { summary: 'CLI 빌드, 부품 도움말 시험 통과' };
  }
  return { summary: site ? '랜딩 페이지 검사 통과, 빌드·시험 생략' : `문서만 변경(${changedPaths.length}개), 빌드·시험 생략` };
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
    const changedPaths = parseDiffPaths(execFileSync('git', ['diff', '--name-only', '-z', '--no-renames',
      '--ignore-submodules=none', main, mergedTree, '--'], { cwd: dir, encoding: 'utf8' }));
    const result = verifyChanges(dir, changedPaths);
    if (result?.summary) {
      console.log(`${prefix} ${result.summary}`);
      return;
    }
    if (result) {
      const { compile, test } = result;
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
