import React from "react";
import { pickerStart } from "./editor-commands.js";
import { CheckBox, ClearDialog, clearRuns, clearedText, planSize, sizeText } from "./run-clear.jsx";
import { clearNotes, clearPlan, failureText, fileName, postSignal } from "./rules.js";

const REMOVABLE = "고정하거나 이름을 붙인 실행, 진행 중인 실행처럼 비울 수 없는 실행은 뺀 크기입니다.";
const FILE_STATES = {
  missing: ["회로 파일 없음", "결과 옆에 회로 파일이 없습니다. 마지막 실행도 함께 비웁니다."],
  unknown: ["회로 파일 확인 불가", "이 폴더에 회로 파일이 없지만 결과 폴더가 다른 위치에 연결되어 있거나 파일을 읽을 수 없어, 지운 회로인지 알 수 없습니다. 마지막 실행은 남길 수 있습니다."],
};

const problemText = ({ error }) => ["runFolderLinked", "runFolderMismatch"].includes(error.code) ? error.message : failureText(error);
const lastFolder = directory => directory.split(/[\\/]/).filter(Boolean).at(-1) ?? directory;

function searchText({ stopped, found, added, unread, skipped }) {
  return [
    stopped && "찾기를 중지했습니다.",
    !found && "실행 결과가 있는 폴더를 찾지 못했습니다.",
    added > 0 && `실행 결과가 있는 폴더 ${added}개를 더했습니다.`,
    !added && found > skipped && `찾은 폴더 ${found - skipped}개는 이미 목록에 있습니다.`,
    unread > 0 && `폴더 ${unread}개는 읽지 못했습니다.`,
    skipped > 0 && `폴더 ${skipped}개는 목록에 저장하지 못했습니다.`,
  ].filter(Boolean).join(" ");
}

