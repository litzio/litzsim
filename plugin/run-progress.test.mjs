import assert from "node:assert/strict";
import { test } from "node:test";
import { observeRun, runAction, runDisplay, runPress } from "./run-progress.js";
import { progressAfterResult, readSignal, resultPublisher, runSignal } from "./rules.js";

const file = "test.litzsim";
const startedAt = 1000;
const initial = { runId: "first", state: "running" };
const sample = (time, state = "running") => ({ ...initial, state, startedAt, simulatedTime: time, stopTime: 2 });

test("starting a run preserves the execute label until the stop action is armed", () => {
  const run = observeRun(null, initial, 1020, startedAt);
  assert.equal(runDisplay(null, 1000).button, "실행");
  assert.equal(runDisplay(run, 1319).button, "실행");
  const reported = observeRun(run, sample(0), 1100);
  assert.equal(runDisplay(reported, 1320).button, "■ 중지 0%");
  assert.equal(runDisplay(reported, 1320, true).button, "중지하는 중");
  assert.equal(runDisplay(reported, 1320, true).announcement, "중지하는 중");
});

test("a run says its status is late only while it has gone three seconds without one", () => {
  const run = observeRun(null, sample(0.5), 2000);
  assert.equal(runDisplay(run, 4999).late, false);
  assert.equal(runDisplay(run, 5000).late, true);
  assert.equal(runDisplay(observeRun(run, sample(0.5), 5000), 5001).late, false);
  assert.equal(runDisplay(observeRun(run, sample(2, "completed"), 5000), 9000).late, false);
});

test("command, circuit switch and click burst gates prevent duplicate start or accidental stop", () => {
  const action = overrides => runAction({ run: null, now: 1000, lockedUntil: 0, ...overrides });
  assert.equal(action({}), "start");
  assert.equal(action({ pending: true }), null);
  assert.equal(action({ switching: true }), null);
  assert.equal(action({ run: initial, lockedUntil: 1300 }), null);
  assert.equal(action({ run: initial, now: 1301, repeat: true }), null);
  assert.equal(action({ run: initial, now: 1301 }), "stop");
  assert.equal(action({ run: { ...initial, state: "stopping" } }), null);
  assert.equal(action({ run: { ...initial, state: "completed" }, lockedUntil: 1300 }), null);
});

test("a press on the run button acts only if the button still does what it did when the press began", () => {
  const press = runPress();
  const key = (key, repeat = false) => ({ type: "keydown", key, repeat, prevented: false, preventDefault() { this.prevented = true; } });
  const pointer = { type: "pointerdown" };
  for (const down of [key(" "), key("Enter"), pointer]) {
    // The run ended, or another one took its place, before the release.
    for (const [began, now] of [["A", "start"], ["A", "B"], ["start", "A"]]) {
      press.begin(down, began);
      assert.equal(press.accepts(now), false, `${down.key ?? down.type} ${began} -> ${now}`);
    }
    for (const same of ["A", "start"]) {
      press.begin(down, same);
      assert.equal(press.accepts(same), true);
    }
  }
  assert.equal(press.accepts("start"), true, "a click without a press, as from assistive technology");
  press.begin(pointer, "A");
  press.accepts("start");
  assert.equal(press.accepts("start"), true, "a refused press is over");

  // A held key repeats. Space keeps the action of its first press, Enter does not click again.
  press.begin(key(" "), "A");
  press.begin(key(" ", true), "start");
  assert.equal(press.accepts("start"), false);
  press.begin(pointer, "A");
  press.begin(key("Tab"), "start");
  assert.equal(press.accepts("A"), true, "other keys do not press");
  const held = key("Enter", true);
  press.begin(held, "start");
  assert.equal(held.prevented, true);
});

test("short completion and other terminal outcomes keep the first observed duration", () => {
  const run = observeRun(null, initial, 1020, startedAt);
  for (const [state, label] of [["completed", "완료"], ["failed", "실행 실패"], ["canceled", "중지됨"]]) {
    const ended = observeRun(run, sample(0.1, state), 1080);
    assert.equal(runDisplay(ended, 1080).terminal, label);
    assert.equal(runDisplay(ended, 1080).finish, `${label} · 80 ms`);
    assert.equal(runDisplay(ended, 1080).visible, false);
    assert.equal(observeRun(ended, sample(0.05), 1200), ended);
  }
  const stopping = observeRun(run, sample(0.4, "stopping"), 1600);
  assert.equal(observeRun(stopping, sample(0.3), 1700), stopping);
  assert.equal(observeRun(run, { ...sample(0.3, "canceled"), runId: "other" }, 1700), run);
});

test("remaining time needs a stable second of progress and updates at most once per second", () => {
  let run = observeRun(null, initial, 1000);
  for (const [ms, time] of [[1100, 0.1], [1350, 0.2], [1600, 0.3], [1850, 0.4]]) {
    run = observeRun(run, sample(time), ms);
  }
  assert.equal(runDisplay(run, 1850).remaining, null);
  run = observeRun(run, sample(0.5), 2100);
  const before = runDisplay(run, 2100).remaining;
  assert.equal(before, 4);
  run = observeRun(run, sample(0.51), 2350);
  assert.equal(runDisplay(run, 2350).remaining, before);
  assert.equal(runDisplay(run, 2350, true).remaining, null);
  run = observeRun(run, sample(0.51), 3100);
  assert.equal(runDisplay(run, 3100).remaining, null);
});

test("waveform timing travels with the run and survives its matching result announcement", async () => {
  const messages = [];
  const publisher = resultPublisher({
    channel: { post: signal => messages.push(readSignal(signal)) },
    storage: { set: async () => {} },
  });
  const running = observeRun(null, sample(0.56), 1500);
  assert.equal(runDisplay(readSignal(runSignal(file, running)), 1900).wave, "실행 중 28%");
  const completed = observeRun(running, sample(2, "completed"), 2400);
  await publisher.report(file, completed);
  const [progress, result] = messages;
  assert.equal(progress.state, "completed");
  assert.equal(result.type, "result");
  assert.equal(runDisplay(progressAfterResult(progress, result), 2500).finish, "완료 · 1.4초");
});
