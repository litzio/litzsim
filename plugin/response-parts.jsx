import React, { useRef, useState } from "react";
import { delay } from "./rules.js";
import { shortNumber } from "./response.js";

export const Chevron = ({ open }) => <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d={open ? "m6 9 6 6 6-6" : "m9 18 6-6-6-6"} /></svg>;

/** One large number under its name, after the earlier value it is compared with. */
export function Metric({ name, note, before, value, tone, word, detail, factor }) {
  return <div data-metric={name}>
    {name}{note && " · " + note}
    <span title={typeof value === "string" ? (before != null ? before + " → " : "") + value : undefined} data-tone={tone} data-word={word || undefined}>{before != null && <small>{before} → </small>}{value}{factor && <small className="litzsim-response-factor"> · {factor}</small>}</span>
    {detail && <div className="litzsim-response-muted">{detail}</div>}
  </div>;
}

/** Repeats of one question with a pressed answer, such as the kind of step. */
export function Choices({ ui, label, options, value, disabled, choose }) {
  return <span role="group" aria-label={label} style={{ display: "flex", gap: 2, flexWrap: "wrap" }}>
    {options.map(option => <ui.Button key={option.value} size="sm" variant={option.value === value ? "outline" : "ghost"}
      aria-pressed={option.value === value} disabled={disabled || option.disabled} onClick={() => choose(option.value)}>{option.label}</ui.Button>)}
  </span>;
}

// Only defer the message. The current draft still determines whether an action is allowed.
export function useInputFeedback() {
  const [typing, setTyping] = useState(null);
  const finish = () => setTyping(null);
  return { typing, events: {
    async onChange(event) {
      if (!event.target.matches("input")) return;
      const edit = {};
      setTyping(edit);
      await delay(500);
      setTyping(current => current === edit ? null : current);
    },
    onBlurCapture: finish,
    onKeyDownCapture(event) {
      if (event.key === "Enter" && !event.nativeEvent.isComposing) finish();
    },
  } };
}

/** Show the exact value while editing, without resizing the field. */
export function ValueInput({ ui, value, title, ...input }) {
  const [focused, setFocused] = useState(false);
  const pressed = useRef(false);
  function focus({ target }) {
    setFocused(true);
    // Tab selects the whole text, but showing the full number drops that selection and typing would add to it.
    if (!pressed.current) queueMicrotask(() => target.select());
  }
  const short = shortNumber(value);
  return <span className="litzsim-response-input"
    onPointerDown={() => { pressed.current = true; }} onFocus={focus}
    onBlur={() => { pressed.current = false; setFocused(false); }}>
    <ui.Input compact value={focused ? value : short} title={title ?? value} {...input} /></span>;
}
