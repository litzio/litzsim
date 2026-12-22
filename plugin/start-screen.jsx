import React from "react";
import css from "./start-screen.css";
import { formatSI } from "./parts.js";
import { pickerStart } from "./editor-commands.js";
import { exampleGroups, failureText, fileName } from "./rules.js";
import { activeRun } from "./run-progress.js";
import { Schematic, contentBounds } from "./schematic.jsx";
import { monitorRecentRuns } from "./recent-runs.js";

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

function useRecents(adapter, root) {
  const [entries, setEntries] = React.useState(null);
  const [error, setError] = React.useState("");
  const [queries, setQueries] = React.useState(null);
  const [examples, setExamples] = React.useState([]);
  const [catalogError, setCatalogError] = React.useState("");
  React.useEffect(() => {
    let current;
    const call = (op, input) => current.call(op, input);
    return monitorRecentRuns(root.current, call, setEntries, setError, shown => {
      if (!shown) {
        adapter.call("cancelStart", { session: current.session }).catch(() => {});
        current = null;
        setQueries(null);
        return;
      }
      const session = Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
      const active = () => current?.session === session;
      current = {
        session, active,
        async call(operation, input = {}) {
          if (!active()) throw new Error("Start screen hidden.");
          return adapter.call("startQuery", { session, operation, input });
        },
      };
      setQueries(current);
    });
  }, [adapter, root]);
  React.useEffect(() => {
    if (!queries || examples.length) return;
    queries.call("listExamples").then(result => {
      if (!queries.active()) return;
      setCatalogError("");
      setExamples(result.examples);
    }, failure => { if (queries.active()) setCatalogError(failureText(failure)); });
  }, [queries, examples.length]);
  return { entries, error: error || catalogError, queries, examples };
}

function useDrawing(adapter, file, modified) {
  const [drawing, setDrawing] = React.useState(null);
  React.useEffect(() => {
    if (!adapter || !file) return undefined;
    let live = true;
    const read = async () => {
      const opened = await adapter.call("inspect", { file, only: "document" });
      if (!live) return;
      const layout = await adapter.call("layout", { document: opened.document });
      if (live) setDrawing({ file, modified, layout });
    };
    read().catch(failure => {
      if (live) setDrawing({ file, modified, error: failureText(failure) });
    });
    return () => { live = false; };
  }, [adapter, file, modified]);
  return drawing && drawing.file === file && drawing.modified === modified ? drawing : null;
}

