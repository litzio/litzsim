import { CHOICES, PARAMETER_LABELS, formatSI, orderedParameters, sinePeakFromInput } from "./parts.js";
import {
  clockOptions, clockParameterOps, clockProperty, clockReferenceLabel, clockReferences, clockTiming,
  initialClock, samplingPositions, timingLabel,
} from "./rules.js";
import { ownEntry } from "./subcircuits.js";
import { clockTargetOptions, NEW_CLOCK_INPUT } from "./clock-inputs.js";

// Keep the editor's existing notation, including its omitted control units.
export const UNIT_LABELS = { ohm: "Ω", deg: "°", "1": "", signal: "", "1/s": "", "signal/s": "1/s" };

export function setParameter(id, key, value, current) {
  return Object.is(ownEntry(current, key), value) ? [] : [{ op: "setParameter", id, key, value }];
}

// A subcircuit block shows each numeric variable of its definition. A variable the
// block does not set has no value of its own: its default is evaluated inside
// the definition, so showing the default as the value would let an untouched
// commit write it back in the block's (outer) scope.
export function valueParameters(document, part, resolved) {
  if (part.type !== "subcircuit") return part.parameters;
  const variables = ownEntry(document.subcircuits, part.definition)?.variables ?? {};
  return { ...Object.fromEntries(Object.keys(resolved ?? variables).map(name => [name, undefined])), ...part.parameters };
}

// Hint text for the variables a block leaves at the definition default: the
// evaluated number, followed by the definition's own formula when it has one.
export function definitionDefaults(document, part, resolved = {}) {
  if (part.type !== "subcircuit") return {};
  const variables = ownEntry(document.subcircuits, part.definition)?.variables ?? {};
  return Object.fromEntries(Object.entries(variables)
    .filter(([name]) => ownEntry(part.parameters, name) === undefined)
    .map(([name, source]) => {
      const value = ownEntry(resolved, name) ?? source;
      const number = typeof value === "number" ? formatSI(value) : null;
      const formula = typeof source === "string" ? source : null;
      return [name, `기본값 ${[number, formula && (number ? `(${formula})` : formula)].filter(Boolean).join(" ")}`];
    }));
}

/** What the core's part list says about clearing a value: its default, and whether that is filled in. */
function clearing(info) {
  return { default: info?.default ?? undefined, auxiliary: info?.auxiliary === true };
}

/** `info` is the part type's entry in the core's part list, or undefined until it arrives. */
export function parameterFields(part, symbol, info, resolved = part.parameters) {
  const choices = Object.fromEntries(symbol?.choices ?? []);
  return orderedParameters(part.type, part.parameters)
    .filter(([name]) => name !== symbol?.clock?.key && !symbol?.arrays?.includes(name))
    .map(([name, value]) => {
      let label = part.type === "subcircuit" ? name : ownEntry(PARAMETER_LABELS, name) ?? name;
      if (name === "frequency_Hz") {
        if (part.type === "lowPassFilter") label = resolved?.order === 2 ? "고유 주파수 (f₀)" : "차단 주파수 (fc)";
        if (part.type === "notchFilter") label = "중심 주파수 (f₀)";
        if (part.type === "prController") label = "공진 주파수 (f₀)";
      }
      if (name === "gain") {
        if (["lowPassFilter", "notchFilter"].includes(part.type)) label = "이득 (K)";
        if (part.type === "type2") label = "중간 대역 이득 (K)";
        if (part.type === "leadLag") label = "직류 이득 (K)";
      }
      const coreUnit = ownEntry(symbol?.parameterUnits, name);
      const unit = UNIT_LABELS[coreUnit] ?? coreUnit ?? "";
      const field = {
        name, label, unit, coreUnit, value, read: values => ownEntry(values, name),
        operations: (next, values, id) => setParameter(id, name, next, values),
        // null gives a block's variable back to its definition.
        ...(part.type === "subcircuit" ? { optional: true } : clearing(ownEntry(info?.parameters, name))),
      };
      if (part.type === "sum" || part.type === "multiply") {
        if (name === "inputs") return part.type === "sum" ? { ...field, label: "입력 부호", textExpression: true }
          : { ...field, label: "입력 연산", textExpression: true };
        if (name === "iconShape") return { ...field, label: "모양", options: [
          { value: "round", label: "원형" }, { value: "rectangular", label: "사각형" },
        ] };
      }
      if (part.type === "lowPassFilter" && name === "order" && typeof value === "number") return {
        ...field, value: String(value), read: values => String(values[name]),
        operations: (next, values, id) => setParameter(id, name, Number(next), values),
        options: [{ value: "1", label: "1차" }, { value: "2", label: "2차" }],
      };
      if (part.type === "carrier" && name === "waveform") return {
        ...field, value: String(value), read: values => String(values[name]),
        operations: (next, values, id) => setParameter(id, name, Number(next), values),
        options: [{ value: "0", label: "삼각파" }, { value: "1", label: "상승 톱니파" }],
      };
      const options = ownEntry(choices, name);
      if (options) return {
        ...field, label: CHOICES[name]?.[0] ?? name,
        options: options.map(option => ({ value: option, label: ownEntry(ownEntry(CHOICES, name)?.[1], option) ?? option })),
      };
      if (part.type === "sine" && name === "amplitude_V") return {
        ...field, scalar: true, toParameter: sinePeakFromInput, invalidMessage: "0 이상의 유한한 전압을 입력하세요.",
      };
      return { ...field, scalar: true, textExpression: part.type === "mathFunction" && name === "expression" };
    });
}

