// The path is relative to a definition. The instance path is only for navigation.
export function tuningPart(blockId, trail) {
  if (!blockId) return;
  const parts = blockId.split("/");
  if (trail.every(({ id }, index) => id === parts[index])) return parts[trail.length];
}

export function tuningFields(candidate) {
  return candidate.targets.map(target => {
    const [, kind, id, , key, index] = target.path.split("/").map(s => s.replaceAll("~1", "/").replaceAll("~0", "~"));
    const variable = kind === "variables";
    const name = variable ? id : index != null ? key + "[" + index + "]"
      : key === "kp" ? "Kp" : key === "ki" ? "Ki" : key;
    const identity = JSON.stringify([target.definition, target.path]);
    const op = variable ? { op: "setVariable", name: id } : { op: "setParameter", id, key };
    return { ...target, identity, name, index, op };
  }).sort((a, b) => Number(b.name === "Kp") - Number(a.name === "Kp"));
}

export function matchingTarget(list, field) {
  return list?.find(t => t.path === field.path && t.definition === field.definition);
}

export function goalProblem({ frequency, margin }) {
  if (frequency.trim() && !(Number.isFinite(Number(frequency)) && Number(frequency) > 0)) {
    return { key: "frequency", message: "교차 주파수에 0보다 큰 수를 입력하세요." };
  }
  if (margin.trim() && !Number.isFinite(Number(margin))) return { key: "margin", message: "위상 여유에 숫자를 입력하세요." };
}

export function tuningInput(candidate, draft) {
  const blockId = candidate.blockId;
  if (draft.goal) {
    const { frequency, margin } = draft.goal;
    if (!frequency.trim() || goalProblem(draft.goal)) return null;
    const goal = { frequency_Hz: Number(frequency) };
    if (margin.trim()) goal.phaseMargin_deg = Number(margin);
    return { blockId, goal };
  }
  const fields = tuningFields(candidate);
  const edits = fields.filter(f => Object.hasOwn(draft.values, f.identity));
  // Rebuild the applied curve from saved measurements when reopening a circuit.
  if (!edits.length && candidate.measuredTargets && fields.length && fields.some(f => matchingTarget(candidate.measuredTargets, f)?.source !== f.source)) {
    edits.push(fields[0]);
  }
  if (!edits.length) return null;
  const scope = edits[0].definition;
  const ops = [];
  for (const field of edits) {
    const text = draft.values[field.identity] ?? String(field.source);
    if (scope !== field.definition || !text.trim()) return null;
    const value = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?$/i.test(text.trim()) && Number.isFinite(Number(text))
      ? Number(text) : text;
    if (field.index === undefined) ops.push({ ...field.op, value });
    else {
      let op = ops.find(item => item.id === field.op.id && item.key === field.op.key);
      if (!op) {
        op = { ...field.op, value: [...candidate.source[field.op.key]] };
        ops.push(op);
      }
      op.value[field.index] = value;
    }
  }
  return { blockId, ops, in: scope ?? undefined };
}

export function repeatSettings(s, target) {
  const { blockId, mode, from_Hz, to_Hz, perDecade, settleCycles, cycles, jobs } = s;
  return { ...(target ? { target } : { blockId, mode }), from_Hz, to_Hz,
    ...(s.points ? { points: s.points } : { perDecade }), settleCycles, cycles, jobs, warmup_s: s.start_s,
    peak: s.peakSelection?.method === "explicit" ? s.peak : undefined,
    minSettle_s: s.settleSelection?.method === "explicit" ? s.minSettle_s : undefined };
}

export function currentPreview(reply, revision, sweepId, draft) {
  return reply?.revision === revision && reply.sweepId === sweepId && reply.draft === draft ? reply : null;
}
