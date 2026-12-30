import React from "react";

export const Chevron = ({ open }) => <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d={open ? "m6 9 6 6 6-6" : "m9 18 6-6-6-6"} /></svg>;

/** One large number under its name, after the earlier value it is compared with. */
export function Metric({ name, note, before, value, tone, word }) {
  return <div data-metric={name}>
    {name}{note && " · " + note}
    <span data-tone={tone} data-word={word || undefined}>{before != null && <small>{before} → </small>}{value}</span>
  </div>;
}

/** Repeats of one question with a pressed answer, such as the kind of step. */
export function Choices({ ui, label, options, value, disabled, choose }) {
  return <span role="group" aria-label={label} style={{ display: "flex", gap: 2, flexWrap: "wrap" }}>
    {options.map(option => <ui.Button key={option.value} size="sm" variant={option.value === value ? "outline" : "ghost"}
      aria-pressed={option.value === value} disabled={disabled || option.disabled} onClick={() => choose(option.value)}>{option.label}</ui.Button>)}
  </span>;
}
