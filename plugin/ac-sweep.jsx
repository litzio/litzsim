import React, { useEffect, useRef, useState } from "react";
import { postSignal, sameFile } from "./rules.js";
import { observeRun, RUN_POLL_MS } from "./run-progress.js";
import { acMessage, drawingChannels, drawingTarget, heldValue, signalName, siteName, pairOf, responseNames, acBlock, acSettings, acState, initialAcForm, matchesAcCircuit, peakRequiredText, pointState, samePreview } from "./ac-sweep.js";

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
    let timer, progress, generation = 0;
    const screen = { read };
    session.current = screen;
    async function read(initial = false) {
      const seq = ++generation;
      const current = () => screen === session.current && seq === generation;
      clearTimeout(timer);
      try {
        const reply = await latest.current.call("readAcSweep", { file, editor: true }, current);
        if (!current()) return;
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
        if (result.interrupted?.length) setError({ message: result.interrupted });
        if (!initial || !result.done) postSignal(latest.current.channel, { type: "acUpdated", file });
        if (!result.done) timer = setTimeout(read, RUN_POLL_MS);
        if (reply.open) latest.current.openBode(file, true);
      } catch (e) {
        if (current()) { setError(e); setData({}); }
      }
    }
    read(true);
    return () => { clearTimeout(timer); session.current = null; };
  }, [file]);

  const { result, progress, point } = data.file === file ? data : {};
  /** `preview` is what the button showed, given when values accepted since then may still match it. */
  async function start(sheet, { settings, revision, comparison, preview }) {
    const screen = session.current;
    setError(null);
    try {
      if (preview && revision !== sheet.revision) {
        const next = await adapter.call("acSweepPreview", { document: sheet.rootDocument, settings }).catch(() => null);
        if (session.current !== screen) return;
        if (!next || !samePreview(preview, next)) throw Object.assign(Error("The previewed sweep changed."), { code: "revisionConflict" });
        revision = sheet.revision;
      }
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

const roles = { output: "출력", reference: "기준" };
const inks = { output: "var(--id-color-accent-blue)", reference: "var(--id-color-success)" };
const purple = "var(--id-color-accent)";
const border = "var(--border-width) solid var(--id-color-border)";

function usePlan(adapter, document, op, input) {
  const [plan, setPlan] = useState({});
  const key = input && JSON.stringify(input);
  useEffect(() => {
    if (!key) return;
    let live = true;
    const update = reply => { if (live) setPlan({ document, key, ...reply }); };
    adapter.call(op, { document, ...JSON.parse(key) }).then(update, error => update({ error }));
    return () => { live = false; };
  }, [adapter, document, op, key]);
  return key && plan.document === document && plan.key === key ? plan : {};
}

export function useAcDrawing(adapter, file, sheet, ac, visible, open) {
  const { result, active, change, form } = ac;
  useEffect(() => {
    if (result?.sweepId) postSignal(adapter.channel, { type: "acQuery", file, sweepId: result.sweepId });
  }, [file, result?.sweepId, adapter.channel]);
  const document = sheet?.rootDocument;
  const [context, setContext] = useState({});
  const [display, setDisplay] = useState({});
  const [pick, setPick] = useState();
  const [editing, setEditing] = useState(false);
  const matches = result && sheet && matchesAcCircuit(result, sheet.revision, sheet.layout.simulationRevision);
  const viewing = result?.done && !editing && (result.state !== "canceled" || display.selected) && !result.error;
  const setup = visible && !viewing && !active;
  const catalog = usePlan(adapter, document, "acSweepPreview", setup && !form.target && document && {});
  const injection = acBlock(catalog.candidates ?? {});
  const target = form.target ?? (injection ? { pin: injection + ".out" } : null);
  const base = usePlan(adapter, document, "acSweepPreview", setup && target && { settings: { target } });
  const settings = acSettings(form, { ...target, ...form.pair });
  const plan = usePlan(adapter, document, "acSweepPreview", setup && target && settings && { settings });
  const current = display.sweepId && display.sweepId === result?.sweepId ? display : null;
  const measured = matches && result.selection && (current?.selected
    ? { ...result.selection, selected: current.selected } : result.selection);
  const selection = setup ? plan.selection ?? base.selection : (visible || current) && measured;
  const marked = setup && selection && form.pair && !plan.selection
    ? { ...selection, selected: form.pair } : selection;
  const latest = useRef();
  const send = payload => postSignal(adapter.channel, { file, sweepId: result?.sweepId, ...payload });
  function begin(target) {
    setEditing(true);
    setPick(null);
    if (target) {
      const { output, reference, ...site } = target;
      change({ target: site, pair: output && reference ? { output, reference } : undefined, custom: false });
    } else change({ target, pair: undefined, custom: false });
    open();
  }
  function choose(pair, custom = true) {
    setPick(null);
    change({ pair, custom });
  }
  useEffect(() => { setEditing(false); setPick(null); setDisplay({}); }, [file, result?.sweepId]);
  useEffect(() => { setPick(null); }, [visible, sheet?.revision]);
  latest.current = message => {
    if (!result || result.sweepId !== message.sweepId || !sameFile(file, message.file)) return;
    if (message.type === "acDisplay") {
      setDisplay(message.selected ? message : {});
      if (message.focus) { setEditing(false); setPick(null); }
    }
    if (message.type === "acSetup" && matches && !active) {
      // A different injection uses the core's own starting pair and automatic peak.
      begin(message.target);
      change({ manualPeak: false });
    }
  };
  useEffect(() => adapter.channel?.subscribe(m => { if (m) latest.current(m); }), [adapter.channel]);
  function menuTarget(data) {
    const target = drawingTarget(sheet, data);
    setContext({ target, sheet });
    if (!target) return;
    adapter.call("acTarget", { document, target }).then(
      () => finish({ ready: true }), e => finish({ reason: acMessage(e) }));
    function finish(state) {
      setContext(prev => prev.target === target ? { ...prev, ...state } : prev);
    }
  }
  const reason = active ? "AC 스윕을 먼저 중지하세요." : context.reason ?? (!context.ready && "위치 확인 중");
  const actions = context.target && context.sheet === sheet ? [{
    id: "ac-sweep", group: "ac", label: "AC 스윕" + (reason ? " · " + reason : ""),
    disabled: !!reason, run: () => begin(context.target),
  }] : [];
  const role = setup ? pick?.role : current?.role;
  function startPick(role) {
    if (setup) setPick(role && { role });
    else send({ type: "acPick", role });
  }
  function hit(event) {
    if (!role || !selection) return false;
    if (event.target.closest("[data-ac-marker]")) return false;
    const options = drawingChannels(sheet, selection, event.target.dataset);
    if (setup) {
      if (options.length === 1) choose({ ...pairOf(selection.selected), ...form.pair, [role]: options[0] });
      else setPick({ role, options });
    } else send({ type: "acPicked", role, options });
    event.stopPropagation();
    return true;
  }
  return { actions, menuTarget, hit, setup, viewing, matches, target, plan, settings, selection, choose,
    begin, defaults: plan.defaults ?? base.defaults ?? {}, error: catalog.error, pick, startPick,
    markers: marked && { trail: sheet.trail, selection: marked,
      targetPin: setup ? target.injectAt ?? target.pin : result.target?.injectAt ?? result.target?.pin,
      pick: setup || current?.enabled ? startPick : null } };
}

export function Location({ selection, operatingPoint }) {
  return <>
    <span style={{ color: purple, overflowWrap: "anywhere" }}><b>+∿ 교란</b>　{siteName(selection.site)}</span>
    {selection.heldCommand && <span style={{ color: "var(--id-color-warning)" }}>
      지령 고정　{siteName(selection.heldCommand)}{operatingPoint && " · " + heldValue(selection, operatingPoint)}
    </span>}
  </>;
}

export function Signals({ ui, selection, draft, choose, pick, startPick, canPick = true }) {
  const values = { ...pairOf(selection.selected), ...draft };
  const options = Object.keys(selection.signals).map(value => ({ value, label: signalName(selection, value) }));
  return <>
    {Object.entries(roles).map(([key, label]) => <div key={key} style={row}>
      <b style={{ color: inks[key] }}>{label}</b>
      <div style={{ flex: 1, minWidth: 0 }}>
        <ui.Select compact hideLabel label={label + " 신호"} value={values[key]} options={options}
          onValueChange={value => choose({ ...values, [key]: value })} />
      </div>
      {canPick && <ui.Button variant="ghost" size="sm" aria-pressed={pick?.role === key} onClick={() => startPick(key)}>
        도면에서</ui.Button>}
    </div>)}
    {pick?.role && <div style={{ ...row, flexWrap: "wrap" }}>
      {pick.options?.length ? pick.options.map(value =>
        <ui.Button key={value} size="sm" onClick={() => choose({ ...values, [pick.role]: value })}>{signalName(selection, value)}</ui.Button>)
        : <span>{pick.options ? "고를 수 없는 위치입니다. " : ""}도면에서 {roles[pick.role]} 신호를 누르세요.</span>}
      <ui.Button variant="ghost" size="sm" onClick={() => startPick(null)}>취소</ui.Button>
    </div>}
  </>;
}

export function PairError({ ui, error, pair, choose }) {
  return <div style={{ ...danger, ...row, flexWrap: "wrap" }} role="alert">
    <span>{acMessage(error)}</span>
    {error.reason === "injectionBetween" && error.expected && <ui.Button size="sm"
      onClick={() => choose({ ...pair, reference: error.expected })}>교란 직후를 기준으로</ui.Button>}
  </div>;
}

export function AcPanel({ ui, adapter, sheet, file, ac, drawing, disabled, start }) {
  const { form, change, active, result } = ac;
  const { setup, viewing, target, selection, settings, plan, matches, choose } = drawing;
  const [details, setDetails] = useState(false);
  const peakField = useRef();
  const defaults = drawing.defaults;
  const failed = ac.error ?? plan.error ?? drawing.error ??
    (matches && result.error?.code === "peakRequired" && !form.manualPeak && result.error);
  const field = (key, label, placeholder) => <ui.Input compact aria-label={label} value={form[key] ?? ""}
    placeholder={String(placeholder ?? "")} disabled={active} onChange={e => change({ [key]: e.target.value })} />;

  const auto = (key, label) => <ui.Select compact hideLabel label={label + " 방식"} disabled={active}
    value={form[key] ? "manual" : "auto"} onValueChange={v => change({ [key]: v === "manual" })}
    options={[{ value: "auto", label: "자동" }, { value: "manual", label: "직접" }]} />;
  const grid = { ...pair, gridTemplateColumns: "94px minmax(0, 1fr)", alignItems: "center", gap: "var(--space-2)" };
  return <>
    <h3 style={{ margin: 0 }}>AC 스윕</h3>
    {setup && !target && <span>도면에서 PI나 신호선을 우클릭해 AC 스윕을 고르세요.</span>}
    {setup && target && <>
      {selection && <>
        <strong>교란 위치</strong>
        <Location selection={selection} />
        <ui.Select compact hideLabel label="응답 종류" value={form.custom ? "custom" : selection.selected.kind}
          options={[...new Set([...selection.responses.map(r => r.kind), "custom"])].map(value => ({ value, label: responseNames[value] }))}
          onValueChange={kind => choose(pairOf(kind === "custom" ? selection.selected : selection.responses.find(r => r.kind === kind)), kind === "custom")} />
        <Signals {...{ ui, selection, choose }} draft={form.pair} pick={drawing.pick} startPick={drawing.startPick} />
        {plan.selection && <span style={muted}>{selection.selected.sign < 0 && "−"}{signalName(selection, selection.selected.output)}
          {" ÷ "}{signalName(selection, selection.selected.reference)}</span>}
      </>}
      <div style={{ ...grid, borderTop: border, paddingTop: "var(--space-2)" }}>
        주파수 (Hz)<div style={{ ...pair, gridTemplateColumns: "1fr auto 1fr", alignItems: "center" }}>
          {field("from_Hz", "시작 주파수", defaults.from_Hz)}–{field("to_Hz", "끝 주파수", defaults.to_Hz)}
        </div>
        {selection && <span style={{ ...muted, gridColumn: "1/-1" }}>권장 상한 {selection.recommendedMax_Hz.toLocaleString()} Hz · 로그 간격</span>}
        측정점 수{field("points", "측정점 수")}
      </div>
      <div style={{ ...row, justifyContent: "space-between" }}>
        <ui.Button size="sm" variant="ghost" aria-expanded={details} onClick={() => setDetails(!details)}>
          {details ? "⌄" : "›"} 고급 설정</ui.Button>
        <span style={muted}>피크 {form.manualPeak ? "직접" : "자동"} · 정착 {form.manualSettle ? "직접" : "자동"}</span>
      </div>
      {details && <div style={grid}>
        교란 피크<div ref={peakField} style={pair}>{auto("manualPeak", "교란 피크")}{form.manualPeak && field("peak", "교란 피크")}</div>
        기동 대기 (ms){field("warmup_s", "기동 대기", defaults.warmup_s * 1000 || "자동")}
        최소 정착 (ms)<div style={pair}>{auto("manualSettle", "최소 정착")}{form.manualSettle && field("minSettle_s", "최소 정착")}</div>
        정착 주기 수{field("settleCycles", "정착 주기 수", defaults.settleCycles)}
        측정 주기 수{field("cycles", "측정 주기 수", defaults.cycles)}
        동시 실행 수{field("jobs", "동시 실행 수", defaults.jobs)}
      </div>}
      {!settings && <span style={danger}>점 수와 직접 지정한 칸에 숫자를 입력하세요.</span>}
      {!!plan.aboveRecommendedBand?.length && <span style={{ color: "var(--id-color-warning)" }}>
        △ 권장 대역 초과 {plan.aboveRecommendedBand.length}점 · 측정 불가 {plan.frequencyOutOfRange.length}점</span>}
      {!active && <ui.Button variant="default" disabled={disabled || !plan.count || !!plan.error || !plan.selection}
        onClick={() => start({ settings, revision: plan.revision, preview: plan })}>AC 스윕 실행{plan.count ? " · " + plan.count + "점" : ""}</ui.Button>}
    </>}
    {viewing && <ui.Button onClick={() => drawing.begin(matches ? result.target : undefined)}>새 스윕 설정</ui.Button>}
    {failed?.reason === "injectionBetween" ? <PairError {...{ ui, choose }} error={failed} pair={form.pair} />
      : failed && <div style={danger} role="alert">{failed.code === "peakRequired" ? <>
      {peakRequiredText}
      <ui.Button size="sm" onClick={() => {
        setDetails(true); change({ manualPeak: true });
        requestAnimationFrame(() => peakField.current?.querySelector("input")?.focus());
      }}>피크 입력</ui.Button>
    </> : failed.code === "revisionConflict" ? "회로가 바뀌었습니다. 미리보기를 확인하고 다시 실행하세요."
      : failed.code === "runInProgress" ? "이 회로에서 실행 중인 작업을 먼저 마치거나 중지하세요."
      : acMessage(failed, failed === plan.error ? "주파수 범위와 측정점 수, 고급 설정을 확인하세요." : undefined)}</div>}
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
