import React from "react";
import { formatValue } from "./plot.js";
import { clearNotes, clearPlan, failureText, fileName } from "./rules.js";

export const sizeText = bytes => formatValue(bytes, "B", 3);
const sum = (items, value) => items.reduce((total, item) => total + value(item), 0);

export const planSize = plans => sum(plans, plan => plan.sizeBytes);

const LEFT = {
  inUse: "다른 프로그램에서 사용 중", kept: "고정했거나 이름을 붙임", running: "진행 중", last: "마지막 실행",
  batch: "회로 실행 중이라 남긴 일괄 실행", nested: "폴더 안에 따로 실행한 결과가 있음",
  changed: "확인한 뒤 바뀜", missing: "이미 없음",
};

/** What was removed, and why the rest stayed. `failed` tells whether the user should look at it. */
export function clearedText(results) {
  const removed = sum(results, item => item.removed.length);
  const text = [removed ? `실행 ${removed}개, ${sizeText(sum(results, item => item.sizeBytes))}를 비웠습니다.` : "비운 실행이 없습니다."];
  const reasons = new Map();
  for (const { reason } of results.flatMap(item => item.left)) reasons.set(reason, (reasons.get(reason) ?? 0) + 1);
  const left = [...reasons].map(([reason, count]) => `${LEFT[reason] ?? reason} ${count}개`);
  if (left.length) text.push(`${sum([...reasons.values()], count => count)}개는 남았습니다: ${left.join(", ")}.`);
  const failed = results.filter(item => item.error);
  for (const item of failed) text.push(`${fileName(item.file)}은 비우지 못했습니다. ${failureText(item.error)}`);
  return { text: text.join(" "), failed: failed.length > 0 || reasons.size > 0 };
}

/** Clears what the dialog showed: exactly those runs, never one that ended meanwhile. */
export async function clearRuns(adapter, plans, keepLast) {
  const { results } = await adapter.call("clearRuns", { keepLast, circuits: plans.map(({ circuit, runs }) => ({
    file: circuit.file, confirmed: runs.map(({ runId, identity }) => ({ runId, identity })),
  })) });
  return results;
}

export function CheckBox({ checked, mixed = false, ...props }) {
  return <input type="checkbox" checked={checked} style={{ accentColor: "var(--id-color-accent)" }}
    ref={element => { if (element) element.indeterminate = mixed; }} {...props} />;
}

/** Asks before removing. With `onKeepLast` the choice to keep the last run is made here. */
export function ClearDialog({ ui, circuits, keepLast, onKeepLast, onClose, onConfirm }) {
  const plans = circuits.map(circuit => clearPlan(circuit, keepLast));
  const count = sum(plans, plan => plan.runs.length);
  const notes = clearNotes(plans, keepLast, Boolean(onKeepLast));
  const muted = { color: "var(--id-color-text-muted)" };
  return <ui.Dialog open onOpenChange={open => { if (!open) onClose(); }} title="실행 결과 비우기" actions={<>
    <ui.Button variant="ghost" onClick={onClose}>취소</ui.Button>
    <ui.Button variant="destructive" disabled={!count} onClick={() => onConfirm(plans.filter(plan => plan.runs.length))}>비우기</ui.Button>
  </>}>
    <div style={{ display: "grid", gap: "var(--space-2)", overflowWrap: "anywhere" }}>
      <div>{count ? <>
        {circuits.length === 1 ? fileName(circuits[0].file) : `회로 ${circuits.length}개`}의
        {` 실행 ${count}개, `}<strong>{sizeText(planSize(plans))}</strong>를 지웁니다. 되돌릴 수 없습니다.
      </> : "지울 실행이 없습니다."}
        {notes.removed && <div>{notes.removed}</div>}
        {notes.kept && <div style={muted}>{notes.kept}</div>}
      </div>
      {onKeepLast && <div>
        <label style={{ display: "inline-flex", alignItems: "center", gap: "var(--space-1)" }}>
          <CheckBox checked={keepLast} onChange={event => onKeepLast(event.target.checked)} />마지막 실행 남기기
        </label>
        <div style={{ ...muted, fontSize: "var(--font-size-sm)" }}>끄면 마지막 파형도 지워져 다시 실행해야 볼 수 있습니다.</div>
      </div>}
    </div>
  </ui.Dialog>;
}
