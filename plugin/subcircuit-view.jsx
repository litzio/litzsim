import React from "react";
import { clockTargetOptions } from "./clock-inputs.js";

const row = { display: "flex", alignItems: "center", gap: "var(--space-1)", flexWrap: "wrap" };
const grid = { display: "grid", gap: "var(--space-2)" };
const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-sm)", overflowWrap: "anywhere" };

export function CircuitPath({ ui, trail, onNavigate }) {
  return <nav aria-label="회로 경로" style={{ ...row, flex: "none", padding: "var(--space-1) var(--space-2)",
    borderBottom: "var(--border-width) solid var(--id-color-border)" }}>
    <ui.Button variant="ghost" size="sm" onClick={() => onNavigate([])}>회로</ui.Button>
    {trail.map(({ id, definition }, index) => <React.Fragment key={index}>
      <span aria-hidden="true" style={muted}>›</span>
      {index === trail.length - 1 ? <strong aria-current="location">{id} ({definition})</strong>
        : <ui.Button variant="ghost" size="sm" onClick={() => onNavigate(trail.slice(0, index + 1))}>{id} ({definition})</ui.Button>}
    </React.Fragment>)}
  </nav>;
}

export function SubcircuitNamePopover({ ui, session, onClose, onApply }) {
  const detach = session.operation.op === "detachSubcircuit";
  const title = detach ? "링크 끊기" : "서브회로로 만들기";
  const id = React.useId();
  const form = React.useRef(null);
  const [name, setName] = React.useState("");
  const [error, setError] = React.useState("");
  const [pending, setPending] = React.useState(false);
  const submitting = React.useRef(false);
  React.useEffect(() => { form.current?.querySelector("input")?.focus(); }, []);
  async function submit(event) {
    event.preventDefault();
    if (!name.trim() || submitting.current) return;
    submitting.current = true;
    setPending(true);
    const result = await onApply(name.trim());
    if (result?.applied) onClose();
    else {
      setError(result?.error ?? "");
      submitting.current = false;
      setPending(false);
    }
  }
  return <ui.Popover anchor={session.anchor} open compact side="right" align="start" label={title}
    onOpenChange={open => { if (!open && !submitting.current) onClose(false); }}>
    <form ref={form} onSubmit={submit} style={{ ...grid, minWidth: "13rem" }}>
      <strong>{title}</strong>
      <span style={muted}>{detach ? `${session.operation.id} · ${session.definition}` : `선택한 소자 ${session.operation.ids.length}개`}</span>
      <label htmlFor={id}>{detach ? "새 정의 이름" : "정의 이름"}</label>
      <ui.Input compact id={id} data-circuit-draft="" value={name} disabled={pending}
        onChange={event => { setName(event.target.value); setError(""); }} aria-invalid={Boolean(error)} />
      {error && <div role="alert" style={{ ...muted, color: "var(--id-color-warning)" }}>{error}</div>}
      <div style={{ ...row, justifyContent: "end" }}>
        <ui.Button size="sm" type="button" variant="ghost" disabled={pending} onClick={() => onClose()}>취소</ui.Button>
        <ui.Button size="sm" type="submit" disabled={pending || !name.trim()}>{detach ? "링크 끊기" : "만들기"}</ui.Button>
      </div>
    </form>
  </ui.Popover>;
}

