import { ellipsis } from "./guidance.jsx";
import React from "react";
import { isComposing } from "./field-edits.js";
import { matchingCandidates, problemText, wordAt } from "./formula.js";

const border = "var(--border-width) solid var(--id-color-border)";
const LIST_HEIGHT = 224;
const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
// The mark behind the text only lines up while both layers share these.
const text = {
  boxSizing: "border-box", width: "100%", margin: 0, padding: "var(--space-1) var(--space-2)",
  fontFamily: "var(--font-family-mono)", fontSize: "var(--font-size-sm)", lineHeight: "18px", letterSpacing: 0,
  whiteSpace: "pre-wrap", overflowWrap: "anywhere",
};

/**
 * A formula field that grows with its text. Enter applies, Shift+Enter breaks the line, Esc
 * cancels and Ctrl+Space lists names and functions. While the list is open its keys come first.
 * With `height` it is one line of that height. The field and what it reports below are items of the
 * parent's grid, so the field can move there without being made again.
 */
export function FormulaEditor({ ui, value, candidates, problem, height, boxStyle, textAlign, controls, typeset, maxLines, onChange, onKeyDown, children, ...input }) {
  const area = React.useRef(null);
  const mark = React.useRef(null);
  const names = React.useRef(null);
  const reported = React.useRef(0);
  const inserting = React.useRef(false);
  const id = React.useId();
  const [list, setList] = React.useState(null);
  const items = React.useMemo(() => list ? matchingCandidates(candidates, list.word) : [], [candidates, list?.word]);
  const active = items[list?.active];
  const located = problem?.start !== undefined;

  // Its scrollbar appears with the field's, so both wrap at the same width.
  function placeMark(node) {
    mark.current = node;
    if (node) node.scrollTop = area.current?.scrollTop ?? 0;
  }

  // The list is in the top layer, where neither the scrolled rows nor the panel cut it off.
  React.useLayoutEffect(() => {
    if (!list) return;
    const view = area.current.ownerDocument.defaultView;
    const gap = 4;
    function place() {
      const box = area.current.getBoundingClientRect();
      const width = Math.max(box.width, 232);
      const below = view.innerHeight - box.bottom - 2 * gap;
      const above = box.top - 2 * gap;
      const up = below < Math.min(LIST_HEIGHT, names.current.scrollHeight + 2) && above > below;
      Object.assign(names.current.style, {
        width: width + "px", left: Math.max(gap, box.right - width) + "px", maxHeight: Math.min(LIST_HEIGHT, up ? above : below) + "px",
        top: up ? "auto" : box.bottom + gap + "px", bottom: up ? view.innerHeight - box.top + gap + "px" : "auto",
      });
    }
    if (!names.current.matches(":popover-open")) names.current.showPopover();
    place();
    view.addEventListener("scroll", place, true);
    view.addEventListener("resize", place);
    // Scrolled out of its rows, the field leaves nothing for the list to belong to.
    const seen = new view.IntersectionObserver(([{ isIntersecting }]) => { if (!isIntersecting) setList(null); });
    seen.observe(area.current);
    return () => {
      seen.disconnect();
      view.removeEventListener("scroll", place, true);
      view.removeEventListener("resize", place);
    };
  });

  // Keep the last typeset height even while the draft is empty, invalid or temporarily numeric.
  function measure(node) {
    if (node && typeset) reported.current = node.getBoundingClientRect().height;
  }

  function follow(value, caret) {
    const { start, word } = wordAt(value, caret);
    setList({ start, word, active: Math.max(0, matchingCandidates(candidates, word).findIndex(item => !item.blocked)) });
  }

  function insert(item) {
    if (!item || item.blocked) return;
    const node = area.current;
    // Typing it keeps the browser's own undo and moves the caret behind the inserted name.
    node.focus();
    node.setSelectionRange(list.start, node.selectionStart);
    setList(null);
    // Its input event arrives before the list has closed.
    inserting.current = true;
    if (!document.execCommand("insertText", false, item.insert)) {
      onChange(value.slice(0, list.start) + item.insert + value.slice(node.selectionEnd));
    }
    inserting.current = false;
  }

  function keyDown(event) {
    // A key that ends a composition must not also break the line or leave the field.
    if (isComposing(event)) {
      if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey)) event.preventDefault();
      return;
    }
    if (event.key === " " && event.ctrlKey) {
      event.preventDefault();
      follow(value, area.current.selectionStart);
      return;
    }
    if (list) {
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
      if (step && items.length) {
        event.preventDefault();
        const active = (list.active + step + items.length) % items.length;
        setList({ ...list, active });
        names.current.querySelectorAll('[role="option"]')[active].scrollIntoView({ block: "nearest" });
        return;
      }
      if (event.key === "Escape" || (active && (event.key === "Tab" || event.key === "Enter") && !event.shiftKey)) {
        event.preventDefault();
        if (event.key === "Escape") setList(null);
        else insert(active);
        return;
      }
    }
    if (event.key === "Enter" && event.shiftKey) return;
    onKeyDown(event);
  }

  const line = height !== undefined;
  const sizing = line
    ? { height, paddingBlock: `calc((${height}px - 18px) / 2 - var(--border-width))`, whiteSpace: "pre", overflow: "hidden" }
    : { fieldSizing: "content", maxHeight: `calc(${maxLines} * 18px + 2 * var(--space-1) + 2 * var(--border-width))` };
  const message = problem && problemText(problem, value);
  const report = (
    <div ref={measure} style={{ display: "flex", alignItems: "center", gap: "var(--space-1)", gridColumn: "1 / -1",
      flex: 1, minWidth: 0, minHeight: !typeset && reported.current ? reported.current : 22 }}>
      {problem && <div role="alert" title={message} id={id + "-problem"} style={{ ...muted, ...ellipsis, color: "var(--id-color-danger)" }}>
        {located ? <button type="button" title={"틀린 자리 고르기 · " + message} onMouseDown={event => event.preventDefault()}
          onClick={() => {
            area.current.focus();
            area.current.setSelectionRange(problem.start, problem.end);
          }}
          style={{ ...ellipsis, maxWidth: "100%", display: "block", padding: 0, border: "none", background: "none", font: "inherit", color: "inherit", textAlign: "start", cursor: "pointer" }}>
          {message}</button> : message}</div>}
      {children}
    </div>
  );

  return <>
    <div style={{ position: "relative", minWidth: 0, ...boxStyle, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)" }}>
      {located && <div ref={placeMark} aria-hidden="true" style={{ ...text, position: "absolute", inset: 0, overflow: "hidden", textAlign,
        ...(line && sizing),
        border: "var(--border-width) solid transparent", color: "transparent", pointerEvents: "none" }}>
        {value.slice(0, problem.start)}
        <mark style={{ color: "transparent", background: "var(--id-color-surface-danger)", textDecoration: "underline wavy var(--id-color-danger)" }}>
          {value.slice(problem.start, problem.end) || " "}</mark>
        {value.slice(problem.end) + (line ? "" : " ")}
      </div>}
      <ui.Textarea {...input} ref={area} data-variable-field="value" value={value} rows={line ? 1 : Math.min(maxLines, value.split("\n").length)}
        spellCheck={false} autoComplete="off" aria-invalid={!!problem} aria-describedby={problem ? id + "-problem" : undefined}
        aria-controls={list ? id + "-names" : undefined} aria-activedescendant={active ? `${id}-${list.active}` : undefined}
        style={{ ...text, position: "relative", display: "block", resize: "none", overflow: "auto", background: "transparent",
          textAlign, ...(!value && { fontFamily: "inherit" }), ...sizing }}
        onScroll={event => { if (mark.current) mark.current.scrollTop = event.currentTarget.scrollTop; }}
        onChange={event => {
          const { value, selectionStart } = event.currentTarget;
          onChange(value);
          if (!list || inserting.current) return;
          if (wordAt(value, selectionStart).word) follow(value, selectionStart);
          else setList(null);
        }}
        onBlur={event => { setList(null); input.onBlur?.(event); }}
        onKeyDown={keyDown} />
      {list && <ul ref={names} popover="manual" id={id + "-names"} role="listbox" aria-label="이름과 함수" style={{ position: "fixed", inset: "auto",
        overflow: "auto", boxSizing: "border-box",
        margin: 0, padding: "var(--space-1) 0", listStyle: "none", border, borderRadius: "var(--id-radius-md)",
        color: "var(--id-color-text)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)", fontSize: "var(--font-size-sm)" }}>
        {items.map((item, index) => <li key={item.label ?? item.name} id={`${id}-${index}`} role="option"
          aria-selected={index === list.active} aria-disabled={item.blocked || undefined} title={`${item.label ?? item.name} · ${item.detail}`}
          onMouseDown={event => { event.preventDefault(); insert(item); }}
          style={{ display: "flex", alignItems: "baseline", justifyContent: "space-between", gap: "var(--space-2)",
            padding: "2px var(--space-2)", cursor: "default", ...(item.blocked && { opacity: 0.55 }),
            ...(index === list.active && { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" }) }}>
          <span style={{ flex: "none", maxWidth: "65%", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
            fontFamily: "var(--font-family-mono)" }}>{item.name}</span>
          <span style={{ ...muted, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{item.detail}</span>
        </li>)}
        {!items.length && <li style={{ ...muted, padding: "2px var(--space-2)" }}>맞는 이름이 없습니다.</li>}
      </ul>}
    </div>
    {controls ? controls(report) : report}
  </>;
}
