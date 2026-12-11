import React from "react";
import { partLabel } from "./parts.js";
import { measurementRows, recordingExclusionText } from "./rules.js";

const border = "var(--border-width) solid var(--id-color-border)";
const list = { display: "grid", gap: "var(--space-1)", margin: 0, padding: 0, listStyle: "none" };
const row = { padding: "var(--space-2) 0", borderBottom: border };
const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };

export function MeasurementView({ ui, sheet, recordings, busy, jumpToPart, edit, setHover, configuredRecordings, revealTarget }) {
  const [changedIds, setChangedIds] = React.useState([]);
  React.useLayoutEffect(() => () => setHover(null), [setHover]);
  const parts = measurementRows(sheet, recordings, changedIds);
  const inDisabledBlock = sheet.trail.some(({ id }, index) => {
    const parent = index ? sheet.rootDocument.subcircuits[sheet.trail[index - 1].definition] : sheet.rootDocument;
    return parent.parts[id]?.state === "disabled";
  });
  const stateNote = state => {
    const note = recordingExclusionText(state);
    return note && <div style={muted}>{note}</div>;
  };
  const partState = id => inDisabledBlock ? "disabled" : sheet.document.parts[id]?.state;
  const prefix = sheet.scope ? sheet.trail.map(({ id }) => id).join("/") + "/" : "";
  const nested = sheet.scope ? [] : Object.entries(configuredRecordings ?? {}).filter(([path]) => path.includes("/"));
  const hover = id => ({ onMouseEnter: () => setHover(id), onMouseLeave: () => setHover(null) });
  const partLink = (id, type) => <ui.Button type="button" size="sm" variant="ghost"
    style={{ justifyContent: "start", paddingInline: 0, maxWidth: "100%", height: "auto",
      minHeight: "var(--size-control-compact)", whiteSpace: "normal", overflowWrap: "anywhere" }}
    onClick={() => { setHover(null); jumpToPart(id); }}>
    <span>{prefix}{id} <span style={muted}>· {partLabel(type)}</span></span>
  </ui.Button>;
  return <>
    <h3 style={{ margin: 0 }} {...hover(true)}>측정 신호</h3>
    <h4 style={{ margin: 0 }}>소자 기록</h4>
    {parts.length ? <ul aria-label="소자 기록" style={list}>
      {parts.map(({ id, type, quantities }) => <li key={id} style={row} {...hover(id)}>
        {partLink(id, type)}
        {stateNote(partState(id))}
        <div role="group" aria-label={id + " 기록"} style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-3)" }}>
          {quantities.map(({ key, label, enabled }) => <label key={key}
            style={{ display: "inline-flex", alignItems: "center", gap: "var(--space-1)" }}>
            <input type="checkbox" checked={enabled} disabled={busy} onChange={event => {
              setChangedIds(previous => previous.includes(id) ? previous : [...previous, id]);
              edit([{ op: "setRecording", id, quantity: key, enabled: event.target.checked }]);
            }} />
            {label}
          </label>)}
        </div>
      </li>)}
    </ul> : <span style={muted}>소자 속성에서 기록할 양을 켤 수 있습니다.</span>}
    <h4 style={{ margin: "var(--space-3) 0 0" }}>항상 기록되는 계측기</h4>
    {recordings.meters.length ? <ul aria-label="항상 기록되는 계측기" style={list}>
      {recordings.meters.map(({ id, type }) => <li key={id} style={row} {...hover(id)}>{partLink(id, type)}{stateNote(partState(id))}</li>)}
    </ul> : <span style={muted}>놓인 계측기가 없습니다.</span>}
    {nested.length > 0 && <>
      <h4 style={{ margin: "var(--space-3) 0 0" }}>서브회로 기록</h4>
      <ul aria-label="서브회로 기록" style={list}>{nested.map(([path, state]) => <li key={path}>
        <ui.Button size="sm" variant="ghost" style={{ ...muted, maxWidth: "100%", whiteSpace: "normal", height: "auto" }}
          disabled={busy} onClick={() => revealTarget(path)}>{path}</ui.Button>
        {stateNote(state)}
      </li>)}</ul>
    </>}
  </>;
}
