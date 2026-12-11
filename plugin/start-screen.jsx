import React from "react";
import css from "./start-screen.css";
import { formatSI } from "./parts.js";
import { circuitFolder, failureText, fileName } from "./rules.js";
import { activeRun } from "./run-progress.js";
import { Schematic, contentBounds } from "./schematic.jsx";

const date = new Intl.DateTimeFormat("ko-KR", {
  month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23",
});
const startTime = new Intl.DateTimeFormat("ko-KR", {
  hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
});
const statusLabels = {
  completed: "완료", failed: "실행 실패", canceled: "중지됨", running: "실행 중", stopping: "중지하는 중",
};
const previewWires = new Set();
const hasWave = run => Boolean(run?.channels?.length);
const stamp = modified => modified === null ? "—" : date.format(modified);

async function readRuns(adapter, entry) {
  try {
    const { runs } = await adapter.call("runs", { file: entry.file });
    return { ...entry, runs: runs.filter(run => run.circuit === fileName(entry.file)) };
  } catch {
    return { ...entry, runs: [], runsUnavailable: true };
  }
}

async function refreshRuns(adapter, entry, previous, force) {
  if (force || !previous || previous.runsUnavailable || entry.runsStamp !== previous.runsStamp) {
    return readRuns(adapter, entry);
  }
  const { runs } = previous;
  const run = runs[0];
  if (!activeRun(run)) return { ...entry, runs };
  try {
    const status = await adapter.call("status", { file: entry.file, runId: run.runId });
    if (!activeRun(status) || (!hasWave(run) && status.writtenTime != null)) return readRuns(adapter, entry);
    return { ...entry, runs: [{ ...run, ...status }, ...runs.slice(1)] };
  } catch {
    return readRuns(adapter, entry);
  }
}

function useRecents(adapter) {
  const [entries, setEntries] = React.useState(null);
  const [error, setError] = React.useState("");

  React.useEffect(() => {
    let live = true;
    let loading = false;
    let force = true;
    let timer;
    let previous = new Map();
    async function refresh() {
      if (loading) return;
      clearTimeout(timer);
      loading = true;
      const refreshAll = force;
      force = false;
      try {
        const { entries } = await adapter.call("listRecentCircuits");
        if (!live) return;
        const refreshed = await Promise.all(entries.map(entry =>
          refreshRuns(adapter, entry, previous.get(entry.file), refreshAll)));
        if (!live) return;
        previous = new Map(refreshed.map(entry => [entry.file, entry]));
        setEntries(refreshed);
        setError("");
      } catch (failure) {
        if (live) setError(failureText(failure));
      } finally {
        loading = false;
        if (live) timer = setTimeout(refresh, force ? 0 : 1500);
      }
    }
    function onFocus() {
      force = true;
      refresh();
    }
    refresh();
    window.addEventListener("focus", onFocus);
    return () => {
      live = false;
      clearTimeout(timer);
      window.removeEventListener("focus", onFocus);
    };
  }, [adapter]);

  return { entries, error };
}

function useDrawing(adapter, file, isRecent, modified) {
  const [drawing, setDrawing] = React.useState(null);
  React.useEffect(() => {
    if (!file) return undefined;
    let live = true;
    const read = async () => {
      const opened = isRecent
        ? await adapter.call("inspect", { file, only: "document" })
        : await adapter.call("inspectExample", { example: file });
      if (!live) return;
      const layout = await adapter.call("layout", { document: opened.document });
      if (live) setDrawing({ file, isRecent, modified, layout, parts: opened.document.parts });
    };
    read().catch(failure => {
      if (live) setDrawing({ file, isRecent, modified, error: failureText(failure) });
    });
    return () => { live = false; };
  }, [adapter, file, isRecent, modified]);
  return drawing && drawing.file === file && drawing.isRecent === isRecent && drawing.modified === modified
    ? drawing : null;
}

