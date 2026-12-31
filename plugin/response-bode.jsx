import React, { useEffect, useRef, useState } from "react";
import { acMessage, directTarget, pairOf, pinOwner, pointWarnings, signalName } from "./ac-sweep.js";
import { draftValues } from "./compensator.js";
import { editorRequest, useCompensator } from "./compensator.jsx";
import { postSignal, sameFile } from "./rules.js";
import { responseRange, ViewButtons } from "./response-zoom.jsx";
import { inks, ResponseChart, Trace } from "./response-chart.jsx";
import { ResponseCompensator } from "./response-compensator.jsx";
import { Chevron, Metric } from "./response-parts.jsx";
import { Elapsed } from "./response-session.jsx";
import {
  between, comparable, conditionForm, conditionProblem, conditionSettings, crossingText, curvePoints, decreaseText, gainText, hertz, limitText, loadText, margin, marginNote, marginText,
  milliseconds, needsProjection, periodText, pointReasons, canRepick, predictedMargin, quantity, reasonNames, reasonTexts, responseKinds, rippleAdvice, stages, stopNotice, troubles, tunable, uncheckedText, wholeCurve,
} from "./response.js";

const warning = "var(--id-color-warning)";
const danger = "var(--id-color-danger)";
const inkOf = { output: inks.gain, reference: "var(--id-color-success)" };
const roles = { output: "분자", reference: "분모" };

/**
 * The chosen signals over the measured points, worked out by the core from the sweep it keeps.
 * While crossings are still checked every new point asks again, over what the last answer shows.
 */
function useProjection(adapter, file, { result, base }, choice) {
  const [reply, setReply] = useState({});
  const pair = wholeCurve(result) && choice ? pairOf(choice) : null;
  const wanted = [result, base].map(sweep => pair && sweep?.rows.length && needsProjection(sweep, pair) ? sweep.sweepId : null);
  const same = wanted.some(Boolean) ? JSON.stringify([...wanted, pair]) : null;
  const key = same && JSON.stringify([...wanted, pair, wanted[0] && !result.done ? result.event?.seq : null]);
  useEffect(() => {
    if (!key) return;
    let live = true;
    const [sweepId, baseId, pair] = JSON.parse(key);
    const project = sweepId => adapter.call("acResponse", { file, sweepId, pair }).then(reply => reply.sweep);
    // An earlier sweep that cannot show this response only leaves the comparison out.
    Promise.all([sweepId ? project(sweepId) : null, baseId ? project(baseId).catch(() => null) : null]).then(
      ([result, base]) => { if (live) setReply({ key, same, result, base }); },
      error => { if (live) setReply({ key, same, error }); });
    return () => { live = false; };
  }, [adapter, file, key]);
  if (!key) return { result, base };
  if (reply.same === same && !reply.error) return { result: wanted[0] ? reply.result : result, base: wanted[1] ? reply.base : base };
  return { result, base, error: reply.same === same ? reply.error : null, pending: reply.same !== same };
}

/** Marks the shown signals on the drawing, and takes the signal picked there. */
function useDrawing(adapter, file, sweepId, selection, enabled, choose) {
  const [pick, setPick] = useState(null);
  const selected = selection?.selected;
  const key = selected && JSON.stringify(selected);
  const role = enabled ? pick?.role : null;
  const latest = useRef();
  const publish = (selected, focus) => postSignal(adapter.channel, { type: "acDisplay", file, sweepId, selected,
    // The channel refuses a message with an undefined field.
    role: focus ?? role ?? null, focus: !!focus, enabled });
  latest.current = message => {
    if (!sameFile(message.file, file) || message.sweepId !== sweepId || !selected) return;
    if (message.type === "acQuery") publish(selected);
    if (!enabled) return;
    if (message.type === "acPick") start(message.role);
    if (message.type === "acPicked" && message.role === pick?.role) {
      if (message.options.length === 1) take(message.options[0]);
      else setPick({ role: message.role, options: message.options });
    }
  };
  useEffect(() => {
    if (!key) return;
    publish(JSON.parse(key));
    return () => { postSignal(adapter.channel, { type: "acDisplay", file, sweepId, selected: null }); };
  }, [adapter.channel, file, sweepId, key, role, enabled]);
  useEffect(() => adapter.channel?.subscribe(message => { if (message) latest.current(message); }), [adapter.channel]);
  function start(role) {
    setPick(role && { role });
    if (role) publish(selected, role);
  }
  function take(value) {
    choose({ ...pairOf(selected), [pick.role]: value });
    setPick(null);
  }
  return { pick: enabled ? pick : null, start, take };
}

