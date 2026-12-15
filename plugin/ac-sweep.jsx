import React, { useEffect, useRef, useState } from "react";
import { failureText, postSignal, sameFile } from "./rules.js";
import { observeRun, RUN_POLL_MS } from "./run-progress.js";
import { acBlock, acSettings, acState, initialAcForm, matchesAcCircuit, peakRequiredText, pointState } from "./ac-sweep.js";

const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };
const row = { display: "flex", alignItems: "center", gap: "var(--space-2)" };
const pair = { display: "grid", gridTemplateColumns: "1fr 1fr", gap: "var(--space-1)" };
const danger = { color: "var(--id-color-danger)", overflowWrap: "anywhere" };

// Mounted above the panel. Closing either screen only ends its own subscription.
export function useAcSweep(adapter, file) {
  const [form, setForm] = useState(initialAcForm);
  const [data, setData] = useState({});
  const [error, setError] = useState(null);
  const session = useRef();
  const latest = useRef();
  latest.current = adapter;
  useEffect(() => {
    setForm(initialAcForm);
    setData({});
    setError(null);
    if (!file) return;
    let timer, progress;
    const screen = { read };
    session.current = screen;
    async function read(initial = false) {
      try {
        const reply = await latest.current.call("readAcSweep", { file, editor: true });
        if (screen !== session.current) return;
        if (initial && reply.snapshot) setForm(reply.snapshot);
        const result = reply.sweep;
        if (!result) return;
        const point = result.rows.find(r => r.status === "running");
        const runId = point?.runId ?? result.sweepId;
        // Parallel points can turn over faster than the toolbar reveal delay.
        const revealAt = progress?.timing.revealAt;
        progress = result.done ? null : observeRun(progress?.runId === runId ? progress : null,
          { ...point, state: result.state, runId }, Date.now());
        if (progress && revealAt) progress.timing.revealAt = revealAt;
        setData({ file, result, point, progress });
        if (!initial || !result.done) postSignal(latest.current.channel, { type: "acUpdated", file });
        if (!result.done) timer = setTimeout(read, RUN_POLL_MS);
        if (reply.open) latest.current.openBode(file, true);
      } catch (e) {
        if (screen === session.current) { setError(e); setData({}); }
      }
    }
    read(true);
    return () => { clearTimeout(timer); session.current = null; };
  }, [file]);

  const { result, progress, point } = data.file === file ? data : {};
  async function start(sheet, { settings, revision, comparison }) {
    const screen = session.current;
    setError(null);
    try {
      await adapter.call("acSweepStart", { document: sheet.rootDocument, expectedRevision: revision,
        file, settings, snapshot: form, comparison });
      if (session.current === screen) await screen.read();
      else postSignal(adapter.channel, { type: "acUpdated", file });
      return true;
    } catch (e) { if (session.current === screen) setError(e); }
  }
  async function stop() {
    const screen = session.current;
    try { await adapter.call("acSweepStop", { sweepId: result.sweepId }); }
    catch (e) { if (session.current === screen && e.code !== "unknownSweep") setError(e); }
  }
  const counts = result?.counts;
  return { form, result, progress, active: !!progress, start, stop, error,
    change: patch => { setError(null); setForm(old => ({ ...old, ...patch })); },
    label: counts && `완료 ${counts.completed} · 실행 중 ${counts.running} · 남음 ${counts.notRun}`,
    hint: point ? `${point.frequency_Hz.toFixed(2)} Hz · ${pointState(point)}` : result && acState(result) };
}

