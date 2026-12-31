import React, { useEffect, useState } from "react";
import { Guidance } from "./guidance.jsx";
import { useInputFeedback } from "./response-parts.jsx";
import { editorRequest } from "./compensator.jsx";
import { conditionForm, conditionProblem, conditionSettings, hertz, quantity } from "./response.js";

export const conditionStyles = `
  .litzsim-response-conditions { font-size: var(--font-size-sm); font-variant-numeric: tabular-nums; }
  .litzsim-response-conditions { display: grid; grid-template-columns: auto 1fr; align-items: center; gap: 6px 12px; }
  .litzsim-response-conditions > span:nth-of-type(even) { display: flex; align-items: center; gap: 6px; }
  .litzsim-response-conditions [role=status] { color: var(--id-color-warning); }
  .litzsim-response-conditions h3 { grid-column: 1/-1; margin: 0 0 4px; font-size: var(--font-size-md); }
`;

function useBand(adapter, file, { value, editor, document }, result, conditions) {
  const [reply, setReply] = useState({});
  const typed = conditions && !conditionProblem(conditions) && (conditions.from_Hz?.trim() || conditions.to_Hz?.trim());
  const key = typed && value ? JSON.stringify([value, conditionSettings(result, conditions)]) : null;
  useEffect(() => {
    if (!key) return;
    let live = true;
    const settings = JSON.parse(key)[1];
    const timer = setTimeout(async () => {
      try {
        if (editor && !document) await editorRequest(adapter.channel, file, value, "tuningSource");
        const { aboveRecommendedBand } = await adapter.call("acSweepPreview", { file, expectedRevision: value, editor, settings, ...document && { document } });
        if (live) setReply({ key, above: aboveRecommendedBand });
      } catch { if (live) setReply({}); } // Starting tells what is wrong with the conditions.
    }, 200);
    return () => { live = false; clearTimeout(timer); };
  }, [adapter, file, value, editor, document, key]);
  return reply.key === key ? reply.above ?? [] : [];
}

export function Conditions({ ui, adapter, file, revision, session, conditions, setConditions, measure, anchor, error }) {
  const { settings, basePeak, selection } = session.result;
  const problem = conditions && conditionProblem(conditions);
  const feedback = useInputFeedback();
  const above = useBand(adapter, file, revision, session.result, conditions);
  const unit = Object.values(selection?.signals ?? {}).find(s => s.kind === "after")?.unit;
  const field = (key, label, placeholder) => <span style={{ width: 84 }}><ui.Input compact aria-label={label} value={conditions[key]}
    placeholder={placeholder} aria-invalid={problem === key || undefined} onChange={e => setConditions({ ...conditions, [key]: e.target.value })} /></span>;
  const run = () => { if (!problem && !session.active) measure({ conditions }); };
  return <ui.Popover label="측정 조건" anchor={anchor.current} open={!!conditions} align="end" onOpenChange={open => { if (!open) setConditions(null); }}>
    {conditions && <div className="litzsim-response-conditions" {...feedback.events} onKeyDown={e => { if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target.matches("input")) run(); }}>
      <style>{conditionStyles}</style>
      <h3>측정 조건{session.name && " · " + session.name}</h3>
      <span>주파수 (Hz)</span><span>{field("from_Hz", "시작 주파수", String(settings.from_Hz))} – {field("to_Hz", "끝 주파수", String(settings.to_Hz))}</span>
      <Guidance error={problem ? !feedback.typing && "0보다 큰 수를 입력하세요. 비우면 자동입니다." : error}
        hint={above.length > 0 && `△ 권장 대역보다 높은 점 ${above.length}개 · ${hertz(Math.min(...above))}부터`} />
      <span>측정점 수</span><span>{field("points", "측정점 수", String(settings.points ?? "자동"))}</span>
      <span>주입 크기</span><span>{field("peak", "주입 크기", "자동")}{settings.peak == null && basePeak != null &&
        <span className="litzsim-response-muted">자동 {quantity(basePeak, unit)}</span>}</span>
      <span>병렬 계산 수</span><span>{field("jobs", "병렬 계산 수", String(settings.jobs ?? "자동"))}</span>
      <span style={{ gridColumn: "1/-1", display: "flex", justifyContent: "space-between", gap: 8 }}>
        <ui.Button size="sm" variant="ghost" onClick={() => setConditions(conditionForm({ result: session.result, snapshot: {} }))}>모두 자동으로</ui.Button>
        <ui.Button size="sm" variant="default" disabled={!!problem || session.active} onClick={run}>이 조건으로 측정</ui.Button></span>
    </div>}
  </ui.Popover>;
}
