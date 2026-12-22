// SPIKE #959: multi-line formula editor shared by the three mockups. Not product code.
import React from "react";
import { formatSI } from "./parts.js";
import { isComposing } from "./field-edits.js";

/** A: row below, B: overlay next to the cell, C: fixed formula bar at the bottom of the view. */
export function formulaMode() {
  return globalThis.litzsimFormulaMockup ?? "A";
}

// Mocked: the core does not expose its function table. Copied from circuit/expression.rs FUNCTIONS.
const FUNCTIONS = [
  ["sin", "x", "사인(라디안)"], ["cos", "x", "코사인(라디안)"], ["tan", "x", "탄젠트(라디안)"],
  ["asin", "x", "역사인"], ["acos", "x", "역코사인"], ["atan", "x", "역탄젠트"], ["atan2", "y, x", "사분면 역탄젠트"],
  ["sinh", "x", "쌍곡사인"], ["cosh", "x", "쌍곡코사인"], ["tanh", "x", "쌍곡탄젠트"],
  ["pow", "x, y", "x의 y제곱"], ["pwr", "x, y", "|x|의 y제곱"], ["sqr", "x", "제곱"], ["sqrt", "x", "제곱근"],
  ["hypot", "a, b, …", "벡터 크기"], ["exp", "x", "eˣ"], ["ln", "x", "자연로그"], ["log", "x", "자연로그"],
  ["log10", "x", "상용로그"], ["abs", "x", "절댓값"], ["sign", "x", "부호"], ["ceil", "x", "올림"],
  ["floor", "x", "내림"], ["min", "a, b, …", "최솟값"], ["max", "a, b, …", "최댓값"],
];
const FUNCTION_NAMES = new Set(FUNCTIONS.map(([name]) => name));

/** Variables that already use `self` would close a loop if `self` referred to them. */
export function formulaCandidates(variables, self) {
  const users = new Map(Object.entries(variables).map(([name, variable]) => [name,
    (variable.uses ?? []).filter(path => path.startsWith("/variables/")).map(path => path.slice(11))]));
  const blocked = new Set(self ? [self] : []);
  const stack = self ? [self] : [];
  while (stack.length) for (const user of users.get(stack.pop()) ?? []) {
    if (!blocked.has(user)) { blocked.add(user); stack.push(user); }
  }
  const names = Object.keys(variables).sort((a, b) => a.localeCompare(b));
  return [
    ...names.map(name => {
      const variable = variables[name];
      const detail = variable.kind === "transfer" ? `s-수식 ${variable.order ?? ""}차`
        : Number.isFinite(variable.value) ? formatSI(variable.value, { space: true }) : "변수";
      return { name, insert: name, kind: "변수", detail, blocked: blocked.has(name) && name !== self ? "순환 참조" : blocked.has(name) ? "자기 자신" : null };
    }),
    { name: "pi", insert: "pi", kind: "상수", detail: "3.14159" },
    ...FUNCTIONS.map(([name, args, detail]) => ({ name, insert: name + "(", kind: "함수", detail: `${name}(${args}) · ${detail}` })),
  ];
}

const KOREAN = [
  [/^Expected ',' or '\)'$/, () => "연산자, 쉼표(,) 또는 닫는 괄호 )가 필요합니다."],
  [/^Expected '\)'$/, () => "연산자(+ - * /)나 닫는 괄호 )가 필요합니다."],
  [/^Expected an operator$/, () => "연산자(+ - * / **)가 필요합니다."],
  [/^Expected a number, name or parenthesis$/, () => "숫자, 이름 또는 여는 괄호가 필요합니다."],
  [/^Expected '\(' after (\w+)$/, ([, name]) => `${name} 뒤에 여는 괄호 (가 필요합니다.`],
  [/^Invalid number$/, () => "숫자 형식이 틀렸습니다."],
  [/^Invalid numeric suffix$/, () => "숫자 뒤의 단위 글자를 알 수 없습니다."],
  [/^Expected exponent digits$/, () => "지수 자리에 숫자가 필요합니다."],
  [/^s is only allowed in a transfer expression$/, () => "s는 s-수식에서만 쓸 수 있습니다."],
];

const lineColumn = (text, index) => {
  const before = text.slice(0, index).split("\n");
  return { line: before.length, column: before.at(-1).length + 1 };
};

