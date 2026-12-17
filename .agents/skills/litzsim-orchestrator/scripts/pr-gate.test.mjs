import assert from 'node:assert/strict';
import path from 'node:path';
import test from 'node:test';
import * as gate from './pr-gate.mjs';
import { cargoSummary, ctestSummary, isDocsOnly, nodeTestFailures, nodeTestSummary, verifyRust } from './pr-verify.mjs';

const head = 'a'.repeat(40);
const main = 'b'.repeat(40);

test('accepts exactly one canonical AI trailer pair in the final block', () => {
  assert.equal(gate.trailerProblem('제목\n\n본문\n\nAI-Agent: Codex\nAI-Model: openai/gpt-6.2-sol\n'), null);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Codex\n'), /AI-Model/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Codex\nAI-Model: GPT-6\n'), /canonical/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: codex\nAI-Model: codex/gpt-6.2-sol\n'), /canonical/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: A\nAI-Agent: B\nAI-Model: openai/x\n'), /exactly once/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Codex\n\n본문\n\nAI-Model: openai/x\n'), /AI-Agent/);
});

test('requires a written review decision on the first line', () => {
  assert.ok(gate.reviewDecision(`﻿독립 리뷰: APPROVE ${head}\n`));
  assert.ok(gate.reviewDecision('독립 리뷰: 생략 — 문서만 바뀜\n'));
  assert.ok(!gate.reviewDecision('작업자: x\n독립 리뷰: 생략 — 문서만 바뀜\n'));
});

test('reads only a fully passing local verification line', () => {
  const line = `로컬 검증: head ${head} on main ${main} — Release 빌드, CTest 9/9 통과 (빌드 3.0분, 시험 20.0 s)`;
  assert.deepEqual(gate.verificationRecord(`독립 리뷰: 생략 — x\n${line}\n`), { head, main });
  assert.equal(gate.verificationRecord(line.replace('9/9', '8/9')), null);
  assert.equal(gate.verificationRecord('로컬 검증: 통과'), null);
  const cargo = `로컬 검증: head ${head} on main ${main} — cargo Release 빌드, 린트 통과, 시험 42/42 통과 (빌드 1.0분, 시험 3.0 s)`;
  assert.deepEqual(gate.verificationRecord(cargo), { head, main });
  assert.equal(gate.verificationRecord(cargo.replace('린트 통과, ', '')), null);
  assert.equal(gate.verificationRecord(cargo.replace('린트 통과', '린트 실패')), null);
  assert.equal(gate.verificationRecord(cargo.replace('42/42', '41/42')), null);
  const plugin = cargo.replace('42/42 통과', '42/42 통과, 플러그인 시험 2/2 통과');
  assert.deepEqual(gate.verificationRecord(plugin), { head, main });
  assert.equal(gate.verificationRecord(plugin.replace('시험 2/2', '시험 1/2')), null);
  assert.equal(gate.verificationRecord(plugin.replace('시험 2/2', '시험 0/0')), null);
  assert.equal(gate.verificationRecord(plugin.replace('42/42', '41/42')), null);
  assert.deepEqual(gate.verificationRecord(`로컬 검증: head ${head} on main ${main} — 빌드 대상 없음 (Cargo.toml·CMakeLists.txt 없음)`), { head, main });
});

test('blocks pending or failing GitHub checks but allows none', () => {
  assert.deepEqual(gate.checkProblems([]), []);
  assert.equal(gate.checkProblems([{ name: 'build', conclusion: 'FAILURE' }]).length, 1);
  assert.equal(gate.checkProblems([{ name: 'build', status: 'IN_PROGRESS' }]).length, 1);
});

test('skips full verification for docs paths and Markdown anywhere', () => {
  assert.ok(isDocsOnly(['docs/images/waveform.png', 'docs/guide/editor.md']));
  assert.ok(isDocsOnly(['README.md', '.agents/skills/litzsim-orchestrator/SKILL.md']));
  assert.ok(isDocsOnly(['docs/images/waveform.png', 'README.md']));
  assert.ok(isDocsOnly([]));
});

test('requires full verification for mixed code and moves across the docs boundary', () => {
  for (const extension of ['rs', 'js', 'mjs', 'py', 'litzsim', 'yml']) {
    assert.equal(isDocsOnly(['docs/README.md', `changed.${extension}`]), false, extension);
  }
  assert.equal(isDocsOnly(['docs/images/waveform.png', 'assets/waveform.png']), false);
});

test('accepts a docs-only record only for the current head and main', () => {
  const line = `로컬 검증: head ${head} on main ${main} — 문서만 변경(2개), 빌드·시험 생략`;
  assert.deepEqual(gate.verificationRecord(line), { head, main });
  assert.equal(gate.verificationRecord(line.replace('2개', '개')), null);
  assert.deepEqual(gate.verificationProblems(line, head, main), []);
  assert.match(gate.verificationProblems(line, 'c'.repeat(40), main)[0], /PR head is c{10}/);
  assert.match(gate.verificationProblems(line, head, 'd'.repeat(40))[0], /origin\/main is d{10}/);
});