export function AcPanel({ ui, adapter, sheet, file, ac, disabled, start, find }) {
  const { form, change, active, result } = ac;
  const document = sheet.rootDocument;
  const [catalog, setCatalog] = useState({});
  const [preview, setPreview] = useState({});
  const [details, setDetails] = useState(false);
  const peakField = useRef();
  useEffect(() => {
    let live = true;
    adapter.call("acSweepPreview", { document }).then(
      reply => { if (live) setCatalog({ document, ...reply }); },
      error => { if (live) setCatalog({ document, error }); });
    return () => { live = false; };
  }, [adapter, document]);
  const current = catalog.document === document ? catalog : {};
  const candidates = current.candidates ?? {};
  const blockId = acBlock(candidates, form.blockId);
  const settings = acSettings(form, blockId);
  const request = settings && blockId && JSON.stringify(settings);
  useEffect(() => {
    if (!request) return;
    let live = true;
    adapter.call("acSweepPreview", { document, settings: JSON.parse(request) }).then(
      reply => { if (live) setPreview({ document, request, ...reply }); },
      error => { if (live) setPreview({ document, request, error }); });
    return () => { live = false; };
  }, [adapter, document, request]);

  const plan = request && preview.document === document && preview.request === request ? preview : {};
  const defaults = plan.defaults ?? {};
  const channels = Object.entries(plan.channels ?? current.channels ?? {}).map(([value, unit]) =>
    ({ value, label: unit === "1" ? value : value + " (" + unit + ")" }));
  const blocks = Object.keys(candidates);
  const empty = current.candidates && !blocks.length;
  const matches = result && matchesAcCircuit(result, sheet.revision, sheet.layout.simulationRevision);
  const failed = ac.error ?? current.error ?? plan.error ??
    (matches && result.error?.code === "peakRequired" && !form.manualPeak && result.error);
  const field = (key, label, placeholder) => <ui.Input compact aria-label={label} value={form[key] ?? ""}
    placeholder={String(placeholder ?? "")} disabled={active} onChange={e => change({ [key]: e.target.value })} />;
  const select = (key, label, options, value = form[key] ?? "") => <ui.Select compact hideLabel label={label}
    value={value} placeholder={key === "input" ? undefined : "선택…"} disabled={active} options={options} onValueChange={value => change({ [key]: value })} />;
  const auto = (key, label) => <ui.Select compact hideLabel label={label + " 방식"} disabled={active}
    value={form[key] ? "manual" : "auto"} onValueChange={v => change({ [key]: v === "manual" })}
    options={[{ value: "auto", label: "자동" }, { value: "manual", label: "직접" }]} />;
  const grid = { ...pair, gridTemplateColumns: "94px minmax(0, 1fr)", alignItems: "center", gap: "var(--space-2)" };
  return <>
    <h3 style={{ margin: 0 }}>AC 스윕</h3>
    {empty ? <>
      <strong>AC 주입 블록이 없습니다</strong>
      <span>부품 → 제어 → 지령·신호원에서 AC 주입을 꺼내 센서 출력과 샘플러 입력 사이에 놓으세요.</span>
      <ui.Button onClick={find}>부품에서 찾기</ui.Button>
    </> : current.candidates && <>
      <div style={grid}>
        주입 블록
        {select("blockId", "주입 블록", blocks.filter(id => !candidates[id]).map(value => ({ value, label: value })), blockId)}
        {blocks.filter(id => candidates[id]).map(id => <span key={id} style={{ ...muted, gridColumn: "1/-1" }}>
          {id} · 블록 또는 상위 사용처 비활성</span>)}
        측정
        {select("mode", "측정", [{ value: "loop", label: "루프 이득" }, { value: "transfer", label: "전송비" }])}
        {form.mode === "transfer" && <>
          출력 신호{select("output", "출력 신호", channels)}
          입력 신호{select("input", "입력 신호", [{ value: "", label: "주입 직후" }, ...channels])}
        </>}
      </div>
      <div style={{ ...grid, borderTop: "var(--border-width) solid var(--id-color-border)", paddingTop: "var(--space-2)" }}>
        주파수 (Hz)<div style={{ ...pair, gridTemplateColumns: "1fr auto 1fr", alignItems: "center" }}>
          {field("from_Hz", "시작 주파수", defaults.from_Hz)}–{field("to_Hz", "끝 주파수", defaults.to_Hz)}
        </div>
        10배당 점 수{field("perDecade", "10배당 점 수")}
      </div>
      <div style={{ ...row, justifyContent: "space-between" }}>
        <ui.Button size="sm" variant="ghost" aria-expanded={details} onClick={() => setDetails(!details)}>
          {details ? "⌄" : "›"} 상세 설정</ui.Button>
        <span style={muted}>피크 {form.manualPeak ? "직접" : "자동"} · 정착 {form.manualSettle ? "직접" : "자동"}</span>
      </div>
      {details && <div style={grid}>
        교란 피크<div ref={peakField} style={pair}>{auto("manualPeak", "교란 피크")}{form.manualPeak && field("peak", "교란 피크")}</div>
        기동 대기 (ms){field("warmup_s", "기동 대기", defaults.warmup_s * 1000 || "자동")}
        최소 정착 (ms)<div style={pair}>{auto("manualSettle", "최소 정착")}{form.manualSettle && field("minSettle_s", "최소 정착")}</div>
        정착 주기 수{field("settleCycles", "정착 주기 수", defaults.settleCycles)}
        측정 주기 수{field("cycles", "측정 주기 수", defaults.cycles)}
      </div>}
      {!settings && <span style={danger}>점 수와 직접 지정한 칸에 숫자를 입력하세요.</span>}
      {!!plan.aboveRecommendedBand?.length && <span style={{ color: "var(--id-color-warning)" }}>
        △ 권장 대역 초과 {plan.aboveRecommendedBand.length}점 · 측정 불가 {plan.frequencyOutOfRange.length}점</span>}
      {!active && <ui.Button disabled={disabled || !plan.count || !!plan.error}
        onClick={() => start({ settings, revision: plan.revision })}>AC 스윕 실행{plan.count ? " · " + plan.count + "점" : ""}</ui.Button>}
    </>}
    {failed && <div style={danger} role="alert">{failed.code === "peakRequired" ? <>
      {peakRequiredText}
      <ui.Button size="sm" onClick={() => {
        setDetails(true); change({ manualPeak: true });
        requestAnimationFrame(() => peakField.current?.querySelector("input")?.focus());
      }}>피크 입력</ui.Button>
    </> : failed.code === "revisionConflict" ? "회로가 바뀌었습니다. 미리보기를 확인하고 다시 실행하세요."
      : failed.code === "runInProgress" ? "이 회로에서 실행 중인 작업을 먼저 마치거나 중지하세요."
      : failed === plan.error && form.mode === "transfer" && !form.output ? "전송비를 측정할 출력 신호를 선택하세요."
      : failureText(failed)}</div>}
    {active && <>
      <strong>{ac.label}</strong>
      <span>{ac.hint}</span>
      <ui.Button disabled={result.stopping} onClick={ac.stop}>{result.stopping ? "중지하는 중" : "■ 중지"}</ui.Button>
    </>}
    {result?.done && !active && result.counts && result.state === "canceled" &&
      <span>완료 {result.counts.completed} · 실패 {result.counts.failed} · 중지 {result.counts.canceled} · 미실행 {result.counts.notRun}</span>}
    {result && <ui.Button onClick={() => adapter.openBode(file, false)}>
      보드선도 보기 · {matches === false ? "이전 결과" : acState(result)}</ui.Button>}
  </>;
}
