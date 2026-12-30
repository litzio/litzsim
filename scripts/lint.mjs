import { execFileSync, spawnSync } from 'node:child_process';
import { globSync, readFileSync } from 'node:fs';
import { isBuiltin } from 'node:module';

const core = 'crates/litzsim-core/src/';
const tests = 'crates/litzsim-core/tests/';
const baseline = 'scripts/lint-counts.json';
const read = file => readFileSync(file, 'utf8');
const hints = {
  indexing_slicing: 'circuit/mod.rs의 validate처럼 get과 Error::invalid로 입력을 확인하세요.',
  unwrap_used: 'circuit/mod.rs의 read처럼 map_err와 ?로 입력 오류를 반환하세요.',
  unused_must_use: 'circuit/file.rs의 save_bytes처럼 ?로 오류를 전달하세요.',
  let_underscore_must_use: 'circuit/file.rs의 save_bytes처럼 ?로 전달하거나 Err를 처리하세요.',
  lifecycle: '기존 이벤트 처리기나 rules.js의 watchCircuitRevision, recent-runs.js의 monitorRecentRuns를 재사용하세요.',
  node: 'Node 작업은 plugin/host.mjs에 두고 adapter.call을 사용하세요.',
  litzio: 'plugin/screen.jsx의 adapter를 거쳐 call, pickCircuit, openCircuit을 사용하세요.',
  dependency: 'circuit/facts.rs의 공통 조회를 쓰거나 호출자가 필요한 값을 넘기세요.',
  suite: tests + 'suite.rs에 #[path]와 mod 두 줄을 추가하세요. 목록에 없는 시험 파일은 실행되지 않습니다.',
};

const input = /^crates\/litzsim-core\/src\/circuit\/(file|mod|migration|library|subcircuit|connections|variables)\.rs$/;
const lints = ['clippy::indexing_slicing', 'clippy::unwrap_used', 'unused_must_use', 'clippy::let_underscore_must_use'];

export function clippy(output, report) {
  for (const line of output.trim().split('\n')) {
    const { message } = JSON.parse(line);
    const code = message?.code?.code;
    if (!lints.includes(code)) continue;
    const span = message.spans.find(s => s.is_primary);
    const file = span.file_name.replaceAll('\\', '/');
    const rule = code.replace('clippy::', '');
    if (['indexing_slicing', 'unwrap_used'].includes(rule) && !input.test(file)) continue;
    report(file, rule, span.line_start);
  }
}

const adapters = new Set(['screen.jsx', 'response-screen.jsx', 'bode-screen.jsx', 'step-screen.jsx', 'waveform-screen.jsx']);
const calls = new Set(['useEffect', 'useLayoutEffect', 'setTimeout', 'setInterval', 'requestAnimationFrame']);

