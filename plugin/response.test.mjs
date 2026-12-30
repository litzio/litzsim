import assert from "node:assert/strict";
import { test } from "node:test";
import { boostSweep, canceledSweep, digitalSteps, periodicSweep } from "../scripts/ui-fixtures/ac-response.mjs";
import {
  acceptSweep, comparable, conditionForm, conditionProblem, crossingText, curvePoints, margin, marginNote, marginText,
  measureSettings, recordRows, responseKinds, rippleAdvice, shortNumber, stages, stopNotice, troubles,
} from "./response.js";
import { blockGains, draftValues } from "./compensator.js";

const play = (replies, session = {}) => replies.reduce((state, sweep) => acceptSweep(state, { sweep }), session);

test("late, skipped and repeated status replies never bring back an earlier state", () => {
  const steps = digitalSteps();
  const [startup, high, , , first] = steps;
  const done = steps.at(-1);
  let session = play([startup, first]);
  assert.equal(session.trace, startup.event.trace, "the startup waveform outlives its own events");
  assert.equal(play([high], session), session);
  const stopping = play([{ ...first, state: "stopping" }], session);
  assert.equal(play([first], stopping).result.state, "stopping");
  session = play([done], stopping);
  assert.equal(session.result, done);
  assert.equal(play([first, { ...first, event: { ...first.event, seq: 99 } }], session), session);
  // A finished sweep read back from the disk may count its events from anywhere.
  assert.equal(play([{ ...canceledSweep(), event: null }], play([first])).result.done, true);
  assert.equal(play([{ ...done, sweepId: "older", startedAt: done.startedAt - 1 }], session), session);
  assert.deepEqual(acceptSweep(session, { sweep: null }), {});
});

test("a new sweep keeps the last curve to compare with and the values a load can be fixed at", () => {
  const stopped = periodicSweep();
  const next = (sweep, id, change) => ({ ...sweep, sweepId: id, startedAt: stopped.startedAt + Number(id), selection: stopped.selection,
    settings: { ...sweep.settings, ...change } });
  const fixed = value => ({ fixedLoad: { pin: "RLOAD.r", value } });
  const done = digitalSteps().at(-1);
  const five = play([stopped, next(done, "1", fixed(5))]);
  assert.equal(five.base, undefined, "a sweep that measured nothing is no curve");
  assert.deepEqual(five.loads, stopped.operating.loads);
  const both = play([next(digitalSteps()[0], "2", fixed(2.5))], five);
  assert.equal(both.base, five.result);
  assert.equal(comparable(both.base, both.result), five.result);
  assert.deepEqual(both.loads, stopped.operating.loads);
  assert.equal(play([next(digitalSteps()[0], "3", { fixedLoad: null })], both).loads, null);
  const custom = structuredClone(both.result);
  custom.selection.selected.output = "VC_V";
  assert.equal(comparable(both.base, custom), null);
  const elsewhere = structuredClone(both.result);
  elsewhere.selection.site.to = ["ERR.in2"];
  assert.equal(comparable(both.base, elsewhere), null);
});

test("only the core's own minimum is called confirmed", () => {
  const steps = digitalSteps();
  const waiting = margin(steps[2], "phase");
  assert.deepEqual([waiting.status, marginText(waiting, "°"), marginNote(waiting, steps[2])], ["waiting", "—", ""]);
  const early = margin(steps[4], "phase");
  assert.deepEqual([early.settled, marginText(early, "°"), marginNote(early, steps[4])], [false, "9.0°", "지금까지 최소"]);
  const done = steps.at(-1);
  const final = margin(done, "phase");
  assert.deepEqual([final.count, crossingText(final), marginNote(final, done)], [3, "10.3 kHz", "확정"]);
  assert.equal(marginText(margin(done, "gain"), " dB"), "4.0 dB");
  const canceled = canceledSweep();
  assert.equal(marginNote(margin(canceled, "phase"), canceled), "확인한 곳 중 최소");
  assert.deepEqual([marginText(margin(canceled, "gain"), " dB"), marginNote(margin(canceled, "gain"), canceled)], ["확인 못함", "확인 전 중지"]);
  const none = { ...done, crossings: [], summary: { ...done.summary, phaseMarginStatus: "none" } };
  assert.equal(crossingText(margin(none, "phase")), "교차 없음");
  const ranged = structuredClone(done);
  Object.assign(ranged.crossings[0], { status: "range", frequency_Hz: null, range_Hz: [600, 618] });
  Object.assign(ranged.summary, { phaseMarginStatus: "range", gainCrossover_Hz: null });
  assert.equal(crossingText(margin(ranged, "phase")), "600–618 Hz");
  assert.equal(margin(boostSweep(), "phase").status, "notApplicable");
});