function RunState({ run }) {
  if (!run) return <span className="muted">실행 없음</span>;
  const progress = run.stopTime > 0 && Number.isFinite(run.simulatedTime)
    ? Math.min(99, Math.max(0, Math.floor(run.simulatedTime / run.stopTime * 100))) : null;
  const detail = run.state === "running" && progress !== null ? ` ${progress}%`
    : run.state === "failed" && run.error?.targetId ? ` · ${run.error.targetId}`
    : run.pinned ? " · 고정" : "";
  const label = (statusLabels[run.state] ?? "상태 확인 중") + detail;
  return <span className={`run-state ${run.state}`} title={label}>
    <span className="status-text">{label}</span>
  </span>;
}

function Preview({ drawing, bypassCatalog }) {
  const ref = React.useRef(null);
  const [size, setSize] = React.useState([1, 1]);
  React.useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      setSize([entry.contentRect.width, entry.contentRect.height]);
    });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, []);
  const bounds = React.useMemo(() => drawing?.layout && contentBounds(drawing.layout), [drawing]);
  const view = bounds && {
    x: bounds.min[0] - 36, y: bounds.min[1] - 36,
    width: bounds.max[0] - bounds.min[0] + 72, height: bounds.max[1] - bounds.min[1] + 72,
  };
  return <div className="canvas" ref={ref}>
    {view ? <Schematic layout={drawing.layout} parts={drawing.parts} bypassCatalog={bypassCatalog}
      view={view} zoom={Math.min(size[0] / view.width, size[1] / view.height, 1.3)}
      selectedIds={[]} selectedWires={previewWires} showNames showGrid />
      : drawing?.error ? <span className="note" role="alert">{drawing.error}</span>
      : <span className="muted">{drawing ? "빈 도면" : "도면 불러오는 중…"}</span>}
  </div>;
}

function RailIcon({ recent }) {
  // Lucide 1.47.0: Clock / Grid2X2, shared with the Host's icon family.
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2"
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {recent ? <><circle cx="12" cy="12" r="10" /><path d="M12 6v6l4 2" /></>
      : <><path d="M12 3v18M3 12h18" /><rect x="3" y="3" width="18" height="18" rx="2" /></>}
  </svg>;
}

function RunActions({ ui, run, active, pending, onWave, onStop }) {
  return <div className="actions">
    <ui.Button size="sm" disabled={!hasWave(run)} onClick={onWave}>파형</ui.Button>
    {activeRun(active) && <ui.Button size="sm" disabled={pending || active.state === "stopping"} onClick={onStop}>중지</ui.Button>}
  </div>;
}

function RecentTable({ ui, rows, selected, pick, openCircuit, openWave, stop, stopping }) {
  return <table className="recent" aria-label="최근 회로">
    <thead><tr><th>회로</th><th className="secondary">폴더</th><th>최근 실행 상태</th>
      <th className="secondary">수정 시각</th><th>열기 · 중지</th></tr></thead>
    <tbody>{rows.map(row => {
      const latest = row.runs[0];
      const playable = row.runs.find(hasWave);
      const name = fileName(row.file);
      return <tr key={row.file} data-picked={row === selected ? "" : undefined}
        onClick={() => pick(row.file)} onDoubleClick={() => openCircuit(row.file)}>
        <td title={name}><button type="button" className="row-title" aria-pressed={row === selected}
          onClick={() => pick(row.file)}>{name}</button>
          <span className="narrow-info muted">{row.folder} · {stamp(row.modified)}</span></td>
        <td className="secondary muted" title={row.folder}>{row.folder}</td>
        <td>{row.runsUnavailable ? "조회 실패" : <RunState run={latest} />}</td>
        <td className="secondary muted">{stamp(row.modified)}</td>
        <td onDoubleClick={event => event.stopPropagation()}><div className="row-actions">
          <ui.Button size="sm" onClick={() => openCircuit(row.file)}>도면</ui.Button>
          <RunActions ui={ui} run={playable} active={latest} pending={stopping === row.file}
            onWave={() => openWave(row.file, playable)} onStop={() => stop(row.file, latest)} />
        </div></td>
      </tr>;
    })}</tbody>
  </table>;
}