// Only module specifiers and computed member names give strings meaning here.
// In templates, resume scanning code at each interpolation, including nested ones.
function* screenTokens(source) {
  const token = /\/\/[^\n]*|\/\*[\s\S]*?\*\/|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|[\w$]+|\?\.|=>|\S/g;
  const template = /(?:\\[\s\S]|(?!\$\{|[`\\])[\s\S])*(?:`|\$\{)/gy;
  const stack = [];
  let depth = 0;
  let previous;
  for (let m; (m = token.exec(source));) {
    const word = m[0];
    if (word.startsWith('//') || word.startsWith('/*')) continue;
    if (word === '/' && ['=', '(', ',', 'return', '=>', ':', '!'].includes(previous)) {
      const regex = /\/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n])+\/[a-z]*/y;
      regex.lastIndex = m.index;
      if (regex.test(source)) {
        token.lastIndex = regex.lastIndex;
        continue;
      }
    }
    previous = word;
    if (word === '`' || (word === '}' && stack.at(-1) === depth)) {
      if (word === '}') stack.pop();
      template.lastIndex = token.lastIndex;
      const part = template.exec(source);
      if (!part) throw new Error('닫히지 않은 템플릿 문자열');
      if (part[0].endsWith('{')) stack.push(depth);
      token.lastIndex = template.lastIndex;
      yield { word: word === '`' && part[0].endsWith('`') ? word + part[0] : '`', at: m.index };
      continue;
    }
    if (word === '{') depth++;
    if (word === '}') depth--;
    yield { word, at: m.index };
  }
}

export function screen(file, source, report) {
  const adapter = adapters.has(file.slice('plugin/'.length));
  const tokens = [...screenTokens(source)];
  const words = tokens.map(t => t.word);
  const aliases = new Map();
  for (const [i, word] of words.entries()) {
    if (calls.has(word) && words[i + 1] === 'as') aliases.set(words[i + 2], word);
  }
  for (const [i, token] of tokens.entries()) {
    const hit = rule => report(file, rule, source.slice(0, token.at).split('\n').length);
    const prev = words[i - 1];
    const quoted = /^['"`]./.test(token.word);
    const name = quoted ? token.word.slice(1, -1) : token.word;
    if (quoted && (['from', 'import'].includes(prev) || (prev === '(' && words[i - 2] === 'import'))) {
      if (isBuiltin(name) || name.startsWith('node:') || /(^|\/)host\.mjs$/.test(name)) hit('node');
      if (!adapter && /(^|[/@])litzio([/.-]|$)/i.test(name)) hit('litzio');
      continue;
    }
    const owner = words[i - 2];
    if (quoted && (prev !== '[' || words[i + 1] !== ']' || !/[\w$)\]]$/.test(owner ?? '')
        || ['return', 'yield', 'throw', 'await'].includes(owner))) continue;
    const next = i + (quoted ? 2 : 1);
    const call = words[next] === '(' || (words[next] === '?.' && words[next + 1] === '(');
    const target = aliases.get(name) ?? name;
    if (call && calls.has(target)) hit('lifecycle/' + target);
    if (['process', 'Buffer', '__dirname', '__filename', 'require', 'module', 'exports'].includes(name)) hit('node');
    if (adapter) continue;
    if (/^_*litzio_*$/i.test(name) || (call && ['invoke', 'pickPath', 'openScreen', 'setUnsaved'].includes(name)
        && !(owner === 'adapter' && (quoted || prev === '.' || prev === '?.')))) hit('litzio');
  }
}

// A test item can be followed by production code in the same file.
function production(source) {
  const tokens = source.match(/\/\/[^\n]*|\/\*[\s\S]*?\*\/|b?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\])'|\w+|::|\S/g)
    ?.filter(t => !t.startsWith('//') && !t.startsWith('/*')) ?? [];
  const result = [];
  if (tokens.slice(0, 8).join('') === '#![cfg(test)]') return result;
  for (let i = 0; i < tokens.length; i++) {
    if (tokens[i] !== '#' || !(tokens.slice(i, i + 7).join('') === '#[cfg(test)]'
        || tokens.slice(i, i + 4).join('') === '#[test]')) {
      result.push(tokens[i]);
      continue;
    }
    while (i < tokens.length && ![';', '{', ','].includes(tokens[i])) i++;
    if (tokens[i] === '{') {
      let depth = 1;
      while (depth && ++i < tokens.length) {
        if (tokens[i] === '{') depth++;
        if (tokens[i] === '}') depth--;
      }
    }
  }
  return result;
}

// Only reverse references have a budget. Splitting callers that consume circuit
// data or emit solver output to waves must not require new allowances.
const reverse = {
  circuit: ['layout', 'solver', 'waves'],
  layout: ['solver', 'waves'],
  waves: ['solver', 'layout'],
  solver: ['layout'],
};