test("phase is continuous only between neighbouring measured points", () => {
  const row = (frequency_Hz, phase_deg, more) => ({ frequency_Hz, phase_deg, gain_dB: 0, status: "completed", ...more });
  const failed = { frequency_Hz: 3, status: "failed", gain_dB: null, phase_deg: null, error: { code: "noResponse" } };
  assert.deepEqual(curvePoints({ rows: [row(1, -170), row(4, 175)], extra: [row(2, 170)] }).map(p => p.phase), [-170, -190, -185]);
  const points = curvePoints({ rows: [row(1, -170), failed, row(4, 170, { reasons: ["unsettled"] }), row(5, 160, { warnings: ["weakReference"] })] });
  assert.deepEqual(points.map(p => p.phase), [-170, null, 170, 160]);
  assert.deepEqual(troubles(points).map(t => [t.code, t.label, t.span]), [
    ["unsettled", "정착하지 않은 점 1개", "4 Hz"], ["failed", "재지 못한 점 1개", "3 Hz"], ["warning", "경고가 있는 점 1개", "5 Hz"]]);
});

test("the stages follow the last event without inventing progress", () => {
  const steps = digitalSteps();
  const now = sweep => stages(sweep).filter(s => s.state === "now").map(s => s.label);
  assert.deepEqual(now({ ...steps[0], event: null, operating: null }), ["기동"]);
  assert.deepEqual([0, 1, 2, 4].map(i => now(steps[i])[0]), ["고역", "저역까지 21점", "교차 확인", "교차 확인 1 / 4곳"]);
  assert.equal(stages(boostSweep()).length, 3, "no crossings to check without a loop");
});

test("measuring again repeats the place and only the conditions that were typed", () => {
  const stopped = periodicSweep();
  const blank = conditionForm({ result: stopped, snapshot: {} });
  assert.deepEqual(measureSettings(stopped, blank), { target: { blockId: "PI_V" } });
  const load = { fixedLoad: { pin: "RLOAD.r", value: 2.5 } };
  assert.deepEqual(measureSettings(stopped, { ...blank, points: "11" }, { load }), { target: { blockId: "PI_V" }, points: 11, ...load });
  assert.deepEqual(measureSettings(stopped, blank, { load: { periodic: "measure" } }), { target: { blockId: "PI_V" }, periodic: "measure" });
  const again = { ...stopped, target: null, settings: { ...stopped.settings, ...load } };
  assert.deepEqual(measureSettings(again, blank), { blockId: "TuneAc1", mode: "loop", input: "TuneAc1_out", output: "TuneAc1_in", ...load });
  const shown = { output: "VOUT_V", reference: "REF_out" };
  assert.deepEqual(measureSettings(stopped, blank, { shown }), { target: { blockId: "PI_V", ...shown } });
  assert.deepEqual(measureSettings(again, blank, { shown: { ...shown, loopGain: true } }), { blockId: "TuneAc1", mode: "loop", ...load });
  assert.deepEqual(measureSettings(again, blank, { shown }), { blockId: "TuneAc1", mode: "transfer", input: "REF_out", output: "VOUT_V", ...load });
  assert.equal(measureSettings(stopped, conditionForm({ result: stopped, snapshot: null })).to_Hz, 25000);
  assert.equal(conditionProblem({ ...blank, peak: "0" }), "peak");
  assert.equal(conditionProblem(blank), undefined);
});

