import React from "react";

export const ellipsis = { minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" };

// Keep the line out of the intrinsic width of its grid or popover.
export function Guidance({ error, hint, label, id, compactControl, children }) {
  const text = error || hint;
  const full = label ? label + ": " + text : text;
  return <div data-value-guidance="" style={{ display: "flex", alignItems: "center", gap: "var(--space-1)",
    color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)", height: compactControl ? "var(--size-control-compact)" : "1lh",
    gridColumn: "1 / -1", width: 0, minWidth: "100%", whiteSpace: "nowrap" }}>
    {text && <span title={full} style={{ ...ellipsis, color: error ? "var(--id-color-danger)" : undefined }}>
      {label && label + ": "}<span id={id} role={error ? "alert" : "status"}>{text}</span>
    </span>}
    {children}
  </div>;
}
