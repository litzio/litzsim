import React from "react";
import { shortcutOf, shortcutProblem, tileId } from "./parts.js";
import { QUIET_INK, SymbolThumbnail } from "./schematic.jsx";

const tile = {
  position: "relative", display: "grid", gridTemplateRows: "36px 1fr", alignItems: "center",
  boxSizing: "border-box", height: 64, minWidth: 0, padding: "2px var(--space-1)",
  border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-sm)",
  background: "var(--id-color-surface)", color: "var(--id-color-text)",
  font: "inherit", fontSize: "var(--font-size-xs)", lineHeight: "11px", textAlign: "center",
};
const shortcut = {
  position: "absolute", top: 2, right: 3,
  fontFamily: "var(--font-family-mono)", fontSize: 9,
  color: "var(--id-color-text-muted)", whiteSpace: "nowrap",
};

export function PartTile({ part, preview, style, ...buttonProps }) {
  const compact = part.compact || Boolean(part.definition);
  return <button type="button" aria-label={part.key ? `${part.label} ${part.key}` : part.label}
    style={{ ...tile, ...(part.changed && { borderColor: "var(--id-color-text-selected)" }), ...(compact && { display: "flex", justifyContent: "center", gap: "var(--space-1)",
      height: "var(--size-control-compact)" }), ...style }} {...buttonProps}>
    {preview ? <SymbolThumbnail preview={preview} /> : part.definition
      ? <span aria-hidden="true" style={{ width: 13, height: 10, flex: "none", border: "1px solid currentColor" }} />
      : !compact && <span aria-hidden="true" />}
    <span style={{ minWidth: 0, wordBreak: "keep-all", overflowWrap: "anywhere" }}>{part.label}</span>
    {/* Over a symbol the shortcut stays inside the white paper of both themes and takes the paper's quiet ink. */}
    {part.key && <kbd aria-hidden="true" style={preview
      ? { ...shortcut, right: "calc(var(--space-1) + 2px)", color: QUIET_INK } : shortcut}>{part.key}</kbd>}
  </button>;
}

export function ShortcutList({ ui, table, save, status }) {
  const [listening, listen] = React.useState(null);
  const [problem, report] = React.useState("");
  async function change(part, key, event) {
    if (status) return;
    // The action button becomes disabled during the write. Keep focus on the tile.
    event?.currentTarget.closest("[data-shortcut-row]").querySelector("[data-shortcut]").focus();
    report("");
    const conflict = await save({ id: tileId(part), key });
    if (conflict) report(conflict);
    else listen(null);
  }
  function capture(event, part) {
    if (event.key === "Tab") return;
    event.preventDefault();
    if (event.repeat || ["Shift", "Control", "Alt", "Meta"].includes(event.key)) return;
    if (event.key === "Escape") {
      listen(null);
      report("");
      return;
    }
    if (status) return;
    // Ownership is checked against the latest storage, not this tab's snapshot.
    const reason = shortcutProblem(event);
    if (reason) report(reason);
    else change(part, shortcutOf(event));
  }
  return <div style={{ display: "flex", flexDirection: "column", minHeight: 0, gap: "var(--space-2)" }}
    onKeyDown={event => {
      if (listening || !(event.ctrlKey || event.metaKey)) event.stopPropagation();
    }}>
    <ui.Button type="button" size="sm" disabled={!!status}
      onClick={() => { report(""); save(null); }}>전체 기본값 복원</ui.Button>
    <div role="status" style={{ fontSize: "var(--font-size-sm)" }}>
      {status || problem || (listening ? "새 키를 누르세요. Esc로 취소합니다." : "부품을 고른 뒤 영문자 하나를 누르세요. Shift와 함께 쓸 수 있습니다.")}
    </div>
    <div style={{ overflow: "auto" }}>
      {Array.from(table.byId, ([id, part]) => <div key={id} data-shortcut-row="" style={{ borderTop: "1px solid var(--id-color-border)", paddingBlock: "var(--space-1)" }}>
        <button type="button" data-shortcut={id} aria-pressed={listening === id} aria-disabled={!!status}
          style={{ display: "flex", width: "100%", justifyContent: "space-between", alignItems: "center",
            border: 0, padding: "var(--space-2)", color: "inherit", font: "inherit", cursor: "pointer",
            background: listening === id ? "var(--id-color-surface-selected)" : "transparent" }}
          onClick={() => { if (!status) { listen(id); report(""); } }} onBlur={() => { listen(null); report(""); }}
          onKeyDown={event => { if (listening === id) capture(event, part); }}>
          {part.label}<kbd>{part.key || "없음"}</kbd>
        </button>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "flex-end" }}>
          {part.changed && <span style={{ marginRight: "auto", fontSize: "var(--font-size-xs)" }}>변경됨</span>}
          <ui.Button type="button" size="sm" variant="ghost" aria-label={part.label + " 단축키 지우기"}
            disabled={!!status || !part.key} onClick={event => change(part, "", event)}>지우기</ui.Button>
          <ui.Button type="button" size="sm" variant="ghost" aria-label={part.label + " 기본값 복원"}
            disabled={!!status || !part.changed} onClick={event => change(part, part.defaultKey, event)}>기본값</ui.Button>
        </div>
      </div>)}
    </div>
  </div>;
}