// Mocked: the core reports a 1-based UTF-8 byte after skipping spaces, in English.
export function locateProblem(problem, source) {
  if (!problem?.message) return null;
  const at = /^(.*) at byte (\d+)$/.exec(problem.message);
  if (at) {
    const bytes = new TextEncoder().encode(source);
    let start = new TextDecoder().decode(bytes.slice(0, Number(at[2]) - 1)).length;
    let end = start + 1;
    let message = KOREAN.map(([pattern, text]) => pattern.exec(at[1]) && text(pattern.exec(at[1]))).find(Boolean) ?? at[1];
    // An unknown name followed by '(' reads as a missing operator.
    const word = /[A-Za-z_]\w*\s*$/.exec(source.slice(0, start));
    if (source[start] === "(" && word && !FUNCTION_NAMES.has(word[0].trim().toLowerCase())) {
      const name = word[0].trim();
      const near = [...FUNCTION_NAMES].find(candidate => candidate.startsWith(name.slice(0, 3).toLowerCase()));
      start = word.index;
      end = start + name.length;
      message = `${name}라는 함수가 없습니다.${near ? ` ${near}를 쓰려고 했나요?` : ""}`;
    }
    return { start, end, message, ...lineColumn(source, start) };
  }
  const undefinedName = /^Undefined variable: (\w+)$/.exec(problem.message);
  if (undefinedName) {
    const found = new RegExp(`\\b${undefinedName[1]}\\b`).exec(source);
    const message = `${undefinedName[1]}라는 변수가 없습니다.`;
    return found ? { start: found.index, end: found.index + found[0].length, message, ...lineColumn(source, found.index) } : { message };
  }
  if (problem.reason === "cycle" && problem.chain) {
    return { message: `순환 참조입니다: ${problem.chain.join(" → ")}` };
  }
  return null;
}

export function problemText(located) {
  return located.line ? `${located.line}줄 ${located.column}번째 글자 · ${located.message}` : located.message;
}

/** Whether a value needs more room than the one-line cell gives it. */
export function needsEditor(input, text) {
  return text.includes("\n") || (!!input && input.scrollWidth > input.clientWidth + 1);
}

export const oneLine = text => text.replace(/\s*\n\s*/g, " ");

const shared = {
  boxSizing: "border-box", width: "100%", margin: 0, padding: "var(--space-1) var(--space-2)",
  fontFamily: "var(--font-family-mono)", fontSize: "var(--font-size-sm)", lineHeight: "20px",
  whiteSpace: "pre-wrap", overflowWrap: "anywhere", letterSpacing: 0,
  border: "var(--border-width) solid transparent",
};
const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };

function currentWord(text, caret) {
  const match = /[A-Za-z_]\w*$/.exec(text.slice(0, caret));
  if (!match) return null;
  // 10k and 2.2u are numbers with unit letters, not names.
  if (/[\d.]$/.test(text.slice(0, match.index))) return null;
  return { start: match.index, text: match[0] };
}

/**
 * Textarea with completion, error mark and the key rules of #959:
 * Enter applies, Shift+Enter breaks the line, Tab goes to the caller, Esc cancels.
 * With the list open: arrows choose, Tab inserts, Enter inserts only after an arrow, Esc closes the list.
 */
