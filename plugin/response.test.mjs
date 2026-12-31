import assert from "node:assert/strict";
import { test } from "node:test";
import { boostSweep, canceledSweep, digitalSteps, periodicSweep } from "../scripts/ui-fixtures/ac-response.mjs";
import {
  absoluteGain, gainFactor, gainTicks, gainUnit,
  acceptSweep, circuitConditions, conditionKey, conditionLabel, comparable, conditionForm, conditionProblem, crossingText, curvePoints, decreaseText, gainText, limitText, margin, marginNote, marginText,
  measureSettings, otherPair, predictedMargin, recordRows, responseKinds, rippleAdvice, shortNumber, stages, stopNotice, troubles, tunable, uncheckedText, wholeCurve,
} from "./response.js";
import { acDrawing, markerCamera, wireRoute } from "./ac-drawing.js";
import { blockGains, draftValues } from "./compensator.js";

test("Bode magnitudes follow the selected signals and margins use unsigned distance", () => {
  const unit = (a, b) => gainUnit({ selected: { kind: "custom", output: "out", reference: "in" },
    signals: { out: { unit: a }, in: { unit: b } } });
  assert.deepEqual([unit("V", "A"), unit("V", "V"), unit("V", "1"), unit("1", "V"), unit("V"), gainUnit()],
    ["V/A", "", "V", "1/V", "", ""]);
  assert.deepEqual([-120, -1.57, 0, 120].map(db => absoluteGain(db)), ["10⁻⁶", "0.835", "1", "10⁶"]);
  assert.equal(gainFactor(-4.6), "×1.7");
  assert.equal(gainFactor(4.6), "×1.7");
});

test("Bode ticks keep their spacing in dB and label even a sliver between decades", () => {
  const labels = room => gainTicks(0, 20, room).map(t => t.name);
  assert.deepEqual(labels(8), ["1", "2", "3", "5", "7", "10"]);
  assert.deepEqual(labels(4), ["1", "2", "5", "10"]);
  assert.deepEqual(labels(2), ["1", "10"]);
  assert.deepEqual(gainTicks(0, .01, 8).map(t => t.name), ["1", "1.0002", "1.0004", "1.0006", "1.0008", "1.001"]);
  for (const [low, high] of [[-180, -121], [110, 190], [-400, 400], [1, 19], [1, 1.00000001], [100, 100.00000000000001]]) {
    for (const room of [2, 8]) {
      const marks = gainTicks(low, high, room);
      assert.ok(marks.length);
      assert.equal(new Set(marks.map(t => t.name)).size, marks.length);
      marks.forEach(({ level, name }, i) => {
        assert.ok(level >= low && level <= high);
        assert.doesNotMatch(name, /NaN|Infinity/);
        if (i) assert.ok(level - marks[i - 1].level >= (high - low) * .7 / room);
      });
    }
  }
});

/** The recorded digital buck at each event: startup, high band, whole curve, first confirmed margin, end. */
function recorded() {
  const steps = digitalSteps();
  return { startup: steps[0], high: steps[1], curve: steps[2], first: steps.find(s => s.event.confirmed === 1), done: steps.at(-1) };
}
const play = (replies, session = {}) => replies.reduce((state, sweep) => acceptSweep(state, { sweep }), session);