export function ResponseBode({ zoom, ui, adapter, file, session, revision, choice, setChoice, measure, conditions, setConditions, conditionsError, stale, fill, setFill }) {
  const { result: original, active, loads, asIs } = session;
  const { trace } = original.event ?? {};
  const { result, base: earlier, error: pairError, pending } = useProjection(adapter, file, session, choice);
  const base = comparable(earlier, result);
  const [cursor, setCursor] = useState(null);
  const [folded, setFolded] = useState(true);
  const [reason, setReason] = useState(null);
  const conditionsButton = useRef();
  const { selection, sweepId } = result;
  const selected = selection?.selected;
  const loop = !!selected?.loopGain;
  const points = curvePoints(result);
  const full = [result.settings.from_Hz, result.settings.to_Hz].map(Math.log10);
  const range = responseRange(zoom, { key: full.join(), full, minimum: .1 });
  const extra = result.extra?.length ?? 0;
  const whole = wholeCurve(original);
  const kinds = selection ? responseKinds(selection) : [];
  // A place that stopped on its output can be measured for another one.
  const repick = canRepick(original);
  const shown = pairError || repick ? choice ?? selected : selected;
  const custom = choice ? !!choice.custom : selected?.kind === "custom";
  const drawing = useDrawing(adapter, file, sweepId, selection, whole && !!revision.editor && !stale, pair => setChoice({ ...pair, custom: true }));

  const canTune = tunable(original);
  const tuning = useCompensator(adapter, file, revision, canTune ? sweepId : null, undefined, original.done, original.selection?.blockId);
  const prediction = canTune && loop && !tuning.applied && tuning.preview?.summary ? tuning.preview : null;
  // Values picked on the map arrive before the candidates of this sweep do.
  const { candidate, version } = tuning;
  useEffect(() => {
    if (!fill || candidate?.blockId !== fill.blockId || version == null) return;
    tuning.change({ values: draftValues(candidate, fill) });
    setFill(null);
  }, [fill, candidate, version]);
  useEffect(() => { setReason(null); setCursor(null); }, [sweepId, selected?.output, selected?.reference]);

  const margins = loop ? { gain: margin(result, "gain"), phase: margin(result, "phase") } : null;
  const notice = stopNotice(original, loads);
  const fixed = original.settings.fixedLoad;
  const held = selection && ["output", "reference"].map(role => selection.signals[selected[role]]).find(s => s?.basis === "held");
  const direct = original.done && whole && original.target && revision.editor && !stale && directTarget(result);
  const trouble = active ? [] : troubles(points);
  const unchecked = active ? [] : (result.crossings ?? []).filter(c => c.status === "unchecked");
  const periodic = original.reasons?.includes("periodic");
  function showReason({ currentTarget }) { setReason(current => current ? null : { anchor: currentTarget }); }
  const label = [gainText(base?.gains), base?.settings.fixedLoad && "부하 " + loadText(base.settings.fixedLoad)].filter(Boolean).join(" · ");
  const automatic = session.snapshot && Object.values(session.snapshot).every(value => !value?.trim());
  const status = result.operating && <span title="여유를 측정한 운전점">{milliseconds(result.operating.to_s)} · 출력 {quantity(result.operating.mean, result.operating.unit)}</span>;

  return <>
    <div className="litzsim-response-row" style={{ marginTop: 8 }}>
      <span role="group" aria-label="응답 종류" style={{ display: "flex", gap: 2, flexWrap: "wrap" }}>
        {kinds.map(({ kind, label }) => {
          const pressed = (custom ? "custom" : selected.kind) === kind;
          return <ui.Button key={kind} size="sm" variant={pressed ? "outline" : "ghost"} aria-pressed={pressed} disabled={pending || !whole && !(repick && (kind === "custom" || custom))}
            onClick={() => setChoice(kind === "custom" ? { ...pairOf(selected), custom: true }
              : pairOf(selection.responses.find(r => r.kind === kind)))}>{label}</ui.Button>;
        })}
      </span>
      <span className="litzsim-response-end">
        <ui.Button ref={conditionsButton} size="sm" variant="ghost" aria-expanded={!!conditions} aria-haspopup="dialog"
          onClick={() => setConditions(conditions ? null : conditionForm(session))}>
          {hertz(original.settings.from_Hz)}–{hertz(original.settings.to_Hz)}{session.snapshot && (automatic ? " · 자동" : " · 직접")} <Chevron open /></ui.Button>
      </span>
    </div>
    <Conditions {...{ ui, adapter, file, revision, session, conditions, setConditions, measure, error: conditionsError }} anchor={conditionsButton} />

    {selection && !loop && <div className="litzsim-response-row litzsim-response-pair">
      {custom ? Object.keys(roles).map((role, i) => <React.Fragment key={role}>
        {i === 1 && "÷"}<b style={{ color: inkOf[role] }}>{roles[role]}</b>
        <span style={{ width: 170 }}><ui.Select compact hideLabel label={roles[role] + " 신호"} disabled={!whole && !repick}
          value={shown[role]} options={Object.keys(selection.signals).map(value => ({ value, label: signalName(selection, value) }))}
          onValueChange={value => setChoice({ ...pairOf(shown), [role]: value, custom: true })} /></span>
        {revision.editor && !stale && <ui.Button size="sm" variant="ghost" disabled={!whole}
          aria-pressed={drawing.pick?.role === role} onClick={() => drawing.start(role)}>도면에서</ui.Button>}
      </React.Fragment>) : <span>{selected.sign < 0 && "−"}<b style={{ color: inkOf.output }}>{signalName(selection, selected.output)}</b>
        {" ÷ "}<b style={{ color: inkOf.reference }}>{signalName(selection, selected.reference)}</b></span>}
    </div>}
    {loop && custom && <div className="litzsim-response-row litzsim-response-pair">
      <span>분자나 분모를 바꾸려면 도면에서 신호를 고르세요.</span>
      {Object.keys(roles).map(role => <ui.Button key={role} size="sm" variant="ghost" disabled={!whole || !revision.editor || stale}
        aria-pressed={drawing.pick?.role === role} onClick={() => drawing.start(role)}>{roles[role]}</ui.Button>)}
    </div>}
    {drawing.pick && <div className="litzsim-response-row" role="status">
      {drawing.pick.options?.length ? drawing.pick.options.map(value =>
        <ui.Button key={value} size="sm" onClick={() => drawing.take(value)}>{signalName(selection, value)}</ui.Button>)
        : <span>{drawing.pick.options ? "고를 수 없는 위치입니다. " : ""}도면에서 {roles[drawing.pick.role]} 신호를 누르세요.</span>}
      <ui.Button size="sm" variant="ghost" onClick={() => drawing.start(null)}>취소</ui.Button>
    </div>}
    {pairError && <div className="litzsim-response-row" role="alert" style={{ color: danger }}>
      <span>{acMessage(pairError)}</span>
      {pairError.reason === "injectionBetween" && pairError.expected &&
        <ui.Button size="sm" onClick={() => setChoice({ ...choice, reference: pairError.expected })}>주입 후단을 분모로</ui.Button>}
    </div>}

    {original.settings.mode === "loop" && <ResponseCompensator {...{ ui, adapter, file, revision, tuning, measure }} blockId={selection?.blockId} waiting={!canTune} />}
    {margins && <Metrics {...{ result, margins, prediction }} advice={prediction && rippleAdvice(result, prediction, tuning)} base={!prediction && base} />}

    <div className="litzsim-response-row litzsim-response-trust" role="status">
      {active ? <ol className="litzsim-response-steps">{stages(result).map(stage =>
        <li key={stage.label.split(" ")[0]} data-state={stage.state}>{stage.label}</li>)}</ol>
        : notice ? <span style={{ color: warning, fontWeight: 600 }}>△ 멈춤 · {periodic ? "운전점이 주기적으로 변함" : notice.title}</span>
        : original.state === "failed" && !points.length ? <span style={{ color: danger, fontWeight: 600 }}>측정 실패</span>
        : !points.length ? <span>{original.state === "canceled" ? "중지됨 · 곡선이 나오기 전" : "측정이 끝나지 않음"}</span>
        : <>
          {periodic ? <span style={{ color: warning, fontWeight: 600 }}>△ 운전점이 {periodText(original.operating?.period_s)} 변해 곡선 전체를 믿기 어려움</span>
            : trouble.length ? <span style={{ color: warning, fontWeight: 600 }}>△ {trouble[0].label} · {trouble[0].span}{trouble.length > 1 && ` 외 ${trouble.length - 1}가지`}</span>
            : null}
          {!periodic && !trouble.length && <span>{endings[original.state]} · 측정점 {result.rows.length}개{extra > 0 && ` + 교차점 확인 ${extra}개`}</span>}
          {(periodic || trouble.length > 0) && original.state !== "completed" && <span>{endings[original.state]}</span>}
          {(fixed || status) && <span>{fixed && <b style={{ color: "var(--id-color-text)" }}>부하 {loadText(fixed)} 고정</b>}{fixed && status && " · "}{status}</span>}
          {held && <span title="PWM이 읽어 유지한 값으로 응답을 나눴습니다.">분모는 유지한 값 · {held.sampleAt ?? held.pin}</span>}
          {stale && <b style={{ color: warning }}>이전 결과</b>}
        </>}
      <span className="litzsim-response-end">
        {!active && points.length > 0 && (periodic || trouble.length > 0 || unchecked.length > 0) &&
          <ui.Button size="sm" variant="ghost" aria-expanded={!!reason} onClick={showReason}>이유</ui.Button>}
        <Elapsed result={original} active={active} />
        {points.length > 0 && <ViewButtons {...{ ui, range }} />}
      </span>
    </div>
    {original.state === "failed" && !notice && <div className="litzsim-response-row" role="alert" style={{ color: danger }}>
      <span>{acMessage(original.error, "측정하지 못했습니다.")}</span>
      {original.error?.targetId && <ui.Button size="sm" onClick={() => tuning.locate(original.error.targetId)}>{original.error.targetId} 보기</ui.Button>}
    </div>}
    {direct && <div className="litzsim-response-row" style={{ color: warning }}>분모 신호가 약한 점이 있습니다.
      <ui.Button size="sm" onClick={() => { setChoice(null); measure({ target: direct }); }}>조작량에 직접 주입해 다시 측정</ui.Button></div>}

    {loads?.length > 0 && !notice && <div className="litzsim-response-row litzsim-response-hold">
      <span>부하를 고정하고 다시 측정</span>
      <LoadButtons {...{ ui, loads, measure }} pressed={original.settings} disabled={active} asIs={asIs} />
      <span className="litzsim-response-end">회로 원본은 그대로</span>
    </div>}

    <ResponseChart {...{ range, result, base, prediction, margins, active, cursor, setCursor }} baseLabel={label}
      openPoint={(point, anchor) => setReason({ point, anchor })}>
      {active && !points.length && <div className="litzsim-response-card" data-chart-card="">
        <p><b>기동{trace && " · " + signalName(selection, trace.channel).replace(/ \(.*\)$/, "")}</b>
          {trace?.samples.length > 0 && <span>{quantity(trace.samples.at(-1)[1], trace.unit)}</span>}</p>
        {trace && <><Trace samples={trace.samples} />
          <p className="litzsim-response-muted"><span>0</span><span>{milliseconds(result.event?.simulated_s ?? trace.samples.at(-1)[0])}</span></p></>}
      </div>}
      {!active && notice && <div className="litzsim-response-card" data-chart-card="" role="group" aria-label={notice.title} style={{ width: "min(400px, calc(100% - 80px))", fontSize: "var(--font-size-sm)" }}>
        <b>{notice.title}</b>
        <div>{notice.text}</div>
        {trace && <StoppedTrace {...{ trace, selection }} operating={original.operating} />}
        {notice.periodic && <>
          {(loads?.length ? loads : [null]).map((load, i) => <div key={load?.pin ?? "none"} className="litzsim-response-row" style={{ marginTop: 10 }}>
            {load && <><span>{loads.length > 1 && pinOwner(load.pin) + " "}부하를 고정하고 측정</span>
              {load.values.map(value => <ui.Button key={value} size="sm" variant="default"
                onClick={() => measure({ load: { fixedLoad: { pin: load.pin, value } } })}>{loadText({ value }, load.unit)}</ui.Button>)}</>}
            {!i && <span className="litzsim-response-end"><ui.Button size="sm" disabled={!notice.asIs} onClick={() => measure({ load: { periodic: "measure" } })}>그대로 측정</ui.Button></span>}
          </div>)}
          <div className="litzsim-response-muted" style={{ marginTop: 6 }}>회로 원본은 그대로</div>
        </>}
        {notice.peak && <div className="litzsim-response-row" style={{ marginTop: 10 }}>
          <ui.Button size="sm" variant="default" onClick={() => setConditions(conditionForm(session))}>주입 크기 입력</ui.Button></div>}
      </div>}
    </ResponseChart>

    <div className="litzsim-response-row">
      <ui.Button size="sm" variant="ghost" aria-expanded={!folded} disabled={!points.length} onClick={() => setFolded(!folded)}>
        <Chevron open={!folded} />측정점 {points.length ? result.rows.length : original.settings.points}개{extra > 0 && ` + 교차점 확인 ${extra}개`}</ui.Button>
    </div>
    {!folded && points.length > 0 && <div className="litzsim-response-fold">
      <table className="litzsim-response-points">
        <thead><tr><th>주파수 (Hz)</th><th>이득 (dB)</th><th>위상 (°)</th><th>상태</th></tr></thead>
        <tbody>{points.map(p => <tr key={p.id} data-selected={p.id === cursor || undefined} onPointerEnter={() => setCursor(p.id)}>
          <td>{p.frequency_Hz.toFixed(1)}</td><td>{p.measured ? p.gain.toFixed(2) : "—"}</td><td>{p.measured ? p.phase.toFixed(1) : "—"}</td>
          <td><PointState point={p} /></td>
        </tr>)}</tbody>
      </table>
    </div>}

    <ui.Popover label={reason?.point ? "측정점" : "믿기 어려운 이유"} anchor={reason?.anchor ?? null} open={!!reason}
      onOpenChange={open => { if (!open) setReason(null); }} align="end">
      {reason && <div className="litzsim-response-why">
        <h3>{reason.point ? hertz(reason.point.frequency_Hz) : "믿기 어려운 이유"}</h3>
        {reason.point ? <PointReason point={reason.point} /> : <>
          {periodic && <div><b>{reasonNames.periodic}</b><br />{reasonTexts.periodic}</div>}
          {trouble.map(({ code, points, span, label }) => <div key={code}><b>{label}</b> · {span}<br />{reasonTexts[code] ?? [...new Set(points.map(pointText))].join(" · ")}</div>)}
          {unchecked.map(c => <div key={c.id}><b>{{ gain: "0 dB 교차", phase: "−180° 교차", touch: "0 dB 접점" }[c.kind]} 확인 못함</b><br />{uncheckedText(c, original)}</div>)}
        </>}
        {periodic && loads?.length > 0 && <div className="litzsim-response-row">부하를 고정하고 다시 측정
          <LoadButtons {...{ ui, loads, measure }} fixedOnly /></div>}
      </div>}
    </ui.Popover>
  </>;
}

