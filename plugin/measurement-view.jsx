import React from "react";
import { Icon } from "./properties.jsx";
import { partLabel } from "./parts.js";
import { measurementLookup, measurementRows, recordingExclusionText, signalActions } from "./rules.js";

const border = "var(--border-width) solid var(--id-color-border)";
const list = { display: "grid", gap: "var(--space-1)", margin: 0, padding: 0, listStyle: "none" };
const row = { padding: "var(--space-2) 0", borderBottom: border };
const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };

const inline = { display: "flex", alignItems: "center", gap: "var(--space-1)", minWidth: 0 };

function SignalPopover({ ui, menu, close, addSignal }) {
  const { anchor, label, targets, error } = menu;
  const [selected, setSelected] = React.useState(null);
  const actions = signalActions(targets, (name, graphId) => {
    close();
    addSignal(targets, name, graphId);
  })[0]?.children;
  const note = error || (!targets ? "신호를 확인하고 있습니다." : !targets.runId
    ? "회로를 실행하면 신호를 넣을 수 있습니다."
    : !actions && "지금 보는 결과에 없는 신호입니다. 다시 실행하면 넣을 수 있습니다.");
  return <ui.Popover anchor={anchor} open compact side="right" align="start" label={label}
    onOpenChange={open => { if (!open) close(); }}>
    <div style={{ display: "grid", maxWidth: "min(320px, 65vw)", maxHeight: "60vh", overflow: "auto",
      overflowWrap: "anywhere", padding: "var(--space-1)", gap: "var(--space-1)" }} onKeyDown={event => {
      if (event.key === "Escape") { event.stopPropagation(); close(); }
    }}>
      <strong>{selected?.label || (targets?.names.length > 1 ? "신호 선택" : targets?.title || label)}</strong>
      {note ? <span role="status" style={muted}>{note}</span> :
        (selected?.children ?? actions).map((action, index) => <ui.Button key={action.id} autoFocus={!index}
          size="sm" variant="ghost" style={{ justifyContent: "start", whiteSpace: "normal", height: "auto",
            minHeight: "var(--size-control-compact)" }} disabled={action.disabled}
          onClick={action.children ? () => setSelected(action) : action.run}>{action.label}</ui.Button>)}
    </div>
  </ui.Popover>;
}

export function MeasurementView({ ui, sheet, recordings, busy, jumpToPart, edit, setHover, configuredRecordings, revealTarget,
  loadSignals, addSignal }) {
  const [menu, setMenu] = React.useState(null);
  const prefix = sheet.scope ? sheet.trail.map(({ id }) => id).join("/") + "/" : "";
  const lookup = React.useMemo(measurementLookup, [sheet.rootDocument, prefix, busy]);
  if (menu && menu.lookup !== lookup) setMenu(null);
  function close() {
    lookup.cancel();
    setMenu(null);
    menu.anchor.focus({ preventScroll: true });
  }
  function addButton(partPath, quantity, text) {
    const label = text + (quantity === "current" ? "를" : quantity ? "을" : " 신호를") + " 그래프에 추가";
    const expanded = menu?.label === label;
    return <ui.Button size="icon" variant="ghost" aria-label={label} title={label} aria-haspopup="dialog"
      aria-expanded={expanded} aria-disabled={busy} style={{ flex: "none", width: "var(--size-control-compact)", height: "var(--size-control-compact)" }}
      onClick={event => {
        if (busy) return;
        if (expanded) return close();
        const button = { lookup, anchor: event.currentTarget, label, partPath, quantity };
        setMenu(button);
        lookup.open(button, loadSignals, result => setMenu(current => current === button ? result : current));
      }}><Icon name="plus" size={16} /></ui.Button>;
  }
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
  const nested = sheet.scope ? [] : Object.entries(configuredRecordings ?? {}).filter(([path]) => path.includes("/"));
  const hover = id => ({ onMouseEnter: () => setHover(id), onMouseLeave: () => setHover(null) });
  const partLink = (id, type) => <ui.Button type="button" size="sm" variant="ghost"
    style={{ justifyContent: "start", paddingInline: 0, minWidth: 0, maxWidth: "100%", height: "auto",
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
        <div role="group" aria-label={id + " 기록"} style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-2)" }}>
          {quantities.map(({ key, label, enabled }) => <div key={key} style={inline}>
            <label style={inline}>
              <input type="checkbox" checked={enabled} disabled={busy} onChange={event => {
                setChangedIds(previous => previous.includes(id) ? previous : [...previous, id]);
                edit([{ op: "setRecording", id, quantity: key, enabled: event.target.checked }]);
              }} />
              {label}
            </label>
            {enabled && addButton(prefix + id, key, prefix + id + " " + label)}
          </div>)}
        </div>
      </li>)}
    </ul> : <span style={muted}>소자 속성에서 기록할 양을 켤 수 있습니다.</span>}
    <h4 style={{ margin: "var(--space-3) 0 0" }}>항상 기록되는 계측기</h4>
    {recordings.meters.length ? <ul aria-label="항상 기록되는 계측기" style={list}>
      {recordings.meters.map(({ id, type }) => <li key={id} style={row} {...hover(id)}>
        <div style={inline}>{partLink(id, type)}{addButton(prefix + id, null, prefix + id)}</div>
        {stateNote(partState(id))}
      </li>)}
    </ul> : <span style={muted}>놓인 계측기가 없습니다.</span>}
    {nested.length > 0 && <>
      <h4 style={{ margin: "var(--space-3) 0 0" }}>서브회로 기록</h4>
      <ul aria-label="서브회로 기록" style={list}>{nested.map(([path, state]) => <li key={path}>
        <div style={inline}>
          <ui.Button size="sm" variant="ghost" style={{ ...muted, minWidth: 0, whiteSpace: "normal", height: "auto", overflowWrap: "anywhere" }}
            disabled={busy} onClick={() => revealTarget(path)}>{path}</ui.Button>
          {addButton(path, null, path)}
        </div>
        {stateNote(state)}
      </li>)}</ul>
    </>}
    {menu && <SignalPopover key={menu.label} ui={ui} menu={menu} close={close} addSignal={addSignal} />}
  </>;
}