test("late, skipped and repeated status replies never bring back an earlier state", () => {
  const { startup, high, first, done } = recorded();
  let session = play([startup, first]);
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
  const next = (sweep, id, change, operating = sweep.operating) => ({ ...sweep, operating, sweepId: id, startedAt: stopped.startedAt + Number(id), selection: stopped.selection,
    settings: { ...sweep.settings, ...change } });
  const fixed = value => ({ fixedLoad: { pin: "RLOAD.r", value } });
  const done = digitalSteps().at(-1);
  const five = play([stopped, next(done, "1", fixed(5))]);
  assert.equal(five.base, undefined, "a sweep that measured nothing is no curve");
  assert.deepEqual(five.loads, stopped.operating.loads);
  // Holding the load does not make it measurable as it is.
  const slow = { ...stopped, operating: { ...stopped.operating, periodicAvailable: false } };
  assert.equal(play([slow, next(done, "1", fixed(5))]).asIs, false);
  assert.equal(play([slow, next(recorded().startup, "1", { fixedLoad: null }, null)]).asIs, undefined, "another request asks the core again");
  const both = play([next(recorded().startup, "2", fixed(2.5), null)], five);
  assert.equal(both.base, five.result);
  assert.equal(comparable(both.base, both.result), five.result);
  assert.deepEqual(both.loads, stopped.operating.loads);
  const other = next(recorded().startup, "3", { fixedLoad: null }, null);
  assert.equal(play([other], both).loads, null, "a circuit without the pin has nothing to fix until the core says so");
  assert.deepEqual(play([other, { ...other, operating: { loads: [] }, event: { ...other.event, seq: 99 } }], both).loads, []);
  const custom = structuredClone(both.result);
  custom.selection.selected.output = "VC_V";
  assert.equal(comparable(both.base, custom), null);
  const elsewhere = structuredClone(both.result);
  elsewhere.selection.site.to = ["ERR.in2"];
  assert.equal(comparable(both.base, elsewhere), null);
});

test("only the core's own minimum is called confirmed", () => {
  const { high, curve, first, done } = recorded();
  const phase = sweep => { const m = margin(sweep, "phase"); return [m.status, m.settled, marginText(m, "°"), marginNote(m, sweep)]; };
  assert.deepEqual(phase(high), ["waiting", false, "—", ""]);
  assert.deepEqual(phase(curve), ["estimated", false, "9.5°", "확인 중"]);
  assert.deepEqual(phase(first), ["confirmed", false, "9.0°", "지금까지 최소"]);
  const final = margin(done, "phase");
  assert.deepEqual([final.count, crossingText(final), marginNote(final, done)], [3, "10.3 kHz", "확정"]);
  assert.equal(marginText(margin(done, "gain"), " dB"), "4.0 dB");
  const canceled = canceledSweep();
  assert.equal(marginNote(margin(canceled, "phase"), canceled), "확인한 곳 중 최소");
  assert.deepEqual([marginText(margin(canceled, "gain"), " dB"), marginNote(margin(canceled, "gain"), canceled)], ["4.5 dB", "확인 전 중지"]);
  const texts = ["canceled", "incomplete", "completed"].map(state => uncheckedText({ diagnostic: null }, { state }));
  assert.deepEqual(texts, ["확인하기 전에 측정을 중지했습니다.", "확인하기 전에 측정이 끊겼습니다.", ""]);
  assert.match(uncheckedText({ diagnostic: "uncertain" }, canceled), /^측정 차이가 커서/);
  // The 0 dB crossings carry the phase margin, the -180 degree crossings the gain margin.
  const prediction = { gainCrossings: [{}, {}, {}], phaseCrossings: [{}], summary: { phaseMargin_deg: 17.7, gainCrossover_Hz: 602, gainMargin_dB: 5.9, phaseCrossover_Hz: 720 } };
  assert.deepEqual(["phase", "gain"].map(name => [predictedMargin(prediction, name).count, crossingText(predictedMargin(prediction, name))]), [[3, "602 Hz"], [1, "720 Hz"]]);
  // The core warns in a list of codes, or of messages in a map. Losing the last phase crossing is no good sign.
  const gone = { ...prediction, phaseCrossings: [], summary: { ...prediction.summary, gainMargin_dB: null, phaseCrossover_Hz: null, gainMarginStatus: "none" } };
  assert.deepEqual([[], ["phaseCrossingCountChanged"], [{ code: "phaseCrossingCountChanged" }]]
    .map(warnings => marginText(predictedMargin({ ...gone, warnings }, "gain"), " dB")), ["교차 없음", "알 수 없음", "알 수 없음"]);
  // Only the core tells which way the gain has to move, and an older record does not tell it.
  const lower = predictedMargin({ ...prediction, summary: { ...prediction.summary, gainMarginForDecrease: true } }, "gain");
  const raise = predictedMargin(prediction, "gain");
  assert.deepEqual([[lower], [lower, raise], [lower, lower], [raise, lower], [raise, raise], [predictedMargin(prediction, "phase")]].map(pair => decreaseText(...pair)),
    ["이득을 낮출 때", "새 값은 이득을 낮출 때", "이득을 낮출 때", "이전 값은 이득을 낮출 때", "", ""]);
  const decreasing = structuredClone(done);
  decreasing.crossings.find(c => c.id === done.summary.gainMarginId).gainMarginForDecrease = true;
  assert.deepEqual([done, decreasing].map(sweep => decreaseText(margin(sweep, "gain"))), ["", "이득을 낮출 때"]);
  const missed = { ...canceled, crossings: [] };
  assert.deepEqual([marginText(margin(missed, "gain"), " dB"), marginNote(margin(missed, "gain"), missed)], ["확인 못함", "확인 전 중지"]);
  const none = { ...done, crossings: [], summary: { ...done.summary, phaseMarginStatus: "none" } };
  assert.equal(crossingText(margin(none, "phase")), "교차 없음");
  const ranged = structuredClone(done);
  Object.assign(ranged.crossings.find(c => c.id === ranged.summary.phaseMarginId), { status: "range", frequency_Hz: null, range_Hz: [600, 618] });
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
    ["unsettled", "정착하지 않은 점 1개", "4 Hz"], ["failed", "측정하지 못한 점 1개", "3 Hz"], ["warning", "경고가 있는 점 1개", "5 Hz"]]);
  // The core names the cause of a size difference in a warning. The screen tells that cause, not the size.
  const amplitude = (hz, warnings) => row(hz, 0, { reasons: ["amplitude"], warnings });
  assert.deepEqual(troubles(curvePoints({ rows: [amplitude(1, ["gridSensitivity"]), amplitude(2, []), amplitude(3, ["conductionChanged"])] }))
    .map(t => [t.code, t.span]), [["gridSensitivity", "1 Hz"], ["conductionChanged", "3 Hz"], ["amplitude", "2 Hz"]]);
});