export function useExampleDrawings(adapter, gallery, rows) {
  // A newly visible tab must request any cards canceled while it was hidden.
  const requested = React.useMemo(() => new Set(), [adapter]);
  const [drawings, setDrawings] = React.useState(() => new Map());
  React.useEffect(() => {
    const root = gallery.current;
    if (!root || !adapter) return;
    const observer = new IntersectionObserver(async entries => {
      const files = [];
      for (const { target, isIntersecting } of entries) {
        if (!isIntersecting || !root.contains(target)) continue;
        observer.unobserve(target);
        const file = target.dataset.example;
        if (requested.has(file)) continue;
        requested.add(file);
        files.push(file);
      }
      if (!files.length) return;
      let batch;
      try {
        batch = (await adapter.call("exampleDrawings", { files })).drawings;
      } catch (error) {
        batch = files.map(file => ({ file, error }));
      }
      if (!adapter.active()) return;
      for (const item of batch) if (item.error) requested.delete(item.file);
      setDrawings(previous => {
        const next = new Map(previous);
        for (const item of batch) next.set(item.file, item.error ? { error: failureText(item.error) } : item);
        return next;
      });
    }, { root });
    for (const card of root.querySelectorAll("[data-example]")) observer.observe(card);
    return () => observer.disconnect();
  }, [adapter, gallery, rows]);
  return drawings;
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

function Preview({ drawing }) {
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
    {view ? <Schematic layout={drawing.layout}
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
      return <tr key={row.fileKey} data-picked={row === selected ? "" : undefined}
        onClick={() => pick(row.fileKey)} onDoubleClick={() => openCircuit(row.file)}>
        <td title={name}><button type="button" className="row-title" aria-pressed={row === selected}
          onClick={() => pick(row.fileKey)}>{name}</button>
          <span className="narrow-info muted" title={row.directory}>{row.folder} · {stamp(row.modified)}</span></td>
        <td className="secondary muted" title={row.directory}>{row.folder}</td>
        <td>{row.runsLoading ? <span className="muted">조회 중…</span>
          : row.runsUnavailable ? "조회 실패" : <RunState run={latest} />}</td>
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

const ExampleCard = React.memo(function ExampleCard({ row, drawing, makeCopy, pending }) {
  return <button type="button" className="example-card" data-example={row.file} disabled={pending}
    title={`${row.title}\n${row.description}\n사본 만들기…`}
    aria-label={`${row.title} 사본 만들기`} aria-description={row.description} onClick={() => makeCopy(row.file)}>
    <strong>{row.title}</strong>
    <span className="description muted">{row.description}</span>
    <Preview drawing={drawing} />
  </button>;
});

export function ExampleCards({ categories, rows, drawings, collapsedExamples, toggleExample, filter, ...props }) {
  return exampleGroups(categories, rows, collapsedExamples, filter).map(({ category, items, open }) =>
    <section key={category} aria-label={category}>
      <h3><button type="button" aria-expanded={open} disabled={Boolean(filter)} onClick={() => toggleExample(category)}>
        <span aria-hidden="true">{open ? "▾" : "▸"}</span>
        {category}<span className="count muted">{items.length}개</span>
      </button></h3>
      {/* Keep cards observed so unfolding loads previews without resetting the scroll position. */}
      <div className="example-grid" hidden={!open}>
        {items.map(row => <ExampleCard key={row.file} row={row} drawing={drawings.get(row.file)} {...props} />)}
      </div>
    </section>);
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
      {entry.runsLoading ? "실행 기록을 불러오는 중…" : entry.runsUnavailable
        ? "실행 기록을 불러올 수 없습니다." : "실행 기록이 없습니다."}</p>}
  </section>;
}

export function StartScreen({ ui, adapter, openError, collapsedExamples, toggleExample, pending,
  createCircuit, openCircuit, openCircuitTab, showWaveform, notices }) {
  const root = React.useRef(null);
  const { entries, error, queries, examples } = useRecents(adapter, root);
  // Spike #973 plan a: the editor's 예제… button opens this screen on the examples view.
  const [requestedView, setView] = React.useState(() => {
    const view = globalThis.__litzsimStartView ?? null;
    globalThis.__litzsimStartView = null;
    return view;
  });
  React.useEffect(() => {
    const show = event => { setView(event.detail); globalThis.__litzsimStartView = null; };
    window.addEventListener("litzsim-spike-start-view", show);
    return () => window.removeEventListener("litzsim-spike-start-view", show);
  }, []);
  const [query, setQuery] = React.useState("");
  const [category, setCategory] = React.useState("");
  const [picked, setPicked] = React.useState("");
  const [stopping, setStopping] = React.useState(null);
  const [actionError, setActionError] = React.useState("");
  const view = requestedView ?? (entries && (entries.length ? "recent" : "examples"));
  const isRecent = view === "recent";
  const filter = query.trim().toLowerCase();
  const matches = React.useCallback((...fields) => fields.join(" ").toLowerCase().includes(filter), [filter]);
  const categories = [...new Set(examples.map(example => example.category || "기타"))];
  const gallery = React.useRef(null);
  React.useLayoutEffect(() => {
    if (gallery.current) gallery.current.scrollTop = 0;
  }, [filter, category]);
  const filtered = React.useMemo(() => examples.filter(entry =>
    (!category || (entry.category || "기타") === category) && matches(entry.title, entry.category, entry.description)),
    [examples, category, matches]);
  const drawings = useExampleDrawings(queries, gallery, view === "examples" ? filtered : null);
  const visible = isRecent ? (entries ?? []).filter(entry => matches(entry.file))
    : filtered;
  const entry = isRecent ? visible.find(entry => entry.fileKey === picked) ?? visible[0] : null;
  const drawing = useDrawing(queries, entry?.file, entry?.modified);

  function selectView(next) {
    setView(next);
    setQuery("");
    setPicked("");
    setActionError("");
  }

  function openWave(file, run) {
    return showWaveform(file, run.runId);
  }

  async function pickWave() {
    setActionError("");
    try {
      const file = await adapter.pickWave?.((await pickerStart(adapter)).directory);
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
  const name = entry && fileName(entry.file);

  return <ui.ScreenLayout fillHeight actions={tools}>
    <div className="litzsim-start" ref={root}>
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
          {openError && <div className="note" role="alert">{openError}</div>}
          {(error || actionError) && <div className="note" role="alert">{error || actionError}</div>}
          {!view ? !error && <p className="note">최근 회로를 불러오는 중…</p> : <>
            <div className="bar">
              <strong>{isRecent ? "최근 회로" : "예제 회로"}<span className="count">{visible.length}개</span>
                {!isRecent && <span className="count">· 카드를 선택하면 사본을 저장할 위치를 묻습니다.</span>}
              </strong>
              {!isRecent && <div className="filter"><ui.Select compact label="분류" hideLabel value={category}
                onValueChange={setCategory} options={[{ label: "전체", value: "" }, ...categories.map(name => ({ label: name, value: name }))]} /></div>}
            </div>
            <div className={isRecent ? "list" : "gallery"} ref={isRecent ? null : gallery}
              tabIndex={isRecent && visible.length ? 0 : undefined} aria-label={isRecent ? "최근 회로 목록" : "예제 목록"}>
              {visible.length ? isRecent
                ? <RecentTable ui={ui} rows={visible} selected={entry} pick={setPicked} openCircuit={openCircuitTab}
                  openWave={openWave} stop={stop} stopping={stopping} />
                : <ExampleCards categories={categories} rows={visible} drawings={drawings}
                  collapsedExamples={collapsedExamples} toggleExample={toggleExample} filter={filter}
                  makeCopy={createCircuit} pending={pending} />
                : <div className="empty"><span className="muted">
                  {filter ? "일치하는 회로가 없습니다." : isRecent ? "최근 회로가 없습니다." : "예제가 없습니다."}</span>
                  {isRecent && !filter && <ui.Button size="sm" onClick={() => selectView("examples")}>예제 보기</ui.Button>}</div>}
            </div>
            {entry && <div className="details">
              <section className="drawing" aria-label="도면 미리보기">
                <div className="bar"><strong title={name}>도면 미리보기<span className="count">{name}</span></strong>
                  <ui.Button size="sm" onClick={() => openCircuitTab(entry.file)}>도면 열기</ui.Button></div>
                <Preview drawing={drawing} />
              </section>
              <RecentRuns ui={ui} entry={entry} openWave={openWave} stop={stop} stopping={stopping === entry.file} />
            </div>}
          </>}
        </div>
      </div>
    </div>
  </ui.ScreenLayout>;
}

// Spike #973 plan b: the start screen's example cards in a dialog over the open circuit.
export function SpikeExampleDialog({ ui, adapter, examples, open, onClose, makeCopy, pending }) {
  const [query, setQuery] = React.useState("");
  const [category, setCategory] = React.useState("");
  const [collapsed, setCollapsed] = React.useState([]);
  // The dialog mounts its body after opening; observe the gallery once it exists.
  const [galleryNode, setGalleryNode] = React.useState(null);
  const gallery = React.useMemo(() => ({ current: galleryNode }), [galleryNode]);
  const queries = React.useMemo(() => ({ call: adapter.call, active: () => true }), [adapter]);
  const filter = query.trim().toLowerCase();
  const categories = [...new Set(examples.map(example => example.category || "기타"))];
  const rows = examples.filter(entry => (!category || (entry.category || "기타") === category)
    && [entry.title, entry.category, entry.description].join(" ").toLowerCase().includes(filter));
  const drawings = useExampleDrawings(open ? queries : null, gallery, open ? rows : null);
  return <ui.Dialog open={open} onOpenChange={shown => { if (!shown) onClose(); }} size="wide" title="예제 회로"
    description="카드를 선택하면 사본을 저장할 위치를 묻습니다. 지금 회로는 그대로 열려 있습니다."
    actions={<ui.Button onClick={onClose}>닫기</ui.Button>}>
    <div className="litzsim-start" style={{ height: "min(70vh, 720px)" }} data-spike-example-dialog="">
      <style>{css}</style>
      <div className="bar">
        <div className="search" style={{ width: 250 }}><ui.Input compact aria-label="예제 검색" placeholder="예제 검색" value={query}
          onChange={event => setQuery(event.target.value)} /></div>
        <div className="filter"><ui.Select compact label="분류" hideLabel value={category} onValueChange={setCategory}
          options={[{ label: "전체", value: "" }, ...categories.map(name => ({ label: name, value: name }))]} /></div>
      </div>
      <div className="gallery" ref={setGalleryNode} aria-label="예제 목록" style={{ flex: 1, minHeight: 0, overflow: "auto" }}>
        <ExampleCards categories={categories} rows={rows} drawings={drawings} collapsedExamples={collapsed}
          toggleExample={name => setCollapsed(list => list.includes(name) ? list.filter(item => item !== name) : [...list, name])}
          filter={filter} makeCopy={file => { onClose(); makeCopy(file); }} pending={pending} />
      </div>
    </div>
  </ui.Dialog>;
}
