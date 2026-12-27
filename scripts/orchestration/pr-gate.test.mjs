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
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Codex\nAI-Model: codex/gpt-6.2-sol\n'), /canonical/);
  for (const agent of gate.AGENTS) assert.equal(gate.trailerProblem(`제목\n\nAI-Agent: ${agent}\nAI-Model: openai/x\n`), null);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: codex\nAI-Model: openai/x\n'), /spelled "Codex"/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: claude code\nAI-Model: anthropic/x\n'), /spelled "Claude Code"/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Cursor\nAI-Model: openai/x\n'), /one of Codex, Claude Code, Antigravity/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: A\nAI-Agent: B\nAI-Model: openai/x\n'), /exactly once/);
  assert.match(gate.trailerProblem('제목\n\nAI-Agent: Codex\n\n본문\n\nAI-Model: openai/x\n'), /AI-Agent/);
});

// Local paths are joined here so that this file does not itself trip the gate.
const profile = ['C:', 'Users', 'gildong', 'x.log'].join('\\');
const names = [{ kind: 'account name', value: 'gilDong' }, { kind: 'PC name', value: 'DESKTOP-7Q', ignoreCase: true }];
const content = changes => gate.contentProblems({
  title: '제목', body: '본문\n\nCloses #1', commits: [{ sha: head, message: '제목\n\n본문' }], added: [], names, ...changes,
});

test('rejects attribution notices in the PR body and commit messages', () => {
  assert.deepEqual(content({}), []);
  for (const notice of ['Co-Authored-By: A <a@example.com>', '🤖 Generated with [Claude Code](https://claude.com/claude-code)', '본문 끝. 🤖 Generated with Codex']) {
    assert.match(content({ body: `Closes #1\n\n${notice}` })[0], /^PR body line 3 .*delete it/);
    assert.match(content({ commits: [{ sha: head, message: `제목\n\n${notice}` }] })[0], /^commit a{10} message line 3 .*delete it/);
  }
  assert.deepEqual(content({ body: 'Closes #1\n`Co-Authored-By`와 "Generated with" 문구를 검사한다.' }), []);
});

test('rejects local paths and names without repeating them', () => {
  const leaks = [profile, profile.replaceAll('\\', '\\\\'), profile.replaceAll('\\', '/'), ['', 'c', 'Users', 'gildong'].join('/'),
    ['D:', 'Temp', 'x.log'].join('\\'), 'gilDong의 PC', 'desktop-7q에서 실행'];
  for (const text of leaks) {
    const problems = [
      ...content({ title: text }), ...content({ body: `Closes #1\n${text}` }),
      ...content({ commits: [{ sha: head, message: text }] }), ...content({ added: [{ file: 'a.md', line: 7, text }] }),
    ];
    assert.deepEqual(problems.map(problem => problem.split(' exposes')[0]),
      ['PR title line 1', 'PR body line 2', `commit ${'a'.repeat(10)} message line 1`, 'a.md:7'], text);
    assert.ok(problems.every(problem => /placeholder/.test(problem) && !/gildong|desktop-7q|x\.log/i.test(problem)), text);
  }
  const allowed = [profile.replace('gildong', '<name>'), profile.replace('gildong', '%USERNAME%'), 'https://api.github.com/users/gildong',
    '@GilDong', 'gilDongs', 'tmp/x.log', '%TEMP%\\x.log'];
  for (const text of allowed) assert.deepEqual(content({ title: text }), [], text);
});

test('does not search for a name that is an ordinary word in the repository', t => {
  t.mock.method(console, 'error', () => {});
  const missing = { kind: 'PC name', value: ['no', 'such', 'word', 'here'].join('') };
  assert.deepEqual(gate.distinctNames([{ kind: 'account name', value: 'description' }, missing], 'HEAD'), [missing]);
});

test('requires an issue link unless the PR raises the workspace version', () => {
  assert.match(content({ body: '본문 #1' })[0], /add "Closes #N", or "Refs #N"/);
  assert.deepEqual(content({ body: 'Refs #12' }), []);
  const bump = { file: 'Cargo.toml', line: 6, text: 'version = "0.13.0"' };
  assert.deepEqual(content({ body: '버전을 올린다', added: [bump] }), []);
  for (const other of [{ ...bump, file: 'xtask/Cargo.toml' }, { ...bump, text: 'serde = { version = "1" }' }]) {
    assert.equal(content({ body: '본문', added: [other] }).length, 1);
  }
});

test('reads added lines with their file and line number from a zero-context diff', () => {
  const diff = ['diff --git a/문서.md b/문서.md', '--- a/문서.md', '+++ b/문서.md', '@@ -2 +2,2 @@ 제목', '--- 옛 줄', '+새 줄', '+++ b/가짜.md',
    '@@ -9,2 +10,0 @@', '-지운 줄', '-지운 줄', 'diff --git a/new b/new', '--- /dev/null', '+++ b/new', '@@ -0,0 +1 @@', '+끝', '\\ No newline at end of file'];
  assert.deepEqual(gate.addedLines(diff.join('\n')), [
    { file: '문서.md', line: 2, text: '새 줄' }, { file: '문서.md', line: 3, text: '++ b/가짜.md' }, { file: 'new', line: 1, text: '끝' },
  ]);
});

test('requires a written review decision on the first line', () => {
  assert.ok(gate.reviewDecision(`﻿독립 리뷰: APPROVE ${head}\n`, head));
  assert.ok(gate.reviewDecision('독립 리뷰: 생략 — 문서만 바뀜\n', head));
  assert.ok(!gate.reviewDecision('작업자: x\n독립 리뷰: 생략 — 문서만 바뀜\n', head));
  assert.ok(!gate.reviewDecision('독립 리뷰: 생략 — ', head));
});