/** Asks which PWM to follow before an edit the core refused without one. Each row is one choice. */
export function ClockTargetPopover({ ui, session, anchor, onClose }) {
  const { title, note, rows, action, apply } = session;
  // A PWM is filled in only when it is the only one, so none is followed by accident.
  const [picked, setPicked] = React.useState(() => new Map(rows.map(({ key, references }) => [key, references.length === 1 ? references[0] : ""])));
  const [error, setError] = React.useState("");
  const [pending, setPending] = React.useState(false);
  const submitting = React.useRef(false);
  const ready = [...picked.values()].every(Boolean);
  async function submit(event) {
    event.preventDefault();
    if (!ready || submitting.current) return;
    submitting.current = true;
    setPending(true);
    const result = await apply(Object.fromEntries(picked));
    if (result?.applied) return onClose();
    setError(result?.error ?? "");
    submitting.current = false;
    setPending(false);
  }
  return <ui.Popover anchor={anchor} open compact side="right" align="start" label={title}
    onOpenChange={open => { if (!open && !submitting.current) onClose(false); }}>
    <form onSubmit={submit} style={{ ...grid, minWidth: "14rem", maxWidth: "20rem" }}>
      <strong>{title}</strong>
      {note && <span style={muted}>{note}</span>}
      {rows.map(({ key, label, detail, references }) => <div key={key} style={{ display: "grid", gap: "var(--space-1)" }}>
        <ui.Select compact label={label} value={picked.get(key)} options={clockTargetOptions(references)} placeholder="PWM 고르기"
          disabled={pending} onValueChange={pwm => { setPicked(current => new Map(current).set(key, pwm)); setError(""); }} />
        {detail && <span style={muted}>{detail}</span>}
      </div>)}
      {error && <div role="alert" style={{ ...muted, color: "var(--id-color-warning)" }}>{error}</div>}
      <div style={{ ...row, justifyContent: "end" }}>
        <ui.Button size="sm" type="button" variant="ghost" disabled={pending} onClick={() => onClose()}>취소</ui.Button>
        <ui.Button size="sm" type="submit" disabled={pending || !ready}>{action}</ui.Button>
      </div>
    </form>
  </ui.Popover>;
}

export function DefinitionInUsePopover({ ui, problem, onClose }) {
  return <ui.Popover anchor={problem.anchor} open compact side="right" align="start" label="정의 삭제"
    onOpenChange={open => { if (!open) onClose(); }}>
    <div role="alert" style={{ display: "grid", gap: "var(--space-1)", maxWidth: "18rem" }}>
      <strong>{problem.name} 정의를 삭제할 수 없습니다</strong>
      <span style={muted}>사용 중인 블록 · {problem.uses.join(", ")}</span>
    </div>
  </ui.Popover>;
}

export function ImportSubcircuitDialog({ ui, session, onApply, onClose, onPick }) {
  const [name, setName] = React.useState(session.names[0] ?? "");
  const replaced = session.comparison?.replaced ?? [];
  const children = replaced.filter(item => item !== name);
  const comparing = session.replace && !session.comparison && !session.problem;
  const [error, setError] = React.useState("");
  const [pending, setPending] = React.useState(false);
  const submitting = React.useRef(false);
  async function handle(task) {
    if (submitting.current) return;
    submitting.current = true;
    setPending(true);
    setError("");
    try {
      const result = await task();
      if (result?.error) setError(result.error);
    } finally {
      submitting.current = false;
      setPending(false);
    }
  }
  return <ui.Dialog open title={session.replace ? "서브회로 다시 가져오기" : "서브회로 가져오기"}
    onOpenChange={open => { if (!open && !submitting.current) onClose(); }}>
    <div style={grid}>
      <div style={muted}>{session.fileName}</div>
      {session.replace ? <strong>{name}</strong> : <ui.Select label="정의" value={name} disabled={pending}
        onValueChange={value => { setName(value); setError(""); }}
        options={session.names.map(value => ({ value, label: value }))} />}
      {comparing && <div role="status" style={muted}>파일과 비교하는 중…</div>}
      {session.problem && <div role="alert" style={{ ...muted, color: "var(--id-color-warning)" }}>
        파일과 비교할 수 없습니다. {session.problem}</div>}
      {session.changed && <div role="status" style={muted}>파일이나 회로가 바뀌어 다시 비교했습니다. 내용을 확인하세요.</div>}
      {replaced.length > 0 && <div role="alert" style={{ ...grid, ...muted, color: "var(--id-color-warning)" }}>
        <div>이 회로의 {name}와 파일의 내용이 다릅니다. 다시 가져오면 이 회로에서 고친 내용이 사라집니다.</div>
        {children.length > 0 && <div>함께 바뀌는 서브회로: {children.join(", ")}</div>}
      </div>}
      {error && <div role="alert" style={{ ...muted, color: "var(--id-color-warning)" }}>{error}</div>}
      <div style={{ ...row, justifyContent: "end" }}>
        {session.replace && <ui.Button disabled={pending} onClick={() => handle(onPick)}>파일 선택…</ui.Button>}
        <ui.Button variant="ghost" disabled={pending} onClick={onClose}>취소</ui.Button>
        <ui.Button disabled={pending || !name || (session.replace && !session.comparison)} onClick={() => handle(() => onApply(name))}>{session.replace ? "다시 가져오기" : "가져오기"}</ui.Button>
      </div>
    </div>
  </ui.Dialog>;
}