test("the stages follow the last event without inventing progress", () => {
  const { startup, high, curve, first } = recorded();
  const now = sweep => stages(sweep).filter(s => s.state === "now").map(s => s.label);
  assert.deepEqual(now({ ...startup, event: null, operating: null }), ["기동"]);
  assert.deepEqual([startup, high, curve, first].map(s => now(s)[0]), ["고주파 0 / 11점", "저주파 11 / 21점", "교차점 확인", "교차점 확인 1 / 4곳"]);
  // A periodic operating point is measured two points at a time.
  assert.deepEqual(now({ ...high, rows: high.rows.slice(0, 4) }), ["고주파 4 / 11점"]);
  assert.deepEqual(now({ ...curve, event: high.event, rows: [...high.rows, ...curve.rows.filter(r => r.band === "low").slice(0, 2)] }), ["저주파 13 / 21점"]);
  assert.equal(stages(boostSweep()).length, 3, "no crossings to check without a loop");
});

test("the whole curve can be read and tuned over before the crossings are checked", () => {
  const { startup, high, curve, done } = recorded();
  assert.deepEqual([startup, high, curve, done, canceledSweep(), periodicSweep()].map(wholeCurve), [false, false, true, true, true, false]);
  assert.deepEqual([high, curve, boostSweep(), { ...done, state: "failed" }].map(tunable), [false, true, false, false]);
});