export function FormulaEditor({ ui, value, caret, openList, label, candidates, problem, maxLines = 6, minLines = 2,
  onChange, onApply, onCancel, onTab, onLeave, editorRef, listOpenRef, hint = true,
  enterBreaks = false, noWrap = false, gutter, onCaret, autoFocus = true, hintText, lineHeight = 20 }) {
  const area = React.useRef(null);
  const back = React.useRef(null);
  const wrap = React.useRef(null);
  const side = React.useRef(null);
  const listId = React.useId();
  const [list, setList] = React.useState(null);
  const pendingCaret = React.useRef(caret ?? value.length);
  React.useImperativeHandle(editorRef, () => area.current, []);
  if (listOpenRef) listOpenRef.current = !!list?.items.length;

  React.useLayoutEffect(() => {
    const node = area.current;
    node.style.height = "auto";
    const lines = Math.max(minLines, Math.min(maxLines, Math.round((node.scrollHeight - 10) / lineHeight)));
    node.style.height = lines * lineHeight + 10 + "px";
    if (pendingCaret.current !== null) {
      node.setSelectionRange(pendingCaret.current, pendingCaret.current);
      pendingCaret.current = null;
    }
    if (back.current) { back.current.scrollTop = node.scrollTop; back.current.scrollLeft = node.scrollLeft; }
    if (side.current) side.current.scrollTop = node.scrollTop;
  });
  // Keep the editor and an opened list inside the scrolled view.
  React.useLayoutEffect(() => { if (autoFocus || list) wrap.current.scrollIntoView({ block: "nearest" }); }, [!!list]);
  React.useLayoutEffect(() => {
    if (!autoFocus) return;
    area.current.focus({ preventScroll: false });
    if (openList) refreshList(value, caret ?? value.length, true);
  }, []);

  function refreshList(text, at, manual = false) {
    const word = currentWord(text, at);
    if (!word && !manual) return setList(null);
    const typed = word?.text ?? "";
    const lower = typed.toLowerCase();
    const items = candidates.filter(item => item.name.toLowerCase().startsWith(lower)).slice(0, 10);
    // A complete, unique name needs no list, so a short value still applies with one Enter.
    if (!items.length || (!manual && items.length === 1 && items[0].name === typed)) return setList(null);
    setList({ items, active: Math.max(0, items.findIndex(item => !item.blocked)), start: word?.start ?? at, typed, navigated: false });
  }

  function insert(item) {
    if (item.blocked) return;
    const node = area.current;
    const at = node.selectionStart;
    const next = value.slice(0, list.start) + item.insert + value.slice(at);
    pendingCaret.current = list.start + item.insert.length;
    setList(null);
    onChange(next);
  }

  function move(step) {
    setList(current => {
      let index = current.active;
      for (let tries = 0; tries < current.items.length; tries += 1) {
        index = (index + step + current.items.length) % current.items.length;
        if (!current.items[index].blocked) break;
      }
      return { ...current, active: index, navigated: true };
    });
  }

  function keyDown(event) {
    if (isComposing(event)) {
      if (event.key === "Tab") event.preventDefault();
      return;
    }
    const open = list?.items.length;
    if (open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        return move(event.key === "ArrowDown" ? 1 : -1);
      }
      if ((event.key === "Tab" && !event.shiftKey) || (event.key === "Enter" && !event.shiftKey && list.navigated)) {
        event.preventDefault();
        return insert(list.items[list.active]);
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        return setList(null);
      }
    }
    if (event.key === " " && event.ctrlKey) {
      event.preventDefault();
      return refreshList(value, area.current.selectionStart, true);
    }
    if (event.key === "Enter") {
      if (event.shiftKey || enterBreaks) return; // The textarea inserts the line break.
      event.preventDefault();
      setList(null);
      return onApply?.();
    }
    if (event.key === "Escape") {
      event.preventDefault();
      return onCancel?.();
    }
    if (event.key === "Tab") onTab?.(event);
  }

  const marked = problem?.end !== undefined;
  // Litzio SDK 0.58.0 adds ui.Textarea. LitzSim still declares 0.56.0, so fall back to the native element.
  const Textarea = ui?.Textarea ?? "textarea";
  const active = list?.items[list.active];
  const flow = noWrap ? { whiteSpace: "pre", overflowWrap: "normal" } : null;
  const caretMoved = event => onCaret?.(event.target.selectionStart, event.target.value);
  return <div data-formula-editor="" ref={wrap} style={{ display: "grid", gap: "var(--space-1)", minWidth: 0 }}
    onBlur={event => {
      if (!wrap.current.contains(event.relatedTarget)) { setList(null); onLeave?.(event); }
    }}>
    <div style={{ display: "flex", minWidth: 0, borderRadius: "var(--id-radius-sm)", background: "var(--id-color-surface)",
      boxShadow: `0 0 0 var(--border-width) ${problem ? "var(--id-color-danger)" : "var(--id-color-border-focus)"}` }}>
    <div style={{ position: "relative", flex: 1, minWidth: 0 }}>
      {marked && <div ref={back} aria-hidden style={{ ...shared, ...flow, lineHeight: lineHeight + "px", position: "absolute", inset: 0, overflow: "hidden", color: "transparent", pointerEvents: "none" }}>
        {value.slice(0, problem.start)}
        <mark style={{ color: "transparent", background: "color-mix(in srgb, var(--id-color-danger) 25%, transparent)",
          textDecoration: "underline wavy var(--id-color-danger)", textDecorationThickness: "2px", textUnderlineOffset: "3px", borderRadius: 2 }}>{value.slice(problem.start, problem.end) || " "}</mark>
        {value.slice(problem.end)}{"\n"}
      </div>}
      <Textarea ref={area} aria-label={label} value={value} spellCheck={false} autoComplete="off" rows={minLines}
        role="combobox" aria-expanded={!!list} aria-controls={listId} aria-autocomplete="list"
        aria-activedescendant={active ? listId + "-" + list.active : undefined} aria-invalid={!!problem}
        style={{ ...shared, ...flow, lineHeight: lineHeight + "px", position: "relative", display: "block", resize: "none", outline: "none", background: "transparent",
          color: "var(--id-color-text)", overflow: "auto" }}
        onScroll={event => {
          if (back.current) { back.current.scrollTop = event.target.scrollTop; back.current.scrollLeft = event.target.scrollLeft; }
          if (side.current) side.current.scrollTop = event.target.scrollTop;
        }}
        onSelect={caretMoved} onKeyUp={caretMoved} onClick={caretMoved} onFocus={caretMoved}
        onChange={event => {
          onChange(event.target.value);
          if (!event.nativeEvent.isComposing) refreshList(event.target.value, event.target.selectionStart);
        }}
        onCompositionEnd={event => refreshList(event.target.value, event.target.selectionStart)}
        onKeyDown={keyDown} />
    </div>
    {gutter && <div ref={side} aria-label="줄별 계산 결과" style={{ ...shared, lineHeight: lineHeight + "px", whiteSpace: "pre", overflow: "hidden",
      width: "auto", flex: "none", maxWidth: "40%", borderInlineStart: "var(--border-width) solid var(--id-color-border-subtle)",
      fontFamily: "var(--font-family-sans)", fontSize: "var(--font-size-xs)", textAlign: "end" }}>{gutter}</div>}
    </div>
    {list && <ul id={listId} role="listbox" aria-label="이름 자동 완성" style={{ margin: 0, padding: "var(--space-1) 0", listStyle: "none",
      border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-sm)", background: "var(--id-color-surface)",
      boxShadow: "var(--shadow-overlay)", fontSize: "var(--font-size-sm)" }}>
      {list.items.map((item, index) => <li key={item.kind + item.name} id={listId + "-" + index} role="option"
        aria-selected={index === list.active} aria-disabled={!!item.blocked || undefined}
        onMouseDown={event => { event.preventDefault(); insert(item); }}
        style={{ display: "flex", gap: "var(--space-2)", alignItems: "baseline", padding: "2px var(--space-2)", minWidth: 0,
          ...(index === list.active && { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" }),
          ...(item.blocked && { opacity: 0.55 }) }}>
        <span style={{ fontFamily: "var(--font-family-mono)", flex: "none" }}>
          <strong>{item.name.slice(0, list.typed.length)}</strong>{item.name.slice(list.typed.length)}</span>
        <span style={{ ...muted, flex: "none" }}>{item.kind}</span>
        <span style={{ ...muted, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", marginInlineStart: "auto" }}>
          {item.blocked ?? item.detail}</span>
      </li>)}
      <li aria-hidden style={{ ...muted, padding: "2px var(--space-2)", borderTop: "var(--border-width) solid var(--id-color-border-subtle)" }}>
        ↑↓ 고르기 · Tab 넣기 · Esc 닫기</li>
    </ul>}
    {problem && <button type="button" role="alert" onMouseDown={event => event.preventDefault()}
      onClick={() => { if (problem.start !== undefined) { area.current.setSelectionRange(problem.start, problem.end); area.current.focus(); } }}
      style={{ ...muted, color: "var(--id-color-danger)", textAlign: "start", background: "none", border: "none", padding: 0, font: "inherit", fontSize: "var(--font-size-xs)", cursor: problem.start !== undefined ? "pointer" : "default" }}>
      {problemText(problem)}</button>}
    {hint && !list && <span style={muted}>{hintText ?? "Enter 적용 · Shift+Enter 줄바꿈 · Ctrl+Space 이름 목록 · Esc 취소"}</span>}
  </div>;
}
