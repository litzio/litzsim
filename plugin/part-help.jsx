import React from "react";
import { partLabel } from "./parts.js";
import { guideUrl, helpPins, partHelp } from "./part-help.js";

const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };
const row = { display: "grid", gridTemplateColumns: "subgrid", gridColumn: "1 / -1" };

export function PartHelpPopover({ ui, anchor, type, info, onClose }) {
  const help = partHelp(type);
  const label = `${partLabel(type)} 도움말`;
  return <ui.Popover anchor={anchor} open compact side="left" align="start" label={label}
    onOpenChange={(open, reason) => { if (!open) onClose(reason); }}>
    <div data-part-help={type} style={{ display: "grid", gap: "var(--space-2)", maxWidth: "26rem", padding: "var(--space-1)",
      fontSize: "var(--font-size-sm)", overflowWrap: "anywhere", wordBreak: "keep-all" }}>
      <strong>{partLabel(type)}</strong>
      <span>{help.summary}</span>
      <div>{help.formula.map(line => <div key={line}>{line}</div>)}</div>
      <div style={{ display: "flex", flexWrap: "wrap", alignItems: "start", gap: "var(--space-2) var(--space-4)" }}>
        {helpPins(help, info).map(([side, pins]) => <div key={side} role="group" aria-label={`${side} 단자`}
          style={{ display: "grid", gridTemplateColumns: "max-content max-content", columnGap: "var(--space-2)" }}>
          <span style={{ ...muted, gridColumn: "1 / -1" }}>{side}</span>
          {pins.map(({ name, text, unit }) => <div key={name} data-help-pin={name} style={row}>
            <code>{name}</code><span>{text}{unit && <> <span data-unit="">[{unit}]</span></>}</span>
          </div>)}
        </div>)}
      </div>
      {help.notes.map(note => <span key={note}>{note}</span>)}
      <a href={guideUrl(help.guide)} target="_blank" rel="noopener noreferrer"
        style={{ justifySelf: "start", color: "var(--id-color-interaction)" }}>가이드에서 자세히 보기</a>
    </div>
  </ui.Popover>;
}
