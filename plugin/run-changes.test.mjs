import assert from "node:assert/strict";
import { test } from "node:test";
import { changesFromPrevious, changesToCurrent, changeText, runSummary } from "./run-changes.js";

test("a change reads like the circuit screen and never looks like no change", () => {
  const texts = [
    [{ kind: "variable", name: "Imax", from: 8, to: "2*5" }, "Imax 8 → 2*5"],
    [{ kind: "variable", name: "Kp", to: 0.1 }, "Kp 없음 → 100m"],
    [{ kind: "parameter", id: "L1", key: "inductance_H", from: 1e-4, to: "150u" }, "L1 인덕턴스 100 µH → 150 µH"],
    [{ kind: "parameter", id: "R1", key: "resistance_ohm", from: 1, to: 1.00000001 }, "R1 저항 1 Ω → 1.00000001 Ω"],
    [{ kind: "parameter", id: "R1", key: "resistance_ohm", from: 1000, to: "1k" }, 'R1 저항 1000 → "1k"'],
    [{ kind: "parameter", id: "PI_V", key: "max", from: 1, to: "inf" }, "PI_V 상한 1 → inf"],
    [{ kind: "parameter", id: "PI_V", key: "min", from: "-inf", to: 0 }, "PI_V 하한 -inf → 0"],
    [{ kind: "parameter", id: "RAMP", key: "slope_per_s", from: 1, to: 2 }, "RAMP 기울기 1 → 2"],
    [{ kind: "parameter", id: "INT", key: "limitMode", from: "clamp", to: "wrap" }, "INT 한계 동작 제한 (Clamp) → 순환 (Wrap)"],
    [{ kind: "parameter", id: "ZOH", key: "soc", from: { mode: "fixed", frequency_Hz: 1e4, phase_deg: 0 }, to: { mode: "onCenter", pwm: "PWM1" } },
      "ZOH 샘플링 시점 고정 주파수 · 10 kHz · 0 ° → PWM 켜짐 구간 중앙 · PWM1"],
    // A block's variable is named by its definition, not by a parameter of the catalog.
    [{ kind: "blockVariable", id: "X", name: "gain", from: 1, to: 2 }, "X gain 1 → 2"],
    [{ kind: "clockInput", id: "X", name: "sync", from: "PWM1", to: "X2/PWM" }, "X 샘플링 기준 sync PWM1 → X2/PWM"],
    [{ kind: "variable", in: "Leg", name: "Ron", from: 0.001, to: 0.002 }, "Leg 정의의 Ron 1m → 2m"],
    [{ kind: "simulation", key: "outputStep_s", to: 1e-6 }, "저장 간격 모든 스텝 → 1 µs"],
    [{ kind: "state", id: "R1", to: "bypassed" }, "R1 활성 → 통과"],
    [{ kind: "partAdded", id: "R2", to: "resistor" }, "R2 추가"],
    [{ kind: "wiring" }, "배선 변경"],
    [{ kind: "later" }, "회로 변경"],
  ];
  for (const [change, expected] of texts) assert.equal(changeText(change), expected);
});

test("a run without a comparable base says why", () => {
  const changes = [{ kind: "variable", name: "Imax", from: 8, to: 10 }, { kind: "wiring" }];
  const note = previous => changesFromPrevious({ previous }).note;
  assert.equal(note({ relation: "first" }), "첫 실행");
  assert.equal(note({ relation: "immediate", changes: [] }), "바뀐 것 없음");
  assert.equal(note({ relation: "unknown" }), "앞 실행 기록 없음");
  assert.match(note({ relation: "immediate", unavailable: "removed" }), /정리 또는 삭제/);
  assert.match(note({ relation: "immediate", unavailable: "previousSnapshot" }), /앞 실행의 회로 사본/);
  assert.match(note({ relation: "immediate", unavailable: "snapshot" }), /^회로 사본/);
  assert.equal(changesFromPrevious({ previous: { relation: "remaining", runId: "a", changes } }, () => "10:00:00").base,
    "남아 있는 앞 기록 10:00:00 기준");
  assert.equal(changesToCurrent({}, { changes: [] }).note, "지금 회로와 같음");
  assert.match(changesToCurrent({}, { unavailable: "snapshot" }).note, /^회로 사본/);
  assert.equal(runSummary({ previous: { relation: "immediate", changes } }), "Imax 8 → 10 외 1개");
  assert.equal(runSummary({ name: "기준", previous: { relation: "first" } }), "기준");
});