function ExampleTable({ ui, rows, selected, pick, makeCopy, pending }) {
  return <table className="examples" aria-label="예제 회로">
    <thead><tr><th>이름</th><th>분류</th><th className="description">설명</th><th>동작</th></tr></thead>
    <tbody>{rows.map(row => <tr key={row.file} data-picked={row === selected ? "" : undefined}
      onClick={() => pick(row.file)}>
      <td title={row.title}><button type="button" className="row-title" aria-pressed={row === selected}
        onClick={() => pick(row.file)}>{row.title}</button>
        <span className="narrow-info muted" title={row.description}>{row.description}</span></td>
      <td className="muted">{row.category}</td>
      <td className="description muted" title={row.description}>{row.description}</td>
      <td><ui.Button size="sm" disabled={pending} onClick={() => makeCopy(row.file)}>사본 만들기</ui.Button></td>
    </tr>)}</tbody>
  </table>;
}

function RecentRuns({ ui, entry, openWave, stop, stopping }) {
  const shown = entry.runs.slice(0, 4);
  const time = seconds => seconds === 0 ? "0" : formatSI(seconds, { unit: "s", space: true, digits: 3 });
  return <section className="history" aria-label="최근 실행">
    <div className="bar"><strong>최근 실행<span className="count">{shown.length}건</span></strong></div>
    {shown.length ? <table aria-label="최근 실행"><thead><tr>
      <th>실행 시각</th><th>상태</th><th>기록 범위</th><th>채널</th><th>동작</th>
    </tr></thead><tbody>{shown.map(run => {
      const range = activeRun(run) && run.timeRange && Number.isFinite(run.writtenTime)
        ? [run.timeRange[0], run.writtenTime] : run.timeRange;
      return <tr key={run.runId}>
        <td className="muted" title={`${date.format(run.startedAt)} · ${run.runId}`}>{startTime.format(run.startedAt)}</td>
        <td><RunState run={run} /></td><td>{range ? range.map(time).join(" – ") : "—"}</td>
        <td>{run.channels?.length ?? "—"}</td>
        <td><RunActions ui={ui} run={run} active={run} pending={stopping}
          onWave={() => openWave(entry.file, run)} onStop={() => stop(entry.file, run)} /></td>
      </tr>;
    })}</tbody></table> : <p className="note">
      {entry.runsUnavailable ? "실행 기록을 불러올 수 없습니다." : "실행 기록이 없습니다."}</p>}
  </section>;
}