const endings = { completed: "완료", canceled: "중지됨", failed: "실패", incomplete: "측정이 끊김" };

const pointText = point => point.error ? acMessage(point.error, "응답이 나오지 않음")
  : pointWarnings({ warnings: (point.warnings ?? []).filter(code => !reasonNames[code]), solverWarnings: point.solverWarnings });

function PointState({ point }) {
  if (point.status === "failed") return <span style={{ color: danger }}>실패 · {pointText(point)}</span>;
  const reasons = [...pointReasons(point).map(code => reasonNames[code]), pointText(point)].filter(Boolean);
  if (reasons.length) return <span style={{ color: warning }}>△ {reasons.join(" · ")}</span>;
  return { turn: "꺾이는 자리", cross: "교차점", range: "교차 구간" }[point.source] ?? "—";
}

function PointReason({ point }) {
  const { windowDelta, sizeDelta } = point;
  const text = pointText(point);
  return <>
    {pointReasons(point).map(code => <div key={code}><b>{reasonNames[code]}</b><br />{reasonTexts[code]}
      {code === "limit" && point.limits?.map(limit => <div key={limit.blockId}>{limitText(limit)}에 닿음</div>)}</div>)}
    {text && <div>{text}</div>}
    {point.measured && windowDelta && sizeDelta && <table>
      <thead><tr><th /><th>이득 차이</th><th>위상 차이</th></tr></thead>
      <tbody>{[["앞뒤 구간", windowDelta[0]], ["주입 크기 절반", sizeDelta]].map(([label, [gain, phase]]) =>
        <tr key={label}><th>{label}</th><td>{gain.toFixed(2)} dB</td><td>{phase.toFixed(1)}°</td></tr>)}</tbody>
    </table>}
  </>;
}