const CLOCK_CHANGED = "시계 설정이 바뀌었습니다. 값을 확인하고 다시 적용하세요.";

/**
 * The fields of a sample clock, which is one parameter with several entries. An edit can run
 * after another that was still pending when these fields were shown, so each one changes the
 * clock it is given then and never writes back what was shown.
 * With `newInput`, inside a definition, the lists also offer a clock input that does not exist yet:
 * `startsInput` gives the function that makes the clock to put it in.
 */
export function clockFields(property, info, newInput = false) {
  const { key, clock } = property;
  const mode = clock?.mode ?? "default";
  const timing = clockTiming(mode);
  const positions = samplingPositions(property);
  const missing = newInput ? property.newInputModes.filter(mode => !property.modes.some(entry => entry.mode === mode)) : [];
  const current = (values, same = mode => clockTiming(mode) === timing) => {
    if (!same(values[key]?.mode)) throw Error(CLOCK_CHANGED);
    return values[key];
  };
  const switchTiming = (next, values, id) => {
    const pwm = values[key]?.pwm;
    // A PWM set after these lists were shown may suit `next` too. Do not replace it unasked.
    if (pwm && pwm !== clock?.pwm && clockReferences(property, next).length && !property.modes.some(({ references }) => references?.includes(pwm))) throw Error(CLOCK_CHANGED);
    return clockParameterOps(id, key, initialClock(next, values[key], clockReferences(property, next)));
  };
  const item = (name, label, value, read, operations, extra) => ({
    name, label, value, read, operations, ...extra,
  });
  // The core takes expressions in the numbers of a sampler's fixed clock only.
  const scalar = key === "soc" && mode === "fixed";
  const number = (name, label, unit) => item(name, label, clock[name], values => values[key]?.[name],
    (value, values, id) => clockParameterOps(id, key, { ...current(values, now => now === mode), [name]: value }),
    { unit, scalar, parent: key, ...clearing(ownEntry(ownEntry(info?.parameters, key)?.fields, name)) });
  const fields = [item(key, key === "soc" ? "샘플링 시점" : "갱신 시점", timing,
    values => clockTiming(values[key]?.mode ?? "default"), switchTiming, {
      options: [...clockOptions(property), ...missing.map(mode => ({ value: mode, label: `${timingLabel(mode)} (새 시계 입력)` }))],
      startsInput: next => missing.includes(next) && (values => initialClock(next, values[key])),
    })];
  if (mode === "fixed") fields.push(number("frequency_Hz", "주파수", "Hz"), number("phase_deg", "위상 (°)"));
  if (clock?.pwm) fields.push(item("pwm", clockReferenceLabel(mode), clock.pwm, values => values[key]?.pwm,
    (pwm, values, id) => clockParameterOps(id, key, { ...current(values), pwm }),
    {
      options: [...clockTargetOptions(clockReferences(property, mode)), ...newInput ? [{ value: NEW_CLOCK_INPUT, label: "새 시계 입력…" }] : []],
      startsInput: next => next === NEW_CLOCK_INPUT && current,
    }));
  if (timing === "pwm" && positions.length > 1) fields.push(item("mode", "샘플링 위치", mode,
    values => values[key]?.mode, (next, values, id) => {
      const now = current(values);
      return clockParameterOps(id, key, initialClock(next, now, [now.pwm]));
    }, { options: positions }));
  if (mode === "pwm") fields.push(number("position", "주기 내 위치 (0–1)"));
  return fields;
}

// Variable extraction and sweeps use the same scalar keys as setParameter.
export function numericTargets(part, symbol, parameters) {
  const clock = part && clockProperty(part, symbol);
  const fields = [...parameters ?? parameterFields(part, symbol), ...(clock ? clockFields(clock) : [])];
  return fields.filter(field => field.scalar && !field.textExpression && !field.options)
    .map(({ name, parent, label, unit, coreUnit, value }) => ({
      name: parent ? parent + "." + name : name, value, coreUnit,
      // The clock input embeds degrees in its caption. Targets display units with the number.
      ...(parent === "soc" && name === "phase_deg" ? { label: "위상", unit: "°" } : { label, unit }),
      read: parameters => ownEntry(parent ? ownEntry(parameters, parent) : parameters, name),
    }));
}

/** Both a block's own values and the definition variables it leaves at their defaults. */
export function shownFields(sheet, id, info) {
  const part = sheet.document.parts[id];
  const resolved = ownEntry(sheet.layout.resolvedParameters, id);
  const defaults = definitionDefaults(sheet.document, part, resolved);
  return parameterFields({ ...part, parameters: valueParameters(sheet.document, part, resolved) },
    sheet.layout.symbols.find(symbol => symbol.id === id), info, resolved)
    .map(field => Object.hasOwn(defaults, field.name) ? { ...field, placeholder: defaults[field.name] } : field);
}
