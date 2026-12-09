import React from "react";
import { parseSI } from "./parts.js";
import { formatValue } from "./plot.js";
import { fileKey, postSignal } from "./rules.js";

const PLACEMENTS = [
  { value: "off", label: "현재 화면" },
  { value: "wave", label: "1 · 파형 아래" },
  { value: "signals", label: "2 · 왼쪽 측정 신호" },
  { value: "results", label: "3 · 도면 아래" },
];
const METRICS = [
  { value: "ripple", label: "리플" },
  { value: "average", label: "평균" },
  { value: "rms", label: "RMS" },
  { value: "minimum", label: "최소" },
  { value: "maximum", label: "최대" },
];
const CLOCK_TYPES = new Set(["pwm", "dutyPwm", "digitalPwm", "carrier", "sine"]);
const border = "var(--border-width) solid var(--id-color-border)";
const flex = { display: "flex", alignItems: "center", gap: "var(--space-2)", flexWrap: "wrap" };
const small = { fontSize: "var(--font-size-sm)", overflowWrap: "anywhere" };
const muted = { ...small, color: "var(--id-color-text-muted)" };
const modeKey = "spike-506-placement";
const keyForFile = file => "spike-506:" + fileKey(file);

export function useMeasurementPlacement(adapter) {
  const [placement, setPlacement] = React.useState("off");
  React.useEffect(() => {
    let live = true;
    adapter.storage.get(modeKey).then(value => {
      if (live && PLACEMENTS.some(option => option.value === value)) setPlacement(value);
    }).catch(() => {});
    const unsubscribe = adapter.channel?.subscribe?.(message => {
      if (message?.type === modeKey) setPlacement(message.value);
    });
    return () => { live = false; unsubscribe?.(); };
  }, [adapter]);
  return [placement, value => {
    setPlacement(value);
    postSignal(adapter.channel, { type: modeKey, value });
    adapter.storage.set(modeKey, value).catch(() => {});
  }];
}

export function MeasurementPlacement({ ui, value, onChange }) {
  return <ui.Select compact hideLabel label="측정 시안" value={value} options={PLACEMENTS} onValueChange={onChange} />;
}

export function useMeasurementRun(adapter, file, completedId) {
  const [result, setResult] = React.useState(null);
  React.useEffect(() => {
    if (!file) return;
    let live = true;
    adapter.call("runs", { file }).then(({ runs }) => {
      if (live) setResult({ file, run: runs.find(run => run.state === "completed") });
    }).catch(() => {});
    return () => { live = false; };
  }, [adapter, file, completedId]);
  return result?.file === file ? result.run : null;
}

function useDefinitions(adapter, file) {
  const key = keyForFile(file);
  const [rows, setRows] = React.useState(null);
  const saving = React.useRef(Promise.resolve());
  React.useEffect(() => {
    let live = true;
    adapter.storage.get(key).then(value => {
      if (live) setRows(Array.isArray(value) ? value : []);
    }).catch(() => { if (live) setRows([]); });
    const unsubscribe = adapter.channel?.subscribe?.(message => {
      if (message?.type === key) setRows(message.rows);
    });
    return () => { live = false; unsubscribe?.(); };
  }, [adapter, key]);
  return [rows, next => {
    setRows(next);
    postSignal(adapter.channel, { type: key, rows: next });
    saving.current = saving.current.then(() => adapter.storage.set(key, next)).catch(() => {});
  }];
}

function useRunClocks(adapter, file, run) {
  const [snapshot, setSnapshot] = React.useState(null);
  const runId = run?.runId;
  const revision = run?.revision;
  React.useEffect(() => {
    if (!runId) return;
    let live = true;
    const folder = file.replace(/[^\\/]+$/, "");
    adapter.call("inspect", { file: folder + "runs/" + runId + "/circuit.litzsim" }).then(opened => {
      if (!live) return;
      const clocks = opened.revision === revision
        ? Object.entries(opened.document.parts).flatMap(([id, part]) => {
          const hz = opened.resolvedParameters[id]?.frequency_Hz;
          if (!CLOCK_TYPES.has(part.type) || !Number.isFinite(hz) || hz <= 0) return [];
          return [{ id, hz, kind: part.type === "sine" ? "사인 전원" : part.type === "carrier" ? "캐리어" : "PWM" }];
        }) : [];
      setSnapshot({ runId, clocks });
    }).catch(() => { if (live) setSnapshot({ runId, clocks: [] }); });
    return () => { live = false; };
  }, [adapter, file, runId, revision]);
  return snapshot?.runId === runId ? snapshot?.clocks : null;
}

const states = {
  pending: ["neutral", "값 대기"],
  missingSignal: ["warning", "대상 신호 없음"],
  missingClock: ["warning", "기준 없음"],
  short: ["warning", "구간 부족"],
  passed: ["ok", "통과"],
  failed: ["error", "실패"],
  measured: ["neutral", "측정됨"],
  unavailable: ["warning", "계산 불가"],
};