function Metrics({ result, margins, prediction, base, advice }) {
  const ahead = prediction && { gain: predictedMargin(prediction, "gain"), phase: predictedMargin(prediction, "phase") };
  const older = prediction ? margins : base && { gain: margin(base, "gain"), phase: margin(base, "phase") };
  const { gain, phase } = ahead ?? margins;
  const many = phase.count > 1 && (phase.settled ? `${phase.count}곳 중 여유 최소` : `${phase.count}곳 확인`);
  const expected = m => m.count > 1 ? "예상 최소" : "예상";
  const cells = [
    ["0 dB 교차", phase, crossingText, many || (prediction ? "" : marginNote(phase, result)), older?.phase],
    ["위상 여유", phase, m => marginText(m, "°"), prediction ? expected(phase) : marginNote(phase, result), older?.phase],
    ["이득 여유", gain, m => marginText(m, " dB"), prediction ? expected(gain) : marginNote(gain, result), older?.gain, decreaseText(gain, older?.gain)],
  ];
  return <div className="litzsim-response-metrics">{cells.map(([name, m, text, note, before, detail]) => <Metric key={name} name={name} note={note} detail={detail}
    before={before && Number.isFinite(before.value) ? text(before) : null} value={(m.crossing?.reasons?.length ? "△ " : "") + text(m)}
    tone={prediction ? m.status === "lost" ? "warning" : "ahead" : m.crossing?.reasons?.length ? "warning" : m.status === "estimated" || !m.settled && !Number.isFinite(m.value) ? "wait" : undefined}
    word={!Number.isFinite(m.value) && m.status !== "waiting"} />)}
    {advice && <p role="note">△ {advice}</p>}
  </div>;
}