export function dependencies(file, source, report) {
  const path = file.slice(core.length).replace(/\.rs$/, '').split('/');
  const from = path[0];
  if (!Object.hasOwn(reverse, from) || path.includes('tests')) return;
  const depth = path.length - Number(path.at(-1) === 'mod');
  const words = production(source);
  const record = to => {
    for (const target of reverse[from]) {
      if (to === '*' || to === target) report(file, 'dependency/' + target);
    }
  };
  for (let i = 0; i < words.length; i++) {
    if (words[i + 1] !== '::') continue;
    if (words[i] === 'super') {
      let levels = 1;
      while (words[i + 2] === 'super') { levels++; i += 2; }
      if (levels !== depth) continue;
    } else if (words[i] !== 'crate') continue;
    if (words[i + 2] !== '{') {
      record(words[i + 2]);
      continue;
    }
    // use crate::{solver, waves::{self, Channel}};
    let nesting = 1;
    for (let j = i + 3; nesting && j < words.length; j++) {
      if (nesting === 1 && ['{', ','].includes(words[j - 1])) record(words[j]);
      if (words[j] === '{') nesting++;
      if (words[j] === '}') nesting--;
    }
  }
}

// Cargo builds only suite.rs from this folder, so a file missing there would stop running unnoticed.
// On its own Cargo would find both tests/<name>.rs and tests/<name>/main.rs.
export function suiteFiles(cwd) {
  return globSync([tests + '*.rs', tests + '*/main.rs'], { cwd }).map(file => file.replaceAll('\\', '/'));
}

export function suite(files, source, report) {
  const listed = new Set(Array.from(source.matchAll(/^#\[path = "(.+)"\]\r?\nmod \w+;/gm), m => m[1]));
  for (const file of files) {
    const name = file.slice(tests.length);
    if (name !== 'suite.rs' && !listed.has(name)) report(file, 'suite');
  }
}

export function compare(expected, actual) {
  const errors = [];
  for (const file of new Set([...Object.keys(expected), ...Object.keys(actual)])) {
    for (const rule of new Set([...Object.keys(expected[file] ?? {}), ...Object.keys(actual[file] ?? {})])) {
      const count = expected[file]?.[rule] ?? 0;
      const lines = actual[file]?.[rule] ?? [];
      if (lines.length === count) continue;
      const location = lines.filter(Boolean).join(',');
      const advice = lines.length < count
        ? baseline + '에서 ' + rule + ' 값을 ' + lines.length + '으로 낮추세요(0이면 삭제).'
        : hints[rule.split('/')[0]];
      errors.push(file + (location ? ':' + location : '') + ' [' + rule + '] ' + count + ' → ' + lines.length + '  ' + advice);
    }
  }
  return errors;
}

export function collect() {
  const actual = {};
  function report(file, rule, line) {
    ((actual[file] ??= {})[rule] ??= []).push(line);
  }
  const output = execFileSync('cargo', ['clippy', '--release', '--workspace', '--lib', '--bins',
    '--no-deps', '--message-format=json', '--', '-A', 'clippy::all', ...lints.flatMap(l => ['-W', l])],
    { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024, stdio: ['ignore', 'pipe', 'inherit'] });
  clippy(output, report);
  for (const file of globSync('plugin/**/*.{js,jsx}', { exclude: ['**/*.{test,browser}.{js,jsx}', 'plugin/vendor/**'] })) {
    screen(file.replaceAll('\\', '/'), read(file), report);
  }
  for (const file of globSync(core + '**/*.rs')) dependencies(file.replaceAll('\\', '/'), read(file), report);
  suite(suiteFiles(), read(tests + 'suite.rs'), report);
  return actual;
}

if (import.meta.main) {
  if (spawnSync('cargo', ['clippy', '--version'], { stdio: ['ignore', 'ignore', 'inherit'] }).status !== 0) {
    console.error('Clippy를 실행할 수 없습니다. 먼저 `RUSTUP_TOOLCHAIN`이 `stable-x86_64-pc-windows-gnu`인지 확인하세요.\n' +
      '공유 PC에서는 설치하지 말고 관리자에게 알리세요.\n' +
      '개인 PC에서는 `rustup component add clippy`로 설치하세요.');
    process.exit(1);
  }
  const errors = compare(JSON.parse(read(baseline)), collect());
  for (const error of errors) console.error(error);
  if (errors.length) process.exitCode = 1;
  else console.log('Rust, 화면, 코어 의존 검사 통과');
}
