import React from "react";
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
    style={{ ...tile, ...(compact && { display: "flex", justifyContent: "center", gap: "var(--space-1)",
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