async function measure(adapter, file, run, clocks, row) {
  const channel = run.channels.find(channel => channel.name === row.channel);
  const clock = clocks.find(clock => clock.id === row.clock);
  if (!channel) return { status: "missingSignal" };
  if (!clock) return { status: "missingClock" };
  const [first, to] = run.timeRange;
  const from = to - row.cycles / clock.hz;
  const reference = { from, to, hz: clock.hz };
  if (from < first - 8 * Number.EPSILON * Math.max(Math.abs(first), Math.abs(to))) {
    return { status: "short", reference };
  }
  try {
    const measured = await adapter.call("measure", {
      file, runId: run.runId, channels: [row.channel], from_s: Math.max(from, first), to_s: to,
    });
    const stats = measured.channels[0];
    const value = row.metric === "ripple" ? stats.maximum - stats.minimum : stats[row.metric];
    if (!Number.isFinite(value)) return { status: "unavailable", reference };
    return {
      reference: { ...reference, from: measured.timeRange[0], to: measured.timeRange[1] },
      value, unit: row.metric === "ripple" && channel.unit === "V" ? "Vpp" : channel.unit,
      status: row.limit === null ? "measured" : value <= row.limit ? "passed" : "failed",
    };
  } catch {
    return { status: "unavailable", reference };
  }
}

function useResults(adapter, file, run, clocks, rows) {
  const [measured, setMeasured] = React.useState(null);
  React.useEffect(() => {
    if (!run || !clocks || !rows?.length) return;
    let live = true;
    Promise.all(rows.map(row => measure(adapter, file, run, clocks, row))).then(values => {
      if (live) setMeasured({ run, rows, values });
    });
    return () => { live = false; };
  }, [adapter, file, run, clocks, rows]);
  return measured?.run === run && measured?.rows === rows ? measured.values : [];
}

function MeasurementForm({ ui, channels, clocks, initial, save, cancel, remove }) {
  const [draft, setDraft] = React.useState(() => ({
    channel: initial?.channel ?? "",
    metric: initial?.metric ?? "ripple",
    clock: initial?.clock ?? (clocks.length === 1 ? clocks[0].id : ""),
    cycles: initial ? String(initial.cycles) : "",
    limit: initial?.limit === null || !initial ? "" : String(initial.limit),
    name: initial?.name ?? "",
  }));
  const change = key => value => setDraft(current => ({ ...current, [key]: value }));
  const unit = channels.find(channel => channel.name === draft.channel)?.unit;
  const cycles = Number(draft.cycles);
  const limit = draft.limit.trim() === "" ? null : parseSI(draft.limit);
  const valid = channels.some(item => item.name === draft.channel) && clocks.some(clock => clock.id === draft.clock)
    && Number.isSafeInteger(cycles) && cycles > 0 && (limit === null || Number.isFinite(limit));
  const input = (key, label, width, placeholder) => <label style={{ ...small, width }}>
    {label}
    <ui.Input compact value={draft[key]} placeholder={placeholder} style={{ width: "100%" }}
      onChange={event => change(key)(event.target.value)} />
  </label>;
  return <form aria-label="측정 정의" style={{ ...flex, alignItems: "end" }} onSubmit={event => {
    event.preventDefault();
    if (valid) save({ ...draft, cycles, limit, name: draft.name.trim(), id: initial?.id ?? crypto.randomUUID() });
  }}>
    <div style={{ minWidth: "7rem", maxWidth: "100%" }}>
      <ui.Select compact label="대상 신호" value={draft.channel} placeholder="신호 선택"
        options={channels.map(channel => ({ value: channel.name, label: channel.name }))}
        onValueChange={change("channel")} />
    </div>
    <ui.Select compact label="측정량" value={draft.metric} options={METRICS} onValueChange={change("metric")} />
    <div style={{ minWidth: "8rem", maxWidth: "100%" }}>
      <ui.Select compact label="기준 소자" value={draft.clock} placeholder="기준 선택"
        options={clocks.map(({ id, hz, kind }) => ({ value: id, label: id + " · " + kind + " · " + formatValue(hz, "Hz") }))}
        onValueChange={change("clock")} />
    </div>
    {input("cycles", "마지막 주기 수", "6rem", "20")}
    {input("limit", unit ? "상한 (" + unit + ")" : "상한", "6rem", "50m")}
    {input("name", "이름 (선택)", "8rem")}
    <ui.Button size="sm" type="submit" disabled={!valid}>{initial ? "적용" : "추가"}</ui.Button>
    <ui.Button size="sm" type="button" variant="ghost" onClick={cancel}>취소</ui.Button>
    {initial && <ui.Button size="sm" type="button" variant="ghost" onClick={remove}>삭제</ui.Button>}
  </form>;
}