test("a stop names its cause and offers only what the core found", () => {
  const stopped = periodicSweep();
  const notice = stopNotice(stopped, stopped.operating.loads);
  assert.equal(notice.title, "부하가 200 Hz로 변함");
  assert.match(notice.text, /5 Ω과 2\.5 Ω/);
  assert.equal(stopNotice(stopped, null).title, "운전점이 5 ms 주기로 변함");
  assert.equal(stopNotice({ ...stopped, reasons: ["limit", "periodic"] }, null).periodic, undefined);
  assert.equal(stopNotice({ ...stopped, state: "failed", error: { code: "peakRequired" } }, null).peak, true);
  assert.equal(stopNotice(digitalSteps().at(-1), null), null);
});

test("records name what changed since the measurement before of the same block", () => {
  const record = (id, gains, more) => ({ sweepId: String(id), startedAt: id * 60000, state: "completed", blockId: "PI_V", gains,
    settings: {}, summary: { phaseMarginStatus: "exact", phaseMargin_deg: 40 + id, gainCrossover_Hz: 1000 * id }, ...more });
  const rows = recordRows([
    record(1, { Kp: "0.2", Ki: "200" }), record(3, { Kp: "0.1", Ki: "200" }, { settings: { fixedLoad: { pin: "R.r", value: 5 } } }),
    record(2, { Kp: "0.1", Ki: "200" }), record(4, { Kp: "9", Ki: "9" }, { blockId: "PI_I", state: "blocked", summary: {} }),
    record(5, { Kp: "0.1", Ki: "200" }, { settings: { fixedLoad: { pin: "R.r", value: 5 } } }),
  ]);
  assert.deepEqual(rows.map(r => [r.sweepId, r.change, r.ending]), [["5", "같은 값", undefined], ["4", "처음", "멈춤"],
    ["3", "부하만", undefined], ["2", "Kp 0.2 → 0.1", undefined], ["1", "처음", undefined]]);
  assert.deepEqual([rows[0].margin.status, rows[0].margin.value, rows[0].margin.frequency], ["exact", 45, 5000]);
  assert.deepEqual(recordRows(["20261230-1"]), [], "a bare list of IDs has nothing to show");
});

test("the ripple is told only where the core could not correct the prediction for it", () => {
  const preview = { advisoryMessage: "표본 리플" }, draft = { values: {} };
  assert.equal(rippleAdvice({ rows: [{}] }, preview, { draft }), "표본 리플");
  assert.equal(rippleAdvice({ rows: [{ sampledFeedback: {} }] }, preview, { draft }), null);
  assert.equal(rippleAdvice({ rows: [{ sampledFeedback: {} }] }, preview, { draft: { ...draft, goal: {} } }), "표본 리플");
  assert.equal(rippleAdvice({ rows: [{}] }, {}, { draft }), null);
});

test("written gains are read from the block itself and planned ones become a draft", () => {
  const pi = (kp, ki) => ({ type: "pi", parameters: { kp, ki } });
  const document = { parts: { PI: pi("KP", 200), R: { type: "resistor", parameters: {} }, X1: { type: "subcircuit", definition: "Loop" } },
    subcircuits: { Loop: { parts: { PI: pi(0.1, 5) } } } };
  assert.deepEqual(blockGains(document, "PI"), { Kp: "KP", Ki: "200" });
  assert.deepEqual(blockGains(document, "X1/PI"), { Kp: "0.1", Ki: "5" });
  for (const id of ["R", "none", "X9/PI", "constructor"]) assert.equal(blockGains(document, id), null);
});

test("a place without a loop offers the free choice of signals once", () => {
  assert.deepEqual(responseKinds({ responses: [{ kind: "custom" }] }).map(k => k.kind), ["custom"]);
  assert.deepEqual(responseKinds(digitalSteps()[0].selection).map(k => k.kind), ["loopGain", "plant", "compensator", "custom"]);
});

test("only long numbers are shortened for reading", () => {
  assert.deepEqual(["0.10637733770593506", "98.80268837215915", "24000000", "0.0117775", "1/20", "2*Kp_of_inner_loop", "", "1."].map(shortNumber),
    ["0.1063773", "98.80269", "24000000", "0.0117775", "1/20", "2*Kp_of_inner_loop", "", "1."]);
});
