import React from "react";
import { canRestoreExtractionFocus, extractionChanged } from "./extract-variable.js";
import { isComposing } from "./field-edits.js";
import { formatSI } from "./parts.js";
import { expressionProblem } from "./rules.js";

export const extractLabel = "값을 변수로 만들기…";
const stack = { display: "grid", gap: "var(--space-1)", minWidth: 0 };

export function ExtractVariablePopover({ ui, session, anchor, canvas, stale, apply, close }) {
  const { ids, values, anchorId } = session;
  const available = values.filter(value => !value.problem);
  const [field, setField] = React.useState(available[0]);
  const [name, setName] = React.useState("");
  const [problem, setProblem] = React.useState(null);
  const [pending, setPending] = React.useState(false);
  const submitting = React.useRef(false);
  const input = React.useRef(null);
  const problemId = React.useId();
  const message = (!pending && stale ? extractionChanged : null) ?? problem;

  React.useEffect(() => {
    const frame = requestAnimationFrame(() => input.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, []);

  function select(value) {
    setField(value);
    setProblem(null);
    input.current?.focus({ preventScroll: true });
  }

  function closeWithFocus(form) {
    const restore = canRestoreExtractionFocus(form, canvas);
    close(() => restore && canRestoreExtractionFocus(form, canvas));
  }

  async function submit(event) {
    event.preventDefault();
    if (submitting.current || stale) return;
    const target = name.trim();
    if (!target) {
      setProblem("변수 이름을 입력하세요.");
      return;
    }
    submitting.current = true;
    setPending(true);
    const failure = await apply(field, target);
    if (!input.current) return;
    const form = input.current.form;
    if (!failure) {
      closeWithFocus(form);
      return;
    }
    submitting.current = false;
    setPending(false);
    setProblem(expressionProblem(failure));
    if (canRestoreExtractionFocus(form, canvas)) input.current.focus({ preventScroll: true });
  }

  return <ui.Popover anchor={anchor} open side="right" align="start" compact label={extractLabel}
    onOpenChange={(open, reason) => {
      if (open || submitting.current) return;
      if (reason === "escape" && input.current?.form) closeWithFocus(input.current.form);
      else close();
    }}>
    <form style={stack} onSubmit={submit} onKeyDown={event => {
      if (isComposing(event)) return;
      if (event.key === "Enter" && event.repeat) event.preventDefault();
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        event.preventDefault();
        if (submitting.current) return;
        const next = available.indexOf(field) + (event.key === "ArrowUp" ? -1 : 1);
        select(available[(next + available.length) % available.length]);
      }
    }} onBlur={event => {
      const form = event.currentTarget;
      if (form.contains(event.relatedTarget)) return;
      queueMicrotask(() => {
        if (!submitting.current && form.getClientRects().length && !form.contains(form.ownerDocument.activeElement)) close();
      });
    }}>
      <span className="type-item-name">{ids.length === 1 ? anchorId : `${anchorId} 외 ${ids.length - 1}개`}</span>
      <div role="group" aria-label="변수로 만들 값" style={stack}>
        {values.map(value => {
          const text = `${value.label} · ${value.problem || formatSI(value.value, { unit: value.unit, space: true })}`;
          return <ui.Button key={value.name} type="button" size="sm"
            variant={value === field ? "default" : "ghost"} aria-pressed={value === field}
            disabled={Boolean(value.problem) || pending} title={value.problem ? text : undefined}
            style={{ justifyContent: "start", height: "var(--size-control-compact)", maxWidth: "min(320px, 75vw)" }}
            onClick={() => select(value)}>
            <span style={{ minWidth: 0, overflow: "hidden", textOverflow: "ellipsis" }}>{text}</span>
          </ui.Button>;
        })}
      </div>
      <ui.Input compact ref={input} size={1} aria-label="변수 이름" placeholder="변수 이름" value={name}
        readOnly={pending} aria-invalid={Boolean(message)} aria-describedby={message ? problemId : undefined}
        autoComplete="off" spellCheck={false} onChange={event => { setName(event.target.value); setProblem(null); }} />
      <ui.FieldError id={problemId}>{message}</ui.FieldError>
    </form>
  </ui.Popover>;
}