function measurementRow(row, result, channels) {
  const unit = channels.find(channel => channel.name === row.channel)?.unit;
  const { reference } = result;
  return {
    ...row,
    label: row.name ? row.name + " · " + row.channel : row.channel,
    quantity: METRICS.find(metric => metric.value === row.metric).label,
    reading: formatValue(result.value, result.unit),
    window: row.clock + " · 마지막 " + row.cycles + "주기" + (reference ? " · " + formatValue(reference.hz, "Hz") : ""),
    times: reference && result.status !== "short"
      ? formatValue(reference.from, "s") + "–" + formatValue(reference.to, "s") : "—",
    bound: row.limit === null ? "—" : formatValue(row.limit, unit) + " 이하",
    status: states[result.status][1],
    tone: states[result.status][0],
  };
}

export function SavedMeasurements({ ui, adapter, file, run, placement, revision }) {
  const [rows, saveRows] = useDefinitions(adapter, file);
  const clocks = useRunClocks(adapter, file, run);
  const results = useResults(adapter, file, run, clocks, rows);
  const [expanded, setExpanded] = React.useState(placement !== "results");
  const [editing, setEditing] = React.useState(null);
  const channels = run?.channels?.filter(channel => channel.name !== "time") ?? [];
  const display = (rows ?? []).map((row, index) => measurementRow(row, results[index] ?? { status: "pending" }, channels));
  const selected = rows?.find(row => row.id === editing);
  const stale = run && revision && run.revision !== revision;
  const compact = placement === "signals";
  const groups = [...new Set(display.map(row => row.channel))];
  const add = () => { setExpanded(true); setEditing("new"); };
  const toggle = () => { setExpanded(!expanded); setEditing(null); };
  const save = value => {
    saveRows(selected ? rows.map(row => row.id === selected.id ? value : row) : [...rows, value]);
    setEditing(null);
  };
  return <section aria-label="저장 측정" data-saved-measurements={placement} style={{
    display: "grid", gap: "var(--space-1)", minWidth: 0, flex: "none",
    borderTop: border, padding: "var(--space-1) var(--space-2)",
  }}>
    <div style={flex}>
      {compact ? <strong style={small}>저장 측정</strong>
        : <ui.Button size="sm" variant="ghost" aria-expanded={expanded} onClick={toggle}>
          {expanded ? "▾" : "▸"} 저장 측정{rows?.length ? " " + rows.length : ""}
        </ui.Button>}
      {!editing && <ui.Button size="sm" disabled={!rows || !channels.length || !clocks?.length}
        onClick={add}>측정 추가</ui.Button>}
      {stale && <ui.Status tone="warning" variant="plain" label="이전 회로 실행" />}
      {!expanded && display.length > 0 && <div aria-label="저장 측정 요약" style={{
        ...flex, flexWrap: "nowrap", flex: "1 1 12rem", minWidth: 0, overflowX: "auto", whiteSpace: "nowrap",
      }}>
        {display.map(row => <span key={row.id} style={{ ...flex, flexWrap: "nowrap", ...small }}>
          {row.label} {row.quantity} <strong>{row.reading}</strong>
          <ui.Status tone={row.tone} variant="plain" label={row.status} />
        </span>)}
      </div>}
    </div>
    {expanded && <>
      {editing && <MeasurementForm key={editing} ui={ui} channels={channels} clocks={clocks ?? []}
        initial={selected} save={save} cancel={() => setEditing(null)}
        remove={() => { saveRows(rows.filter(row => row.id !== editing)); setEditing(null); }} />}
      {!display.length && !editing && <span style={muted}>
        {!run ? "실행을 완료하면 기록된 신호를 고를 수 있습니다." : "저장한 측정이 없습니다."}
      </span>}
      {display.length > 0 && (compact ? <div style={{ display: "grid", gap: "var(--space-1)" }}>
        {groups.map(channel => <div key={channel} style={{ borderTop: border }}>
          <strong style={small}>{channel}</strong>
          {display.filter(row => row.channel === channel).map(row => <div key={row.id} style={small}>
            <div style={flex}>
              <ui.Button size="sm" variant="ghost" onClick={() => setEditing(row.id)}>
                {row.name || row.quantity}
              </ui.Button>
              <strong>{row.reading}</strong>
              <ui.Status tone={row.tone} variant="plain" label={row.status} />
            </div>
            <div style={muted}>{row.window} · {row.times}{row.limit !== null ? " · " + row.bound : ""}</div>
          </div>)}
        </div>)}
      </div> : <div style={{ maxHeight: "min(29vh, 18rem)", overflow: "auto" }}>
        <ui.DataTable title="저장한 측정 결과" rowKey="id" rows={display}
          columns={["label", "quantity", "reading", "window", "times", "bound", "status"]}
          labels={{ label: "신호", quantity: "양", reading: "값", window: "기준 · 구간",
            times: "실제 시각", bound: "한계", status: "상태" }}
          selectedKey={editing} onSelectRow={row => setEditing(row.id)} />
      </div>)}
    </>}
  </section>;
}