test('rejects approval of a different head', () => {
  assert.ok(!gate.reviewDecision(`독립 리뷰: APPROVE ${main}`, head));
});

test('rejects abbreviated and overlong approval SHAs', () => {
  for (const sha of [head.slice(0, 7), head.slice(0, 39), head + 'a']) {
    assert.ok(!gate.reviewDecision(`독립 리뷰: APPROVE ${sha}`, head), sha);
  }
});

const windows = { name: 'LitzSim Windows', conclusion: 'SUCCESS' };

test('requires exactly one LitzSim Windows check', () => {
  assert.deepEqual(gate.checkProblems([windows]), []);
  for (const checks of [[], [{ name: 'build', conclusion: 'SUCCESS' }], [windows, windows]]) {
    assert.match(gate.checkProblems(checks)[0], /LitzSim Windows/);
  }
});

test('requires success even when the Windows check is skipped or neutral', () => {
  for (const result of [{ status: 'IN_PROGRESS' }, { state: 'PENDING' }, { conclusion: 'FAILURE' },
    { conclusion: 'CANCELLED' }, { conclusion: 'SKIPPED' }, { conclusion: 'NEUTRAL' }]) {
    assert.match(gate.checkProblems([{ name: windows.name, ...result }])[0], /LitzSim Windows/);
  }
});

test('blocks pending or failing GitHub checks alongside Windows success', () => {
  assert.equal(gate.checkProblems([windows, { name: 'build', conclusion: 'FAILURE' }]).length, 1);
  assert.equal(gate.checkProblems([windows, { name: 'build', status: 'IN_PROGRESS' }]).length, 1);
});

function threadPage(nodes, hasNextPage, endCursor) {
  const reviewThreads = { nodes, pageInfo: { hasNextPage, endCursor } };
  return { data: { repository: { pullRequest: { reviewThreads } } } };
}

const resolved = { isResolved: true };
const firstPage = threadPage(Array(100).fill(resolved), true, 'next+/=');

function reviewStatus(...pages) {
  const cursors = [];
  const queries = [];
  const result = gate.reviewThreadStatus(1, args => {
    cursors.push(args.find(arg => arg.startsWith('after=')));
    queries.push(args.find(arg => arg.startsWith('query=')));
    const page = pages.shift();
    if (page instanceof Error) throw page;
    return JSON.stringify(page);
  });
  // The gate catches request errors, so assert outside the stub.
  for (const query of queries) {
    assert.match(query, /\bquery\s*\([^)]*\$after\s*:\s*String\b/);
    assert.match(query, /\breviewThreads\s*\([^)]*\bafter\s*:\s*\$after\b/);
  }
  return { ...result, cursors };
}

test('blocks the PR when only review thread 101 is unresolved', () => {
  const result = reviewStatus(firstPage, threadPage([{ isResolved: false }], false, 'last'));
  assert.equal(result.unresolved, 1);
  assert.deepEqual(result.problems, ['1 unresolved review thread(s)']);
  assert.deepEqual(result.cursors, [undefined, 'after=next+/=']);
});

test('counts unresolved review threads across all pages', () => {
  const open = { isResolved: false };
  const result = reviewStatus(threadPage([open, resolved], true, 'next'), threadPage([open, open], false, 'last'));
  assert.equal(result.unresolved, 3);
  assert.deepEqual(result.problems, ['3 unresolved review thread(s)']);
});

test('passes after the last resolved review page or an empty review list', () => {
  const result = reviewStatus(firstPage, threadPage([resolved], true, 'more'), threadPage([resolved], false, 'last'));
  assert.deepEqual(result, { unresolved: 0, problems: [], cursors: [undefined, 'after=next+/=', 'after=more'] });
  assert.deepEqual(reviewStatus(threadPage([], false, null)), { unresolved: 0, problems: [], cursors: [undefined] });
});

test('stops without a count when a middle review page fails', () => {
  const result = reviewStatus(firstPage, new Error('request failed'), threadPage([resolved], false, 'last'));
  assert.deepEqual(result.cursors, [undefined, 'after=next+/=']);
  assert.equal(result.unresolved, null);
  assert.match(result.problems[0], /review thread/);
});

test('rejects incomplete review responses and cursors that cannot advance', () => {
  for (const page of [
    {}, { ...threadPage([resolved], false, 'last'), errors: [{ message: 'partial data' }] },
    threadPage(null, false, null), threadPage([resolved], false, undefined),
    threadPage([null], false, 'last'), threadPage([{ isResolved: 'false' }], false, 'last'),
    threadPage([resolved], null, 'last'), threadPage([resolved], true, null), firstPage,
  ]) {
    const result = reviewStatus(firstPage, page);
    assert.deepEqual(result.cursors, [undefined, 'after=next+/=']);
    assert.equal(result.unresolved, null);
    assert.match(result.problems[0], /review thread/);
  }
});

test('skips full verification for docs paths and Markdown anywhere', () => {
  assert.ok(isDocsOnly(['docs/images/waveform.png', 'docs/guide/editor.md']));
  assert.ok(isDocsOnly(['README.md', 'site/README.md']));
  assert.ok(isDocsOnly(['docs/images/waveform.png', 'README.md']));
  assert.ok(isDocsOnly([]));
});

test('requires full verification for mixed code and moves across the docs boundary', () => {
  for (const extension of ['rs', 'js', 'mjs', 'py', 'litzsim', 'yml']) {
    assert.equal(isDocsOnly(['docs/README.md', `changed.${extension}`]), false, extension);
  }
  assert.equal(isDocsOnly(['docs/images/waveform.png', 'assets/waveform.png']), false);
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
