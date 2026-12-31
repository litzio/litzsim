import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { partLabel } from "./parts.js";
import { SymbolFigure } from "./schematic.jsx";
import { guideUrl, helpPins, partHelp } from "./part-help.js";

// One page: every section but the first starts with a thin rule.
const muted = { color: "var(--id-color-text-muted)" };
const section = { borderTop: "var(--border-width) solid var(--id-color-border)", paddingTop: "var(--space-2)" };
const styles = {
  page: { display: "grid", gap: "var(--space-2)", boxSizing: "border-box", width: 374, maxWidth: "100%", padding: "var(--space-2) var(--space-3)",
    fontSize: "var(--font-size-sm)", lineHeight: 1.5, overflowWrap: "anywhere", wordBreak: "keep-all" },
  title: { margin: 0, fontSize: "var(--font-size-md)", fontWeight: 700, lineHeight: 1.3 },
  equations: { ...section, display: "grid", gridTemplateColumns: "max-content minmax(0, 1fr)", gap: "var(--space-4)", alignItems: "center" },
  formulas: { display: "grid", gap: "var(--space-2)" },
  pins: { ...section, display: "grid", gridTemplateColumns: "max-content max-content minmax(0, 1fr)", columnGap: "var(--space-3)" },
  subgrid: { display: "grid", gridTemplateColumns: "subgrid", gridColumn: "1 / -1", alignItems: "baseline" },
  unit: { color: "var(--id-color-interaction)", fontWeight: 600 },
  notes: { margin: 0, paddingInlineStart: "var(--space-4)", listStyle: "disc", display: "grid", gap: "var(--space-1)" },
  link: { justifySelf: "start", color: "var(--id-color-interaction)" },
};

export function Equation({ formula }) {
  const [label, latex] = Array.isArray(formula) ? formula : [undefined, formula];
  // KaTeX adds MathML for screen readers beside the drawn equation.
  const html = React.useMemo(() => katex.renderToString(latex, { throwOnError: false }), [latex]);
  return <div>
    {label && <div style={{ ...muted, fontWeight: 600 }}>{label}</div>}
    <div data-help-formula="" dangerouslySetInnerHTML={{ __html: html }} />
  </div>;
}

export function PartHelpPopover({ ui, anchor, side, type, info, preview, onClose }) {
  const { summary, lead, formula = [], notes = [], guide } = partHelp(type);
  const pins = helpPins(partHelp(type), info);
  return <ui.Popover anchor={anchor} open compact side={side} align="start" label={`${partLabel(type)} 도움말`}
    onOpenChange={(open, reason) => { if (!open) onClose(reason); }}>
    <article data-part-help={type} style={styles.page}>
      <style>{katexCss}</style>
      <h2 style={styles.title}>{partLabel(type)}</h2>
      <div>{summary}</div>
      {(preview || lead || formula.length > 0) && <div style={styles.equations}>
        {preview ? <SymbolFigure preview={preview} /> : <span />}
        <div style={styles.formulas}>
          {lead && <div>{lead}</div>}
          {formula.map((item, index) => <Equation key={index} formula={item} />)}
        </div>
      </div>}
      {pins.length > 0 && <div style={styles.pins}>
        {pins.map(([group, list]) => <div key={group} role="group" aria-label={group} style={styles.subgrid}>
          {list.map(({ name, text, unit, condition }, index) => <div key={name} data-help-pin={name} style={styles.subgrid}>
            <span aria-hidden="true" style={muted}>{index ? "" : group}</span>
            <code>{name}</code>
            <span>{text}{unit && <> <span style={styles.unit}>[{unit}]</span></>}{condition && ` (${condition})`}</span>
          </div>)}
        </div>)}
      </div>}
      {notes.length > 0 && <div style={section}>
        {notes.length > 1 ? <ul style={styles.notes}>{notes.map(note => <li key={note}>{note}</li>)}</ul> : notes[0]}
      </div>}
      {guide && <a href={guideUrl(guide)} target="_blank" rel="noopener noreferrer" style={styles.link}>가이드에서 자세히 보기</a>}
    </article>
  </ui.Popover>;
}