test("a sweep run names what the sweep set once and keeps the other changes", () => {
  const run = {
    case: { kind: "batch", operations: [{ op: "setVariable", name: "Imax", value: 6 }, { op: "setParameter", id: "L1", key: "inductance_H", value: 1e-4 }] },
    previous: { relation: "immediate", changes: [
      { kind: "variable", name: "Imax", from: 12, to: 6 }, { kind: "variable", in: "Leg", name: "Imax", from: 1, to: 2 },
    ] },
  };
  assert.deepEqual(changesFromPrevious(run), {
    sweep: "스윕 Imax = 6, L1 인덕턴스 = 100 µH", changes: ["Leg 정의의 Imax 1 → 2"], note: undefined, base: undefined,
  });
  assert.equal(runSummary(run), "스윕 Imax = 6, L1 인덕턴스 = 100 µH");
  const clock = {
    case: { operations: [{ op: "setParameter", id: "Z", key: "soc.frequency_Hz", value: 20000 }] },
    previous: { relation: "immediate", changes: [{
      kind: "parameter", id: "Z", key: "soc",
      from: { mode: "fixed", frequency_Hz: 10000, phase_deg: 0 },
      to: { mode: "fixed", frequency_Hz: 20000, phase_deg: 90 },
    }] },
  };
  assert.deepEqual(changesFromPrevious(clock).changes, ["Z 위상 0 ° → 90 °"]);
  clock.case.operations.push({ op: "setParameter", id: "Z", key: "soc.phase_deg", value: 90 });
  assert.equal(runSummary(clock), "스윕 Z 주파수 = 20 kHz, Z 위상 = 90 °");
  assert.deepEqual(changesFromPrevious(clock).changes, []);
  const sweep = value => runSummary({ case: { kind: "batch", operations: [{ op: "setParameter", id: "R1", key: "resistance_ohm", value }] } });
  assert.deepEqual([500, 500.0001, 500.0002, 4 / 3].map(sweep), [
    "스윕 R1 저항 = 500 Ω", "스윕 R1 저항 = 500.0001 Ω", "스윕 R1 저항 = 500.0002 Ω", "스윕 R1 저항 = 1.33333333333 Ω",
  ]);
  assert.equal(runSummary({ case: { kind: "acSweep", frequency_Hz: 1000 } }), "AC 스윕 1 kHz");
});

test("a damaged sweep record costs only the sweep line", () => {
  const changes = [{ kind: "parameter", id: "R1", key: "resistance_ohm", from: 1000, to: 500 }];
  const lines = ["R1 저항 1 kΩ → 500 Ω"];
  const set = { op: "setParameter", id: "R1", key: "resistance_ohm", value: 500 };
  for (const operations of [[{ ...set, value: { toString: null } }], [{ ...set, name: { toString: null } }], [set, null], null]) {
    const run = { case: { kind: "batch", operations }, previous: { relation: "immediate", changes } };
    const previous = changesFromPrevious(run);
    assert.deepEqual([previous.sweep, previous.changes], [undefined, lines]);
    const current = changesToCurrent(run, { changes });
    assert.deepEqual([current.sweep, current.changes], [undefined, lines]);
    assert.equal(runSummary(run), lines[0]);
  }
  // A comparison is the core's own result. An error in it is not hidden.
  assert.throws(() => changesToCurrent({}, { changes: [null] }));
});