test("measuring again repeats the place and only the conditions that were typed", () => {
  const stopped = periodicSweep();
  const { target } = stopped;
  assert.equal(target.blockId, "PI_V");
  const blank = conditionForm({ result: stopped, snapshot: {} });
  assert.deepEqual(measureSettings(stopped, blank), { target });
  const load = { fixedLoad: { pin: "RLOAD.r", value: 2.5 } };
  assert.deepEqual(measureSettings(stopped, { ...blank, points: "11" }, { load }), { target, points: 11, ...load });
  assert.deepEqual(measureSettings(stopped, blank, { load: { periodic: "measure" } }), { target, periodic: "measure" });
  const again = { ...stopped, target: null, settings: { ...stopped.settings, ...load } };
  assert.deepEqual(measureSettings(again, blank), { blockId: "TuneAc1", mode: "loop", ...load });
  const transfer = { ...boostSweep(), target: null };
  assert.deepEqual(measureSettings(transfer, blank), { blockId: "TuneAc1", mode: "transfer", input: "TuneAc1_out", output: "L1_A" });
  const shown = { output: "VOUT_V", reference: "REF_out" };
  assert.deepEqual(measureSettings(stopped, blank, { shown }), { target: { ...target, ...shown } });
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
  // A load that changes too slowly can only be held.
  const slow = { ...stopped, operating: { ...stopped.operating, period_s: 0.04, periodicAvailable: false } };
  const held = [slow.operating.loads, []].map(loads => stopNotice(slow, loads));
  assert.deepEqual([notice, ...held].map(n => n.asIs), [true, false, false]);
  assert.equal(held[0].title, "부하가 25 Hz로 변함");
  for (const { text } of held) assert.match(text, /그대로는 측정할 수 없습니다\.$/);
  assert.equal(stopNotice({ ...stopped, reasons: ["limit", "periodic"] }, null).periodic, undefined);
  assert.equal(stopNotice({ ...stopped, state: "failed", error: { code: "peakRequired" } }, null).peak, true);
  const limits = [{ blockId: "PI", output: 0.3, min: 0, max: 0.3 }];
  assert.match(stopNotice({ ...stopped, reasons: ["limit"], limits }, []).text, /PI 출력이 최댓값 0\.3에 닿아/);
  assert.equal(limitText({ ...limits[0], output: 0 }), "PI 출력이 최솟값 0");
  assert.match(stopNotice({ ...stopped, reasons: ["unsettled"] }, []).text, /^20 ms까지 기동해도/);
  const drifting = projectedDrift => stopNotice({ ...stopped, reasons: ["unsettled"], operating: { ...stopped.operating, projectedDrift } }, []).text;
  assert.match(drifting(0.032), /약 3\.2% 변할 것.*시작 주파수를 올리세요/);
  assert.match(drifting(0.005), /종료 시각을 늘리세요\.$/);
  assert.equal(stopNotice(recorded().done, null), null);
  assert.doesNotMatch(stopNotice(stopped, []).text, /부하|고정/);
  // Only a response that has other outputs can be measured again for one of them.
  const { selection } = boostSweep(), place = { selection, state: "blocked", reasons: ["unsettled"], settings: { mode: "transfer" } };
  assert.deepEqual([place, { ...place, settings: { mode: "loop" } }].map(s => /다른 분자 신호/.test(stopNotice(s, []).text)), [true, false]);
  assert.deepEqual([null, selection.selected, { ...selection.selected, output: "other" }].map(pair => otherPair(place, pair)), [false, false, true]);
});

test("records name what changed since the measurement before of the same block", () => {
  const record = (id, gains, more) => ({ sweepId: String(id), startedAt: id * 60000, state: "completed", blockId: "PI_V", gains,
    settings: {}, summary: { phaseMarginStatus: "exact", phaseMargin_deg: 40 + id, gainCrossover_Hz: 1000 * id }, ...more });
  const rows = recordRows([
    record(1, { Kp: 0.2, Ki: 200 }), record(3, { Kp: 0.1, Ki: 200 }, { settings: { fixedLoad: { pin: "R.r", value: 5 } } }),
    record(2, { Ki: 200, Kp: 0.1 }), record(4, { Kp: 9, Ki: 9 }, { blockId: "PI_I", state: "blocked", summary: {} }),
    record(5, { Kp: 0.1, Ki: 200 }, { settings: { fixedLoad: { pin: "R.r", value: 5 } } }),
  ]);
  assert.deepEqual(rows.map(r => [r.sweepId, r.change, r.ending]), [["5", "같은 값", undefined], ["4", "처음", "멈춤"],
    ["3", "부하만", undefined], ["2", "Kp 0.2 → 0.1", undefined], ["1", "처음", undefined]]);
  assert.deepEqual([rows[0].margin.status, rows[0].margin.value, rows[0].margin.frequency], ["exact", 45, 5000]);
  assert.deepEqual(recordRows(["20261230-1"]), [], "a bare list of IDs has nothing to show");
});