test('lint runs on the merged tree after build and a failure stops verification', () => {
  const commands = [];
  verifyRust('merged', (_, command, args, { cwd, env }) => {
    assert.equal(cwd, 'merged');
    assert.equal(env.CARGO_TARGET_DIR, path.join('merged', 'target'));
    commands.push([command, ...args]);
  });
  assert.deepEqual(commands, [
    ['cargo', 'build', '--release', '--workspace', '--all-targets'],
    [process.execPath, 'scripts/lint.mjs'],
    ['cargo', 'test', '--release', '--workspace'],
  ]);
  assert.throws(() => verifyRust('merged', label => {
    if (label === 'lint') throw new Error('lint failed');
    assert.equal(label, 'cargo build');
  }), /lint failed/);
});

test('sums every cargo test result line', () => {
  const output = 'test result: ok. 3 passed; 0 failed; 0 ignored\ntest result: ok. 2 passed; 0 failed; 0 ignored\n';
  assert.deepEqual(cargoSummary(output), { passed: 5, total: 5 });
  assert.deepEqual(cargoSummary('test result: FAILED. 4 passed; 1 failed; 0 ignored'), { passed: 4, total: 5 });
  assert.equal(cargoSummary('Compiling litzsim'), null);
});

test('requires a complete, nonempty and fully passing Node TAP summary', () => {
  const output = 'TAP version 13\r\n1..2\r\n# tests 2\r\n# pass 2\r\n# fail 0\r\n# cancelled 0\r\n# skipped 0\r\n';
  assert.deepEqual(nodeTestSummary(output), { passed: 2, total: 2 });
  assert.equal(nodeTestSummary(output.replace('# pass 2', '# pass 1')), null);
  assert.equal(nodeTestSummary(output.replaceAll(' 2\r\n', ' 0\r\n')), null);
  assert.equal(nodeTestSummary(output.replace('# skipped 0\r\n', '')), null);
  for (const count of ['fail', 'cancelled', 'skipped']) {
    assert.equal(nodeTestSummary(output.replace(`# ${count} 0`, `# ${count} 1`)), null);
  }
});

test('extracts Node TAP failure names and first error lines before the output tail', () => {
  const output = [
    'TAP version 13',
    'not ok 1 - circuit validation',
    '  ---',
    "  error: 'unexpected circuit version'",
    '  stack: |-',
    '    TestContext.<anonymous>',
    '  ...',
    '    not ok 1 - layout response',
    '      ---',
    '      error: |-',
    '        invalid layout',
    '        missing terminal',
    '      ...',
    ...Array.from({ length: 65 }, (_, i) => `ok ${i + 2} - passing test`),
    '# fail 2',
  ].join('\r\n');
  assert.deepEqual(nodeTestFailures(output), [
    "circuit validation: 'unexpected circuit version'",
    'layout response: invalid layout',
  ]);
  assert.deepEqual(nodeTestFailures(output.split('\r\n').slice(-60).join('\r\n')), []);
});

test('parses the CTest summary', () => {
  assert.deepEqual(ctestSummary('100% tests passed, 0 tests failed out of 9\n'), { passed: 9, total: 9 });
  assert.deepEqual(ctestSummary('89% tests passed, 1 tests failed out of 9\n'), { passed: 8, total: 9 });
  assert.equal(ctestSummary('No tests were found!!!'), null);
});

test('merges without the orchestrator only for explanatory documents with a passing required check', () => {
  const passed = [{ name: 'LitzSim Windows', conclusion: 'SUCCESS' }];
  const guide = ['docs/guide/runs.md', 'docs/spikes/2026-12-17-x.md', 'docs/README.md'];
  assert.deepEqual(gate.lowRiskProblems(guide, passed), []);
  for (const file of ['AGENTS.md', 'README.md', 'docs/purpose.md', 'docs/ui-rules.md', 'docs/guide/file-format.md',
    '.agents/skills/litzsim-orchestrator/SKILL.md', 'docs/reviews/run.mjs', 'docs/reviews/assets/x.png', 'docs/spikes/rc.litzsim', 'plugin/rules.js', '.github/workflows/ci.yml']) {
    assert.match(gate.lowRiskProblems([...guide, file], passed)[0], /not low risk/, file);
  }
  for (const checks of [[], [{ name: 'other', conclusion: 'SUCCESS' }], [{ name: 'LitzSim Windows', conclusion: 'SKIPPED' }]]) {
    assert.match(gate.lowRiskProblems(guide, checks)[0], /has not passed/);
  }
  assert.equal(gate.lowRiskProblems([], passed).length, 1);
});
