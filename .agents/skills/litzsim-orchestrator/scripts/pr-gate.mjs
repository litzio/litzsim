#!/usr/bin/env node
// Check that a LitzSim PR may be merged into main; optionally record the note and merge it.
// In addition to CI, the note must carry a local verification line
// (from pr-verify.mjs) that names the current PR head and the current origin/main.
// Usage: node pr-gate.mjs --pr <N> [--merge (--note-file <file> | --low-risk) --ai-agent <agent> --ai-model <provider/model>]
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const REPO = 'litzio/litzsim';
const BASE = 'main';
const REQUIRED_CHECK = 'LitzSim Windows';
const run = (command, args, options = {}) => execFileSync(command, args, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();
const gh = args => run('gh', args);
const git = (args, options) => run('git', args, options);

// The provider is the model's maker, not the agent tool ("codex/…" is a recurring slip).
export const MODEL_ID = /^(openai|anthropic|google)\/[a-z0-9][a-z0-9._/-]*$/;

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
  }
  return null;
}

// The record must state the review decision so that skipping a review is always a written judgment.
export const reviewDecision = note => /^독립 리뷰: (APPROVE [0-9a-f]{7,64}|생략 — \S)/.test(note.replace(/^﻿/, '').trimStart());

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

// Explanatory documents only. Rules, product decisions and the file format are read by every
// later agent, so a mistake there spreads. README is public copy, and captures need a look.
export const isLowRisk = file => file === 'docs/README.md'
  || (/^docs\/(guide|reviews|spikes)\//.test(file) && file !== 'docs/guide/file-format.md' && file.endsWith('.md'));

export function lowRiskProblems(files, checks) {
  const blocked = files.filter(file => !isLowRisk(file));
  const problems = [];
  if (!files.length) problems.push('no changed files');
  if (blocked.length) problems.push(`not low risk, needs the orchestrator: ${blocked.join(', ')}`);
  // No one verifies these locally, so the required check must have actually passed.
  if (!checks.some(check => check.name === REQUIRED_CHECK && check.conclusion === 'SUCCESS')) {
    problems.push(`${REQUIRED_CHECK} has not passed`);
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
  return problems;
}

async function main() {
  const argv = process.argv.slice(2);
  const option = name => { const i = argv.indexOf(name); return i >= 0 ? argv[i + 1] : undefined; };
  const pr = Number(option('--pr'));
  const merge = argv.includes('--merge');
  const noteFile = option('--note-file');
  const lowRisk = argv.includes('--low-risk');
  const aiAgent = option('--ai-agent');
  const aiModel = option('--ai-model');
  if (!Number.isInteger(pr) || pr <= 0) throw new Error('Usage: pr-gate.mjs --pr <N> [--merge (--note-file <file> | --low-risk) --ai-agent <agent> --ai-model <provider/model>]');
  if (noteFile && lowRisk) throw new Error('Use either --note-file or --low-risk');
  if (merge && (!(noteFile || lowRisk) || !aiAgent || !aiModel)) throw new Error('--merge requires --note-file or --low-risk, --ai-agent and --ai-model');
  if (merge && !MODEL_ID.test(aiModel)) throw new Error('--ai-model must be a canonical <provider>/<model> id');

  if (!/github\.com[/:]litzio\/litzsim(\.git)?$/.test(git(['remote', 'get-url', 'origin']))) {
    throw new Error('This script only runs inside the litzio/litzsim repository');
  }
  const root = git(['rev-parse', '--show-toplevel']);

  const view = JSON.parse(gh(['pr', 'view', String(pr), '--repo', REPO, '--json',
    'state,isDraft,title,headRefName,headRefOid,baseRefName,mergeable,statusCheckRollup']));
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
  let changed = [];
  if (fetched !== view.headRefOid) problems.push(`remote branch ${fetched} differs from PR head ${view.headRefOid}`);
  else {
    const base = git(['merge-base', main, view.headRefOid], { cwd: root });
    // Without rename detection a move out of a blocked path still lists that path.
    changed = git(['diff', '--name-only', '-z', '--no-renames', base, view.headRefOid], { cwd: root }).split('\0').filter(Boolean);
    const commits = git(['rev-list', `${base}..${view.headRefOid}`], { cwd: root }).split('\n').filter(Boolean);
    for (const sha of commits) {
      const problem = trailerProblem(git(['show', '-s', '--format=%B', sha], { cwd: root }), root);
      if (problem) problems.push(`trailer ${sha.slice(0, 10)}: ${problem}`);
    }
  }

  if (noteFile) {
    const note = readFileSync(noteFile, 'utf8');
    if (!reviewDecision(note)) problems.push('note must start with "독립 리뷰: APPROVE <head>" or "독립 리뷰: 생략 — <사유>"');
    problems.push(...verificationProblems(note, view.headRefOid, main));
  } else if (lowRisk) problems.push(...lowRiskProblems(changed, view.statusCheckRollup ?? []));

  console.log(JSON.stringify({ pr, head: view.headRefOid, main, unresolved, problems }, null, 2));
  if (problems.length) process.exit(1);
  if (!merge) process.exit(0);

  if (lowRisk) {
    gh(['pr', 'comment', String(pr), '--repo', REPO, '--body',
      `독립 리뷰: 생략 — 설명 문서만 변경\n자동 병합: head ${view.headRefOid}, 문서 ${changed.length}개, ${REQUIRED_CHECK} 통과`]);
  } else gh(['pr', 'comment', String(pr), '--repo', REPO, '--body-file', noteFile]);
  gh(['pr', 'merge', String(pr), '--repo', REPO, '--merge', '--match-head-commit', view.headRefOid,
    '--body', `${view.title}\n\nAI-Agent: ${aiAgent}\nAI-Model: ${aiModel}`]);
  const after = JSON.parse(gh(['pr', 'view', String(pr), '--repo', REPO, '--json', 'state,mergeCommit']));
  console.log(JSON.stringify({ pr, state: after.state, mergeCommit: after.mergeCommit?.oid ?? null }));
  if (after.state !== 'MERGED') process.exit(1);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