function LoadButtons({ ui, loads, measure, pressed, disabled, asIs, fixedOnly }) {
  return <span role="group" aria-label="고정할 부하" className="litzsim-response-segments">
    {loads.flatMap(load => load.values.map(value => {
      const current = pressed?.fixedLoad?.pin === load.pin && pressed.fixedLoad.value === value;
      return <ui.Button key={load.pin + value} size="sm" variant="ghost" aria-pressed={current} disabled={disabled}
        onClick={() => { if (!current) measure({ load: { fixedLoad: { pin: load.pin, value } } }); }}>
        {loads.length > 1 && pinOwner(load.pin) + " "}{loadText({ value }, load.unit)}</ui.Button>;
    }))}
    {!fixedOnly && <ui.Button size="sm" variant="ghost" aria-pressed={!pressed.fixedLoad} disabled={disabled || asIs === false}
      onClick={() => { if (pressed.fixedLoad) measure({ load: { periodic: "measure" } }); }}>그대로</ui.Button>}
  </span>;
}

// Three periods show the repetition. The whole startup would flatten it.
function StoppedTrace({ trace, selection, operating }) {
  const end = operating?.to_s ?? trace.samples.at(-1)?.[0] ?? 0;
  const from = operating?.period_s ? Math.max(0, end - 3 * operating.period_s) : 0;
  const values = trace.samples.filter(([t]) => t >= from).map(([, v]) => v);
  if (values.length < 2) return null;
  return <div style={{ marginTop: 6 }}>
    <Trace samples={trace.samples} from={from} height={44} zero={false} />
    <p className="litzsim-response-muted"><span>{signalName(selection, trace.channel).replace(/ \(.*\)$/, "")} {Math.min(...values).toFixed(2)}–{Math.max(...values).toFixed(2)} {trace.unit}</span>
      <span>{between([from, end], milliseconds)}</span></p>
  </div>;
}

