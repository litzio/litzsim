import { Guidance, ellipsis } from "./guidance.jsx";
import React, { useEffect, useRef, useState } from "react";
import { formatSI } from "./parts.js";
import { CORE_STOPPED, failureText, runFailureText, sameFile, renamedSweepForm, sweepInterval, sweepIntervals, sweepProblem, sweepWarningText } from "./rules.js";
import { definitionUseLabel, ownEntry } from "./subcircuits.js";
import { numericTargets, valueParameters } from "./value-fields.js";
import { readableRun, useRunList } from "./run-progress.jsx";
import { observeRun, RUN_REVEAL_MS } from "./run-progress.js";

const labels = { average: "평균", rms: "RMS", minimum: "최소", maximum: "최대", ripple: "리플" };
const stages = { candidate: "후보 검사", admission: "접수", simulation: "해석", measurement: "측정" };
const states = { completed: "완료", failed: "실패", canceled: "중지됨", skipped: "미실행" };
const row = { display: "flex", alignItems: "center", gap: "var(--space-2)", minWidth: 0 };
const between = { ...row, justifyContent: "space-between" };
const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };
const danger = { color: "var(--id-color-danger)", overflowWrap: "anywhere" };
const border = "var(--border-width) solid var(--id-color-border)";
const selectedStyle = { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" };
const unitLabel = unit => unit ? " (" + unit + ")" : "";
const reading = (n, unit) => Number.isFinite(n) ? formatSI(n, { unit }) : n ?? "정의 기본값";
const caseId = i => "c" + (i + 1);
const initial = { mode: "list", list: "", range: ["", "", ""], stats: ["average", "ripple"] };

function targets(document, scope, layout) {
  const body = scope ? ownEntry(document.subcircuits, scope) : document;
  if (!body || !layout) return [];
  const items = Object.entries(body.variables ?? {})
    .filter(([name]) => ownEntry(layout.variables, name)?.kind === "number")
    .map(([name, source]) => ({
      op: { op: "setVariable", name, in: scope }, label: "변수 · " + name, name, source, unit: "",
    }));
  for (const symbol of layout.symbols) {
    const id = symbol.id;
    const part = body.parts[id];
    if (!part || part.type === "transferFunction") continue;
    const parameters = valueParameters(document, part, ownEntry(layout.resolvedParameters, id));
    for (const field of numericTargets({ ...part, parameters }, symbol)) {
      const key = field.name;
      const resolved = field.read(ownEntry(layout.resolvedParameters, id));
      // The only resolved text is inf or -inf, an unlimited limit that a sweep can replace with numbers.
      if (field.value !== undefined && !Number.isFinite(resolved) && typeof resolved !== "string") continue;
      items.push({ op: { op: "setParameter", id, key, in: scope }, label: id + " · " + field.label,
        name: id, unit: field.unit, source: field.value });
    }
  }
  return items;
}

const sourceText = target => reading(target.source, target.unit);
const targetName = target => (target.op.in ?? "회로") + " · " + target.label;

// One searchable popover for the sweep's target and channel: same parts, layout and keys.
function SearchPicker({ ui, label, placeholder, text, side, sections, selected, pick, children, footer }) {
  const [anchor, setAnchor] = useState(null);
  const [query, setQuery] = useState("");
  function keepHeight(node) {
    if (node && !node.style.height) node.style.height = node.getBoundingClientRect().height + "px";
  }
  const term = query.trim().toLowerCase();
  const shown = sections.map(section => ({ ...section, items: section.items.filter(item => item.search.toLowerCase().includes(term)) }));
  return <div style={row}>
    <ui.Button size="sm" aria-label={label} aria-expanded={!!anchor}
      style={{ ...between, flex: 1 }} onClick={event => { setQuery(""); setAnchor(event.currentTarget); }}>
      <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{text}</span>⌄
    </ui.Button>
    {side && <span style={{ ...muted, maxWidth: "40%", overflowWrap: "anywhere" }}>{side}</span>}
    {anchor && <ui.Popover open anchor={anchor} label={label + " 찾기"} compact align="start"
        onOpenChange={open => { if (!open) setAnchor(null); }}>
      <div style={{ display: "grid", gap: "var(--space-1)", width: "min(280px, 65vw)" }}>
        <ui.Input compact autoFocus aria-label={placeholder} placeholder={placeholder} value={query}
          onChange={event => setQuery(event.target.value)} />
        {children}
        <div ref={keepHeight} style={{ overflow: "auto", maxHeight: "min(40vh, 300px)" }}>
          {shown.map(({ title, items }) => !!items.length && <React.Fragment key={title ?? ""}>
            {title && <div style={{ ...muted, padding: "var(--space-1)", background: "var(--id-color-surface-subtle)" }}>{title}</div>}
            {items.map(item => <ui.Button size="sm" variant="ghost" key={item.key}
              style={{ ...between, width: "100%", ...(item.key === selected && selectedStyle) }}
              onClick={() => { pick(item); setAnchor(null); }}>
              {item.label}<span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{item.detail}</span>
            </ui.Button>)}
          </React.Fragment>)}
          {!shown.some(section => section.items.length) && <span style={muted}>선택할 값이 없습니다.</span>}
        </div>
        {footer}
      </div>
    </ui.Popover>}
  </div>;
}

function TargetPicker({ ui, document, scope, change, items, target, uses }) {
  const option = item => ({ key: JSON.stringify(item.op), label: item.label, detail: sourceText(item),
    search: item.label + " " + (item.op.key ?? "") });
  const sections = [["setVariable", "변수"], ["setParameter", "부품 파라미터"]].map(([kind, title]) =>
    ({ title, items: items.filter(item => item.op.op === kind).map(option) }));
  return <SearchPicker ui={ui} label="바꿀 값" placeholder="소자나 변수 검색"
    text={target ? targetName(target) : "소자나 변수 선택"} side={target && "현재 " + sourceText(target)}
    sections={sections} selected={target && JSON.stringify(target.op)} pick={item => change({ key: item.key })}
    footer={scope && <span style={muted}>이 정의를 쓰는 곳 · {uses || "없음"}</span>}>
    <ui.Select compact label="범위" value={scope ?? ""} onValueChange={value => change({ scope: value || undefined, key: null })}
      options={[{ value: "", label: "회로" }, ...Object.keys(document.subcircuits ?? {}).map(value => ({ value, label: "정의 · " + value }))]} />
  </SearchPicker>;
}

function ChannelPicker({ ui, channels, channel, change }) {
  const items = Object.entries(channels).map(([name, unit]) => ({ key: name, label: name, detail: unit, search: name + " " + unit }));
  return <SearchPicker ui={ui} label="측정 채널" placeholder="채널이나 단위 검색"
    text={ownEntry(channels, channel) ? channel + " · " + channels[channel] : "채널 선택"}
    sections={[{ items }]} selected={channel} pick={item => change({ channel: item.key })} />;
}

// Keep the poll and the immutable result above the collapsible panel.
export function useSweep(adapter, file, setError) {
  const [refusal, setRefusal] = useState(null);
  const [form, setForm] = useState(initial);
  const [result, setResult] = useState(null);
  const job = useRef(null);
  const session = useRef(null);
  const call = useRef(adapter.call);
  call.current = adapter.call;
  useEffect(() => {
    const screen = { attached: false };
    session.current = screen;
    setRefusal(null);
    setForm(initial);
    setResult(null);
    if (file) call.current("readSweep", { file }, () => session.current === screen && !screen.attached).then(reply => {
      if (session.current !== screen || screen.attached || !reply.snapshot) return;
      setForm(reply.snapshot.form);
      attach(reply.snapshot, reply.batchId, reply);
    }, error => {
      if (session.current === screen && !screen.attached) setError(failureText(error));
    });
    return () => {
      session.current = null;
      job.current = null;
    };
  }, [file]);

  async function start(sheet, path, plan) {
    const screen = session.current;
    if (plan.revision !== sheet.revision) {
      // A blur can commit an edit between the click and admission.
      const document = sheet.rootDocument;
      const scope = plan.target.op.in;
      const layout = scope === sheet.scope ? sheet.layout : await adapter.call("layout", { document, in: scope });
      const target = targets(document, scope, layout).find(item => JSON.stringify(item.op) === JSON.stringify(plan.target.op));
      if (!target) throw Error("바꿀 값이 변경되었습니다. 다시 선택하세요.");
      const info = scope && await adapter.call("inspect", { document, only: "subcircuits" });
      const uses = ownEntry(info?.subcircuits, scope)?.usedBy.map(definitionUseLabel).join(", ");
      plan = { ...plan, target, uses };
    }
    // Resolve untouched bounds against the sheet after pending edits commit.
    const { from, to, from_s, to_s } = sweepInterval(form, sheet.rootDocument.simulation);
    const measures = plan.stats.map(stat => ({ id: stat, stat, channel: plan.channel, from_s, to_s }));
    const { batch, ...settings } = plan;
    // Batch rows report resolved intervals only for formulas in the admitted circuit.
    const { timeStep_s, outputStep_s } = sheet.rootDocument.simulation;
    const showIntervals = typeof timeStep_s === "string" || typeof outputStep_s === "string";
    const snapshot = { ...settings, form, from, to, file: path, revision: sheet.revision, showIntervals };
    setRefusal(null);
    try {
      const { batchId } = await adapter.call("batchStart", { document: sheet.rootDocument, file: path,
        expectedRevision: sheet.revision, batch: { ...batch, measures }, snapshot });
      if (session.current === screen) attach(snapshot, batchId, { rows: [] });
      return true;
    } catch (error) {
      const message = sweepProblem(error, plan.values);
      if (!message) throw error;
      if (session.current === screen) setRefusal({ form, revision: sheet.revision, message });
      return false;
    }
  }

  function attach(snapshot, batchId, status) {
    session.current.attached = true;
    const revealAt = Date.now() + RUN_REVEAL_MS;
    const state = { batchId };
    job.current = status.done ? null : state;
    let observed;
    function publish({ rows, running = [], current, done, stopping }) {
      const completed = rows.filter(r => r.status === "completed").length;
      const now = Date.now();
      const runId = current?.runId ?? String(batchId);
      observed = observeRun(observed?.runId === runId ? observed : null,
        { ...current, runId, state: stopping || state.stopping ? "stopping" : "running" }, now);
      observed.timing.revealAt = revealAt;
      setResult({ ...snapshot, batchId, rows, completed, running, progress: done ? null : observed, active: !done });
    }
    publish(status);
    async function poll() {
      if (job.current !== state) return;
      try {
        const reply = await call.current("batchStatus", { batchId }, () => job.current === state);
        if (job.current !== state) return;
        publish(reply);
        if (reply.done) { job.current = null; return; }
        poll();
      } catch (error) {
        if (job.current !== state) return;
        setError(failureText(error));
        job.current = null;
        setResult(old => ({ ...old, active: false, progress: null, lost: error.code === CORE_STOPPED ? "중단됨" : "확인 불가" }));
      }
    }
    poll();
  }
  async function stop() {
    const state = job.current;
    if (!state || state.stopping) return;
    state.stopping = true;
    setResult(old => ({ ...old, progress: { ...old.progress, state: "stopping" } }));
    try { await call.current("batchStop", { batchId: state.batchId }); }
    catch (error) { if (job.current === state && error.code !== "unknownBatch") setError(failureText(error)); }
  }
  function applied(source, document, value) {
    setResult(old => old === source ? { ...old, applied: { document, value } } : old);
  }
  const failures = result?.rows.filter(r => r.status === "failed").length;
  const stopped = result?.rows.some(r => r.status === "skipped" || r.status === "canceled");
  const status = result?.active ? { label: "완료 " + result.completed + " / " + result.values.length + " · 실행 중 " + result.running.length }
    : result?.lost ? { label: "스윕 " + result.lost, tone: "error" }
    : stopped ? { label: "스윕 중지됨" }
    : failures ? { label: failures + "개 실패", tone: "error" }
    : { label: "스윕 완료", tone: "ok" };
  function renameVariable(document, scope, rename) {
    setForm(previous => renamedSweepForm(previous, document, scope, rename));
  }
  return { form, status, refusal, renameVariable, change: patch => setForm(old => ({ ...old, ...patch })), result, start, stop,
    active: !!result?.active, progress: result?.progress, job, applied };
}


export function SweepPanel({ ui, adapter, sheet, sweep, disabled, wide, togglePlacement, start, apply, open, file, runId }) {
  const { form, change, result, active } = sweep;
  const { rootDocument: document } = sheet;
  const { scope, mode, stats } = form;
  const [data, setData] = useState({});
  const [preview, setPreview] = useState({});
  const [expandedBatch, setExpandedBatch] = useState(null);
  const folded = result && expandedBatch !== result.batchId && (active || result.completed > 0);
  const request = JSON.stringify(mode === "range" ? { range: form.range } : { text: form.list });
  useEffect(() => {
    let live = true;
    Promise.all([
      adapter.call("sweepChannels", { document }),
      scope === sheet.scope ? sheet.layout : adapter.call("layout", { document, in: scope }),
      scope ? adapter.call("inspect", { document, only: "subcircuits" }) : {},
    ]).then(([{ channels }, layout, { subcircuits }]) => {
      const uses = ownEntry(subcircuits, scope)?.usedBy.map(definitionUseLabel).join(", ");
      if (live) setData({ document, scope, channels, items: targets(document, scope, layout), uses });
    }, error => { if (live) setData({ document, scope, error: failureText(error) }); });
    return () => { live = false; };
  }, [adapter, document, scope, sheet.scope, sheet.layout]);
  useEffect(() => {
    let live = true;
    if (request !== '{"text":""}') adapter.call("sweepValues", JSON.parse(request)).then(
      ({ values }) => { if (live) setPreview({ request, values }); },
      error => { if (live) setPreview({ request, error: error.message }); });
    return () => { live = false; };
  }, [adapter, request]);

  const { channels = {}, items = [], uses, error } = document === data.document && scope === data.scope ? data : {};
  const target = items.find(item => JSON.stringify(item.op) === form.key);
  const unit = target?.unit ?? "";
  const channel = form.channel ?? Object.keys(channels)[0];
  const output = ownEntry(channels, channel);
  const { values = [], error: invalid } = preview.request === request ? preview : {};
  const { from, to, from_s, to_s } = sweepInterval(form, document.simulation);
  const interval = from_s >= 0 && to_s > from_s && Number.isFinite(to_s);
  const slope = form.slope;
  const points = values.map((value, i) => ({ value: caseId(i), label: String(value) }));
  const neighbors = ["minus", "center", "plus"];
  const validSlope = !slope || stats.includes(slope.measure) && neighbors.every(k => points.some(p => p.value === slope[k]));
  const ready = target && values.length && stats.length && output && interval && validSlope;
  const refusal = sweep.refusal?.form === form && sweep.refusal.revision === sheet.revision && sweep.refusal.message;
  const problem = [invalid, !interval && "0 이상인 시작과 그보다 큰 끝을 입력하세요.", refusal, error].filter(Boolean).join(" · ");
  const hint = slope && !validSlope ? "측정 항목을 고르고 같은 간격의 세 조건을 선택하세요." : values.join(", ") + " " + unit;
  const input = (label, value, onChange) => <ui.Input compact aria-label={label} placeholder={label}
    value={value} onChange={event => onChange(event.target.value)} />;
  const check = (label, checked, onChange) => <label key={label} style={{ ...row, gap: "var(--space-1)" }}>
    <input type="checkbox" checked={checked} style={{ margin: 0, accentColor: "var(--id-color-accent)" }}
      onChange={event => onChange(event.target.checked)} />{label}</label>;
  function execute() {
    const batch = {
      version: 1, targets: { x: target.op },
      cases: values.map((x, i) => ({ caseId: caseId(i), values: { x } })),
      slopes: slope ? [{ ...slope, axis: "x" }] : [],
    };
    start({ revision: sheet.revision, target, batch, values, stats, slope, channel, output, uses });
  }
  return <>
    <div style={between}>
      <h3 style={{ margin: 0 }}>파라미터 스윕</h3>
      <div style={row}>
        {result && !active && !folded &&
          <ui.Button size="sm" variant="ghost" onClick={() => setExpandedBatch(null)}>설정 접기</ui.Button>}
        <ui.Button size="sm" variant="ghost" onClick={togglePlacement}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
      </div>
    </div>
    {result && (active || folded) && <div style={between}>
      <strong>{targetName(result.target)}</strong>
      <span>{result.channel} · {result.from}–{result.to} ms</span>
      <ui.Button size="sm" variant="ghost" disabled={active} onClick={() => setExpandedBatch(result.batchId)}>설정 ⌄</ui.Button>
    </div>}
    {!active && (!result || !folded) && <>
      <div style={{ display: "grid", gridTemplateColumns: "66px minmax(0, 1fr)", gap: "var(--space-2)", alignItems: "center" }}>
        <span>바꿀 값</span>
        <TargetPicker {...{ ui, document, scope, change, items, target, uses }} />
        <span>값{unitLabel(unit)}</span>
        <div style={{ display: "grid", gap: "var(--space-1)", gridTemplateColumns: "92px " + (mode === "range" ? "repeat(3,minmax(0,1fr))" : "minmax(0,1fr)") }}>
          <ui.Select compact hideLabel label="값 입력 방식" value={mode} onValueChange={mode => change({ mode })}
            options={[{ value: "list", label: "목록" }, { value: "range", label: "범위" }]} />
          {mode === "list" ? input("쉼표로 구분한 값", form.list, list => change({ list }))
            : ["시작", "끝", "간격"].map((name, i) => <div key={name} style={{ minWidth: 0 }}>
              <span style={muted}>{name}</span>
              {input(name, form.range[i], text => change({ range: form.range.map((v, j) => i === j ? text : v) }))}
            </div>)}
        </div>
        <span>채널</span>
        {Object.keys(channels).length ? <ChannelPicker ui={ui} channels={channels} channel={channel} change={change} />
          : <span style={muted}>기록할 신호를 선택하세요.</span>}
        <span>구간 (ms)</span>
        <div style={row}>{input("구간 시작 (ms)", from, from => change({ from }))}–{input("구간 끝 (ms)", to, to => change({ to }))}</div>
        <span>측정</span>
        <div style={{ ...row, flexWrap: "wrap" }}>
          {Object.entries(labels).map(([id, label]) => check(label, stats.includes(id),
            yes => change({ stats: yes ? [...stats, id] : stats.filter(s => s !== id) })))}
        </div>
        {check("기울기", !!slope, yes => change({ slope: yes ? { measure: stats[0], minus: "", center: "", plus: "" } : null }))}
        {slope && <div style={{ display: "grid", gridTemplateColumns: "repeat(4,minmax(0,1fr))", gap: "var(--space-1)" }}>
          {["measure", ...neighbors].map((k, i) => <div key={k} style={{ minWidth: 0 }}>
            <span style={muted}>{["측정", "작은 값", "중심", "큰 값"][i]}</span>
            <ui.Select compact hideLabel label={["기울기 측정", "작은 값", "중심", "큰 값"][i]} placeholder="선택"
              value={slope[k] || ""} onValueChange={value => change({ slope: { ...slope, [k]: value } })}
              options={i ? points : stats.map(value => ({ value, label: labels[value] }))} />
          </div>)}
        </div>}
      </div>
      <div style={between}>
        <div style={{ flex: 1, minWidth: 0 }}><Guidance error={problem} hint={hint.trim()} /></div>
        <ui.Button variant="default" size="sm" style={{ width: "9rem", fontVariantNumeric: "tabular-nums" }}
          disabled={disabled || !ready} onClick={execute}>
          {values.length}개 {result ? "다시 " : ""}실행</ui.Button>
      </div>
    </>}
    {result && <Results key={result.batchId} {...{ ui, adapter, result, apply, open, disabled, runId, folded }}
      applied={document === result.applied?.document && sameFile(file, result.file)}
      stale={sheet.revision !== result.revision || !sameFile(file, result.file)} />}
  </>;
}


function Results({ ui, adapter, result, stale, applied, apply, open, disabled, runId, folded }) {
  const { values, rows, target, stats, channel, output, slope, from, to, active, running, file } = result;
  const byId = new Map(rows.map(r => [r.caseId, r]));
  const inProgress = new Set(running);
  const [selected, select] = useState(null);
  const [confirm, setConfirm] = useState(false);
  const { runs: available, showWave, error: problem } = useRunList(adapter, file, result.batchId,
    [rows.length, active, runId].join(), open);
  const current = selected === null ? null : byId.get(caseId(selected));
  const unit = target.unit;
  const value = v => v + (unit ? " " + unit : "");
  const showIntervals = result.showIntervals ?? rows.some(row => row.resolvedSimulation);
  const cell = { ...ellipsis, borderBottom: border, paddingInline: "var(--space-1)", height: "32px", whiteSpace: "nowrap" };
  const errors = rows.filter(r => r.status === "failed");
  const summary = active || folded
    ? "완료 " + result.completed + (active ? " · 실행 중 " + running.length : "") + " · 실패 " + errors.length
    : targetName(target) + " · " + channel + " · " + from + "–" + to + " ms";
  const warned = rows.filter(r => r.warnings?.length).length;
  const [expanded, expand] = useState(null);
  // Focus opens the explanation before click. Collapsing it on blur would move the next row under the pointer.
  const closing = useRef(false);
  const detailId = React.useId();
  return <>
    <div style={{ ...between, borderTop: border, paddingTop: "var(--space-2)" }}>
      <strong>{"조건 " + values.length + "개"}</strong>
      <span title={summary} style={{ ...muted, ...ellipsis }}>{summary}</span>
    </div>
    <Guidance hint={warned > 0 && `조건 ${values.length}개 가운데 ${warned}개에서 해석 경고가 났습니다.`} />
    <div style={{ overflowX: "auto", flex: "none" }}>
      <table aria-label="스윕 결과" style={{ tableLayout: "fixed", minWidth: (12.75 + stats.length * 5) + "rem", width: "100%", borderCollapse: "collapse", textAlign: "right", fontVariantNumeric: "tabular-nums" }}>
        <thead style={{ background: "var(--id-color-surface-subtle)" }}><tr>
          <th title={target.name + unitLabel(unit)} style={{ ...cell, width: "15%" }}>{target.name}{unitLabel(unit)}</th>
          {stats.map(id => {
            const label = labels[id] + unitLabel(output === "1" ? "" : output + (id === "ripple" ? "pp" : ""));
            return <th key={id} title={label} style={{ ...cell, paddingInlineStart: 0 }}>{label}</th>;
          })}
          <th style={{ ...cell, width: "6rem" }}>상태</th><th style={{ ...cell, width: "3.75rem" }}>파형</th>
        </tr></thead>
        <tbody>{values.map((v, i) => {
          const r = byId.get(caseId(i));
          const id = r?.runId;
          const pruned = r?.runDirectoryReason === "pruned" || id && available && !available.has(id);
          const running = active && inProgress.has(i);
          const state = pruned ? "정리됨" : r ? states[r.status] : running ? "실행 중" : result.lost || "대기";
          const picked = selected === i || running;
          const warnings = r?.warnings ?? [];
          const shown = expanded === i;
          return <React.Fragment key={i}><tr aria-selected={picked} title={id ?? undefined} onClick={() => select(i)}
            style={{ cursor: "pointer", ...(picked && selectedStyle) }}>
            <td style={cell}><ui.Button title={String(v)} style={{ maxWidth: "100%" }} variant="ghost" size="sm" onClick={() => select(i)}><span style={ellipsis}>{v}</span></ui.Button>
              {showIntervals && <div style={{ ...muted, ...ellipsis, height: "1lh" }} title={r?.resolvedSimulation && sweepIntervals(r.resolvedSimulation)}>
                {r?.resolvedSimulation && sweepIntervals(r.resolvedSimulation)}
              </div>}
            </td>
            {stats.map(stat => {
              const n = r?.measures[stat];
              return <td style={cell} key={stat} title={n?.toString()}>{n == null ? "—" :
                n && Math.abs(n) < 0.0001 ? n.toExponential(4) : n.toFixed(4)}</td>;
            })}
            <td style={{ ...cell, ...(r?.error && r.status === "failed" && danger) }}>{state}
              {warnings.length > 0 && <> · <ui.Button size="sm" variant="ghost"
                style={{ color: "var(--id-color-warning)", paddingInline: "var(--space-1)" }}
                aria-expanded={shown} aria-describedby={shown ? detailId : undefined}
                onFocus={() => expand(i)} onPointerDown={() => { closing.current = shown; }}
                onClick={event => {
                  event.stopPropagation();
                  expand((event.detail ? closing.current : shown) ? null : i);
                }}
                onKeyDown={event => { if (event.key === "Escape") expand(null); }}>
                경고 {warnings.length}
              </ui.Button></>}
            </td>
            <td style={cell}><ui.Button size="sm" variant="ghost" disabled={!!pruned || !readableRun(available?.get(id))}
              onClick={() => showWave(id)}>열기</ui.Button></td>
          </tr>
          {shown && <tr><td colSpan={stats.length + 3} id={detailId}
            style={{ textAlign: "left", padding: "var(--space-2)", borderBottom: border, overflowWrap: "anywhere" }}>
            {warnings.map((warning, index) => <div key={index}>{sweepWarningText(warning)}</div>)}
          </td></tr>}
          </React.Fragment>;
        })}</tbody>
      </table>
    </div>
    {errors.map(r => <div key={r.caseId} style={danger}>{value(r.requested.x)} · {stages[r.stage]} 실패 · {target.op.key && r.error?.message === target.op.key + " must be positive"
      ? target.label + " 값은 0보다 커야 합니다." : runFailureText(r.error)}</div>)}
    {problem && <div role="alert" style={danger}>{failureText(problem)}</div>}
    {slope && rows.map(r => r.slopes.map(s => <div style={between} key={r.caseId}>
      <strong>{value(r.requested.x)}에서 {labels[s.measure]} 기울기</strong>
      {s.reason ? <span style={danger}>{s.reason}</span> : formatSI(s.value, {
        digits: 5, unit: output + (unit ? "/" + unit : ""),
      })}
    </div>))}
    {applied ? <div role="status">{target.label} {value(result.applied.value)} 적용됨</div>
      : stale && <div style={danger}>원본 회로가 바뀌었습니다. 적용하려면 다시 실행하세요.</div>}
    {!active && current?.status === "completed" && <div style={{ ...between, borderTop: border, paddingTop: "var(--space-2)" }}>
      <span>{stale && "실행 당시 "}{target.label}　{sourceText(target)} → <strong>{value(values[selected])}</strong></span>
      <ui.Button size="sm" disabled={disabled || stale} onClick={() => setConfirm(true)}>회로에 적용…</ui.Button>
    </div>}
    {confirm && <ui.Dialog open title="회로에 적용" onOpenChange={open => { if (!open) setConfirm(false); }}>
      <div style={{ display: "grid", gap: "var(--space-3)", overflowWrap: "anywhere" }}>
        <strong>{targetName(target)}</strong>
        <div>현재 수식/값　{typeof target.source === "number" ? value(target.source) : sourceText(target)} → {value(values[selected])}</div>
        {target.op.in && <div>이 정의를 쓰는 곳 · {result.uses || "없음"}</div>}
        <span>{stale ? "원본이 바뀌었습니다. 다시 실행하세요." : "작업본에 적용합니다. 되돌릴 수 있으며 저장은 별도입니다."}</span>
        <div style={{ ...row, justifyContent: "end" }}>
          <ui.Button variant="ghost" onClick={() => setConfirm(false)}>취소</ui.Button>
          <ui.Button disabled={disabled || stale} onClick={() => { setConfirm(false); apply(result, values[selected]); }}>적용</ui.Button>
        </div>
      </div>
    </ui.Dialog>}
  </>;
}