export function StartScreen({ ui, adapter, examples, pending, createCircuit, openCircuit, openCircuitTab, showWaveform, notices }) {
  const { entries, error } = useRecents(adapter);
  const [bypassCatalog, setBypassCatalog] = React.useState({});
  const [requestedView, setView] = React.useState(null);
  const [query, setQuery] = React.useState("");
  const [category, setCategory] = React.useState("");
  const [picked, setPicked] = React.useState("");
  const [stopping, setStopping] = React.useState(null);
  const [actionError, setActionError] = React.useState("");
  const view = requestedView ?? (entries && (entries.length ? "recent" : "examples"));
  const isRecent = view === "recent";
  const filter = query.trim().toLowerCase();
  const matches = (...fields) => fields.join(" ").toLowerCase().includes(filter);
  const categories = [...new Set(examples.map(example => example.category).filter(Boolean))];
  const visible = isRecent ? (entries ?? []).filter(entry => matches(fileName(entry.file), entry.folder))
    : examples.filter(entry => (!category || entry.category === category) && matches(entry.title, entry.category, entry.description));
  const entry = visible.find(entry => entry.file === picked) ?? visible[0];
  const drawing = useDrawing(adapter, view ? entry?.file : null, isRecent, entry?.modified);

  React.useEffect(() => {
    let live = true;
    adapter.call("parts").then(({ parts }) => {
      if (live) setBypassCatalog(Object.fromEntries(parts.map(({ type, bypass }) => [type, bypass])));
    }).catch(() => {});
    return () => { live = false; };
  }, [adapter]);

  function selectView(next) {
    setView(next);
    setQuery("");
    setPicked("");
    setActionError("");
  }

  function openWave(file, run) {
    if (activeRun(run)) return showWaveform(file);
    const folder = circuitFolder(file);
    const separator = folder.at(-1);
    return showWaveform([folder + "runs", run.runId, "result.litzwave"].join(separator));
  }

  async function pickWave() {
    setActionError("");
    try {
      const file = await adapter.pickWave?.();
      if (file) showWaveform(file);
    } catch (failure) {
      setActionError(failureText(failure));
    }
  }

  async function stop(file, run) {
    setStopping(file);
    setActionError("");
    try {
      await adapter.call("stop", { file, runId: run.runId });
    } catch (failure) {
      setActionError(failureText(failure));
    } finally {
      setStopping(null);
    }
  }

  const tools = <div className="litzsim-start-tools">
    <div role="toolbar" aria-label="파일">
      <ui.Button size="sm" variant="default" disabled={pending} onClick={() => createCircuit()}>새 회로…</ui.Button>
      <ui.Button size="sm" disabled={pending} onClick={openCircuit}>열기…</ui.Button>
      <ui.Button size="sm" onClick={pickWave}>파형 열기…</ui.Button>
    </div>
    <div className="search"><ui.Input compact aria-label="검색" value={query}
      placeholder={isRecent ? "회로·폴더 검색" : "예제 검색"} onChange={event => setQuery(event.target.value)} /></div>
  </div>;
  const name = entry && (isRecent ? fileName(entry.file) : entry.title);

  return <ui.ScreenLayout fillHeight actions={tools}>
    <div className="litzsim-start">
      <style>{css}</style>
      {notices}
      <div className="workspace">
        <nav className="rail" aria-label="시작 화면 보기">
          {[["recent", "최근"], ["examples", "예제"]].map(([key, label]) =>
            <ui.Button key={key} variant="ghost" aria-pressed={view === key} onClick={() => selectView(key)}>
              <span className="rail-label"><RailIcon recent={key === "recent"} />{label}</span>
            </ui.Button>)}
        </nav>
        <div className="content">
          {(error || actionError) && <div className="note" role="alert">{error || actionError}</div>}
          {!view ? !error && <p className="note">최근 회로를 불러오는 중…</p> : <>
            <div className="bar">
              <strong>{isRecent ? "최근 회로" : "예제 회로"}<span className="count">{visible.length}개</span></strong>
              {!isRecent && <div className="filter"><ui.Select compact label="분류" hideLabel value={category}
                onValueChange={setCategory} options={[{ label: "전체", value: "" }, ...categories.map(name => ({ label: name, value: name }))]} /></div>}
            </div>
            <div className="list" tabIndex={visible.length ? 0 : undefined} aria-label={isRecent ? "최근 회로 목록" : "예제 목록"}>
              {visible.length ? isRecent
                ? <RecentTable ui={ui} rows={visible} selected={entry} pick={setPicked} openCircuit={openCircuitTab}
                  openWave={openWave} stop={stop} stopping={stopping} />
                : <ExampleTable ui={ui} rows={visible} selected={entry} pick={setPicked} makeCopy={createCircuit} pending={pending} />
                : <div className="empty"><span className="muted">
                  {filter ? "일치하는 회로가 없습니다." : isRecent ? "최근 회로가 없습니다." : "예제가 없습니다."}</span>
                  {isRecent && !filter && <ui.Button size="sm" onClick={() => selectView("examples")}>예제 보기</ui.Button>}</div>}
            </div>
            {entry && <div className={`details${isRecent ? "" : " example-detail"}`}>
              <section className="drawing" aria-label="도면 미리보기">
                <div className="bar"><strong title={name}>도면 미리보기<span className="count">{name}</span></strong>
                  {isRecent && <ui.Button size="sm" onClick={() => openCircuitTab(entry.file)}>도면 열기</ui.Button>}</div>
                <Preview drawing={drawing} bypassCatalog={bypassCatalog} />
              </section>
              {isRecent && <RecentRuns ui={ui} entry={entry} openWave={openWave} stop={stop} stopping={stopping === entry.file} />}
            </div>}
          </>}
        </div>
      </div>
    </div>
  </ui.ScreenLayout>;
}