/** The runs of every circuit the plugin knows, largest first. It is read when opened and after a change. */
export function RunStorage({ ui, adapter, matches, filtered, stamp }) {
  const [stored, setStored] = React.useState(null);
  const [selected, setSelected] = React.useState(() => new Set());
  const [keepLast, setKeepLast] = React.useState(true);
  const [busy, setBusy] = React.useState("list");
  const [search, setSearch] = React.useState(null);
  const [message, setMessage] = React.useState(null);
  const [asking, setAsking] = React.useState(null);
  const live = React.useRef({ closed: false, search: null }).current;

  const read = async () => {
    setBusy("list");
    const listed = await adapter.call("runStorage");
    if (!live.closed) setStored(listed);
  };
  /** One job at a time. A failure stays visible until the next job. */
  const job = async task => {
    setMessage(null);
    try {
      await task();
    } catch (failure) {
      if (!live.closed) setMessage({ text: failureText(failure), failed: true });
    } finally {
      if (!live.closed) {
        setBusy(null);
        setSearch(null);
      }
    }
  };
  React.useEffect(() => {
    live.closed = false;
    void job(read);
    return () => {
      live.closed = true;
      if (live.search) adapter.call("stopRunFolderSearch", { id: live.search }).catch(() => {});
    };
  }, [adapter]);

  const circuits = stored?.circuits ?? [];
  const plans = circuits.map(circuit => clearPlan(circuit, keepLast));
  const visible = plans.filter(({ circuit }) => matches(circuit.circuit, ...circuit.directories));
  const chosen = plans.filter(plan => plan.runs.length && selected.has(plan.circuit.key));
  const choosable = visible.filter(plan => plan.runs.length);
  const allChosen = choosable.length > 0 && choosable.every(plan => selected.has(plan.circuit.key));
  const toggle = (keys, on) => setSelected(current => {
    const next = new Set(current);
    for (const key of keys) on ? next.add(key) : next.delete(key);
    return next;
  });

  function clear(plans) {
    setAsking(null);
    void job(async () => {
      setBusy("clear");
      const results = await clearRuns(adapter, plans, keepLast);
      for (const { file, removed } of results) if (removed.length) postSignal(adapter.channel, { type: "runsRemoved", file });
      if (live.closed) return;
      setSelected(new Set());
      setMessage(clearedText(results));
      await read();
    });
  }

  function find() {
    void job(async () => {
      const directory = await adapter.pickFolder((await pickerStart(adapter)).directory);
      if (!directory || live.closed) return;
      setBusy("search");
      const { id } = await adapter.call("searchRunFolders", { directory });
      live.search = id;
      try {
        for (;;) {
          const state = await adapter.call("readRunFolderSearch", { id });
          if (live.closed) return;
          setSearch(state);
          if (state.done) {
            setMessage({ text: searchText(state), failed: state.skipped > 0 });
            break;
          }
        }
      } finally {
        live.search = null;
      }
      await read();
    });
  }

  const total = `회로 ${circuits.length}개 · 실행 ${circuits.reduce((sum, row) => sum + row.runs, 0)}개 · ${sizeText(circuits.reduce((sum, row) => sum + row.sizeBytes, 0))}`;
  const status = busy === "clear" ? "비우는 중…"
    : busy === "search" ? `폴더 ${search?.visited ?? 0}개를 확인했습니다. 실행 결과가 있는 폴더 ${search?.found ?? 0}개를 찾았습니다.`
    : chosen.length ? `회로 ${chosen.length}개 선택` : message?.text ?? (circuits.length ? "비울 회로를 선택하세요." : "");
  return <>
    <div className="bar">
      <strong>실행 결과{stored && <span className="count">{total}</span>}</strong>
      <div className="storage-tools">
        <label><CheckBox checked={keepLast} disabled={busy === "clear"} onChange={event => setKeepLast(event.target.checked)} />회로마다 마지막 실행 남기기</label>
        {busy === "search"
          ? <ui.Button size="sm" disabled={!live.search} onClick={() => adapter.call("stopRunFolderSearch", { id: live.search }).catch(() => {})}>찾기 중지</ui.Button>
          : <ui.Button size="sm" disabled={Boolean(busy)} title="목록에 없는 폴더의 실행 결과를 찾아 더합니다." onClick={find}>폴더에서 찾기…</ui.Button>}
      </div>
    </div>
    <div className="list storage-list" aria-label="실행 결과 목록" aria-busy={Boolean(busy)}>
      {visible.length > 0 && <table className="storage" aria-label="회로별 실행 결과">
        <thead><tr>
          <th><CheckBox aria-label="모두 선택" checked={allChosen} mixed={!allChosen && chosen.length > 0} disabled={!choosable.length || Boolean(busy)}
            onChange={event => toggle(choosable.map(plan => plan.circuit.key), event.target.checked)} /></th>
          <th>회로</th><th className="secondary">폴더</th><th className="secondary">마지막 실행</th>
          <th className="number secondary">실행</th><th className="number">전체</th>
          <th className="number" title={REMOVABLE}>비울 수 있음 ⓘ</th>
        </tr></thead>
        <tbody>{visible.map(plan => {
          const { circuit, runs, sizeBytes } = plan;
          const name = fileName(circuit.file);
          const on = runs.length > 0 && selected.has(circuit.key);
          const paths = circuit.directories.join("\n");
          const [label, reason] = FILE_STATES[circuit.fileState] ?? [];
          return <tr key={circuit.key} data-picked={on ? "" : undefined} data-choosable={runs.length ? "" : undefined}
            onClick={() => { if (runs.length && !busy) toggle([circuit.key], !on); }}>
            {/* A click on the box, or the space bar, reaches the row. */}
            <td><CheckBox aria-label={`${name} 선택`} checked={on} disabled={!runs.length || Boolean(busy)} onChange={() => {}} /></td>
            <td title={name}><div className="storage-name"><span>{name}</span>
              {label && <span className="file-state" title={reason}>{label}</span>}</div>
              <span className="narrow-info muted" title={paths}>{circuit.folder} · {stamp(circuit.lastStartedAt)} · 실행 {circuit.runs}개</span></td>
            <td className="secondary muted" title={paths}>{circuit.folder}</td>
            <td className="secondary muted">{stamp(circuit.lastStartedAt)}</td>
            <td className="number secondary muted">{circuit.runs}</td>
            <td className="number muted">{sizeText(circuit.sizeBytes)}</td>
            <td className="number" title={clearNotes([plan], keepLast).kept || undefined}>{runs.length ? sizeText(sizeBytes) : <span className="muted">—</span>}</td>
          </tr>;
        })}</tbody>
      </table>}
      {!visible.length && <p className="note">{!stored ? busy ? "실행 결과를 확인하는 중…" : ""
        : filtered && circuits.length ? "일치하는 회로가 없습니다." : "실행 결과가 없습니다."}</p>}
      {stored?.problems.map((problem, index) => <p key={index} className="note" title={problem.directory}>
        {[lastFolder(problem.directory), problem.folder, problem.runId].filter(Boolean).join(" / ")}: {problemText(problem)}</p>)}
    </div>
    <div className="foot">
      <span role="status" className={!chosen.length && message?.failed && !busy ? "failed" : "muted"}>{status}</span>
      <ui.Button size="sm" variant="default" disabled={!chosen.length || Boolean(busy)} onClick={() => setAsking(chosen.map(plan => plan.circuit))}>
        {chosen.length ? `비우기 · ${sizeText(planSize(chosen))}…` : "비우기…"}</ui.Button>
    </div>
    {asking && <ClearDialog ui={ui} circuits={asking} keepLast={keepLast} onClose={() => setAsking(null)} onConfirm={clear} />}
  </>;
}
