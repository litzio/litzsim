import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { clippy, compare, dependencies, screen, suite, suiteFiles } from './lint.mjs';

function rules(scan, file, source) {
  const result = [];
  scan(file, source, (_, rule) => result.push(rule));
  return result;
}

test('screen calls include interpolation, React aliases and optional calls, not text', () => {
  const source = [
    'import { useEffect as watch } from "react";',
    '// useEffect(); require("fs")',
    '/* window.litzio.invoke(); */ const s = "setTimeout()";',
    "const t = 'requestAnimationFrame()'; const p = /process/;",
    'const m = "`setInterval()`"; const n = ["Buffer"];',
    '`useEffect() ${`${React.useLayoutEffect()}`}`;',
    'watch /* run */ (); window?.setTimeout?.(f);',
    'setInterval(f); window["requestAnimationFrame"](f);',
  ].join('\n');
  assert.deepEqual(rules(screen, 'plugin/view.jsx', source),
    ['useLayoutEffect', 'useEffect', 'setTimeout', 'setInterval', 'requestAnimationFrame'].map(name => 'lifecycle/' + name));
});

test('only screen entries can call Host APIs directly, Node stays in host.mjs', () => {
  const source = 'invoke(); props.pickPath?.(); openScreen(); adapter.openScreen(); adapter.setUnsaved?.();';
  assert.deepEqual(rules(screen, 'plugin/view.jsx', source), ['litzio', 'litzio', 'litzio']);
  assert.deepEqual(rules(screen, 'plugin/response-screen.jsx', source), []);
  assert.deepEqual(rules(screen, 'plugin/other-screen.jsx', 'import "@litzio/sdk"; window.litzio;'), ['litzio', 'litzio']);
  for (const code of ['import fs from "fs";', 'import("node:path")', 'require("os")', 'process.env', 'Buffer.from(s)']) {
    assert.deepEqual(rules(screen, 'plugin/screen.jsx', code), ['node']);
  }
});

test('only reverse dependencies count when modules split or regroup imports', () => {
  const root = 'crates/litzsim-core/src/';
  const paths = 'use crate::{circuit, layout, solver, waves};';
  for (const [file, targets] of [
    ['circuit/mod.rs', ['layout', 'solver', 'waves']],
    ['layout/mod.rs', ['solver', 'waves']],
    ['waves.rs', ['layout', 'solver']],
    ['solver.rs', ['layout']],
  ]) {
    assert.deepEqual(rules(dependencies, root + file, paths), targets.map(to => 'dependency/' + to));
  }
  assert.deepEqual(rules(dependencies, root + 'solver/observe.rs',
    'use crate::waves::Channel; use crate::circuit::Document; fn f() { crate::waves::write() }'), []);
});

test('count reverse paths, including grouped imports and production code after tests', () => {
  const source = [
    'use crate::{solver, waves::{self, Channel}, circuit::Error};',
    '// crate::layout',
    'let s = r#"crate::layout and "crate::waves""#;',
    '#[cfg(test)] mod tests { fn f() { crate::layout::f() } }',
    '#[test] fn example() { crate::waves::f() }',
    'fn g() { crate::solver::f(); super::super::layout::g() }',
  ].join('\n');
  const root = 'crates/litzsim-core/src/circuit/';
  assert.deepEqual(rules(dependencies, root + 'part.rs', source),
    ['dependency/solver', 'dependency/waves', 'dependency/solver', 'dependency/layout']);
  assert.deepEqual(rules(dependencies, root + 'tests.rs', source), []);
  assert.deepEqual(rules(dependencies, root + 'other.rs', '#![cfg(test)]\n' + source), []);
});

test('an unavailable Clippy advises checking the toolchain and avoiding installation on shared PCs', () => {
  const result = spawnSync(process.execPath, ['scripts/lint.mjs'], {
    encoding: 'utf8', env: { ...process.env, PATH: '' },
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /`RUSTUP_TOOLCHAIN`이 `stable-x86_64-pc-windows-gnu`인지 확인/);
  assert.match(result.stderr, /공유 PC에서는 설치하지 말고 관리자에게 알리세요/);
  assert.match(result.stderr, /개인 PC에서는 `rustup component add clippy`로 설치하세요/);
});

test('Clippy filters unrelated diagnostics and normalizes Windows input paths', () => {
  const input = 'crates/litzsim-core/src/circuit/mod.rs';
  const diagnostic = (code, file_name = input) => JSON.stringify({ message: {
    code: { code }, spans: [{ is_primary: true, file_name, line_start: 42 }],
  } });
  const results = [];
  clippy([
    diagnostic('clippy::unwrap_used', input.replaceAll('/', '\\')),
    diagnostic('clippy::indexing_slicing'), diagnostic('clippy::indexing_slicing', 'xtask/src/main.rs'),
    diagnostic('clippy::let_underscore_must_use'), diagnostic('unused_must_use'), diagnostic('dead_code'),
  ].join('\n'), (...args) => results.push(args));
  assert.deepEqual(results, ['unwrap_used', 'indexing_slicing', 'let_underscore_must_use', 'unused_must_use']
    .map(rule => [input, rule, 42]));
});

test('counts cannot move to another file or leave room after a reduction', () => {
  const expected = { 'old.js': { 'lifecycle/useEffect': 2 } };
  const actual = { 'old.js': { 'lifecycle/useEffect': [1] }, 'new.js': { 'lifecycle/useEffect': [2] } };
  const [lower, higher] = compare(expected, actual);
  assert.match(lower, /old.js.*useEffect.*2 → 1.*lint-counts.json.*1으로/);
  assert.match(higher, /new.js:2.*useEffect.*0 → 1.*watchCircuitRevision/);
  assert.match(compare(expected, {})[0], /2 → 0.*삭제/);
  assert.deepEqual(compare({ 'old.js': { 'lifecycle/useEffect': 1 } }, { 'old.js': actual['old.js'] }), []);
});

test('a core test file or folder missing from suite.rs is reported, a commented entry does not count', t => {
  const folder = 'crates/litzsim-core/tests/';
  const root = mkdtempSync(join(tmpdir(), 'litzsim-lint-'));
  t.after(() => rmSync(root, { recursive: true }));
  for (const name of ['solver.rs', 'step.rs', 'suite.rs', 'listed/main.rs', 'regression/main.rs',
    'regression/helper.rs', 'example_observables/mod.rs']) {
    mkdirSync(dirname(join(root, folder, name)), { recursive: true });
    writeFileSync(join(root, folder, name), '');
  }
  const files = suiteFiles(root).sort();
  assert.deepEqual(files, ['listed/main.rs', 'regression/main.rs', 'solver.rs', 'step.rs', 'suite.rs'].map(name => folder + name));
  const source = '#[path = "solver.rs"]\r\nmod solver;\n#[path = "listed/main.rs"]\nmod listed;\n// #[path = "step.rs"]\n// mod step;\n';
  const actual = {};
  suite(files, source, (file, rule) => ((actual[file] ??= {})[rule] ??= []).push(undefined));
  assert.deepEqual(Object.keys(actual), [folder + 'regression/main.rs', folder + 'step.rs']);
  assert.match(compare({}, actual)[0], /regression\/main\.rs \[suite\] 0 → 1.*suite\.rs에/);
  assert.deepEqual(rules(suite, files.slice(2, 3), source), []);
});
