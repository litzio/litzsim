import React from "react";
import { RECORDING_LABELS, partLabel } from "./parts.js";
import { RECORDING_QUANTITIES } from "./rules.js";

const styles = {
  group: { display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  groupTitle: { margin: 0, fontSize: "var(--font-size-xs)", fontWeight: "var(--font-weight-semibold)" },
  fact: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
};

export function RecordedSignals({ ui, recordings, busy, jumpToPart, stopRecording, setHover }) {
  React.useLayoutEffect(() => () => setHover(null), [setHover]);
  const { configurable, meters } = recordings;
  const onHover = id => ({
    onMouseEnter: () => setHover(id),
    onMouseLeave: () => setHover(null),
  });
  const listStyle = { ...styles.group, margin: 0, padding: 0, listStyle: "none" };
  return <section aria-label="기록 중인 신호" style={styles.group}>
    <h4 style={{ margin: 0 }} {...onHover(true)}>기록 중인 신호</h4>
    {configurable.length > 0 && <ul aria-label="소자 기록" style={listStyle}>
      {configurable.map(({ id, quantities }) => <li key={id} style={styles.fact} {...onHover(id)}>
        <ui.Button size="sm" variant="ghost" style={{ alignSelf: "start", maxWidth: "100%", overflowWrap: "anywhere", whiteSpace: "normal" }}
          onClick={() => jumpToPart(id, { focusCanvas: true })}>{id} · {quantities.map(quantity => RECORDING_QUANTITIES[quantity].label).join("·")}</ui.Button>
        <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-1)" }}>
          {quantities.map(quantity => <ui.Button key={quantity} size="sm" variant="ghost" disabled={busy}
            aria-label={`${id} ${RECORDING_LABELS[quantity]} 해제`}
            onClick={() => stopRecording(id, quantity)}>{RECORDING_QUANTITIES[quantity].label} 해제</ui.Button>)}
        </div>
      </li>)}
    </ul>}
    {meters.length > 0 && <>
      <div style={{ ...styles.groupTitle, color: "var(--id-color-text-muted)" }}>항상 기록되는 계측기</div>
      <ul aria-label="항상 기록되는 계측기" style={listStyle}>
        {meters.map(({ id, type }) => <li key={id} {...onHover(id)}>
          <ui.Button size="sm" variant="ghost" style={{ maxWidth: "100%", overflowWrap: "anywhere", whiteSpace: "normal" }}
            onClick={() => jumpToPart(id, { focusCanvas: true })}>{id} · {partLabel(type)}</ui.Button>
        </li>)}
      </ul>
    </>}
    {!configurable.length && !meters.length && <span style={{ fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" }}>
      기록 중인 신호가 없습니다.
    </span>}
  </section>;
}
