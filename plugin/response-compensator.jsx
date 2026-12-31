import React, { useEffect, useState } from "react";
import { acMessage } from "./ac-sweep.js";
import { blockGains, goalProblem, matchingTarget, tuningFields } from "./compensator.js";
import { editorRequest } from "./compensator.jsx";
import { Guidance, ellipsis } from "./guidance.jsx";
import { ValueInput } from "./response-parts.jsx";
import { stepMessage } from "./step-response.js";

const plain = n => Number.isFinite(n) ? String(Number(n.toPrecision(7))) : "";
const kinds = { pi: "PI", gain: "이득", transferFunction: "전달함수" };

/** The gains written in the circuit now, for the time before the core offers its candidates. */
function useWrittenGains(adapter, file, { value, editor }, blockId) {
  const [read, setRead] = useState({});
  const key = value && blockId ? value + " " + blockId : null;
  useEffect(() => {
    if (!key) return;
    let live = true;
    const gains = editor ? editorRequest(adapter.channel, file, value, "blockGains", { blockId })
      : adapter.call("inspect", { file, only: "document" }).then(({ document }) => blockGains(document, blockId));
    // Without them the row still names the block.
    gains.catch(() => null).then(gains => { if (live) setRead({ key, gains }); });
    return () => { live = false; };
  }, [adapter, file, value, editor, key, blockId]);
  return read.key === key ? read.gains : null;
}

/**
 * One row: the block, its values, and the button that applies them. With `measure` the same press
 * measures again. The step response and the Bode plot share one draft of these values.
 */
