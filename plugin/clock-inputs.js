// PWMs that sampling can follow across subcircuit boundaries. The core lists what each
// sheet offers and checks every choice; this only words its answers.

/** A list entry that starts a new clock input. No PWM or input can have this name. */
export const NEW_CLOCK_INPUT = "@";

/** A PWM reference as the user reads it: `X2/PWM`, or the clock input behind `@sync`. */
export function clockTargetName(reference) {
  return reference?.startsWith("@") ? `블록의 시계 입력 ${reference.slice(1)}` : reference;
}

export function clockTargetOptions(references) {
  return references.map(value => {
    const inside = value.lastIndexOf("/");
    return { value, label: inside < 0 ? clockTargetName(value) : `${value} (${value.slice(0, inside)} 블록 안)` };
  });
}

/** The PWM selections of a block, one per clock input of its definition. */
export function blockClockFields(symbol) {
  const inputs = symbol?.clockInputs ?? [];
  return inputs.map(({ name, consumers, reference, references }) => ({
    name, consumers, value: reference ?? "", options: clockTargetOptions(references),
    problem: references.includes(reference) ? undefined
      : !references.length ? "이 도면에 따를 수 있는 PWM이 없어 실행할 수 없습니다. PWM을 먼저 놓으세요."
        : reference ? `${clockTargetName(reference)}을(를) 따를 수 없습니다. 다른 PWM을 고르세요.`
          : "따를 PWM이 없어 실행할 수 없습니다. PWM을 고르세요.",
    operations: (pwm, id) => [{ op: "setClockInput", id, input: name, pwm }],
  }));
}

/** The PWM each block of `definition` really follows through clock input `input`, by path. */
export function clockFollowers(instances, definition, input) {
  return Object.entries(instances ?? {}).filter(([, block]) => block.definition === definition)
    .map(([path, { clockInputs }]) => ({ path, pwm: clockInputs?.[input] }));
}

export function unusedClockInput(clockInputs) {
  const used = new Set(Object.keys(clockInputs ?? {}));
  for (let n = 1; ; n += 1) {
    const name = n === 1 ? "sync" : `sync${n}`;
    if (!used.has(name)) return name;
  }
}

/**
 * Whether the PWM names in `ops` still mean what they did when their list was shown. `since` are
 * the edits accepted after that. A part added, renamed or removed in one can have taken over a name.
 */
export function clockTargetsKept(ops, parts, since) {
  const picked = ops.some(({ op, id, key, value }) => op === "setClockInput"
    || (op === "setParameter" && value?.pwm !== undefined && value.pwm !== parts[id]?.parameters[key]?.pwm));
  return !picked || since.every(({ receipt }) => !receipt.created.length && !receipt.deleted.length
    && !Object.keys(receipt.renamed).length);
}

/**
 * Ask the core which PWMs each of `keys` may follow. `send` tries an edit with one PWM per key
 * and must not keep its result. The core refuses one name at a time and lists the valid ones, so
 * a key starts with a stand-in name and then takes the first PWM offered. Resolves to a Map of
 * the choices, which stops at the first key without any.
 */
export async function clockTargetChoices(keys, send) {
  const trial = new Map(keys.map((key, index) => [key, `?${index}`]));
  const choices = new Map();
  for (;;) {
    try {
      await send(Object.fromEntries(trial));
      return choices;
    } catch (error) {
      const key = keys.find(key => !choices.has(key) && trial.get(key) === error.relatedIds?.[0]);
      if (error.reason !== "clockTargetMissing" || key === undefined) throw error;
      choices.set(key, error.validClockTargets ?? []);
      if (!choices.get(key).length) return choices;
      trial.set(key, choices.get(key)[0]);
    }
  }
}
