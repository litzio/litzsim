import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { PARAMETER_LABELS, orderedParameters, parseSI, scalarInput, sinePeakFromInput, sineRmsFromPeak } from "./parts.js";

test("SI input rounds once after combining the decimal exponent and prefix", () => {
  for (const [text, expected] of [
    ["4.2m", 0.0042], ["1.05m", 0.00105], ["16.8m", 0.0168],
    ["100n", 1e-7], ["200n", 2e-7], ["5u", 5e-6], ["10u", 1e-5], ["50n", 5e-8], ["25n", 2.5e-8],
    ["  -5 µ ", -5e-6], ["+.5", 0.5], ["1.2e-3", 0.0012], ["42E-1m", 0.0042], ["1e+2 n", 1e-7],
    ["1e309m", 1e306], ["1e-325k", 1e-322],
  ]) assert.equal(parseSI(text), expected, text);
  for (const text of ["", " ", "1e", "1e-m", "1ms", "2kk", "1K", "2*pi"]) assert.ok(Number.isNaN(parseSI(text)), text);
});

test("scalar input preserves source formulas and keeps plain numbers numeric", () => {
  for (const [text, value] of [[" 1e-6 ", 1e-6], ["+12", 12], ["0", 0], ["2.2 µ", 2.2e-6]]) {
    assert.equal(scalarInput(text), value);
  }
  for (const text of ["f_sw", "2*pi*f_c", "100u", "  f_c  ", "1e999", "1K", "12.5kOhm",
    "1u*100uH", "sqrt(2)*220V", "MAX(1u, 2u)*50", "2**3", "1ms"]) assert.equal(scalarInput(text), text);
});

test("sine Peak and RMS convert in both directions at floating-point precision", () => {
  const close = (actual, expected) => {
    assert.ok(Math.abs(actual - expected) <= Math.abs(expected) * 1e-15, `${actual} vs ${expected}`);
  };
  close(sineRmsFromPeak(1), 0.7071067811865475);
  close(sinePeakFromInput(230, true), 325.2691193458119);
  for (const peak of [0, 1e-12, 1, 325, 1e9, 1e308]) {
    assert.equal(sinePeakFromInput(peak), peak);
    close(sinePeakFromInput(sineRmsFromPeak(peak), true), peak);
  }
});

test("sine amplitude rejects negative, non-finite and overflowing edits", () => {
  for (const value of [-1, NaN, Infinity, -Infinity]) {
    assert.equal(sinePeakFromInput(value), undefined);
    assert.equal(sinePeakFromInput(value, true), undefined);
  }
  assert.equal(sinePeakFromInput(Number.MAX_VALUE, true), undefined);
});

test("parameters follow engineering order and preserve additional fields", () => {
  const orders = {
    sine: "amplitude_V frequency_Hz phase_deg internalResistance_ohm",
    dcCurrent: "current_A",
    dc: "voltage_V internalResistance_ohm",
    capacitor: "capacitance_F initialVoltage_V esr_ohm",
    inductor: "inductance_H initialCurrent_A",
    step: "before after stepTime_s",
    ramp: "startTime_s slope_per_s finalValue",
    pwm: "frequency_Hz duty",
    digitalPwm: "frequency_Hz initialDuty socEvent isrDelay_s shadowLoad deadTime_s",
    phaseShiftPwm: "legs minFrequency_Hz maxFrequency_Hz deadTime_s",
    carrier: "waveform frequency_Hz amplitude_pp offset phase_deg",
    pi: "kp ki min max initialIntegral",
    limiter: "min max",
    integrator: "initialValue min max",
    timedSwitch: "initiallyClosed switchTime_s",
    transferFunction: "numerator denominator initialState",
  };
  for (const [type, fields] of Object.entries(orders)) {
    const expected = fields.split(" ").map((key, index) => [key, index]);
    const extra = [["extraZ", "z"], ["extraA", "a"]];
    const parameters = Object.fromEntries([extra[0], ...expected.toSorted(), extra[1]]);
    assert.deepEqual(orderedParameters(type, parameters), [...expected, ...extra], type);
  }
  assert.deepEqual(orderedParameters("sine", { phase_deg: 90, frequency_Hz: 50 }), [
    ["frequency_Hz", 50], ["phase_deg", 90],
  ]);
  assert.deepEqual(orderedParameters("constructor", { z: 1, a: 2 }), [["z", 1], ["a", 2]]);
});

test("all core library numeric parameters have Korean UI labels or the ESR acronym", () => {
  const library = readFileSync(new URL("../crates/litzsim-core/src/circuit/library.rs", import.meta.url), "utf8");
  const definitions = library.split("let (pins, defaults)")[1].split("let measurement")[0];
  const arrays = library.split("arrays: if")[1].split("pin_kinds: match")[0];
  const constants = Object.fromEntries(Array.from(
    library.matchAll(/const (\w+): &str = "([^"]+)";/g), ([, name, value]) => [name, value],
  ));
  for (const [, literal, constant] of (definitions + arrays).matchAll(/\(\s*(?:"([^"]+)"|(\w+)),\s*(?:-?\d|\&\[)/g)) {
    const key = literal ?? constants[constant];
    assert.ok(Object.hasOwn(PARAMETER_LABELS, key), `Missing label for ${key ?? constant}`);
    assert.match(PARAMETER_LABELS[key], key === "esr_ohm" ? /^ESR$/ : /[가-힣]/, key);
  }
});

test("a subcircuit block lists every definition variable and leaves defaults out of its values", async () => {
  const { definitionDefaults, parameterFields, valueParameters } = await import("./value-fields.js");
  const { partLabel } = await import("./parts.js");
  const document = { subcircuits: { Loop: { variables: { Kp: 0.1, Ki: "Kp*10", Kd: 2 } } } };
  const part = { type: "subcircuit", definition: "Loop", parameters: { Kd: 3 } };
  const shown = valueParameters(document, part);
  assert.deepEqual(shown, { Kp: undefined, Ki: undefined, Kd: 3 });
  const fields = parameterFields({ ...part, parameters: shown });
  assert.deepEqual(fields.map(field => [field.name, field.value]), [["Kp", undefined], ["Ki", undefined], ["Kd", 3]]);
  // The default is evaluated inside the definition, so it is only a hint.
  assert.deepEqual(definitionDefaults(document, part, { Kp: 0.1, Ki: 1, Kd: 3 }),
    { Kp: "기본값 100m", Ki: "기본값 1 (Kp*10)" });
  assert.deepEqual(definitionDefaults(document, part), { Kp: "기본값 100m", Ki: "기본값 Kp*10" });
  // An untouched empty field reads back the same nothing and writes nothing.
  assert.equal(fields[1].read(part.parameters), undefined);
  // Editing writes only the block's own value; the definition keeps its default.
  assert.deepEqual(fields[0].operations(0.2, part.parameters, "X1"),
    [{ op: "setParameter", id: "X1", key: "Kp", value: 0.2 }]);
  const resistor = { type: "resistor", parameters: { resistance_ohm: 1 } };
  assert.equal(valueParameters(document, resistor), resistor.parameters);
  assert.deepEqual(definitionDefaults(document, resistor), {});
  assert.equal(partLabel("subcircuit"), "서브회로");
  const namedFields = parameterFields({ ...part, parameters: { gain: 1, kp: 0.1, ki: 10 } });
  assert.deepEqual(namedFields.map(({ label }) => label).sort(), ["gain", "ki", "kp"]);
});