export function ResponseCompensator({ ui, adapter, file, revision, tuning, blockId, waiting, measure, advice, feedback }) {
  const { candidates, candidate, draft, preview, applied, change, editor, error, stepLoop } = tuning;
  const [measuring, setMeasuring] = useState(false);
  const written = useWrittenGains(adapter, file, revision, candidate && !waiting ? null : blockId);
  const goal = !waiting && tuning.measurement && draft.goal;
  const problem = goal && goalProblem(goal);
  const range = preview?.phaseMarginRange_deg ?? error?.phaseMarginRange_deg;
  const fields = candidate && !waiting ? tuningFields(candidate) : [];
  const solved = f => matchingTarget(preview?.draftTargets, f);
  const scope = fields.find(f => Object.hasOwn(draft.values, f.identity));
  const locked = waiting || tuning.busy || measuring;
  const ready = !!preview?.ops?.length && preview.draftRevision !== tuning.catalog.revision;
  const lost = !waiting && tuning.active && draft.blockId && !candidate;
  const text = stepLoop ? stepMessage : acMessage;
  const excluded = (tuning.catalog.excluded ?? []).filter(e => !blockId || blockId === e.blockId)
    .map(e => e.blockId + " · " + acMessage(e));
  const messages = waiting ? [] : [error && text(error), ...(error?.paths ?? []), ...(error?.relatedIds ?? []), problem?.message,
    ...(preview?.warningMessages ?? []), !candidates.length && tuning.catalog.advisoryMessage,
    ...excluded].filter(Boolean);
  if (!waiting && !stepLoop && tuning.active && !candidates.length && !messages.length) messages.push("이 루프에는 조정할 수 있는 보상기가 없습니다.");

  const results = goal ? [
    preview?.ops && fields.map(f => f.name + " " + plain(solved(f)?.value)).join(" · "),
    range && `가능 ${range.min.toFixed(1)}–${range.max.toFixed(1)}°`,
    preview?.goalCrossing && preview.gainCrossings.length > 1 && `${preview.goalCrossing}번째 교차`,
  ] : fields.map(f => {
    const value = draft.values[f.identity] ?? String(f.source);
    const calculated = solved(f) ?? (!Object.hasOwn(draft.values, f.identity) ? f : null);
    return calculated && Number(value) !== calculated.value && f.name + " = " + plain(calculated.value);
  });
  const hint = results.filter(Boolean).join(" · ");
  const issue = !feedback.typing && (error || problem) && messages[0];
  const info = [...messages, hint].filter(Boolean);
  const note = advice && <span role="note" title={advice} style={{ ...ellipsis, color: "var(--id-color-warning)" }}>△ {advice}</span>;
  async function apply() {
    setMeasuring(true);
    try {
      if (applied || await tuning.command("applyTuning")) await measure?.();
    } finally { setMeasuring(false); }
  }
  function direct() {
    const values = {};
    if (preview?.ops) for (const f of fields) if (solved(f) && solved(f).source !== f.source) values[f.identity] = String(solved(f).source);
    change({ values });
  }
  function onKeyDown(event) {
    if (event.key === "Enter" && !event.nativeEvent.isComposing && event.target.matches("input") && ready && editor && !locked) apply();
  }
  const goalInput = (key, label, unit) => <label>{label}
    <ValueInput ui={ui} aria-label={"목표 " + label} value={goal[key]} disabled={locked} aria-invalid={problem?.key === key || undefined}
      onChange={e => change({ values: {}, goal: { ...goal, [key]: e.target.value } })} />{unit}</label>;
  const name = candidate?.blockId ?? blockId;
  const period = candidate?.block.values.period_s;
  const nearby = candidate && [[...candidate.before, candidate.blockId, ...candidate.after].join(" → "), kinds[candidate.block.type],
    period && plain(period * 1e6) + " µs"].filter(Boolean).join(" · ");
  return <div className="litzsim-response-row litzsim-response-compensator" {...feedback.events} onKeyDown={onKeyDown}>
    {candidates.length > 1 && !waiting
      ? <span style={{ width: 150 }}><ui.Select compact hideLabel label="보상기 선택" placeholder="보상기 선택" disabled={locked}
        value={candidate?.blockId ?? ""} options={candidates.map(c => ({ value: c.blockId, label: c.blockId + " · " + kinds[c.block.type] }))}
        onValueChange={blockId => change({ blockId, values: {} })} /></span>
      : name && <ui.Button size="sm" variant="ghost" disabled={!candidate} title={nearby && "회로에서 보기 · " + nearby}
        style={{ paddingInline: 0 }}
        onClick={() => tuning.locate(name)}><b>{name}</b></ui.Button>}
    {lost && <ui.Button size="sm" variant="ghost" onClick={() => change({ blockId: undefined, values: {} })}>{draft.blockId} 사용 불가 · 원래대로</ui.Button>}
    {!fields.length && !lost && written && Object.entries(written).map(([name, value]) => <label key={name}>{name}
      <ValueInput ui={ui} aria-label={name} value={value} disabled /></label>)}
    {goal ? <>
      {goalInput("frequency", "교차", "Hz")}
      {candidate?.block.type === "pi" && goalInput("margin", "위상 여유", "°")}
    </> : fields.map(f => {
      const old = matchingTarget(candidate.measuredTargets, f) ?? f;
      const value = draft.values[f.identity] ?? String(f.source);
      return <label key={f.identity} title={[f.definition, f.path, ...(f.uses ?? []), (stepLoop ? "지금 값 " : "측정한 값 ") + plain(old.value)].filter(Boolean).join(" · ")}>{f.name}
        <ValueInput ui={ui} aria-label={f.name} value={value} disabled={locked || !!scope && scope.definition !== f.definition}
          onChange={e => change({ values: { ...draft.values, [f.identity]: e.target.value } })} />
      </label>;
    })}
    {!goal && fields.length > 0 && tuning.measurement && <ui.Button size="sm" variant="ghost" disabled={locked}
      onClick={() => change({ values: {}, goal: { frequency: "", margin: "" } })}>목표로 구하기</ui.Button>}
    <span className="litzsim-response-end">
      {goal ? <ui.Button size="sm" variant="ghost" disabled={locked} onClick={direct}>직접 입력</ui.Button>
        : <ui.Button size="sm" variant="ghost" disabled={locked || !Object.keys(draft.values).length}
          onClick={() => change({ values: {} })}>원래대로</ui.Button>}
      <ui.Button size="sm" variant="default" style={{ minWidth: measure ? 116 : 82 }} disabled={locked || !editor || !ready && !(applied && measure)} onClick={apply}
        title={editor ? undefined : "적용하려면 회로 탭을 여세요."}>{!measure ? applied ? "적용됨" : "회로에 적용" : applied ? "적용됨 · 다시 측정" : "적용하고 다시 측정"}</ui.Button>
    </span>
    {info.length > 1 && !feedback.typing ? <details style={{ color: issue ? "var(--id-color-danger)" : "var(--id-color-warning)" }}>
      <summary><span title={info.join(" · ")}>{info[0]} 외 {info.length - 1}개</span>{note}</summary>
      {info.slice(1).map(message => <div key={message}>{message}</div>)}
    </details> : <Guidance error={issue} hint={error || problem ? hint : info[0]}>
      {note}
    </Guidance>}
  </div>;
}