/** Points the core would measure above its recommended band, asked while the range is typed. */
function useBand(adapter, file, { value, editor }, result, conditions) {
  const [reply, setReply] = useState({});
  const typed = conditions && !conditionProblem(conditions) && (conditions.from_Hz?.trim() || conditions.to_Hz?.trim());
  const key = typed && value ? JSON.stringify([value, conditionSettings(result, conditions)]) : null;
  useEffect(() => {
    if (!key) return;
    let live = true;
    const settings = JSON.parse(key)[1];
    const timer = setTimeout(async () => {
      try {
        if (editor) await editorRequest(adapter.channel, file, value, "tuningSource");
        const { aboveRecommendedBand } = await adapter.call("acSweepPreview", { file, expectedRevision: value, editor, settings });
        if (live) setReply({ key, above: aboveRecommendedBand });
      } catch { if (live) setReply({}); } // Starting tells what is wrong with the conditions.
    }, 200);
    return () => { live = false; clearTimeout(timer); };
  }, [adapter, file, value, editor, key]);
  return reply.key === key ? reply.above ?? [] : [];
}

function Conditions({ ui, adapter, file, revision, session, conditions, setConditions, measure, anchor, error }) {
  const { settings, basePeak, selection } = session.result;
  const problem = conditions && conditionProblem(conditions);
  const above = useBand(adapter, file, revision, session.result, conditions);
  const unit = Object.values(selection?.signals ?? {}).find(s => s.kind === "after")?.unit;
  const field = (key, label, placeholder) => <span style={{ width: 84 }}><ui.Input compact aria-label={label} value={conditions[key]}
    placeholder={placeholder} aria-invalid={problem === key || undefined} onChange={e => setConditions({ ...conditions, [key]: e.target.value })} /></span>;
  const run = () => { if (!problem && !session.active) measure({ conditions }); };
  return <ui.Popover label="측정 조건" anchor={anchor.current} open={!!conditions} align="end" onOpenChange={open => { if (!open) setConditions(null); }}>
    {conditions && <div className="litzsim-response-conditions" onKeyDown={e => { if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target.matches("input")) run(); }}>
      <h3>측정 조건</h3>
      <span>주파수 (Hz)</span><span>{field("from_Hz", "시작 주파수", String(settings.from_Hz))} – {field("to_Hz", "끝 주파수", String(settings.to_Hz))}</span>
      {above.length > 0 && <span role="status" style={{ gridColumn: "1/-1", color: warning }}>△ 권장 대역보다 높은 점 {above.length}개 · {hertz(Math.min(...above))}부터</span>}
      <span>측정점 수</span><span>{field("points", "측정점 수", String(settings.points))}</span>
      <span>주입 크기</span><span>{field("peak", "주입 크기", "자동")}{settings.peak == null && basePeak != null &&
        <span className="litzsim-response-muted">자동 {quantity(basePeak, unit)}</span>}</span>
      <span>병렬 계산 수</span><span>{field("jobs", "병렬 계산 수", String(settings.jobs ?? "자동"))}</span>
      {(problem || error) && <span role="alert" style={{ gridColumn: "1/-1", color: danger }}>{problem ? "0보다 큰 수를 입력하세요. 비우면 자동입니다." : error}</span>}
      <span style={{ gridColumn: "1/-1", textAlign: "end" }}><ui.Button size="sm" variant="default" disabled={!!problem || session.active} onClick={run}>이 조건으로 측정</ui.Button></span>
    </div>}
  </ui.Popover>;
}
