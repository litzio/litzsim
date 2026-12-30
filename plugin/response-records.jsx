import React, { useEffect, useRef, useState } from "react";
import { acMessage } from "./ac-sweep.js";
import { crossingText, loadText, marginText, recordRows } from "./response.js";
import { Chevron } from "./response-parts.jsx";

const KEPT = 10;

/**
 * The kept sweeps of a circuit. One of them can take the place of the newest result, and one
 * can lie behind it as the earlier curve. A new sweep ends both choices.
 */
export function useRecords(adapter, file, session) {
  const [list, setList] = useState([]);
  const [chosen, setChosen] = useState({});
  const [error, setError] = useState(null);
  const saved = useRef(new Map());
  const { result, active } = session;
  const newest = result?.sweepId;
  useEffect(() => {
    if (!newest || active) return;
    let live = true;
    adapter.call("runs", { file, sweeps: true }).then(
      reply => { if (live) setList(recordRows(reply.sweeps).slice(0, KEPT)); }, () => { if (live) setList([]); });
    return () => { live = false; };
  }, [adapter, file, newest, active]);
  const current = chosen.newest === newest && !active ? chosen : {};

  async function read(sweepId) {
    if (sweepId === newest) return result;
    if (!saved.current.has(sweepId)) {
      const { sweep } = await adapter.call("runs", { file, sweepId });
      saved.current.set(sweepId, { ...sweep, done: true });
    }
    return saved.current.get(sweepId);
  }
  async function choose(change) {
    setError(null);
    try {
      const next = {};
      for (const [key, sweepId] of Object.entries(change)) next[key] = sweepId === null ? null : await read(sweepId);
      setChosen(old => ({ ...(old.newest === newest ? old : {}), ...next, newest }));
    } catch (failure) { setError(acMessage(failure, "기록을 읽지 못했습니다.")); }
  }
  const older = current.shown && current.shown.sweepId !== newest ? current.shown : null;
  const base = current.base !== undefined ? current.base : older ? null : session.base;
  const shown = older ? { ...session, result: older, active: false, snapshot: null, trace: null, error: null,
    loads: older.operating?.loads } : session;
  return { list, error, disabled: active, gains: sweepId => list.find(r => r.sweepId === sweepId)?.gains,
    session: { ...shown, base: base?.sweepId === shown.result?.sweepId ? null : base },
    // The shown record cannot also be the curve behind it.
    show: sweepId => choose({ shown: sweepId, ...base?.sweepId === sweepId && { base: null } }),
    overlay: sweepId => choose({ base: sweepId }) };
}

export function Records({ ui, records }) {
  const [anchor, setAnchor] = useState(null);
  const { list, session, disabled } = records;
  const loads = list.some(r => r.fixedLoad || r.periodic === "measure");
  return <>
    <ui.Button disabled={disabled || !list.length} aria-haspopup="dialog" aria-expanded={!!anchor}
      onClick={event => setAnchor(anchor ? null : event.currentTarget)}>측정 기록 {list.length || ""} <Chevron open /></ui.Button>
    <ui.Popover label="측정 기록" compact align="end" anchor={anchor} open={!!anchor} onOpenChange={open => { if (!open) setAnchor(null); }}>
      <div className="litzsim-response-records">
        <h3>측정 기록</h3>
        <table className="litzsim-response-points">
          <thead><tr><th>시각</th><th>바꾼 값</th>{loads && <th>부하</th>}<th>교차</th><th>위상 여유</th><th>겹쳐 보기</th></tr></thead>
          <tbody>{list.map(r => {
            const selected = r.sweepId === session.result?.sweepId;
            return <tr key={r.sweepId} data-selected={selected || undefined}>
              <td><ui.Button size="sm" variant="ghost" aria-pressed={selected} title={new Date(r.startedAt).toLocaleString("ko-KR")}
                onClick={() => records.show(r.sweepId)}>{r.time}</ui.Button></td>
              <td>{r.change}</td>
              {loads && <td>{r.fixedLoad ? loadText(r.fixedLoad) + " 고정" : "원본대로"}</td>}
              <td>{r.ending ?? crossingText(r.margin)}</td>
              <td>{r.ending ? "—" : marginText(r.margin, "°")}</td>
              <td><ui.Checkbox hideLabel label={r.time + " 겹쳐 보기"} disabled={selected || !!r.ending} checked={!selected && r.sweepId === session.base?.sweepId}
                onCheckedChange={checked => records.overlay(checked ? r.sweepId : null)} /></td>
            </tr>;
          })}</tbody>
        </table>
        {records.error && <div role="alert" style={{ color: "var(--id-color-danger)" }}>{records.error}</div>}
        <p className="litzsim-response-muted">이 회로의 최근 {KEPT}개를 보관합니다. 파형 실행 기록과는 따로입니다.</p>
      </div>
    </ui.Popover>
  </>;
}
