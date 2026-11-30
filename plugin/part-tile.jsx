import React from "react";
import { SymbolThumbnail } from "./schematic.jsx";

const tile = {
  display: "grid", gridTemplateRows: "auto 1fr auto", justifyItems: "center", alignItems: "center",
  minWidth: 0, padding: "var(--space-1)", gap: "var(--space-1)",
  border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-sm)",
  background: "var(--id-color-surface)", color: "var(--id-color-text)",
  font: "inherit", fontSize: "var(--font-size-sm)", textAlign: "center",
};
const shortcut = {
  fontFamily: "var(--font-family-mono)", fontSize: "var(--font-size-xs)",
  color: "var(--id-color-text-muted)", whiteSpace: "nowrap",
};

export function PartTile({ part, preview, style, ...buttonProps }) {
  return <button type="button" style={{ ...tile, ...style }} {...buttonProps}>
    {preview ? <SymbolThumbnail preview={preview} /> : <span aria-hidden="true" style={{ height: 38 }} />}
    <span style={{ minWidth: 0, overflowWrap: "anywhere" }}>{part.label}</span>
    {part.key && <kbd style={shortcut}>{part.key}</kbd>}
  </button>;
}