test("gains read with Kp first whatever the block", () => {
  assert.equal(gainText({ Ki: 80, Kp: 0.08 }), "Kp 0.08 · Ki 80");
  assert.equal(gainText({ gain: 0.10637733770593506 }), "이득 0.1063773");
  assert.equal(gainText({ numerator: [1, 2], denominator: [1, 0] }), "numerator 1, 2 · denominator 1, 0");
  assert.equal(gainText(null), "");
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

test("circuit measurement retains only typed conditions for this file and group", () => {
  const target = { blockId: "A/PI" }, file = "first.litzsim";
  const form = { points: "12", from_Hz: "1000", to_Hz: "", peak: "0.01", jobs: "2" };
  const saved = new Map([[conditionKey(file, target), form]]);
  const plan = circuitConditions("FIRST.litzsim", target, saved);
  assert.deepEqual(plan, { settings: { target, from_Hz: 1000, points: 12, peak: .01, jobs: 2 }, snapshot: form });
  assert.equal(conditionLabel({ ...plan.settings, to_Hz: 10000 }, plan.snapshot), "1 kHz–10 kHz · 12점 · 직접");
  assert.deepEqual(circuitConditions(file, { ...target, output: "new" }, saved).snapshot, form);
  assert.deepEqual(circuitConditions("second.litzsim", target, saved).snapshot, {});
  assert.deepEqual(circuitConditions(file, { blockId: "B/PI" }, saved).snapshot, {});
  assert.deepEqual(circuitConditions(file, { pin: "A/PI.out" }, saved).snapshot, {});
  const reset = conditionForm({ result: plan, snapshot: {} });
  assert.deepEqual(circuitConditions(file, target, saved, reset).settings, { target });
  assert.equal(conditionLabel({ from_Hz: 100, to_Hz: 10000 }, reset), "100 Hz–10 kHz · 자동");
});

test("an incomplete path ends without an arrow, even in a nested sheet; custom keeps the badges", () => {
  const wire = (from, to, netId = "s") => ({ from, to, netId });
  const layout = { symbols: [], labels: [], pins: {
    "A.out": { at: [100, 10], netId: "s" }, "B.in": { at: [40, 30], netId: "s" },
    "C.in": { at: [70, 30], netId: "other" },
  }, segments: [wire([0,10], [100,10]), wire([40,10], [40,30]), wire([70,0], [70,30], "other")] };
  assert.deepEqual(wireRoute(layout, "A.out", "B.in"), [[100,10],[40,10],[40,30]]);
  assert.deepEqual(wireRoute(layout, "A.out", "C.in"), []);
  const from = "X/A.out", to = "X/B.in";
  const selection = { site: { from, to: [to] }, selected: { kind: "loopGain", loopGain: true, output: "a", reference: "b" },
    signals: { a: { kind: "before", pin: from }, b: { kind: "after", pin: to } },
    paths: { loopGain: { complete: false, segments: [[from, to]] } } };
  const draw = () => acDrawing(layout, { selection, trail: [{ id: "X" }], width: 240 }, 1);
  const { items, legs } = draw();
  assert.equal(legs.length, 1);
  assert.equal(legs[0].arrows, false);
  assert.equal(items.length, 3);
  assert.equal(new Set(items.map(b => b.y)).size, 1);
  const sorted = items.toSorted((a, b) => a.x - b.x);
  assert.deepEqual(sorted.map(b => b.key), ["reference", "site", "output"]);
  assert.ok(sorted[0].bounds.max[0] < sorted[1].bounds.min[0]);
  selection.selected.kind = "custom";
  assert.equal(draw().legs.length, 0);
  assert.equal(draw().items.length, 3);
});

test("camera preserves visible marks, moves around a cover, and shrinks only if necessary", () => {
  const draw = z => ({ items: [30, 160].map(x => ({ at: [x*z, 50*z], bounds: {
    min: [x*z-10, 40*z], max: [x*z+10, 60*z],
  } })) });
  assert.equal(markerCamera(draw, 1, [0,0], [200,120]), undefined);
  const moved = markerCamera(draw, 1, [30,0], [200,120]);
  assert.equal(moved.zoom, 1);
  assert.equal(moved.scene[0], 14);
  const covered = markerCamera(draw, 1, [0,0], [200,120], [{ min: [0,45], max: [180,120] }]);
  assert.equal(covered.zoom, 1);
  assert.ok(covered.scene[1] > 0);
  assert.ok(markerCamera(draw, 1, [0,0], [130,120]).zoom < 1);
});
