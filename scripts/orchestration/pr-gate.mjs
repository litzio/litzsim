#!/usr/bin/env node
// Check that a LitzSim PR may be merged into main; optionally record the note and merge it.
// In addition to CI, the note must carry a local verification line
// (from pr-verify.mjs) that names the current PR head and the current origin/main.
// Usage: node pr-gate.mjs --pr <N> [--merge --note-file <file> --ai-agent <agent> --ai-model <provider/model>]
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { hostname, userInfo } from 'node:os';
import { pathToFileURL } from 'node:url';

const REPO = 'litzio/litzsim';
const BASE = 'main';
const run = (command, args, options = {}) => execFileSync(command, args, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();
const gh = args => run('gh', args);
const git = (args, options) => run('git', args, options);

// The provider is the model's maker, not the agent tool ("codex/…" is a recurring slip).
export const MODEL_ID = /^(openai|anthropic|google)\/[a-z0-9][a-z0-9._/-]*$/;
// The agent tool's own spelling, so history stays searchable ("codex" is a recurring slip).
export const AGENTS = ['Codex', 'Claude Code', 'Antigravity'];

// Git owns trailer parsing; the source scan only catches duplicated or misplaced AI trailers.
export function trailerProblem(message, cwd = process.cwd()) {
  const normalized = message.replace(/\r\n/g, '\n');
  const parsed = git(['interpret-trailers', '--parse'], { cwd, input: normalized });
  const finalBlock = normalized.trimEnd().split(/\n[\t ]*\n/).at(-1).split('\n');
  for (const key of ['AI-Agent', 'AI-Model']) {
    const mentions = normalized.split('\n').filter(line => new RegExp(`^[\\t ]*${key}[\\t ]*:`, 'i').test(line));
    const entries = parsed.split('\n').filter(line => line.toLowerCase().startsWith(`${key.toLowerCase()}:`));
    if (mentions.length !== 1 || entries.length !== 1) return `${key} must occur exactly once in the final trailer block`;
    const value = entries[0].slice(key.length + 1).trim();
    if (!value || !finalBlock.includes(`${key}: ${value}`)) return `${key} must have a value in the final contiguous trailer block`;
    if (key === 'AI-Model' && !MODEL_ID.test(value)) return 'AI-Model must be a canonical <provider>/<model> id';
    if (key === 'AI-Agent' && !AGENTS.includes(value)) {
      const known = AGENTS.find(agent => agent.toLowerCase() === value.toLowerCase());
      return known ? `AI-Agent must be spelled "${known}"` : `AI-Agent must be one of ${AGENTS.join(', ')}`;
    }
  }
  return null;
}

// The record must state the review decision so that skipping a review is always a written judgment.
export function reviewDecision(note, head) {
  const start = note.trimStart();
  if (/^독립 리뷰: 생략 — \S/.test(start)) return true;
  const approval = start.match(/^독립 리뷰: APPROVE ([0-9a-f]{40})(?=\s|$)/);
  return approval !== null && approval[1] === head;
}

// Returns { head, main } from the "로컬 검증:" line written by pr-verify.mjs, or null.
export function verificationRecord(note) {
  const line = note.match(/^로컬 검증: head ([0-9a-f]{40}) on main ([0-9a-f]{40}) — (.*)$/m);
  if (!line) return null;
  if (line[3].startsWith('cargo ') && !line[3].startsWith('cargo Release 빌드, 린트 통과, ')) return null;
  if (!/^빌드 대상 없음/.test(line[3]) && !/^문서만 변경\(\d+개\), 빌드·시험 생략$/.test(line[3])) {
    const counts = [...line[3].matchAll(/(?:CTest|시험) (\d+)\/(\d+) 통과/g)];
    if (!counts.length || counts.some(([, passed, total]) => passed !== total || passed === '0')) return null;
  }
  return { head: line[1], main: line[2] };
}

export function verificationProblems(note, head, main) {
  const record = verificationRecord(note);
  if (!record) return ['note has no passing "로컬 검증:" line (run pr-verify.mjs)'];
  const problems = [];
  if (record.head !== head) problems.push(`local verification is for head ${record.head.slice(0, 10)}, PR head is ${head.slice(0, 10)} (run pr-verify.mjs again)`);
  if (record.main !== main) problems.push(`local verification is on main ${record.main.slice(0, 10)}, origin/main is ${main.slice(0, 10)} (run pr-verify.mjs again)`);
  return problems;
}

// Account and host names of this PC. The account must match by case: a public GitHub login may differ from it only by case.
const localNames = () => [
  { kind: 'account name', value: userInfo().username },
  { kind: 'PC name', value: hostname(), ignoreCase: true },
].filter(({ value }) => value);

// A name that the base tree already uses as a word (say "runner") cannot be told apart from a leak.
export const distinctNames = (names, tree, cwd) => names.filter(({ kind, value, ignoreCase }) => {
  const { status } = spawnSync('git', ['grep', '-qwF', ...(ignoreCase ? ['-i'] : []), '-e', value, tree], { cwd });
  if (status === 0) console.error(`note: this PC's ${kind} is an ordinary word in the repository, so it is not searched for`);
  return status !== 0;
});

// Added lines of a `git diff -U0`. Hunk counts keep an added "++ b/x" from looking like a file header.
export function addedLines(diff) {
  const added = [];
  let file, line, removals = 0, additions = 0;
  for (const text of diff.split('\n')) {
    const hunk = text.match(/^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
    if (removals && text.startsWith('-')) removals--;
    else if (additions && text.startsWith('+')) {
      added.push({ file, line: line++, text: text.slice(1) });
      additions--;
    } else if (text.startsWith('+++ ')) file = text.slice(4).trimEnd().replace(/^b\//, '');
    else if (hunk) [removals, line, additions] = [Number(hunk[1] ?? 1), Number(hunk[2]), Number(hunk[3] ?? 1)];
  }
  return added;
}

// A user profile or a drive's temporary folder; placeholders such as <name> or %USERNAME% pass.
const LOCAL_PATH = /(?:\b[a-z]:[\\/]+|(?<![\w.-])\/(?:mnt\/)?[a-z]\/)(?:users|(?:windows[\\/]+)?te?mp)[\\/]+[^\s\\/<>%$*.…]/i;
// Only a line that starts with the phrase counts, so a PR may still discuss it.
const ATTRIBUTION = /^[ \t]*co-authored-by[ \t]*:|(?:^[ \t>*_-]*|🤖[ \t]*)generated with\b/iu;

// Problems name the place, never the local value that was found there.
export function contentProblems({ title, body, commits, added, names }) {
  const patterns = [['local path', LOCAL_PATH], ...names.map(({ kind, value, ignoreCase }) =>
    // ASCII boundaries, so that an attached Korean particle does not hide the name.
    [kind, new RegExp(`(?<![A-Za-z0-9_])${RegExp.escape(value)}(?![A-Za-z0-9_])`, ignoreCase ? 'i' : '')])];
  const written = [['PR title', title], ['PR body', body],
    ...commits.map(({ sha, message }) => [`commit ${sha.slice(0, 10)} message`, message])]
    .flatMap(([where, text]) => text.split('\n').map((line, i) => ({ where: `${where} line ${i + 1}`, text: line })));
  const problems = written.filter(({ text }) => ATTRIBUTION.test(text))
    .map(({ where }) => `${where} has a "Co-Authored-By" or "Generated with" notice (delete it; the AI-Agent and AI-Model trailers record authorship)`);
  for (const { where, text } of [...written, ...added.map(({ file, line, text }) => ({ where: `${file}:${line}`, text }))]) {
    for (const [kind, pattern] of patterns) {
      if (pattern.test(text)) problems.push(`${where} exposes a ${kind} (use a repository-relative path or a placeholder; it is already public, so report to the parent agent before rewriting it)`);
    }
  }
  // A release PR gathers finished issues, so raising the workspace version replaces the link.
  const release = added.some(({ file, text }) => file === 'Cargo.toml' && /^version = "/.test(text));
  if (!release && !/\b(?:closes|refs):?[ \t]+#\d+/i.test(body)) {
    problems.push('PR body links no issue (add "Closes #N", or "Refs #N" if the issue stays open)');
  }
  return problems;
}

export function checkProblems(checks) {
  const state = check => check.conclusion || check.state || check.status || '';
  const pending = checks.filter(check => !state(check) || ['PENDING', 'QUEUED', 'IN_PROGRESS', 'EXPECTED'].includes(state(check)));
  const failed = checks.filter(check => !pending.includes(check) && !['SUCCESS', 'SKIPPED', 'NEUTRAL'].includes(state(check)));
  const problems = [];
  if (pending.length) problems.push(`checks pending: ${pending.map(check => check.name ?? check.context).join(', ')}`);
  if (failed.length) problems.push(`checks failed: ${failed.map(check => `${check.name ?? check.context}=${state(check)}`).join(', ')}`);
  const required = checks.filter(check => check.name === 'LitzSim Windows');
  if (required.length !== 1 || state(required[0]) !== 'SUCCESS') {
    problems.push('exactly one LitzSim Windows check must report SUCCESS for the current head');
  }
  return problems;
}

async function main() {
  const argv = process.argv.slice(2);
  const option = name => { const i = argv.indexOf(name); return i >= 0 ? argv[i + 1] : undefined; };
  const pr = Number(option('--pr'));
  const merge = argv.includes('--merge');
  const noteFile = option('--note-file');
  const aiAgent = option('--ai-agent');
  const aiModel = option('--ai-model');
  if (!Number.isInteger(pr) || pr <= 0) throw new Error('Usage: pr-gate.mjs --pr <N> [--merge --note-file <file> --ai-agent <agent> --ai-model <provider/model>]');
  if (merge && (!noteFile || !aiAgent || !aiModel)) throw new Error('--merge requires --note-file, --ai-agent and --ai-model');
  if (merge && !MODEL_ID.test(aiModel)) throw new Error('--ai-model must be a canonical <provider>/<model> id');
  if (merge && !AGENTS.includes(aiAgent)) throw new Error(`--ai-agent must be one of ${AGENTS.join(', ')}`);

  if (!/github\.com[/:]litzio\/litzsim(\.git)?$/.test(git(['remote', 'get-url', 'origin']))) {
    throw new Error('This script only runs inside the litzio/litzsim repository');
  }
  const root = git(['rev-parse', '--show-toplevel']);

  const view = JSON.parse(gh(['pr', 'view', String(pr), '--repo', REPO, '--json',
    'state,isDraft,title,body,headRefName,headRefOid,baseRefName,mergeable,statusCheckRollup']));
  const problems = [];
  if (view.state !== 'OPEN') problems.push(`PR is ${view.state}`);
  if (view.baseRefName !== BASE) problems.push(`base is ${view.baseRefName}, not ${BASE}`);
  if (view.isDraft) problems.push('PR is a draft (run `gh pr ready` first)');
  if (view.mergeable === 'CONFLICTING') problems.push(`PR conflicts with ${BASE}`);
  problems.push(...checkProblems(view.statusCheckRollup ?? []));

  const threads = JSON.parse(gh(['api', 'graphql', '-f',
    `query={repository(owner:"litzio",name:"litzsim"){pullRequest(number:${pr}){reviewThreads(first:100){nodes{isResolved}}}}}`]))
    .data.repository.pullRequest.reviewThreads.nodes;
  const unresolved = threads.filter(thread => !thread.isResolved).length;
  if (unresolved) problems.push(`${unresolved} unresolved review thread(s)`);

  if (view.state !== 'OPEN') {
    console.log(JSON.stringify({ pr, head: view.headRefOid, problems }, null, 2));
    process.exit(1);
  }

  git(['fetch', '-q', 'origin', BASE, view.headRefName], { cwd: root });
  const main = git(['rev-parse', `refs/remotes/origin/${BASE}`], { cwd: root });
  const fetched = git(['rev-parse', `refs/remotes/origin/${view.headRefName}`], { cwd: root });
  if (fetched !== view.headRefOid) problems.push(`remote branch ${fetched} differs from PR head ${view.headRefOid}`);
  else {
    const base = git(['merge-base', main, view.headRefOid], { cwd: root });
    const commits = git(['rev-list', `${base}..${view.headRefOid}`], { cwd: root }).split('\n').filter(Boolean)
      .map(sha => ({ sha, message: git(['show', '-s', '--format=%B', sha], { cwd: root }) }));
    for (const { sha, message } of commits) {
      const problem = trailerProblem(message, root);
      if (problem) problems.push(`trailer ${sha.slice(0, 10)}: ${problem}`);
    }
    const diff = git(['-c', 'core.quotePath=false', 'diff', '-U0', '--no-color', '--no-ext-diff', base, view.headRefOid],
      { cwd: root, maxBuffer: 2 ** 29 });
    problems.push(...contentProblems({ title: view.title, body: view.body, commits, added: addedLines(diff),
      names: distinctNames(localNames(), base, root) }));
  }

  if (noteFile) {
    const note = readFileSync(noteFile, 'utf8');
    if (!reviewDecision(note, view.headRefOid)) problems.push('note must start with "독립 리뷰: APPROVE <head>" (current 40-character PR head) or "독립 리뷰: 생략 — <사유>"');
    problems.push(...verificationProblems(note, view.headRefOid, main));
  } else if (merge) problems.push('missing note file');

  console.log(JSON.stringify({ pr, head: view.headRefOid, main, unresolved, problems }, null, 2));
  if (problems.length) process.exit(1);
  if (!merge) process.exit(0);

  gh(['pr', 'comment', String(pr), '--repo', REPO, '--body-file', noteFile]);
  gh(['pr', 'merge', String(pr), '--repo', REPO, '--merge', '--match-head-commit', view.headRefOid,
    '--body', `${view.title}\n\nAI-Agent: ${aiAgent}\nAI-Model: ${aiModel}`]);
  const after = JSON.parse(gh(['pr', 'view', String(pr), '--repo', REPO, '--json', 'state,mergeCommit']));
  console.log(JSON.stringify({ pr, state: after.state, mergeCommit: after.mergeCommit?.oid ?? null }));
  if (after.state !== 'MERGED') process.exit(1);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
