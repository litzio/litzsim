import { Guidance, ellipsis } from "./guidance.jsx";
import React from "react";
import { fileCommands, followOutsideRuns, openExamples, pickerStart, runCommands, runTuningCommand, saveCircuit, watchExamplesRequests } from "./editor-commands.js";
import { previewRequest, requestEdit } from "./edit-preview.js";
import { blockGains, tuningPart } from "./compensator.js";
import { CATEGORIES, CHOICES, formatSI, ROTATE_SHORTCUT, isFilter, libraryCategories, partLabel, partShortcuts, readShortcuts, shortcutOf, tileId, writeShortcuts } from "./parts.js";
import { Schematic, sheetView, contentBounds } from "./schematic.jsx";
import { PartTile, ShortcutList } from "./part-tile.jsx";
import { partHelp, tileTitle } from "./part-help.js";
import { PartHelpPopover } from "./part-help.jsx";
import { clockTargetChoices, clockTargetName, clockTargetsKept, unusedClockInput } from "./clock-inputs.js";
import { CircuitPath, ClockTargetPopover, DefinitionInUsePopover, ImportSubcircuitDialog, SubcircuitNamePopover } from "./subcircuit-view.jsx";
import { canUseImportedValues, definitionUseLabel, editorSheet, expandBlockReason, locatedPart, ownEntry, scopedRequest, subcircuitTrail } from "./subcircuits.js";
import {
  DEFAULT_VIEW, EMPTY_SELECTION, LEFT_VIEWS, PANEL_SHORTCUTS, ambiguousText, checkConnection, circuitResult, circuitSignal, clampPanelWidth, clipboardShortcut, connectOp, deleteSelection, diskChange, editorNotices, errorNotice, fieldCommits, warningPartIds,
  NAME_VIEW_SHORTCUT, RECORDING_VIEW_SHORTCUT, VALUE_VIEW_SHORTCUT, addCircuitSignal, circuitWaveTargets, recordedParts, recordingActions, signalActions,
  circuitFolder, circuitStorageKey, failureText, fileName, fileOpenRequest, hasUnsavedWork, integrationStepText, libraryGroups, matchesCircuit, movedRunsNotice, nearestPair, ownsEditingKeys,
  panelShortcut, partStateActions, partStateShortcut, pasteClipboard, pasteNotice, postSignal, readSignal, renameOps, renameProblem, renamedIds, resultPublisher, runBlockReason, runSignal, sameFile, selectInBox, selectedSegmentIndex,
  pruneVariableDrafts, revealAxis, sameVariableValue, selectionBox, subcircuitFailureText, toggleAllGroups, toggleGroup, toggleLeftView, undoRenamed, updateVariableDraft, viewSession, handleAt, handleOp, routeHandles, startsWireDrag, wireHint, wireSelectionAt, wireSource, wireTarget, yieldNotice,
} from "./rules.js";
import { canEditPartValues, dismissPartValues, finishPartValues, partDismissals, fieldKeys, isComposing, labelDraftSubmission, labelSubmitKey, opensNamePopover, ownedParts, PORT_TYPES, pruneVariableDraftsAfterEdit, queuedFieldOps, refusedDrafts, refusedText, variableSubmissions } from "./field-edits.js";
import { DisplayOptions, Icon, PartValueFields, SimulationFields, propertyStyles } from "./properties.jsx";
import { applyVariableExtraction, extractionTargets } from "./extract-variable.js";
import { ExtractVariablePopover, extractLabel } from "./extract-variable.jsx";
import { TransferFunctionDialog } from "./transfer-function-panel.jsx";
import { MeasurementView } from "./measurement-view.jsx";
import { VariablePanel } from "./variable-panel.jsx";
import { watchLatestRun } from "./recent-runs.js";
import { activeRun, runAction, runPress, RUN_POLL_MS } from "./run-progress.js";
import { AcLoops, useAcEditor, useMapMenu } from "./ac-editor.jsx";
import { acDrawing, markerCamera } from "./ac-drawing.js";
import { acMessage } from "./ac-sweep.js";
import { SweepPanel, useSweep } from "./sweep.jsx";
import { RunButton, RunStatus, RunTime, useRunDisplay } from "./run-progress.jsx";
import { limitedBlocks, limitedSymbols } from "./limit-report.js";
import { LimitLine, useLimitList } from "./limit-report.jsx";
import { FieldCommits, PartValueDrafts, RefusedDrafts } from "./field-commit.jsx";
import { StartScreen } from "./start-screen.jsx";

// The editor owns only screen state: selection, drag previews, hover, the
// folded library groups, the hidden panels and the undo snapshots it hands back to the core. Every
// circuit change is one core `apply`; every drawing is the core `layout`.
// Waveforms are a separate Litzio screen: this one tells it which run finished and
// which revision the circuit has now (see `resultPublisher` and the signals in rules.js).
const GRID = 32;
const DISK_POLL_MS = 2000;
const OPEN_HEARTBEAT_MS = 10_000;
const ZOOM = { min: 0.25, max: 4, fitMax: 1.25, step: 1.25, margin: 48 };

const border = "var(--border-width) solid var(--id-color-border)";
const floatingRight = "calc(var(--space-3) + var(--litzsim-scrollbar-width, 0px))";
const sidebarWidth = "var(--layout-sidebar-width)";
const variableWidth = "calc(2 * var(--layout-sidebar-width))";
const styles = {
  ...propertyStyles,
  body: { display: "flex", flexDirection: "column", flex: 1, minHeight: 0, gap: "var(--space-2)" },
  // Beside the waveform screen the editor can be narrower than its panels: the drawing keeps
  // a usable width and the frame scrolls sideways instead of squeezing it to nothing.
  frame: { display: "flex", flex: 1, minHeight: 0, border, borderRadius: "var(--id-radius-md)", overflowX: "auto", overflowY: "hidden", background: "var(--id-color-surface)" },
  rail: { zIndex: 5, width: "var(--layout-activity-bar-width)", flex: "none", display: "flex", flexDirection: "column", alignItems: "center", gap: "var(--space-1)", padding: "var(--space-2) var(--space-1)", borderRight: border, background: "var(--id-color-surface-subtle)" },
  library: { background: "var(--id-color-surface)", zIndex: 4, flex: "0 1 auto", overflow: "auto", borderRight: border, padding: "var(--space-3)", display: "flex", flexDirection: "column", gap: "var(--space-2)" },
  canvas: { flex: 1, minWidth: 0, overflow: "auto", background: "var(--id-color-canvas)", outline: "none" },
  status: { display: "flex", whiteSpace: "nowrap", overflowX: "auto", fontVariantNumeric: "tabular-nums", alignItems: "center", justifyContent: "space-between", gap: "var(--space-1) var(--space-4)", padding: "var(--space-1) var(--space-3)", border, borderRadius: "var(--id-radius-md)", fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)", minHeight: "var(--size-control)" },
  // Leave room for the progress and warning controls.
  shortHint: { flex: "1 1 8rem", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
  // A folder row: the whole width folds and unfolds its group.
  groupToggle: { display: "flex", alignItems: "center", gap: "var(--space-1)", width: "100%", minHeight: "var(--size-control-compact)", padding: "0 var(--space-1)", border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", font: "inherit", textAlign: "start", cursor: "pointer" },
  groupCount: { marginInlineStart: "auto", fontWeight: "var(--font-weight-regular, 400)", fontVariantNumeric: "tabular-nums" },
  libraryHead: { display: "flex", alignItems: "center", gap: "var(--space-1)" },
  libraryGrid: { display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: "var(--space-1)" },
  libraryTile: { cursor: "grab", touchAction: "none" },
  hint: { position: "absolute", zIndex: 1 },
  stage: { position: "relative", flex: 1, minWidth: sidebarWidth, display: "flex" },
  quickInsert: {
    position: "absolute", zIndex: 3, boxSizing: "border-box", display: "flex", flexDirection: "column",
    gap: "var(--space-2)", padding: "var(--space-2)", overflow: "auto", border,
    borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)",
  },
  zoom: { position: "absolute", right: floatingRight, bottom: "calc(var(--space-3) + var(--litzsim-scrollbar-height, 0px))", display: "flex", alignItems: "center", gap: "var(--space-1)", padding: "var(--space-1)", border, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)", fontSize: "var(--font-size-sm)", zIndex: 2 },
  zoomValue: { minWidth: "3.5em", textAlign: "center", fontVariantNumeric: "tabular-nums", color: "var(--id-color-text-muted)" },
};

const gridOf = ([x, y]) => [Math.round(x / GRID), Math.round(y / GRID)];
const additive = event => event.button === 0 && (event.shiftKey || event.ctrlKey);
const toggle = (items, item) => items.includes(item) ? items.filter(value => value !== item) : [...items, item];
const attachmentNotice = "분기할 위치가 모호합니다. 교차나 분기점을 피해 직선 한 곳을 가리키세요.";
const branchTieNotice = "도선 가지를 구분할 수 없습니다. 선택할 가지에서 조금 옆을 누르세요.";

function intersects(a, b) {
  return a.min[0] < b.max[0] && b.min[0] < a.max[0] && a.min[1] < b.max[1] && b.min[1] < a.max[1];
}

/** A screen convenience for click placement: the nearest grid cell clear of symbols. */
function freeSpot(layout, near) {
  const boxes = [...layout.symbols.map(symbol => symbol.bounds), ...layout.labels.map(item => item.bounds)];
  for (let ring = 0; ring < 24; ++ring) {
    for (let dx = -ring; dx <= ring; ++dx) {
      for (let dy = -ring; dy <= ring; ++dy) {
        if (Math.max(Math.abs(dx), Math.abs(dy)) !== ring) continue;
        const at = [near[0] + 3 * dx, near[1] + 3 * dy];
        const box = { min: [at[0] * GRID - 48, at[1] * GRID - 48], max: [at[0] * GRID + 48, at[1] * GRID + 48] };
        if (!boxes.some(other => intersects(other, box))) return at;
      }
    }
  }
  return near;
}

const [SIDE_LABEL, SIDE_NAMES] = CHOICES.side;
const SIDE_OPTIONS = Object.entries(SIDE_NAMES).map(([value, label]) => ({ value, label }));

function NamePopover({ ui, anchor, drawing, type, value, side, part, count, checkMerge, rename, close }) {
  const isLabel = type === "label";
  const title = partLabel(type) + " 이름";
  const { useRef, useState } = React;
  const input = useRef(null);
  const submitting = useRef(false);
  const mergeCheck = useRef(null);
  const [submission] = useState(labelDraftSubmission);
  const [draft, setDraft] = useState(value);
  const [showName, setShowName] = useState(part.showName !== false);
  const [all, setAll] = useState(false);
  const [sideDraft, setSideDraft] = useState(side);
  const [mergeWarning, setMergeWarning] = useState(false);
  const [problem, setProblem] = useState(null);
  const [pending, setPending] = useState(false);
  const problemId = React.useId();
  const mergeId = React.useId();

  function dismiss(restoreFocus = false) {
    close();
    requestAnimationFrame(() => {
      // Renaming a meter replaces its SVG target. Keep drawing shortcuts available.
      const target = isLabel ? anchor : drawing;
      if (target?.isConnected && (restoreFocus || document.activeElement === document.body)) {
        target.focus({ preventScroll: true });
      }
    });
  }

  function closeOnFocusExit(event) {
    const form = event.currentTarget;
    if (form.contains(event.relatedTarget)) return;
    // The SDK can move Tab focus through a guard without sending onOpenChange.
    // Wait for the destination and keep drafts when the Host hides the screen.
    queueMicrotask(() => {
      if (!submitting.current && form.getClientRects().length && anchor.getClientRects().length
          && !form.contains(form.ownerDocument.activeElement)) close();
    });
  }

  async function submit(event) {
    event.preventDefault();
    if (submitting.current) return;
    if (draft === value && !all && sideDraft === side && showName === (part.showName !== false)) {
      dismiss(true);
      return;
    }
    const form = event.currentTarget;
    const submitted = { text: draft, all, side: sideDraft };
    const checked = await submission.check(mergeCheck.current, mergeWarning);
    if (!checked || submitting.current || !form.isConnected) return;
    if (checked.error) {
      setProblem(checked.error.message);
      return;
    }
    submitting.current = true;
    setPending(true);
    const reason = await rename(submitted.text, submitted.all, submitted.side, showName);
    if (reason === null) dismiss(true);
    else if (input.current) {
      submitting.current = false;
      setPending(false);
      setProblem(reason ?? "이름을 변경하지 못했습니다.");
      input.current.focus({ preventScroll: true });
    }
  }

  function changeDraft(text) {
    submission.invalidate();
    setDraft(text);
    setProblem(null);
    setMergeWarning(false);
    const check = isLabel && text !== value ? checkMerge(text).catch(error => ({ error })) : null;
    mergeCheck.current = check;
    check?.then(({ merges }) => {
      if (mergeCheck.current === check) setMergeWarning(Boolean(merges));
    });
  }

  return <ui.Popover anchor={anchor} open label={title + " 변경"}
    compact={!isLabel} side={type === "voltageProbe" ? "top" : undefined} align={isLabel ? undefined : "start"}
    onOpenChange={open => { if (!open && !submitting.current) dismiss(); }}>
    <form onSubmit={submit} onKeyDown={labelSubmitKey} onBlur={closeOnFocusExit} style={{ display: "grid", gap: "var(--space-2)" }}>
      <label style={{ display: "grid", gap: "var(--space-1)" }}>
        <span className="type-item-name">{title}</span>
        <ui.Input compact={!isLabel} ref={input} onFocus={event => event.target.select()}
          value={draft} readOnly={pending} aria-invalid={!!problem}
          aria-describedby={[problem && problemId, mergeWarning && mergeId].filter(Boolean).join(" ") || undefined}
          data-circuit-draft=""
          autoComplete="off" spellCheck={false}
          onChange={event => changeDraft(event.target.value)} />
      </label>
      {side !== undefined && <label style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
        <span className="type-item-name">{SIDE_LABEL}</span>
        <ui.Select compact hideLabel label={SIDE_LABEL} value={sideDraft} options={SIDE_OPTIONS} disabled={pending}
          onValueChange={next => { setSideDraft(next); setProblem(null); }} />
      </label>}
      {!isLabel && side === undefined && <DisplayOptions part={{ showName }} disabled={pending}
        change={(_key, show) => setShowName(show)} />}
      {isLabel && count > 1 && <label style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
        <input type="checkbox" checked={all} disabled={pending}
          onChange={event => {
            submission.invalidate();
            setAll(event.target.checked);
            setProblem(null);
          }} />
        같은 이름 {count}개 모두 바꾸기
      </label>}
      <Guidance id={problem ? problemId : mergeId} error={problem}
        hint={mergeWarning && "같은 이름이 이미 있어 두 연결이 합쳐집니다."} />
      <div style={{ display: "flex", justifyContent: "end", gap: "var(--space-2)" }}>
        <ui.Button type="button" size="sm" disabled={pending} onClick={() => dismiss(true)}>취소</ui.Button>
        <ui.Button type="submit" size="sm" variant="default" disabled={pending}>적용</ui.Button>
      </div>
    </form>
  </ui.Popover>;
}

// A sibling can move focus before this popover's layout effects run, even on
// updates. Own the draft registry and pending close for the whole edit session.
function partValueSession(options, close, restore) {
  const form = { current: null };
  const lastField = { current: null };
  const drafts = new Map();
  const requestDismiss = partDismissals();
  const session = { ...options, form, lastField, drafts, listeners: new Set(), dismiss, nextInputs: { pending: new Map() } };
  return session;

  function dismiss(reason) {
    if (reason === "close") session.keepPrevious = true;
    // Selects submit on change. Revisiting a rejected choice must not apply it on close.
    const submit = () => {
      if (lastField.current?.matches("input")) drafts.get(lastField.current)?.submit();
    };
    const settle = () => dismissPartValues(reason, () => session.commits.accepted(), () => restore(session));
    return requestDismiss(reason, submit, settle, accepted => {
      const outcome = finishPartValues(session, reason, accepted);
      if (outcome.close) {
        const outsideField = reason !== "enter" && reason !== "escape"
          ? form.current?.ownerDocument.activeElement : null;
        close(session, outsideField, outcome.message);
        return outcome.accepted;
      }
      session.keepPrevious = session.leave = false;
      requestAnimationFrame(() => {
        const root = form.current;
        const invalid = root?.querySelector('input[aria-invalid="true"], [data-value-invalid] select');
        const field = invalid ?? (root?.contains(lastField.current) ? lastField.current : null);
        field?.focus({ preventScroll: true });
      });
      return false;
    });
  }
}

function PartValuePopover({ session, fields, setTyping, save }) {
  const { id, commits, form, lastField, dismiss } = session;
  const [anchor, setAnchor] = React.useState(session.anchor);
  const { ui, sheet } = fields;
  const part = id && sheet.document.parts[id];
  const title = id ?? "실행 설정";
  const filter = isFilter(part?.type);
  const subtitle = part ? [partLabel(part.type), part.definition].filter(Boolean).join(" · ") : sheet.scope && "회로 전체";
  const mark = React.useRef(null);
  const [moved, setMoved] = React.useState(false);
  const drag = React.useRef(null);

  function move(event) {
    const start = drag.current;
    if (!start || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    pin(event.clientX - start.x, event.clientY - start.y, start);
  }

  // Keep the public Popover anchored in the viewport after a drag or when zoom/scroll
  // takes its symbol off screen. CSS clamps the point again when the window shrinks.
  function pin(x, y, { width, height }) {
    mark.current.style.left = `clamp(4px, ${x - 4}px, 100vw - ${width + 12}px)`;
    mark.current.style.top = `clamp(4px, ${y}px, 100vh - ${height + 8}px)`;
    setMoved(true);
  }

  function focus(info) {
    const root = form.current;
    const key = info?.name && CSS.escape(info.name);
    const field = (key && root?.querySelector(key === "id" && !info.block ? "[data-name]"
      : `[data-parameter="${key}"], [data-parameter-choice="${key}"] select`))
      || root?.querySelector("input:enabled, select:enabled");
    field?.focus({ preventScroll: true });
    field?.select?.();
  }
  React.useEffect(() => {
    if (moved) return;
    const frame = requestAnimationFrame(() => {
      if (!session.leave && (!form.current?.contains(document.activeElement) || session.initialFocus?.name)) focus(session.initialFocus);
    });
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting || !anchor.isConnected || !form.current) return;
      const box = form.current.closest('[role="dialog"]').getBoundingClientRect();
      pin(box.left, box.top, box);
    });
    observer.observe(anchor);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [session, anchor, moved]);

  React.useLayoutEffect(() => {
    if (id && !anchor.isConnected) {
      const renamed = session.partAnchor(id);
      if (renamed) setAnchor(renamed);
    }
    session.focus = focus;
  });

  return <>
    <span ref={mark} aria-hidden="true" style={{ position: "fixed", pointerEvents: "none", width: 1, height: 1 }} />
    <ui.Popover anchor={moved ? mark.current : anchor} open side={moved || id ? "right" : "bottom"} align="start" compact
      label={id ? `${id} 값 편집` : title}
      onOpenChange={(open, reason) => {
        // During handoff Esc belongs to the queued list input, not the popover snapshot.
        if (reason === "escape" && session.nextInputs.pending?.size && document.activeElement?.closest("[data-left-view='variables']")) return;
        if (!open) void dismiss(reason);
      }}>
      <form ref={form} data-edit-fields="" style={{ display: "grid", gap: "var(--space-2)", padding: "0 var(--space-2) var(--space-2)", minWidth: !id ? "min(23rem, 80vw)" : part?.type === "subcircuit" ? "18rem" : "16rem", maxWidth: "26rem",
        ...(filter && { width: 354, boxSizing: "border-box", maxHeight: "calc(100vh - 40px)", overflowY: "auto" }) }}
        onFocusCapture={event => {
          if (event.target.matches("input:not([type=checkbox]), select")) lastField.current = event.target;
        }}
        onChangeCapture={event => {
          // Pin before the clock mode swaps its rows. The right-hand anchor includes the mark's width.
          if (event.target.matches("select") && !moved && !filter) {
            const root = form.current;
            const box = root.closest('[role="dialog"]').getBoundingClientRect();
            root.style.width = root.getBoundingClientRect().width + "px";
            pin(box.left - mark.current.offsetWidth, box.top, box);
          }
        }}
        onChange={() => setTyping(true)}
        onSubmit={event => event.preventDefault()}
        onKeyDown={event => {
          if (isComposing(event)) return;
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            void dismiss("escape");
          } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            save();
          } else if (!event.target.closest("button")) fieldKeys(event => { if (!event.repeat) void dismiss("enter"); })(event);
        }}>
        <div data-edit-title="" style={{ display: "flex", alignItems: "center", gap: "var(--space-2)", cursor: "move",
          touchAction: "none", userSelect: "none", borderBottom: border, paddingBottom: "var(--space-1)" }}
          onPointerDown={event => {
            if (event.button !== 0 || event.target.closest("button")) return;
            event.preventDefault();
            const box = form.current.closest('[role="dialog"]').getBoundingClientRect();
            drag.current = { x: event.clientX - box.left, y: event.clientY - box.top, width: box.width, height: box.height };
            event.currentTarget.setPointerCapture(event.pointerId);
          }} onPointerMove={move} onLostPointerCapture={() => { drag.current = null; }}>
          <strong style={{ overflowWrap: "anywhere" }}>{title}</strong>
          <span className="type-helper" style={{ overflowWrap: "anywhere" }}>{subtitle}</span>
          <ui.Button type="button" variant="ghost" size="sm" aria-label="닫기" title="닫기 · 바꾼 값을 적용합니다 (취소는 Esc)"
            style={{ ...styles.iconButton, marginInlineStart: "auto" }} onClick={() => dismiss("close")}>×</ui.Button>
        </div>
        <FieldCommits.Provider value={commits}>
          <PartValueDrafts.Provider value={session}>
            {id ? <PartValueFields {...fields} selectedId={id} nextInputs={session.nextInputs} /> : <SimulationFields {...fields} />}
          </PartValueDrafts.Provider>
        </FieldCommits.Provider>
      </form>
    </ui.Popover>
  </>;
}

function ConnectionWarnings({ ui, layout, parts, jump }) {
  const [anchor, setAnchor] = React.useState(null);
  const [open, setOpen] = React.useState(false);
  const groups = React.useMemo(() => [
    ["미접속 단자", Object.entries(layout.pins).filter(([, pin]) => pin.netId === null)
      .map(([pin, { partId }]) => ({
        text: parts[partId]?.type === "label" ? parts[partId].parameters.text + ".p" : pin, partId,
      }))],
    ["짝 없는 라벨", layout.labelWarnings ?? []],
  ].filter(([, rows]) => rows.length), [layout, parts]);
  if (!groups.length) return null;
  return <>
    <ui.Button ref={setAnchor} size="sm" variant="ghost" aria-haspopup="dialog" aria-expanded={open}
      style={{ color: "var(--id-color-warning)", marginInlineStart: "auto" }} onClick={() => setOpen(!open)}>
      <span aria-hidden="true">⚠</span>{groups.map(([label, rows]) => label + " " + rows.length).join(" · ")}
    </ui.Button>
    {open && <ui.Popover anchor={anchor} open compact side="top" align="end" label="회로 경고" onOpenChange={setOpen}>
      <div style={{ ...styles.group, maxHeight: "22rem", overflow: "auto", minWidth: "13rem", padding: "var(--space-1)" }}>
        {groups.map(([label, rows]) => <React.Fragment key={label}>
          <strong className="type-helper">{label} {rows.length}</strong>
          {rows.map(({ text, partId }) => <ui.Button key={partId + ":" + text} variant="ghost" size="sm"
            style={{ justifyContent: "start", height: "auto", whiteSpace: "normal", overflowWrap: "anywhere" }}
            onClick={() => { setOpen(false); jump(partId); }}>{text}</ui.Button>)}
        </React.Fragment>)}
      </div>
    </ui.Popover>}
  </>;
}

// After dragging, the button is outside the popover. Its pointerdown can dismiss
// the popover before the click, which must then leave it closed.
function usePopoverToggle(open, toggle) {
  const closing = React.useRef(false);
  return {
    "aria-expanded": open,
    onPointerDown: () => { closing.current = open; },
    onClick: event => { if (!event.detail || !closing.current || open) toggle(); },
  };
}

// The first stroke of a block is the body rectangle. The symbol bounds include its terminal leads.
function BlockGear({ symbol, scaled, view, visible, open, toggle, enter, leave }) {
  const [x, y] = symbol.strokes[0].points[0].map(Math.abs);
  const [width, height] = symbol.rotation % 180 ? [y, x] : [x, y];
  const trigger = usePopoverToggle(open, toggle);
  return <button type="button" title="속성 (Enter)" aria-label={symbol.id + " 속성 (Enter)"} aria-haspopup="dialog" {...trigger}
    style={{ ...styles.iconButton, position: "absolute", width: 26, height: 26, border,
      visibility: visible ? "visible" : "hidden", transition: visible ? "none" : "visibility 0s 140ms", boxShadow: "var(--shadow-overlay)",
      background: open ? "var(--id-color-interaction)" : "var(--id-color-surface)", color: open ? "var(--id-color-surface)" : "var(--id-color-text)",
      left: scaled(symbol.center[0] + width - view.x) - 17, top: scaled(symbol.center[1] - height - view.y) - 9 }}
    onPointerEnter={enter} onPointerLeave={leave}>
    <Icon name="settings" size={16} />
  </button>;
}

// Sample before React removes the panel. Only the user's own toggles request a slide.
function panelSlide() {
  let pending, running;

  function stop() {
    pending = null;
    running?.clear();
    running = null;
  }

  function request(frame, panel) {
    const style = getComputedStyle(frame);
    const time = style.getPropertyValue("--duration-panel").trim();
    const duration = parseFloat(time) * (time.endsWith("ms") ? 1 : 1000);
    const easing = style.getPropertyValue("--ease-motion").trim();
    const offset = running && new DOMMatrixReadOnly(getComputedStyle(running.node).transform).m41;
    stop();
    if (!duration) return;
    pending = { panel, width: panel?.getBoundingClientRect().width, offset, duration, easing };
  }

  function commit(pane, panel, covered, redraw) {
    if (!pane || covered || (running && (running.panel !== panel || running.done()))) {
      stop();
      return;
    }
    if (!pending) return;
    const { panel: old, width: previousWidth, offset, duration, easing } = pending;
    pending = null;
    if (Boolean(old) === Boolean(panel)) return;
    const node = panel ?? old;
    const width = previousWidth ?? node.getBoundingClientRect().width;
    const out = -width;
    let clip;
    if (panel) {
      // Keep the real, interactive drawing under the whole opening, including the grid.
      // The stage and its floating controls already have their final positions.
      pane.style.marginLeft = -width + "px";
    } else {
      // React has unmounted the fields and cleared their refs and commit handlers.
      // Paint only the detached DOM, outside the flex layout, until it slides away.
      node.inert = true;
      node.removeAttribute("id");
      delete node.dataset.leftView;
      delete node.dataset.panel;
      Object.assign(node.style, { width: width + "px", height: "100%" });
      clip = document.createElement("div");
      Object.assign(clip.style, { position: "absolute", insetBlock: 0, left: 0,
        width: width + "px", maxWidth: "100%", overflow: "clip", pointerEvents: "none", zIndex: 4 });
      clip.append(node);
      pane.parentElement.append(clip);
    }
    const frames = [offset ?? (panel ? out : 0), panel ? 0 : out].map(x => ({ transform: `translateX(${x}px)` }));
    const timing = { duration, easing, fill: "both" };
    const animation = node.animate(frames, timing);
    const handle = panel ? panel.parentElement.querySelector("[data-left-panel-resize]").animate(frames, timing) : null;
    // Remove the extra drawing area in the same layout effect that compensates scroll.
    animation.onfinish = redraw;
    running = {
      node, panel,
      done: () => animation.playState === "finished" || node.offsetWidth !== Math.round(width),
      clear() {
        animation.cancel();
        handle?.cancel();
        clip?.remove();
        pane.style.marginLeft = "";
      },
    };
  }

  return { request, commit, stop };
}

function LeftPanelResize({ label, panelId, panelRef, frameRef, stageRef, previewWidth, saveWidth }) {
  const drag = React.useRef(null);
  const [range, setRange] = React.useState(null);

  function measure() {
    const panel = panelRef.current;
    const frame = frameRef.current;
    const stage = stageRef.current;
    const min = parseFloat(getComputedStyle(panel).minWidth);
    const railWidth = frame.firstElementChild.offsetWidth;
    const max = Math.max(min, frame.clientWidth - railWidth - parseFloat(getComputedStyle(stage).minWidth));
    return { min, max, now: Math.round(panel.getBoundingClientRect().width) };
  }

  React.useEffect(() => {
    const observer = new ResizeObserver(() => setRange(measure()));
    observer.observe(panelRef.current);
    observer.observe(frameRef.current);
    observer.observe(stageRef.current);
    return () => observer.disconnect();
  }, [label]);

  function pointerWidth(event) {
    const { min, max } = measure();
    return clampPanelWidth(drag.current.width + event.clientX - drag.current.x, min, max);
  }

  return <div style={{ flex: "none", position: "relative", zIndex: 4 }}>
    <style>{`
      [data-left-panel-resize] {
        position: absolute; inset: 0 auto 0 calc(-1 * var(--space-1));
        width: var(--space-2); z-index: 2; cursor: ew-resize; touch-action: none;
      }
      [data-left-panel-resize]:hover, [data-left-panel-resize][data-dragging] {
        background: linear-gradient(var(--id-color-accent), var(--id-color-accent)) center / var(--border-width) 100% no-repeat;
      }
      [data-left-panel-resize]:focus-visible { outline: none; box-shadow: var(--focus-ring-inset); }
    `}</style>
    <div data-left-panel-resize="" role="separator" aria-orientation="vertical" aria-label={label + " 패널 폭"} tabIndex={0}
      aria-controls={panelId} aria-valuemin={range?.min} aria-valuemax={range?.max} aria-valuenow={range?.now}
      onDoubleClick={() => saveWidth(null)}
      onKeyDown={event => {
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        event.preventDefault();
        event.stopPropagation();
        const { min, max, now } = measure();
        const width = clampPanelWidth(now + (event.key === "ArrowRight" ? 20 : -20), min, max);
        if (width !== now) saveWidth(width);
      }}
      onPointerDown={event => {
        if (event.button !== 0 || !event.isPrimary) return;
        event.preventDefault();
        drag.current = { x: event.clientX, width: measure().now };
        event.currentTarget.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
        event.currentTarget.dataset.dragging = "";
      }}
      onPointerMove={event => {
        if (event.currentTarget.hasPointerCapture(event.pointerId)) previewWidth(pointerWidth(event));
      }}
      onPointerUp={event => {
        if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
        const width = pointerWidth(event);
        if (width !== drag.current.width) saveWidth(width);
      }}
      onLostPointerCapture={event => {
        drag.current = null;
        delete event.currentTarget.dataset.dragging;
        previewWidth(null);
      }} />
  </div>;
}

export function Editor({ ui, adapter, fileOpen, language }) {
  const { useState, useRef, useEffect, useLayoutEffect, useMemo } = React;
  const [sheet, setSheet] = useState(null);
  const [inspection, setInspection] = useState(null);
  const [subcircuitNameEdit, setSubcircuitNameEdit] = useState(null);
  // An edit waiting for the user to choose the PWMs it follows, and the mark its popover points at.
  const [clockChoice, setClockChoice] = useState(null);
  const [clockMark, setClockMark] = useState(null);
  const [importSubcircuit, setImportSubcircuit] = useState(null);
  const firstPlacements = useRef(new Map());
  const [definitionInUse, setDefinitionInUse] = useState(null);
  const cameras = useRef(new Map());
  const pendingCamera = useRef(null);
  const currentInspection = inspection?.document === sheet?.rootDocument ? inspection?.data : null;
  const definitionInfo = currentInspection?.subcircuits;
  // The disk baseline advances when the screen adopts or the user acknowledges a version.
  const [storage, setStorage] = useState({ file: null, disk: null, pendingDisk: null });
  const { file, pendingDisk } = storage;
  const hasDefinitions = Object.keys(sheet?.rootDocument.subcircuits ?? {}).length > 0;
  // Keep the current circuit's list in place while its new exclusion states are queried.
  const configuredRecordings = hasDefinitions && inspection?.file === file ? inspection.data.configuredRecordings : null;
  const [history, setHistory] = useState([]);
  const scopeHistory = useMemo(() => sheet && inScope(sheet, history), [sheet, history]);
  const [redoHistory, setRedoHistory] = useState([]);
  const [pendingUndos, setPendingUndos] = useState(0);
  const [restoreVersion, setRestoreVersion] = useState(0);
  const [selected, setSelection] = useState(EMPTY_SELECTION);
  const [diagnosticParts, setDiagnosticParts] = useState(null);
  const selectionVersion = useRef(0);
  const selectedCount = selected.parts.length + selected.wires.length;
  const selectedId = selectedCount === 1 ? selected.parts[0] : undefined;
  // The core's part list by type: which parts can be bypassed, and what clearing each value does.
  const [catalog, setCatalog] = useState(null);
  const [helpOpen, setHelpOpen] = useState(null);
  const [helpTarget, setHelpTarget] = useState(null);
  const extraction = useMemo(() => sheet && extractionTargets(sheet, selected.parts), [sheet, selected.parts]);
  const [marquee, setMarquee] = useState(null);
  const [showGrid, setShowGrid] = useState(true);
  const [showNames, setShowNames] = useState(true);
  const [showValues, setShowValues] = useState(true);
  const [showRecording, setShowRecording] = useState(false);
  const [recordingHover, setRecordingHover] = useState(null);
  const recordings = useMemo(() => sheet && recordedParts(sheet), [sheet]);
  // A wire being drawn: `drawing` holds the pointer state, `wiring` what the drawing shows.
  const [wiring, setWiring] = useState(null);
  const [wireCheck, setWireCheck] = useState(null);
  const [menuWire, setMenuWire] = useState(null);
  const [waveMenu, setWaveMenu] = useState(null);
  const menuRequest = useRef(0);
  const menuGrid = useRef(undefined);

  const [hoverSegment, setHoverSegment] = useState(null);
  const [preview, setPreview] = useState(null);
  const visibleWires = preview || wiring ? EMPTY_SELECTION.wires : selected.wires;
  const selectedWires = useMemo(() => new Set(visibleWires), [visibleWires]);
  const [ghost, setGhost] = useState(null);
  const [suggestion, setSuggestion] = useState(null);
  // Folded groups and hidden panels: screen state remembered in the Host's plugin storage.
  const [panels, setPanels] = useState(DEFAULT_VIEW);
  const { leftView, collapsedGroups } = panels;
  const leftPanelId = React.useId();
  const [variablesWide, setVariablesWide] = useState(false);
  const [variableSelection, setVariableSelection] = useState(undefined);
  const [blockId, blockKey] = variableSelection?.split("/") ?? [];
  const variableBlock = leftView === "variables" && blockKey && ownEntry(ownEntry(sheet?.layout.resolvedParameters, blockId), blockKey) !== undefined
    ? blockId : null;
  const [variableReturn, setVariableReturn] = useState(null);
  const [widthPreview, setWidthPreview] = useState(null);
  const [variableDrafts, setShownVariableDrafts] = useState(() => new Map());
  // Commands read the drafts right after an edit, before the next render.
  const setVariableDrafts = React.useCallback(update => {
    const drafts = typeof update === "function" ? update(latest.current.variableDrafts) : update;
    latest.current.variableDrafts = drafts;
    setShownVariableDrafts(drafts);
    followDrafts();
  }, []);
  const changeVariableDraft = React.useCallback((name, base, update) => {
    const current = ownEntry(latest.current.sheet?.layout.variables, name);
    if (name !== undefined && !sameVariableValue(base, current)) return;
    setVariableDrafts(drafts => updateVariableDraft(drafts, name, current, update));
  }, []);
  const [sweepWide, setSweepWide] = useState(false);
  const sweepPanel = leftView === "sweep";
  const variablesCoverCanvas = sweepPanel ? sweepWide : leftView === "variables" && variablesWide;
  const variablePanel = leftView === "variables" || sweepPanel || leftView === "ac";
  // The list needs less room than the two sweeps, which keep the width stored before it.
  const widthKey = leftView === "variables" ? "variableListWidth" : variablePanel ? "variablesWidth" : "leftWidth";
  const preferredWidth = widthPreview ?? panels[widthKey];
  const leftPanelStyle = {
    ...styles.library,
    width: preferredWidth ?? (sweepPanel ? 424 : leftView === "ac" ? 224 : leftView === "variables" ? 260 : sidebarWidth),
    minWidth: leftView === "variables" ? sidebarWidth : "var(--layout-sidebar-width-narrow)",
  };
  const viewState = useRef(null);
  viewState.current ??= viewSession(adapter.storage);
  const [previews, setPreviews] = useState({});
  const [query, setQuery] = useState("");
  const [settingKeys, setSettingKeys] = useState(false);
  const [savedKeys, setSavedKeys] = useState(null);
  const [keyStatus, setKeyStatus] = useState("단축키를 불러오는 중입니다.");
  const [keyError, setKeyError] = useState("");
  const keyRequest = useRef(0);
  const savingKeys = useRef(false);
  async function loadKeys() {
    if (savingKeys.current) return;
    const request = ++keyRequest.current;
    setKeyStatus("단축키를 불러오는 중입니다.");
    setKeyError("");
    try {
      const value = await readShortcuts(adapter.storage);
      if (request === keyRequest.current) {
        setSavedKeys(value);
        setKeyStatus("");
      }
    } catch {
      if (request === keyRequest.current) setKeyStatus("단축키를 불러오지 못했습니다. 설정을 다시 열어 주세요.");
    }
  }
  async function saveKeys(change) {
    savingKeys.current = true;
    setKeyStatus("단축키를 저장하는 중입니다.");
    setKeyError("");
    try {
      const result = await writeShortcuts(adapter.storage, change, shortcutParts);
      setSavedKeys(result.overrides);
      return result.problem;
    } catch {
      setKeyError("단축키를 저장하지 못했습니다. 다시 시도하세요.");
    } finally {
      savingKeys.current = false;
      setKeyStatus("");
    }
  }
  const shortcutParts = useMemo(() => {
    // Include ports even at the root so editing another binding preserves them.
    const groups = libraryCategories({ controlKinds: sheet?.layout.controlKinds,
      powerSwitchKinds: sheet?.layout.powerSwitchKinds, scope: true });
    return groups.flatMap(group => group.parts);
  }, [sheet?.layout.controlKinds, sheet?.layout.powerSwitchKinds]);
  const shortcuts = useMemo(() => partShortcuts(shortcutParts, savedKeys), [shortcutParts, savedKeys]);
  const [quickInsert, setQuickInsert] = useState(null);
  const [nameEdit, setNameEdit] = useState(null);
  const [transferEditId, setTransferEditId] = useState(null);
  const [pasteInfo, setPasteInfo] = useState(null);
  const [transferNotice, setTransferNotice] = useState(null);
  const [hoverBlock, setHoverBlock] = useState(null);
  const submittingUndo = useRef(false);
  const settingsButton = useRef(null);
  const [typing, setTyping] = useState(false);
  const [partEdit, setPartEdit] = useState(null);
  const [extractEdit, setExtractEdit] = useState(null);
  const [routeNotice, setRouteNotice] = useState(null);
  const [extractNotice, setExtractNotice] = useState(null);
  const extractAnchor = useRef(null);
  const activePartEdit = useRef(null);
  const floatingEdit = useRef(false);
  floatingEdit.current = Boolean(nameEdit || transferEditId || partEdit);
  const retryCreation = useRef(null);
  const [run, setRun] = useState(null);
  const latestRun = useRef(null);
  const waveformRequestedFor = useRef(null);
  const lockedUntil = useRef(0);
  const stopRequest = useRef(null);
  const [stoppingRun, setStoppingRun] = useState(null);
  // The last refused edit, stop or status failure, and the shown run's start warning:
  // cards of the window notification center (see `editorNotices`).
  const [error, setErrorNotice] = useState(null);
  const [start, setStart] = useState(null);
  // Runs of the old name after the explorer renamed or moved this circuit (see `followMovedCircuit`).
  const [movedNotice, setMovedNotice] = useState(null);
  const errorSeq = useRef(0);
  const [busy, setBusy] = useState(false);
  // Edits typed or drawn whose outcome is not known yet.
  const editsOnTheirWay = useRef(0);
  const [editWaiting, setEditWaiting] = useState(false);
  const countEdit = React.useCallback(change => {
    editsOnTheirWay.current += change;
    setEditWaiting(editsOnTheirWay.current > 0);
    followDrafts();
  }, []);
  const [inputCommits] = useState(() => fieldCommits(countEdit));
  const [valueDrafts] = useState(() => refusedDrafts(followDrafts));
  const [hasRefused, setHasRefused] = useState(false);
  // The command a refused value stopped: { text, live }, shown beside the run button while `live()`.
  const [blocked, setBlocked] = useState(null);
  // Finds the field a stopped command returns to. It can be drawn only by the change that sets this.
  const [returning, setReturning] = useState(null);
  useEffect(() => {
    if (!returning) return;
    const id = ownersOf(returning)[0];
    if (!activePartEdit.current) openPartEdit(id, returning);
    else activePartEdit.current.focus?.(returning);
    setReturning(null);
  }, [returning]);
  const command = useRef(false);
  const [commandPending, setCommandPending] = useState(false);
  const circuitSwitches = useRef(0);
  const circuitSession = useRef(0);
  const unsavedClipboardId = useRef(null);
  const [switchingCircuit, setSwitchingCircuit] = useState(false);
  // View controls are screen state only.
  const [zoom, setZoom] = useState(1);
  const [canvasSize, setCanvasSize] = useState([0, 0]);
  const [, setAnchorTick] = useState(0);
  const [panning, setPanning] = useState(false);
  const svgRef = useRef(null);
  const anchor = useRef(null);
  const geometry = useRef(null);
  const shown = useRef(null);
  const fitPending = useRef(false);
  const pan = useRef(null);
  const space = useRef(false);
  const stageRef = useRef(null);
  const scrollRef = useRef(null);
  const frameRef = useRef(null);
  const leftPanelRef = useRef(null);
  const [leftSlide] = useState(() => panelSlide());
  const queue = useRef(Promise.resolve());
  const waiting = useRef(0);
  // Queued work reads the newest document and undo snapshots, not a render's copy.
  const latest = useRef({ sheet: null, history: [], redoHistory: [], storage, variableDrafts, hasRefused });
  const screenRoot = useRef(null);
  const reportCircuit = useRef(null);
  const reportActivity = useRef(null);
  const lastActiveAt = useRef(0);
  const [diskProblem, setDiskProblem] = useState("");
  const drag = useRef(null);
  const drawing = useRef(null);
  const previewQueue = useRef(Promise.resolve());
  const area = useRef(null);
  const backgroundClick = useRef(false);
  const firstBackgroundClick = useRef(false);
  const libraryDrag = useRef(null);
  const pointer = useRef(null);
  // `local` stands in for a denied clipboard write. `copied` serves the menu when a read is denied.
  const circuitClipboard = useRef({ pending: null, local: null, copied: null });
  const groups = useRef({});
  const symbolClick = useRef({ down: null, first: null });
  // The circuit file of the run being polled (the editor can show another circuit by
  // then), the run already published as a result and the `fileOpen` already handled.
  const runFile = useRef(null);
  const results = useRef(null);
  results.current ??= resultPublisher(adapter);
  const handledOpen = useRef(null);
  const [finishedOpen, setFinishedOpen] = useState(null);

  // The remembered view arrives once and only rearranges a screen the user has not started
  // working in (see `viewSession`). Storage failures leave the defaults.
  useEffect(() => {
    let live = true;
    viewState.current.restore().then(stored => { if (live && stored) setPanels(stored); });
    loadKeys();
    return () => { live = false; keyRequest.current++; };
  }, []);

  function updatePanels(change) {
    setPanels(viewState.current.change(change));
  }

  function refusedCommit(commits) {
    const info = commits?.refused();
    return info && { info, live: () => commits.refused() === info };
  }

  /** The refused property field a command has to return to: { info, live }. */
  function refusedProperty() {
    const kept = valueDrafts.first();
    return kept ? { info: kept.info, live: () => valueDrafts.refused(kept) } : refusedCommit(inputCommits);
  }

  function followDrafts() {
    latest.current.hasRefused = Boolean(valueDrafts.hasInline() || refusedProperty() || refusedCommit(activePartEdit.current?.commits));
    setHasRefused(latest.current.hasRefused);
    setBlocked(current => current?.live() ? current : null);
  }

  function toggleView(id, direct = true) {
    if (id === "variables") void leavePartValues();
    const focused = document.activeElement;
    if (focused?.closest("[data-left-view]:not([data-left-view='variables'])")) focused.blur();
    if (direct && !variablesCoverCanvas && (!leftView || leftView === id)) leftSlide.request(frameRef.current, leftPanelRef.current);
    updatePanels(view => ({ leftView: toggleLeftView(view.leftView, id) }));
    setWidthPreview(null);
    setQuickInsert(null);
    clearWire();
  }

  function showGroup(id) {
    setQuery("");
    updatePanels(view => ({ collapsedGroups: view.collapsedGroups.filter(other => other !== id) }));
    requestAnimationFrame(() => groups.current[id]?.scrollIntoView({ block: "start", inline: "nearest" }));
  }

  function setSelected(next) {
    setMenuWire(null);
    selectionVersion.current += 1;
    setDiagnosticParts(null);
    setSelection(next);
  }

  function jumpToPart(id) {
    if (!latest.current.sheet.layout.symbols.some(symbol => symbol.id === id)) return;
    setSelected({ ...EMPTY_SELECTION, parts: [id] });
    revealParts([id]);
  }

  function revealParts(parts) {
    const symbols = latest.current.sheet.layout.symbols.filter(symbol => parts.includes(symbol.id));
    if (!symbols.length) return;
    if (variablesCoverCanvas) updatePanels(() => ({ leftView: null }));
    requestAnimationFrame(() => {
      const pane = scrollRef.current;
      const frame = frameRef.current;
      if (!pane?.clientWidth || !frame) return;
      const viewport = frame.getBoundingClientRect();
      const start = viewport.left + frame.clientLeft;
      const end = start + frame.clientWidth;
      const before = pane.getBoundingClientRect();
      frame.scrollLeft += revealAxis(start, end, before.left, before.left + pane.clientWidth);
      const { left } = pane.getBoundingClientRect();
      const visibleLeft = Math.max(start, left);
      const visibleRight = Math.min(end, left + pane.clientWidth);
      const at = [(visibleLeft + visibleRight) / 2 - left, pane.clientHeight / 2];
      pane.focus({ preventScroll: true });
      if (symbols.length === 1) {
        const { center, bounds, id } = symbols[0];
        // A label's origin is the pin at its edge. Center the tag itself.
        const point = latest.current.sheet.document.parts[id]?.type === "label"
          ? bounds.min.map((v, axis) => (v + bounds.max[axis]) / 2) : center;
        zoomTo(geometry.current.zoom, point, at);
        return;
      }
      const bounds = symbols.map(item => item.bounds);
      const size = [visibleRight - visibleLeft, pane.clientHeight];
      const min = [0, 1].map(axis => Math.min(...bounds.map(box => box.min[axis])));
      const max = [0, 1].map(axis => Math.max(...bounds.map(box => box.max[axis])));
      const fit = Math.min(geometry.current.zoom, ...size.map((value, axis) =>
        (value - 2 * ZOOM.margin) / Math.max(GRID, max[axis] - min[axis])));
      zoomTo(fit, min.map((value, axis) => (value + max[axis]) / 2), at);
    });
  }

  function setError(message) {
    if (!message) setDiagnosticParts(null);
    const seq = ++errorSeq.current;
    setErrorNotice(previous => errorNotice(previous, "reject", seq, message));
  }

  // Inputs run one at a time in arrival order; none is dropped while another waits.
  // The next input clears the previous error card; a new failure replaces it.
  function afterPartValues(task) {
    const session = activePartEdit.current;
    if (!session) return task();
    return session.dismiss("other").then(accepted => accepted ? task() : undefined);
  }

  // Selection, placement and variable editing can leave a refused draft behind.
  // Commands such as Save still require acceptance of every field.
  function leavePartValues() {
    const session = activePartEdit.current;
    if (!session) return;
    session.leave = true;
    return session.dismiss("other");
  }

  function perform(task, { clearError = true, switchCircuit = false } = {}) {
    if (switchCircuit && activePartEdit.current) return afterPartValues(() => perform(task, { clearError, switchCircuit }));
    waiting.current += 1;
    setBusy(true);
    if (switchCircuit) {
      circuitSwitches.current += 1;
      setSwitchingCircuit(true);
    }
    const result = queue.current.then(async () => {
      if (clearError) setError("");
      try {
        return await task();
      } catch (failure) {
        setError(failureText(failure));
        return undefined;
      } finally {
        if (switchCircuit && --circuitSwitches.current === 0) setSwitchingCircuit(false);
        if (--waiting.current === 0) setBusy(false);
        // Buttons disabled while busy drop focus; keep shortcuts on the drawing.
        requestAnimationFrame(() => {
          if (!document.activeElement || document.activeElement === document.body) scrollRef.current?.focus({ preventScroll: true });
        });
      }
    });
    queue.current = result;
    return result;
  }

  function followVariableRename(next, scope, rename, undoing = false) {
    if (!rename) return;
    const { name, newName } = rename;
    const change = undoing ? { name: newName, newName: name } : rename;
    if (scope === next.scope) next.variableRename = change;
    sweep.renameVariable(next.rootDocument, scope, change);
  }

  function commit(next, history, redoHistory = [], edit) {
    setPasteInfo(null);
    if (!edit) setRestoreVersion(version => version + 1);
    const session = activePartEdit.current;
    if (session?.id && !Object.hasOwn(next.document.parts, session.id)) closePartEdit(session);
    const { variableRename } = next;
    if (variableRename) setVariableSelection(current => current === variableRename.name ? variableRename.newName : current);
    setVariableDrafts(drafts => edit || next.variableRename
      ? pruneVariableDraftsAfterEdit(drafts, next.layout.variables, edit?.activeName, next.variableRename)
      : pruneVariableDrafts(drafts, next.layout.variables));
    setNameEdit(current => current?.revision === next.revision
      && next.document.parts[current.id]?.type === current.type
      && (current.type !== "label" || next.document.parts[current.id].parameters.text === current.value) ? current : null);
    Object.assign(latest.current, { sheet: next, history, redoHistory });
    valueDrafts.prune(next.document, inScope(next, history), next.variableRename);
    setSheet(next);
    setHistory(history);
    setRedoHistory(redoHistory);
  }

  function inScope(sheet, history) {
    return history.filter(({ scope }) => (scope || undefined) === (sheet.scope || undefined));
  }

  function updateStorage(next) {
    latest.current.storage = next;
    setStorage(next);
  }

  function reset(next, nextFile, nextDisk) {
    circuitSession.current += 1;
    firstPlacements.current.clear();
    unsavedClipboardId.current = null;
    cameras.current.clear();
    pendingCamera.current = null;
    setSubcircuitNameEdit(null);
    setClockChoice(null);
    setImportSubcircuit(null);
    setDefinitionInUse(null);
    lastActiveAt.current = Date.now();
    if (!sameFile(nextFile, latest.current.storage.file)) {
      setVariableDrafts(new Map());
      setVariableSelection(undefined);
    }
    valueDrafts.clear();
    commit(next, []);
    updateStorage({ file: nextFile, disk: nextDisk, pendingDisk: null });
    setDiskProblem("");
    setSelected(EMPTY_SELECTION);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    setQuickInsert(null);
    setNameEdit(null);
    setTransferEditId(null);
    activePartEdit.current = null;
    setPartEdit(null);
    setTyping(false);
    setTransferNotice(null);
    setMovedNotice(null);
    fitPending.current = true;
    // A finished run belongs to the previous circuit; an active one stays stoppable.
    if (!activeRun(latestRun.current)) updateRun(null);
  }

  async function showCircuit(path, opened) {
    const drawn = await adapter.call("layout", { document: opened.document });
    reset(editorSheet(opened.document, drawn), path,
      { diskRevision: opened.diskRevision, revision: opened.revision });
    rememberRecentCircuit(path);
  }

  function rememberRecentCircuit(file, from) {
    // Bookkeeping must not undo a successful circuit open or save.
    adapter.call("rememberRecentCircuit", { file, from }).catch(() => {});
  }

  const ready = Boolean(sheet);
  // 예제… in a circuit tab asks the start tab, the only one without a file, for its examples.
  const startTab = !fileOpen;
  const [examplesRequest, setExamplesRequest] = useState(0);
  useEffect(() => startTab ? watchExamplesRequests(adapter, () => setExamplesRequest(count => count + 1)) : undefined,
    [adapter, startTab]);
  useEffect(() => {
    if (!ready) return undefined;
    let live = true;
    adapter.call("parts").then(({ parts }) => {
      if (live) setCatalog(Object.fromEntries(parts.map(part => [part.type, part])));
    }, failure => { if (live) setError(failureText(failure)); });
    return () => { live = false; };
  }, [adapter, ready]);

  useEffect(() => {
    if (!ready) return;
    const types = libraryCategories(sheet.layout).flatMap(group => group.parts.map(({ id, type, inputs }) => id ? { id, type, inputs } : type));
    perform(async () => {
      const symbols = await adapter.call("librarySymbols", { types });
      setPreviews(symbols.previews);
    });
  }, [ready]);

  useEffect(() => {
    const pane = scrollRef.current;
    const stage = stageRef.current;
    if (!pane || !stage) return undefined;
    const observer = new ResizeObserver(() => {
      if (!pane.clientWidth) return;
      const { clientWidth, clientHeight, offsetWidth, offsetHeight } = pane;
      stage.style.setProperty("--litzsim-scrollbar-width", `${offsetWidth - clientWidth}px`);
      stage.style.setProperty("--litzsim-scrollbar-height", `${offsetHeight - clientHeight}px`);
      setCanvasSize([clientWidth, clientHeight]);
    });
    observer.observe(pane);
    // The stage can resize by the scrollbar thickness while the pane's content box stays the same.
    observer.observe(stage);
    // Wheel zoom must cancel scrolling, which a passive React wheel handler cannot do.
    const onWheel = event => {
      event.preventDefault();
      zoomAt(Math.exp(-event.deltaY * 0.0015), event.clientX, event.clientY);
    };
    pane.addEventListener("wheel", onWheel, { passive: false });
    const stopSlides = () => {
      leftSlide.stop();
    };
    window.addEventListener("resize", stopSlides);
    return () => {
      window.removeEventListener("resize", stopSlides);
      stopSlides();
      observer.disconnect();
      pane.removeEventListener("wheel", onWheel);
    };
  }, [ready]);

  const inspectFields = [
    hasDefinitions && (sheet?.scope || leftView === "measurements") && "subcircuits",
    sheet?.scope && partEdit?.id && "instances",
    hasDefinitions && leftView === "measurements" && "configuredRecordings",
    "stepGuidance", sheet?.scope && "resolvedSimulation",
  ].filter(Boolean).join(",");
  useEffect(() => {
    const document = sheet?.rootDocument;
    if (!document || !inspectFields) return;
    let live = true;
    adapter.call("inspect", { document, only: inspectFields }).then(data => {
      if (live) setInspection({ document, file, data });
    }, failure => { if (live) setError(failureText(failure)); });
    return () => { live = false; };
  }, [adapter, file, sheet?.rootDocument, inspectFields]);

  function cameraKey(trail) { return trail.map(({ id }) => id).join("/"); }

  function moveTo(next, current, history, redoHistory) {
    const pane = scrollRef.current;
    if (pane?.clientWidth) {
      const { left, top, width, height } = pane.getBoundingClientRect();
      const center = sceneFromClient(left + width / 2, top + height / 2);
      if (center) cameras.current.set(cameraKey(current.trail), { zoom: geometry.current.zoom, center });
    }
    pendingCamera.current = cameras.current.get(cameraKey(next.trail));
    fitPending.current = true;
    setSelected(EMPTY_SELECTION);
    setVariableDrafts(new Map());
    setVariableSelection(undefined);
    valueDrafts.clear();
    setNameEdit(null);
    setTransferEditId(null);
    setQuickInsert(null);
    setSubcircuitNameEdit(null);
    setClockChoice(null);
    setDefinitionInUse(null);
    setSuggestion(null);
    setRecordingHover(null);
    setHoverSegment(null);
    setGhost(null);
    pointer.current = null;
    clearWire();
    commit(next, history, redoHistory);
  }

  async function restoreSheet(document, current, layout, scope) {
    const trail = subcircuitTrail(document, current.trail.map(({ id }) => id));
    const inScope = trail.at(-1)?.definition;
    const drawn = layout && scope === inScope ? layout : await adapter.call("layout", { document, in: inScope });
    return editorSheet(document, drawn, trail);
  }

  function navigate(trail, targetId) {
    withCommittedInputs(async () => {
      const { sheet: current, history, redoHistory } = latest.current;
      const resolved = subcircuitTrail(current.rootDocument, trail.map(({ id }) => id));
      if (resolved.length !== trail.length) return;
      if (variablesCoverCanvas) (sweepPanel ? setSweepWide : setVariablesWide)(false);
      if (cameraKey(resolved) !== cameraKey(current.trail)) {
        const layout = await adapter.call("layout", { document: current.rootDocument, in: resolved.at(-1)?.definition });
        moveTo(editorSheet(current.rootDocument, layout, resolved), current, history, redoHistory);
      }
      requestAnimationFrame(() => {
        scrollRef.current?.focus({ preventScroll: true });
        if (targetId) jumpToPart(targetId);
      });
    });
  }

  function enterBlock(id) {
    const current = latest.current.sheet;
    const definition = ownEntry(current.document.parts, id)?.definition;
    if (definition) navigate([...current.trail, { id, definition }]);
  }

  function revealTarget(partPath) {
    const found = locatedPart(latest.current.sheet.rootDocument, partPath);
    if (found) navigate(found.trail, found.id);
  }

  function exportSubcircuit(name, blockId) {
    const scope = blockId ? sheet.scope : undefined;
    return withCommittedInputs(async () => {
      const { sheet: current, storage } = latest.current;
      const start = await pickerStart(adapter, storage.file, { name });
      const file = await adapter.pickNewCircuit({
        title: "서브회로 파일로 저장", defaultName: start.name || name, initialPath: start.directory,
      });
      if (!file) return;
      const result = await adapter.call("exportSubcircuit", { document: current.rootDocument, file, name, blockId, in: scope });
      const message = result.definitionOnly
        ? `바깥 PWM이 필요해 ${fileName(file)}에 정의만 저장했습니다.${result.omittedParameters ? " 블록에 지정한 값은 빠졌습니다." : ""}`
        : fileName(file) + " 파일로 저장했습니다.";
      setRouteNotice(null);
      setExtractNotice({ sheet: current, message });
    }, "저장");
  }

  async function prepareImport(session, name) {
    const { sheet: current, storage: { file } } = latest.current;
    const result = await adapter.call("prepareSubcircuitImport", {
      document: current.rootDocument, file, sourceFile: session.sourceFile, name, replace: session.replace,
    });
    return { ...result, revision: current.revision, file };
  }

  async function compareReplacement(session) {
    const checking = { ...session, comparison: null, problem: null };
    setImportSubcircuit(checking);
    let update;
    try {
      update = { comparison: await prepareImport(session, session.names[0]) };
    } catch (failure) {
      update = { problem: failureText(failure) };
    }
    setImportSubcircuit(active => active === checking ? { ...checking, ...update } : active);
  }

  function startImport(definition) {
    const current = latest.current.sheet;
    if (definition) {
      const source = ownEntry(current.rootDocument.subcircuits, definition)?.source;
      if (source) compareReplacement({ names: [source.definition], fileName: source.file, replace: true });
      return;
    }
    perform(async () => {
      const sourceFile = await adapter.pickCircuit((await pickerStart(adapter, latest.current.storage.file)).directory);
      if (!sourceFile) return;
      const result = await adapter.call("inspect", { file: sourceFile, only: "subcircuits" });
      const names = Object.keys(result.subcircuits);
      if (!names.length) throw Error("선택한 파일에 서브회로 정의가 없습니다.");
      setImportSubcircuit({ names, sourceFile, fileName: fileName(sourceFile), replace: false });
    });
  }

  async function pickReplacement() {
    try {
      const sourceFile = await adapter.pickCircuit((await pickerStart(adapter, latest.current.storage.file)).directory);
      if (sourceFile) compareReplacement({ names: importSubcircuit.names, replace: true, sourceFile, fileName: fileName(sourceFile) });
    } catch (failure) {
      if (failure.name !== "AbortError") return { error: failureText(failure) };
    }
  }

  function confirmImport(session, name) {
    return afterPartValues(() => perform(async () => {
      try {
        const prepared = await prepareImport(session, name);
        const previous = session.comparison;
        if (session.replace && (previous.sourceRevision !== prepared.sourceRevision
          || previous.revision !== prepared.revision || previous.file !== prepared.file)) {
          setImportSubcircuit({ ...session, comparison: prepared, changed: true });
          return;
        }
        const result = await applyNow([prepared.operation], {
          fileLevel: true, replacedDefinitions: prepared.replaced,
        });
        if (result) {
          if (!session.replace) {
            // An identical import has no undo entry. Keep the original import's
            // identity even when the latest file supplies no overrides.
            const { receipt } = result;
            const original = receipt.beforeRevision === receipt.afterRevision
              ? firstPlacements.current.get(name)?.receipt : receipt;
            if (original) {
              firstPlacements.current.set(name, { receipt: original, parameters: prepared.firstParameters });
            } else if (prepared.firstParameters) {
              setExtractNotice({ sheet: latest.current.sheet, message: "이미 있는 서브회로라 파일에 지정된 값은 쓰지 않습니다." });
            }
          }
          setImportSubcircuit(null);
          updatePanels(view => ({ collapsedGroups: view.collapsedGroups.filter(id => id !== "subcircuits") }));
        }
      } catch (failure) {
        return { error: failureText(failure) };
      }
    }));
  }

  function openSubcircuitName(operation, id) {
    const anchor = partAnchor(id);
    if (anchor) setSubcircuitNameEdit({ sheet, operation, anchor, selectionVersion: selectionVersion.current,
      definition: sheet.document.parts[id]?.definition });
  }

  function applySubcircuitName(session, name) {
    return perform(async () => {
      const current = latest.current.sheet;
      if (current !== session.sheet) return { error: "회로가 바뀌었습니다. 소자를 다시 선택하세요." };
      try {
        const result = await applyNow([{ ...session.operation, name }], { review: confirmShortedSources });
        return { applied: Boolean(result) };
      } catch (failure) {
        if (session.operation.op !== "createSubcircuit") return { error: failureText(failure) };
        const message = subcircuitFailureText(failure);
        if (failure.reason === "invalidSubcircuitName") return { error: message };
        setSubcircuitNameEdit(null);
        setError(message);
        if (selectionVersion.current !== session.selectionVersion) return;
        const ids = [failure.targetId, ...(failure.relatedIds ?? [])];
        const parts = [...new Set(ids.map(id => id?.split(".", 1)[0]))]
          .filter(id => ownEntry(current.document.parts, id));
        if (parts.length) {
          setDiagnosticParts(parts);
          revealParts(parts);
        }
      }
    });
  }

  function closePopover(setSession, focus = true) {
    setSession(null);
    if (focus) requestAnimationFrame(() => scrollRef.current?.focus({ preventScroll: true }));
  }

  /**
   * Opens the PWM choice for an edit that needs one. `send` tries the edit with one PWM per row
   * key without keeping it, and `submit` applies it, at once if `direct` and no row has a second PWM.
   * Returns false when a row has no PWM to offer.
   */
  async function chooseClocks({ rows, send, submit, direct, ...session }) {
    const before = latest.current.sheet;
    const choices = await clockTargetChoices(rows.map(({ key }) => key), send);
    if (!rows.every(({ key }) => choices.get(key)?.length)) return false;
    if (direct && [...choices.values()].every(({ length }) => length === 1)) {
      await submit(Object.fromEntries([...choices].map(([key, [only]]) => [key, only])));
      return true;
    }
    setClockChoice({
      ...session,
      rows: rows.map(row => ({ ...row, references: choices.get(row.key) })),
      apply: picked => perform(async () => {
        if (latest.current.sheet !== before) return { error: "회로가 바뀌었습니다. 닫고 다시 시도하세요." };
        try {
          return { applied: Boolean(await submit(picked)) };
        } catch (failure) {
          return { error: failureText(failure) };
        }
      }),
    });
    return true;
  }

  const tryEdit = (before, ops) => adapter.call("apply", { ...scopedRequest(before), expectedRevision: before.revision, ops });

  /** Where on the canvas a popover for grid point `at` belongs. */
  function markAt([x, y]) {
    const box = scrollRef.current.getBoundingClientRect();
    const stage = stageRef.current.getBoundingClientRect();
    const point = new DOMPoint(x * GRID, y * GRID).matrixTransform(svgRef.current.getScreenCTM());
    return [[point.x - stage.left, stage.width], [point.y - box.top, box.height]].map(([value, size]) => Math.max(0, Math.min(value, size - 1)));
  }

  /**
   * Lets a part follow a PWM through a new clock input, which every block of the definition has to
   * be given. `clockOf` makes the clock from the part's values at that time.
   */
  function startClockInput(id, key, clockOf) {
    return afterPartValues(() => perform(async () => {
      const current = latest.current;
      const [target] = queuedFieldOps([{ id }], sheet.rootDocument, history, current, sheet.scope) ?? [];
      if (!target) throw Error("회로가 바뀌었습니다. 소자를 다시 선택하세요.");
      const before = current.sheet;
      const { subcircuits } = await adapter.call("inspect", { document: before.rootDocument, only: "subcircuits" });
      const input = unusedClockInput(subcircuits[before.scope].clockInputs);
      const set = { op: "setParameter", id: target.id, key, value: { ...clockOf(before.document.parts[target.id].parameters), pwm: `@${input}` } };
      try {
        return await applyNow([set]);
      } catch (failure) {
        if (failure.reason !== "missingClockInput") throw failure;
        const withBlocks = blocks => [set, { op: "assignClockInput", input, blocks }];
        const opened = await chooseClocks({
          part: target.id,
          title: `새 시계 입력 ${input}`,
          note: "이 정의를 쓰는 블록마다 따를 PWM을 고르세요.",
          action: "적용",
          rows: failure.uses.map(path => ({ key: path, label: `${definitionUseLabel(path)} 블록` })),
          send: blocks => tryEdit(before, withBlocks(blocks)),
          submit: blocks => applyNow(withBlocks(blocks)),
        });
        if (!opened) throw Error("이 정의를 쓰는 블록이 있는 도면에 따를 수 있는 PWM이 없습니다. 그 도면에 PWM을 먼저 놓으세요.");
      }
    }));
  }

  /** A block whose definition has clock inputs cannot be placed before their PWMs are known. */
  async function placeWithClocks(add) {
    const before = latest.current.sheet;
    const { subcircuits } = await adapter.call("inspect", { document: before.rootDocument, only: "subcircuits" });
    const inputs = Object.entries(subcircuits[add.definition].clockInputs);
    const withClocks = clockInputs => [{ ...add, clockInputs }];
    const opened = await chooseClocks({
      mark: markAt(add.grid),
      title: `${add.definition} 블록이 따를 PWM`,
      action: "배치",
      direct: true,
      rows: inputs.map(([key, { consumers }]) => ({ key, label: inputs.length > 1 ? key : "따르는 PWM", detail: `쓰는 소자 ${consumers.join(", ")}` })),
      send: clockInputs => tryEdit(before, withClocks(clockInputs)),
      submit: async clockInputs => {
        const next = await placeBlock({ ...add, clockInputs });
        if (next?.created.length) setSuggestion(nearestPair(next.layout, next.created[0]));
        return next;
      },
    });
    if (!opened) throw Error(`${add.definition} 블록이 따를 PWM이 이 도면에 없습니다. PWM을 먼저 놓고 다시 배치하세요.`);
  }

  function removeDefinition(name) {
    const anchor = leftPanelRef.current?.querySelector(`[data-definition="${CSS.escape(name)}"]`);
    const session = circuitSession.current;
    return afterPartValues(() => perform(async () => {
      if (circuitSession.current !== session) return;
      setDefinitionInUse(null);
      try {
        await applyNow([{ op: "removeSubcircuit", name }], { fileLevel: true });
      } catch (failure) {
        if (failure.reason !== "inUse" || !anchor?.isConnected) throw failure;
        setDefinitionInUse({ name, anchor, uses: failure.uses.map(definitionUseLabel) });
      }
    }));
  }

  // Keep the drawing in place across zoom, panel changes, and changes to the padded sheet.
  useLayoutEffect(() => {
    const pane = scrollRef.current;
    const redraw = () => setAnchorTick(tick => tick + 1);
    leftSlide.commit(pane, leftPanelRef.current, variablesCoverCanvas, redraw);
    const current = geometry.current;
    if (!pane?.clientWidth || !current || !canvasSize[0]) return;
    // Update the sheet padding before adjusting scroll, which would otherwise clamp to the old sheet.
    if (pane.clientWidth !== canvasSize[0] || pane.clientHeight !== canvasSize[1]) {
      setCanvasSize([pane.clientWidth, pane.clientHeight]);
      return;
    }
    if (fitPending.current) {
      fitPending.current = false;
      const camera = pendingCamera.current;
      pendingCamera.current = null;
      if (camera) zoomTo(camera.zoom, camera.center, [pane.clientWidth / 2, pane.clientHeight / 2]);
      else fitAll();
      return;
    }
    const target = anchor.current;
    const last = shown.current;
    const left = pane.getBoundingClientRect().left;
    // A layout change can clamp the DOM scroll position before this effect runs.
    // Keep the last displayed scroll position, including subpixel compensation.
    const moved = last && (last.left !== left || last.x !== current.view.x);
    let scrollLeft = moved || last?.scrollLeft === pane.scrollLeft ? last.scrollLeft + last.fraction : pane.scrollLeft;
    if (target) {
      anchor.current = null;
      scrollLeft = (target.scene[0] - current.view.x) * current.zoom - target.at[0];
      pane.scrollTop = (target.scene[1] - current.view.y) * current.zoom - target.at[1];
    } else if (last) {
      scrollLeft += left - last.left;
      if (last.zoom === current.zoom) {
        scrollLeft += (last.x - current.view.x) * current.zoom;
        pane.scrollTop += (last.y - current.view.y) * current.zoom;
      }
    }
    pane.scrollLeft = scrollLeft;
    const remainder = scrollLeft - pane.scrollLeft;
    shown.current = {
      x: current.view.x, y: current.view.y, zoom: current.zoom, left,
      scrollLeft: pane.scrollLeft, fraction: Math.abs(remainder) <= 0.5 ? remainder : 0,
    };
    revealAcMarkers(pane);
  });

  function zoomTo(next, scene, at) {
    anchor.current = { scene, at };
    setZoom(Math.min(ZOOM.max, Math.max(ZOOM.min, next)));
    setAnchorTick(tick => tick + 1);
  }

  /** Zoom by a factor, keeping the scene point under the client position fixed. */
  function zoomAt(factor, clientX, clientY) {
    const pane = scrollRef.current;
    const { view, zoom: current } = geometry.current;
    const box = pane.getBoundingClientRect();
    const at = [clientX - box.left, clientY - box.top];
    const scene = [view.x + (pane.scrollLeft + at[0]) / current, view.y + (pane.scrollTop + at[1]) / current];
    zoomTo(current * factor, scene, at);
  }

  function zoomCenter(factor) {
    const box = scrollRef.current.getBoundingClientRect();
    zoomAt(factor, box.left + box.width / 2, box.top + box.height / 2);
  }

  /** Show the whole drawing centered, no larger than a comfortable reading size. */
  function fitAll() {
    const pane = scrollRef.current;
    const bounds = contentBounds(latest.current.sheet.layout);
    const size = [pane.clientWidth, pane.clientHeight];
    if (!bounds) {
      zoomTo(1, [-2 * GRID, -2 * GRID], [0, 0]);
      return;
    }
    const extent = [0, 1].map(axis => Math.max(GRID, bounds.max[axis] - bounds.min[axis]));
    const fit = Math.min(...[0, 1].map(axis => (size[axis] - 2 * ZOOM.margin) / extent[axis]), ZOOM.fitMax);
    const center = [0, 1].map(axis => (bounds.min[axis] + bounds.max[axis]) / 2);
    zoomTo(fit, center, size.map(value => value / 2));
  }

  function startPan(event) {
    const pane = scrollRef.current;
    pan.current = { x: event.clientX, y: event.clientY, left: pane.scrollLeft, top: pane.scrollTop };
    svgRef.current.setPointerCapture(event.pointerId);
    setPanning(true);
  }

  function keepSelection(next, createdId, renamed) {
    if (renamed) setVariableSelection(current => {
      if (!current?.includes("/")) return current;
      const [id, key] = current.split("/");
      const [name] = renamedIds([id], renamed);
      return name + "/" + key;
    });
    setSelected(current => createdId ? { ...EMPTY_SELECTION, parts: [createdId] } : {
      parts: renamedIds(current.parts, renamed).filter(id => next.document.parts[id]),
      wires: current.wires.map(wire => next.layout.segments[selectedSegmentIndex(next.layout, wire)]).filter(Boolean),
    });
  }

  // `review` sees the core result before it replaces the working sheet; false discards it.
  function edit(ops, options) {
    return afterPartValues(() => perform(() => applyNow(ops, options)));
  }

  function applyNow(ops, { kind = ops[0].op, ...options } = {}) {
    return applyEdit("apply", { ops }, { kind, ...options });
  }

  function applyField(ops, options, typed = { sheet, history }) {
    const current = latest.current;
    const resolved = queuedFieldOps(ops, typed.sheet.rootDocument, typed.history, current, typed.sheet.scope);
    if (!resolved) {
      throw Object.assign(new Error("회로가 바뀌었습니다. 초안을 확인하고 다시 적용하세요."), { reason: "revisionConflict" });
    }
    return applyNow(resolved, options);
  }

  async function applyEdit(operation, input, { kind, review, partSession, onApplied, fileLevel, editScope, trialResult, hasDraft, replacedDefinitions }) {
    // Esc restores the opening snapshot. Keep other edits out until the popover closes.
    if (activePartEdit.current !== (partSession ?? null) || partSession?.restoring) {
      throw Error("소자 값 편집을 먼저 마치세요.");
    }
    const { sheet: before, history: undoable } = latest.current;
    const scope = fileLevel ? undefined : editScope ?? before.scope;
    countEdit(1);
    try {
      const response = await requestEdit(before, scope, input, trialResult, payload => adapter.call(operation, payload));
      if (review && !(await review(response))) return undefined;
      const next = await restoreSheet(response.document, before, response.layout, scope);
      if (hasDraft?.()) return;
      const variableRename = kind === "renameVariable" ? input.ops[0] : undefined;
      // Keep the core's comparison on the undoable edit, including changed child definitions.
      const receipt = replacedDefinitions?.length ? { ...response.receipt, replacedDefinitions } : response.receipt;
      return acceptEdit(before, next, receipt, undoable, { kind, scope, onApplied, variableRename });
    } finally {
      countEdit(-1);
    }
  }

  function acceptEdit(before, next, receipt, undoable, { kind, scope, onApplied, variableRename }) {
    const result = { ...next, receipt, created: receipt.created, notices: receipt.notices ?? [] };
    if (receipt.beforeRevision === receipt.afterRevision) return result;
    const activeName = screenRoot.current?.querySelector("[data-variable-name]:focus")?.dataset.variableName;
    const session = activePartEdit.current;
    if (session?.id) [session.id] = renamedIds([session.id], receipt.renamed);
    onApplied?.(next.document);
    followVariableRename(next, scope, variableRename);
    commit(next, [...undoable, { previous: before.rootDocument, next: next.rootDocument, scope, receipt, variableRename }], [], { activeName });
    if (!Object.keys(before.document.parts).length && Object.keys(next.document.parts).length) fitPending.current = true;
    setHoverSegment(null);
    if (kind === "paste") {
      const message = pasteNotice(result.notices);
      if (message) {
        const conflict = result.notices.some(n => n.copiedValue || n.kind === "pasteRouteFailed" || (n.kind === "pasteDefinition" && n.copiedName !== n.targetId));
        setPasteInfo({ id: "paste-" + receipt.afterRevision, severity: conflict ? "warning" : "info", message });
      }
      setSelected({ ...EMPTY_SELECTION, parts: receipt.created });
      clearWire();
      setSuggestion(null);
    } else {
      keepSelection(next, receipt.created[0], receipt.renamed);
    }
    if (receipt.routeChanges?.length) {
      const notice = yieldNotice(receipt);
      if (notice) setRouteNotice({ ...notice, sheet: next, selection: selectionVersion.current });
    }
    return result;
  }

  /** Resolves to the name field's reason when the core refuses the name, else null. */
  function rename(id, text, before = [], partSession) {
    const ops = [...before, ...renameOps(id, text)];
    if (!ops.length) return Promise.resolve(null);
    return perform(async () => {
      try {
        await applyField(ops, { partSession });
        return null;
      } catch (failure) {
        return renameProblem(failure);
      }
    });
  }

  function editValue(id, operations, onApplied, partSession) {
    return perform(async () => {
      try {
        const current = latest.current;
        const [target] = queuedFieldOps([{ id }], sheet.rootDocument, history, current, sheet.scope) ?? [];
        if (!target) throw Error("회로가 바뀌었습니다. 초안을 확인하고 다시 적용하세요.");
        const { document } = current.sheet;
        const part = target.id === undefined ? undefined : document.parts[target.id];
        const ops = operations(part ? part.parameters : document.simulation, target.id, part);
        if (!ops.length) return {};
        if (!clockTargetsKept(ops, document.parts, current.history.slice(history.length))) {
          throw Error("그 사이 회로가 바뀌었습니다. PWM을 다시 고르세요.");
        }
        const next = await applyNow(ops, { partSession, onApplied, fileLevel: id === undefined });
        return { notices: next.notices.map(notice => notice.message) };
      } catch (problem) {
        return { problem };
      }
    });
  }

  function editDraft(ops, typed) {
    return perform(async () => {
      try {
        const next = await applyField(ops, undefined, typed);
        return { notices: next.notices.map(notice => notice.message), variables: next.layout.variables };
      } catch (problem) {
        return { problem };
      }
    });
  }

  // Buttons and variable edits report errors separately from the field registry.
  // Use the queued promise as a unique key so even consecutive clicks are awaited.
  function trackAction(commits, outcome) {
    commits.run(outcome, () => outcome.then(() => true));
  }

  // The outcome stays with the draft, so a toolbar command only waits for it here.
  const variableEdits = variableSubmissions({
    store: { get: () => latest.current.variableDrafts, update: setVariableDrafts },
    snapshot: () => ({ sheet: latest.current.sheet, history: latest.current.history }),
    apply: editDraft,
    track: outcome => trackAction(inputCommits, outcome),
  });

  function editExtraction(session, field, name) {
    return perform(async () => {
      try {
        const message = await applyVariableExtraction(session.sheet, latest.current.sheet, session.ids, field, name, applyNow);
        setExtractNotice({ sheet: latest.current.sheet, message });
        return null;
      } catch (problem) {
        return problem;
      }
    });
  }

  function closeExtraction(session, restoreFocus = () => document.activeElement === document.body) {
    setExtractEdit(current => current === session ? null : current);
    requestAnimationFrame(() => {
      if (restoreFocus()) scrollRef.current?.focus({ preventScroll: true });
    });
  }

  async function editTransferDraft(ops) {
    const result = await editDraft(ops);
    if (result?.notices?.length) {
      setTransferNotice({
        id: `transfer-${latest.current.sheet.revision}`,
        severity: "info",
        message: result.notices.join(" "),
      });
    }
    return result;
  }

  function editLabelText(id, value, expectedRevision, all = false) {
    return perform(async () => {
      if (expectedRevision && latest.current.sheet.revision !== expectedRevision) {
        return "회로가 바뀌었습니다. 라벨 이름을 다시 확인하세요.";
      }
      try {
        const op = all ? { op: "renameLabelGroup", id, text: value }
          : { op: "setParameter", id, key: "text", value };
        const next = await applyField([op], {
          review: confirmShortedSources,
        });
        return next ? null : "라벨 변경을 취소했습니다.";
      } catch (failure) {
        return failure.message;
      }
    });
  }

  async function restoreEdit(operation) {
    if (activePartEdit.current) {
      await leavePartValues();
      if (activePartEdit.current) return;
    }
    // A queued undo can remove an earlier edit if the one ahead of it fails.
    const undoing = operation === "undo";
    if (undoing) setPendingUndos(count => count + 1);
    perform(async () => {
      // A refused draft is the latest change. Undo takes it back before any accepted edit.
      const refused = undoing && valueDrafts.last();
      if (refused) {
        returnToField(refused.info);
        valueDrafts.discard(refused);
        return;
      }
      const { sheet: current, history: undoable, redoHistory: redoable } = latest.current;
      const last = (undoing ? undoable : redoable).at(-1);
      if (!last) return;
      // A restored snapshot can shorten the open path. Ask for the sheet that will be visible.
      const trail = subcircuitTrail(undoing ? last.previous : last.next, current.trail.map(({ id }) => id));
      const response = await adapter.call(operation, {
        in: trail.at(-1)?.definition,
        document: current.rootDocument, expectedAfter: last.receipt.afterRevision,
        expectedBefore: last.receipt.beforeRevision,
        ...(undoing ? { previous: last.previous } : { next: last.next }),
      });
      const next = editorSheet(response.document, response.layout, trail);
      const nextHistory = undoing ? undoable.slice(0, -1) : [...undoable, last];
      const nextRedo = undoing ? [...redoable, last] : redoable.slice(0, -1);
      followVariableRename(next, last.scope, last.variableRename, undoing);
      if (cameraKey(next.trail) !== cameraKey(current.trail)) moveTo(next, current, nextHistory, nextRedo);
      else commit(next, nextHistory, nextRedo);
      setSuggestion(null);
      clearWire();
      setHoverSegment(null);
      if (current.scope === next.scope && current.scope === last.scope) keepSelection(next, undefined, undoing ? undoRenamed(last.receipt) : last.receipt.renamed);
    }).finally(() => {
      if (undoing) setPendingUndos(count => count - 1);
    });
  }

  const hasParts = Boolean(sheet && Object.keys(sheet.rootDocument.parts).length);
  const dirty = Boolean(sheet && hasUnsavedWork(sheet.revision, storage, { waiting: editWaiting || typing, variableDrafts, hasRefused }));
  useLayoutEffect(() => { adapter.setUnsaved?.(dirty, dirty ? { save } : undefined); }, [adapter.setUnsaved, dirty, save]);
  const running = activeRun(run);
  const sweep = useSweep(adapter, file, setError);
  const ac = useAcEditor(adapter, file, sheet, startAcSweep, () => { if (leftView !== "ac") toggleView("ac"); });
  // Reframe once for a new target or available area. Wheel and pan events
  // deliberately do not participate, nor do progress updates for the same pair.
  const marker = ac.markers && { ...ac.markers, width: canvasSize[0] || undefined };
  const markerKey = marker && JSON.stringify([file, sheet.revision, sheet.scope, marker.trail.map(t => t.id),
    marker.sweepId, marker.selection.site, marker.selection.selected, marker.popup, marker.menu]);
  const followed = useRef({});
  function revealAcMarkers(pane) {
    const { clientWidth: width, clientHeight: height } = pane;
    const locate = marker?.locate;
    const last = followed.current;
    if (last.key === markerKey && last.locate === locate && last.width === width && last.height === height) return;
    followed.current = { key: markerKey, locate, width, height };
    if (!markerKey || pan.current || preview || !width || !height) return;
    const { view, zoom } = geometry.current;
    const { left, top } = pane.getBoundingClientRect();
    const covers = Array.from(document.querySelectorAll('[role="menu"], [role="dialog"], [role="toolbar"][aria-label="확대"]'))
      .filter(e => e.getClientRects().length).map(e => {
        const r = e.getBoundingClientRect();
        return { min: [r.left-left, r.top-top], max: [r.right-left, r.bottom-top] };
      });
    const next = markerCamera(z => acDrawing(sheet.layout, marker, z), zoom,
      [view.x + pane.scrollLeft / zoom, view.y + pane.scrollTop / zoom],
      [width, height], covers, locate?.key, ZOOM.min);
    if (next) zoomTo(next.zoom, next.scene, next.at);
  }
  useEffect(() => {
    if (!menuWire && !ac.menu) return;
    // ContextMenu has no dismissal callback. Clear the scope at the next input.
    const clear = () => { setMenuWire(null); ac.clearMenu(); };
    const escape = event => { if (event.key === "Escape") clear(); };
    window.addEventListener("pointerdown", clear, true);
    window.addEventListener("keydown", escape, true);
    return () => {
      window.removeEventListener("pointerdown", clear, true);
      window.removeEventListener("keydown", escape, true);
    };
  }, [menuWire, ac.menu]);
  const mapMenu = useMapMenu(adapter, file, sheet, withCommittedInputs, () => latest.current.sheet, () => ac.open("map"));
  const [tuning, setTuning] = useState(null);
  const tuningCommand = useRef();
  tuningCommand.current = message => runTuningCommand(message, {
    latest, screenRoot, withCommittedInputs, refreshDisk, adapter, file, applyNow,
  });
  const measureCommand = useRef();
  measureCommand.current = startAcSweep;
  // Popovers are outside the screen root. Variable drafts survive closing the table.
  latest.current.tuningDraftPending = !!(variableDrafts.size || floatingEdit.current || subcircuitNameEdit || hasRefused);

  useEffect(() => {
    if (!file) return;
    let timer;
    const markers = new Map();
    function refreshMarker() {
      clearTimeout(timer);
      for (const [key, item] of markers) if (item.until <= Date.now()) markers.delete(key);
      setTuning([...markers.values()].at(-1)?.message ?? null);
      if (markers.size) timer = setTimeout(refreshMarker, Math.min(...[...markers.values()].map(m => m.until)) - Date.now());
    }
    const unsubscribe = adapter.channel?.subscribe(message => {
      const current = latest.current;
      if (!message || !sameFile(message.file, file) || !sameFile(file, current.storage.file) || !current.sheet) return;
      const reply = (error, value = null) => postSignal(adapter.channel, { type: "tuningReply", file, id: message.id, error, value });
      if (message.type === "tuningMarker") {
        if (message.blockId) markers.set(message.source, { message, until: Date.now() + 3500 });
        else markers.delete(message.source);
        refreshMarker();
      } else if (message.type === "tuningSource" && current.sheet.revision === message.revision) {
        adapter.call("shareTuningSource", { file, revision: message.revision, document: current.sheet.rootDocument })
          .then(() => reply(null), error => reply(failureText(error)));
      } else if (message.type === "applyTuning") {
        tuningCommand.current(message).then(reply);
      } else if (message.type === "blockGains") {
        reply(null, blockGains(current.sheet.rootDocument, message.blockId));
      } else if (message.type === "measureResponse") {
        measureCommand.current(message.settings, message).then(reply);
      }
    });
    return () => { clearTimeout(timer); unsubscribe?.(); setTuning(null); };
  }, [file, adapter.channel]);
  const shownRun = ac.progress ?? sweep.progress ?? run;
  const analyzing = useRef(false);
  analyzing.current = Boolean(ac.active || sweep.active);
  // An edit or a newer run makes the marks and the line about this run's limits go away together.
  const limitedRun = shownRun === run && matchesCircuit(run, sheet?.revision, sheet?.layout.simulationRevision) ? run : null;
  const [limitsOpen, setLimitsOpen] = useLimitList(limitedRun);
  const display = useRunDisplay(shownRun, running && stoppingRun === run.timing.revealAt);

  useEffect(() => {
    if (!ready) return undefined;
    const root = screenRoot.current;
    const id = Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
    let inFlight = false;
    let pending = false;
    let activityTimer;
    let closed = false;

    function publish() {
      pending = true;
      if (inFlight) return;
      pending = false;
      inFlight = true;
      const { sheet, storage, variableDrafts, hasRefused } = latest.current;
      const path = closed ? null : storage.file;
      const report = {
        id, file: path,
        lastActiveAt: lastActiveAt.current,
        dirty: path !== null && hasUnsavedWork(sheet.revision, storage, { waiting: editsOnTheirWay.current > 0, variableDrafts, hasRefused }),
      };
      // The next state change or heartbeat restores the entry after a Host reload.
      adapter.call("reportOpenCircuit", report).catch(() => {}).finally(() => {
        inFlight = false;
        if (pending) publish();
      });
    }

    function recordActivity() {
      lastActiveAt.current = Date.now();
      activityTimer ??= setTimeout(() => {
        activityTimer = undefined;
        publish();
      }, 250);
    }
    function onFocus(event) {
      if (event.target === window && !root.contains(document.activeElement)) return;
      recordActivity();
      publish();
    }
    // Any press in the editor is the user starting to work: a later view restore is dropped.
    const touchView = () => viewState.current.touch();
    const touches = ["pointerdown", "keydown", "wheel", "paste"];
    touches.forEach(type => root.addEventListener(type, touchView, { capture: true, passive: true }));
    root.addEventListener("pointerdown", recordActivity, true);
    root.addEventListener("keydown", recordActivity, true);
    root.addEventListener("focusin", onFocus);
    window.addEventListener("focus", onFocus);
    reportCircuit.current = publish;
    reportActivity.current = recordActivity;
    const heartbeat = setInterval(publish, OPEN_HEARTBEAT_MS);
    return () => {
      closed = true;
      // If the Host cancels this call on unmount, the Node entry expires.
      publish();
      reportCircuit.current = null;
      reportActivity.current = null;
      clearTimeout(activityTimer);
      clearInterval(heartbeat);
      touches.forEach(type => root.removeEventListener(type, touchView, { capture: true }));
      root.removeEventListener("pointerdown", recordActivity, true);
      root.removeEventListener("keydown", recordActivity, true);
      root.removeEventListener("focusin", onFocus);
      window.removeEventListener("focus", onFocus);
    };
  }, [adapter, ready]);

  useEffect(() => { reportCircuit.current?.(); }, [file, dirty, adapter]);

  async function refreshDisk({ reload = false, background = false, hasDraft } = {}) {
    const { sheet: current, storage } = latest.current;
    const { file, disk, pendingDisk } = storage;
    const opened = await adapter.call("inspect", reload ? { file } : { file, expectedDiskRevision: disk.diskRevision });
    setDiskProblem("");
    const change = reload ? "reload" : diskChange(current.revision, storage, opened);
    if (change === "unchanged") {
      if (pendingDisk) updateStorage({ ...storage, pendingDisk: null });
      return true;
    }
    const nextDisk = { diskRevision: opened.diskRevision, revision: opened.revision };
    if (change === "conflict") {
      if (pendingDisk?.diskRevision !== nextDisk.diskRevision) updateStorage({ ...storage, pendingDisk: nextDisk });
      return false;
    }
    const next = opened.revision === current.revision ? current : await restoreSheet(opened.document, current);
    if (hasDraft?.()) return false;
    if (background && (waiting.current || drag.current || area.current || libraryDrag.current || drawing.current?.mode === "drag"
        || floatingEdit.current || screenRoot.current?.querySelector("[data-circuit-draft]:focus"))) return false;
    firstPlacements.current.clear();
    if (cameraKey(next.trail) !== cameraKey(current.trail)) moveTo(next, current, [], []);
    else commit(next, []);
    updateStorage({ file, disk: nextDisk, pendingDisk: null });
    keepSelection(next);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    setQuickInsert(null);
    setNameEdit(null);
    setTransferEditId(null);
    activePartEdit.current = null;
    setPartEdit(null);
    setTyping(false);
    setTransferNotice(null);
    return true;
  }

  useEffect(() => {
    if (!file) return undefined;
    let live = true;
    let checking = false;
    function checkDisk() {
      if (checking || waiting.current || drag.current || area.current || libraryDrag.current) return;
      checking = true;
      queue.current = queue.current.then(async () => {
        if (!live || latest.current.storage.file !== file) return;
        try {
          await refreshDisk({ background: true });
        } catch {
          if (live) setDiskProblem("디스크에서 회로를 읽지 못했습니다.");
        }
      }).finally(() => { checking = false; });
    }
    function onVisible() {
      if (!document.hidden) checkDisk();
    }
    const root = screenRoot.current;
    const stopWatching = watchLatestRun(root, adapter, file, followOutsideRuns({
      file, latestRun, runFile, updateRun, setStart, readResult: () => circuitResult(adapter.call)(file),
      isBusy: () => command.current || circuitSwitches.current > 0 || analyzing.current || !!sweep.job.current
        || latest.current.storage.file !== file,
    }));
    function onFocusIn(event) {
      if (!root.contains(event.relatedTarget)) checkDisk();
    }
    const interval = setInterval(checkDisk, DISK_POLL_MS);
    root.addEventListener("focusin", onFocusIn);
    window.addEventListener("focus", checkDisk);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      live = false;
      stopWatching();
      clearInterval(interval);
      root.removeEventListener("focusin", onFocusIn);
      window.removeEventListener("focus", checkDisk);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [file, adapter]);

  async function discardChanges(title) {
    const { sheet, storage, variableDrafts, hasRefused } = latest.current;
    // This runs in the edit queue, so every earlier edit is already in the revision or back in a draft.
    return !sheet || !hasUnsavedWork(sheet.revision, storage, { variableDrafts, hasRefused })
      || adapter.confirm({ title, message: "저장하지 않은 변경을 버립니다.", confirmLabel: "변경 버리기" });
  }

  function createCircuit(example = null) {
    perform(async () => {
      const title = example ? "예제 회로 만들기" : "새 회로";
      const retry = retryCreation.current?.example === example ? retryCreation.current : null;
      const name = retry?.name ?? example?.replace(/\.litzsim$/i, "") ?? "circuit";
      const start = await pickerStart(adapter, latest.current.storage.file, { name, ...retry && { directory: retry.folder } });
      const path = await adapter.pickNewCircuit({ title, defaultName: start.name || name, initialPath: start.directory });
      if (!path) return;
      retryCreation.current = null;
      try {
        await adapter.call(example ? "createExample" : "create", { file: path, example });
      } catch (failure) {
        if (failure.code === "fileExists") {
          const name = path.split(/[\\/]/).at(-1);
          retryCreation.current = { example, folder: path.slice(0, -name.length), name: name.replace(/\.litzsim$/i, "") };
        }
        throw failure;
      }
      openCircuitTab(path);
    }, { switchCircuit: true });
  }

  // The start tab shows the example cards; this tab keeps its unsaved work.
  function showExamples() {
    openExamples(adapter).then(opened => {
      if (!opened) setError("시작 화면을 열 수 없습니다. 작업 막대에서 LitzSim을 열어 예제를 고르세요.");
    });
  }

  const { openCircuit, openCircuitTab } = fileCommands({ adapter, perform, setError,
    currentFile: () => latest.current.storage.file });

  // A field blur can queue an edit before the click. Keep the command clickable
  // during that edit, then wait for its outcome before adding the command to the queue.
  // A refused value stops the command, named by `action`, even after its field has gone.
  async function withCommittedInputs(task, action = "진행") {
    if (command.current || circuitSwitches.current) return;
    const session = circuitSession.current;
    command.current = true;
    setCommandPending(true);
    try {
      // Drafts can be left behind by a view change. Submit them as they read at the click.
      const editing = activePartEdit.current;
      if (editing && !await editing.dismiss("other")) {
        const refused = refusedProperty() ?? refusedCommit(editing.commits);
        if (refused) noteStop(action, refused);
        return;
      }
      const inline = valueDrafts.submitInline();
      const submitted = variableEdits.submitAll();
      await inline;
      const accepted = await inputCommits.accepted();
      const refusedVariable = await submitted;
      if (refusedVariable) {
        const { name, problem, explained } = refusedVariable;
        if (!explained) setError(failureText(problem));
        if (name === null) return;
        const refused = variableEdits.refusal(name);
        returnToVariable(name, refused.field);
        noteStop(action, refused);
        return;
      }
      const refused = refusedProperty();
      if (refused) {
        returnToField(refused.info);
        noteStop(action, refused);
        return;
      }
      if (!accepted || valueDrafts.hasInline()) return;
      const partSession = activePartEdit.current;
      const result = await afterPartValues(() => perform(() => {
        if (session === circuitSession.current && !circuitSwitches.current) return task();
      }));
      // The value popover keeps its own refused field open.
      const kept = activePartEdit.current === partSession && refusedCommit(partSession?.commits);
      if (kept) noteStop(action, kept);
      return result;
    } catch (failure) {
      setError(failureText(failure));
    } finally {
      command.current = false;
      setCommandPending(false);
    }
  }

  function ownersOf(info) {
    const { sheet, history } = latest.current;
    return ownedParts(info.owners, sheet.document, inScope(sheet, history))?.flatMap(({ id }) => id ?? []) ?? [];
  }

  function noteStop(action, { info, live }) {
    setBlocked({ action, text: refusedText(action, ownersOf(info), info), live });
  }

  function returnToVariable(name, field) {
    // The new variable has its own fields, so the selected one stays.
    if (name !== undefined) setVariableSelection(name);
    updatePanels(() => ({ leftView: "variables" }));
    setVariableReturn({ name, field });
  }

  function returnToField(info) {
    if (info.inline) {
      const [id] = ownersOf(info);
      if (id) return returnToVariable(id + "/" + info.name, "value");
    }
    setSelected({ ...EMPTY_SELECTION, parts: ownersOf(info) });
    setSweepWide(false);
    setVariablesWide(false);
    setReturning(info);
  }

  function save() {
    return saveCircuit({ withCommittedInputs, refreshDisk, latest, adapter, updateStorage, waiting, rememberRecentCircuit });
  }

  function updateRun(next, file = runFile.current) {
    runFile.current = file;
    latestRun.current = next;
    setRun(next);
  }

  /**
   * Measures the drawn circuit at once and shows the response tab. `request` is what the tab sent
   * when it asked. Its problem goes back there, and here it becomes a notification.
   */
  async function startAcSweep(settings, request, conditions) {
    const plan = request ? { settings, snapshot: request.snapshot } : ac.read(settings.target, conditions);
    let problem = "회로 탭에서 편집 상태와 입력 중인 값을 확인하세요.";
    const started = await withCommittedInputs(async () => {
      // The tab may have stopped a sweep this screen has not heard the end of. The Host refuses a second one.
      if (activeRun(latestRun.current) || sweep.job.current || ac.active && !request) {
        problem = "이 회로에서 실행 중인 작업을 먼저 마치거나 중지하세요.";
        if (request) return;
        throw Error(problem);
      }
      if (!(await refreshDisk())) return;
      const { sheet: current, storage } = latest.current;
      if (!sameFile(file, storage.file)) return;
      try {
        await adapter.call("acSweepStart", { document: current.rootDocument, expectedRevision: current.revision, file, ...plan });
        ac.remember(plan.settings.target, plan.snapshot);
      } catch (failure) {
        problem = acMessage(failure);
        if (request || conditions) return;
        throw Error(problem);
      }
      updateRun(null);
      ac.refresh();
      return true;
    }, "실행");
    if (started && !request) ac.open("bode");
    return started ? null : problem;
  }

  function startSweep(plan) {
    withCommittedInputs(async () => {
      if (activeRun(latestRun.current) || sweep.job.current || ac.active || !(await refreshDisk())) return;
      const { sheet: current, storage } = latest.current;
      if (!sameFile(file, storage.file)) return;
      if (await sweep.start(current, storage.file, plan)) updateRun(null);
    }, "실행");
  }

  function applySweep(result, value) {
    withCommittedInputs(async () => {
      if (!(await refreshDisk())) return;
      const { sheet: current, storage } = latest.current;
      if (current.revision !== result.revision || !sameFile(result.file, storage.file)) {
        throw Error("원본 회로가 바뀌었습니다. 다시 실행하세요.");
      }
      const { in: scope, ...op } = result.target.op;
      await applyEdit("apply", { ops: [{ ...op, value }] },
        { kind: op.op, fileLevel: !scope, editScope: scope });
      sweep.applied(result, latest.current.sheet.rootDocument, value);
    });
  }

  const { startRun, acceptRunStatus, showWaveform } = runCommands({
    adapter, withCommittedInputs, refreshDisk, latest, lockedUntil, setStart, updateRun,
    setError, latestRun, runFile, waveformRequestedFor,
  });

  async function stopRun({ runId, timing: { revealAt } }) {
    stopRequest.current = revealAt;
    setStoppingRun(revealAt);
    try {
      acceptRunStatus(await adapter.call("stop", { file: runFile.current, runId }), revealAt);
    } catch (failure) {
      if (latestRun.current?.timing.revealAt === revealAt && activeRun(latestRun.current)) setError(failureText(failure));
    } finally {
      if (stopRequest.current === revealAt) {
        stopRequest.current = null;
        setStoppingRun(null);
      }
    }
  }

  // What the run button does: pressed as last painted, clicked as the refs say now.
  const press = useRef(null);
  press.current ??= runPress();
  const runTarget = (run, sweeping) => ac.active ? "ac" : sweeping ? "sweep" : activeRun(run) ? run.runId : "start";
  const beginPress = event => press.current.begin(event, runTarget(run, sweep.active));

  function activateRun(event) {
    if (!press.current.accepts(runTarget(latestRun.current, sweep.job.current || sweep.active))) return;
    if (ac.active) {
      if (display.visible && !display.stopping && event.detail <= 1) ac.stop();
      return;
    }
    if (sweep.job.current || sweep.active) {
      if (display.visible && !display.stopping && event.detail <= 1) sweep.stop();
      return;
    }
    const current = latestRun.current;
    const action = runAction({
      run: current, now: Date.now(), lockedUntil: lockedUntil.current,
      pending: command.current || stopRequest.current === current?.timing.revealAt,
      switching: circuitSwitches.current > 0, repeat: event.detail > 1,
    });
    if (action === "stop") stopRun(current);
    if (action === "start") startRun();
  }

  // Pressing the button applied the value on blur. Return there so the next value can be typed.
  const valueField = useRef(null);
  function runFromValue(event) {
    const field = event.detail ? valueField.current : null;
    activateRun(event);
    if (!field?.isConnected) return;
    field.focus({ preventScroll: true });
    field.select();
  }

  useEffect(() => {
    if (!running) return undefined;
    let live = true;
    let inFlight = false;
    let timer;
    const request = { file: runFile.current, runId: run.runId };
    const earlyDelays = [50, 40, 40, 70];
    const current = () => live && latestRun.current?.timing.revealAt === run.timing.revealAt && activeRun(latestRun.current);
    async function poll() {
      if (inFlight || !current()) return;
      inFlight = true;
      try {
        const status = await adapter.call("status", request, current);
        if (live) acceptRunStatus(status, run.timing.revealAt, { fromPoll: true });
      } catch (failure) {
        if (!current()) return;
        updateRun(null);
        setError("실행 상태 확인 불가 · " + failureText(failure));
      } finally {
        inFlight = false;
        if (current()) timer = setTimeout(poll, earlyDelays.shift() ?? RUN_POLL_MS);
      }
    }
    function onVisible() {
      if (document.hidden) return;
      clearTimeout(timer);
      void poll();
    }
    timer = setTimeout(poll, earlyDelays.shift());
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      live = false;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [run?.timing.revealAt, running]);

  // Coalesce pointer samples while the resident core is busy. Never display a
  // response for a different revision, scope, segment, attachment or bend.
  const aiming = sheet && wiring?.target && !wiring.target.ambiguous;
  const aimed = aiming && connectOp(wiring.source, wiring.target, sheet.layout, wiring.viaGrid);
  const trial = aimed ? [aimed] : preview?.ops;
  const trialKey = trial && sheet && JSON.stringify([sheet.revision, sheet.scope, trial]);
  const pendingTrials = useMemo(() => new Map(), [sheet]);
  const trialResult = useMemo(() => {
    if (!trialKey) return null;
    return previewRequest(sheet, trialKey, pendingTrials, () =>
      adapter.call("apply", { ...scopedRequest(sheet), expectedRevision: sheet.revision, ops: trial }));
  }, [trialKey, sheet, pendingTrials]);
  useEffect(() => {
    if (!trialResult) return;
    let live = true;
    const { apply } = trialResult;
    previewQueue.current = previewQueue.current.then(async () => {
      if (!live) return;
      let result;
      try {
        if (aimed) result = await checkConnection(apply, aimed);
        else {
          const response = await apply();
          result = { ok: true, layout: response.layout, response };
        }
      } catch (failure) {
        result = { ok: false, sceneArea: failure.sceneArea, message: failureText(failure),
          reason: failure.reason, targetId: failure.targetId };
      }
      if (live) setWireCheck({ key: trialKey, sheet, ...result });
    });
    return () => { live = false; };
  }, [trialResult]);
  const check = trialKey && wireCheck?.sheet === sheet && wireCheck.key === trialKey ? wireCheck : null;
  const aimedCheck = aiming && !aimed ? { ok: false, message: attachmentNotice } : aimed ? check : null;

  // Every polled state of the run goes to the waveform screen; a completed run is also
  // remembered once as the last result for a waveform screen opened later.
  useEffect(() => {
    results.current.report(runFile.current, run);
  }, [run]);

  // The waveform screen marks a result as older than the circuit by the working revision.
  const revision = sheet?.revision;
  const simulationRevision = sheet?.layout.simulationRevision;
  useEffect(() => {
    postSignal(adapter.channel, circuitSignal(file, revision, simulationRevision));
  }, [file, revision, simulationRevision]);

  // A waveform screen that opens later asks for the state it missed.
  useEffect(() => {
    if (typeof adapter.channel?.subscribe !== "function") return undefined;
    let unsubscribe;
    try {
      unsubscribe = adapter.channel.subscribe(message => {
        const signal = readSignal(message);
        const { sheet: current, storage: { file: openFile } } = latest.current;
        if (signal?.type === "revealSignal") {
          if (!current || !sameFile(signal.file, openFile)) return;
          if (locatedPart(current.rootDocument, signal.partPath)) revealTarget(signal.partPath);
          else setError(`지금 회로에 ${signal.partPath} 소자가 없습니다.`);
          return;
        }
        if (signal?.type === "circuitQuery") {
          if (sameFile(signal.file, openFile)) postSignal(adapter.channel, circuitSignal(openFile, current?.revision, current?.layout.simulationRevision));
          return;
        }
        if (signal?.type !== "hello") return;
        postSignal(adapter.channel, circuitSignal(openFile, current?.revision, current?.layout.simulationRevision));
        results.current.replay(runSignal(runFile.current, latestRun.current));
      });
    } catch {
      return undefined;
    }
    return () => { try { unsubscribe?.(); } catch { /* the Host already dropped the subscription */ } };
  }, [adapter, sheet?.scope, variablesCoverCanvas]);

  // A circuit chosen in Litzio keeps its working copy if it is already open.
  const openRequest = fileOpen?.request;
  const openPath = fileOpen?.path;
  useEffect(() => {
    const request = fileOpenRequest(fileOpen, handledOpen.current);
    if (!request) return;
    handledOpen.current = { request: fileOpen.request, path: fileOpen.path };
    if (request.kind === "moved") {
      followMovedCircuit(request.from, request.path);
      return;
    }
    perform(async () => {
      if (sameFile(latest.current.storage.file, request.path)) {
        rememberRecentCircuit(latest.current.storage.file);
        return;
      }
      if (!(await discardChanges("다른 회로를 열까요?"))) return;
      await showCircuit(request.path, await adapter.call("inspect", { file: request.path }));
    }, { switchCircuit: true })?.then(() => setFinishedOpen(openRequest));
  }, [openRequest, openPath]);

  // The explorer renamed or moved the circuit this tab opened. The working copy, its undo
  // history and the disk baseline (a hash of the file's bytes) stay; saving, running, the
  // open-circuit report and the waveform signals take the new path. A run already started
  // keeps the folder it runs in.
  function followMovedCircuit(from, to) {
    perform(async () => {
      const current = latest.current.storage;
      if (!sameFile(current.file, from)) return;
      updateStorage({ ...current, file: to });
      rememberRecentCircuit(to, from);
      setDiskProblem("");
      if (sameFile(from, to)) return;
      await adapter.call("moveWaveView", { from, to }).catch(() => {});
      let listed;
      try {
        listed = await adapter.call("runs", { directory: circuitFolder(from) });
      } catch {
        return;
      }
      if (latest.current.storage.file === to) setMovedNotice(movedRunsNotice(from, to, listed.runs));
    }, { clearError: false });
  }

  function queryPartWaves(partPath) {
    const latest = sameFile(file, runFile.current) ? latestRun.current : null;
    return circuitWaveTargets(adapter, file, partPath, latest);
  }

  function loadWaveMenu(id) {
    const request = ++menuRequest.current;
    setWaveMenu(null);
    if (!id || !file) return;
    const partPath = [...sheet.trail.map(block => block.id), id].join("/");
    queryPartWaves(partPath).then(targets => {
      if (request === menuRequest.current) setWaveMenu(targets);
    }).catch(() => {}); // The editing menu remains available without run history.
  }

  function sceneFromClient(x, y) {
    const svg = svgRef.current;
    const box = scrollRef.current?.getBoundingClientRect();
    if (!svg || !box || x < box.left || x > box.right || y < box.top || y > box.bottom) return null;
    const point = new DOMPoint(x, y).matrixTransform(svg.getScreenCTM().inverse());
    return [point.x, point.y];
  }

  function visibleCenter() {
    const box = scrollRef.current.getBoundingClientRect();
    return gridOf(sceneFromClient(box.left + box.width / 2, box.top + box.height / 2) ?? [0, 0]);
  }

  async function placeBlock(add) {
    const { definition } = add;
    const first = firstPlacements.current.get(definition);
    if (!first?.parameters) return applyNow([add], { kind: "add" });
    const { sheet: before, history } = latest.current;
    const { subcircuits } = await adapter.call("inspect", { document: before.rootDocument, only: "subcircuits" });
    if (subcircuits[definition].hasBlocks) return applyNow([add], { kind: "add" });

    let placed;
    if (canUseImportedValues(history, definition, first)) {
      // Resolve the new ID and verify that the default block alone is valid.
      const { receipt } = await tryEdit(before, [add]);
      const values = Object.entries(first.parameters).map(([key, value]) =>
        ({ op: "setParameter", id: receipt.created[0], key, value }));
      try {
        placed = await applyNow([add, ...values], { kind: "add" });
      } catch (failure) {
        // A local edit can make the original overrides invalid even with the same keys.
        if (failure.code !== "invalidCircuit" && failure.code !== "operationFailed") throw failure;
      }
    }
    const result = placed ?? await applyNow([add], { kind: "add" });
    const message = placed
      ? "파일에 지정된 값으로 놓았습니다. 다음 블록은 기본값을 씁니다."
      : "정의가 바뀌어 파일에 지정된 값 없이 놓았습니다.";
    setExtractNotice({ sheet: latest.current.sheet, message });
    return result;
  }

  async function place({ type, definition, inputs }, grid) {
    const at = grid ?? (pointer.current ? gridOf(pointer.current) : freeSpot(sheet.layout, visibleCenter()));
    setSuggestion(null);
    const add = { op: "add", type, grid: at, definition, inputs };
    if (activePartEdit.current) {
      await leavePartValues();
      if (activePartEdit.current) return;
    }
    const next = await perform(async () => {
      try {
        return await placeBlock(add);
      } catch (failure) {
        if (failure.reason !== "missingClockInput") throw failure;
        await placeWithClocks(add);
      }
    });
    if (next?.created.length) setSuggestion(nearestPair(next.layout, next.created[0]));
  }

  function confirmShortedSources({ receipt }) {
    return !receipt.shortedSources.length || adapter.confirm({
      title: "전압원을 단락할까요?",
      message: `${receipt.shortedSources.join(", ")}의 두 단자가 같은 네트가 됩니다.`,
      confirmLabel: "그래도 적용",
    });
  }

  /** Connect two terminals; if the core reports a newly shorted voltage source, ask first. */
  function connect(op) {
    return edit([op], {
      kind: "connect",
      trialResult,
      review: confirmShortedSources,
    });
  }

  async function acceptSuggestion() {
    const { a, b } = suggestion;
    const partId = sheet.layout.pins[a].partId;
    setSuggestion(null);
    const next = await connect({ op: "connect", a, b });
    if (next) setSuggestion(nearestPair(next.layout, partId));
  }

  // A wire starts at a terminal or is pulled out of a wire. Dragging ends it where the button
  // is released; a click on a terminal leaves it waiting for the next click (docs/design-rules.md).
  function showWire() {
    const active = drawing.current;
    setWiring(active && active.mode !== "press" ? { ...active } : null);
  }

  function clearWire() {
    const active = drawing.current;
    drawing.current = null;
    if (active?.pointerId !== undefined && svgRef.current?.hasPointerCapture(active.pointerId)) {
      svgRef.current.releasePointerCapture(active.pointerId);
    }
    setWiring(null);
  }

  function beginWire(source, event) {
    drawing.current = { source, viaGrid: [], mode: "press", client: [event.clientX, event.clientY], end: source.at, target: null, pointerId: event.pointerId };
    svgRef.current.setPointerCapture(event.pointerId);
    setSuggestion(null);
    if (source.pin !== undefined) setWiring({ source, end: source.at, target: null, mode: "press" });
  }

  /** Follow the pointer: snap to the terminal or wire it would join, else to the grid. */
  function aimWire(at) {
    const active = drawing.current;
    const target = wireTarget(sheet.layout, at, active.source, zoom);
    const end = target?.at ?? [Math.round(at[0] / GRID) * GRID, Math.round(at[1] / GRID) * GRID];
    if (target?.key === active.target?.key && target?.branchTie === active.target?.branchTie
      && end[0] === active.end[0] && end[1] === active.end[1]) return;
    Object.assign(active, { target, end });
    showWire();
  }

  function finishWire(target) {
    const { source, viaGrid } = drawing.current;
    clearWire();
    if (!target || (source.pin !== undefined && !sheet.layout.pins[source.pin])) return;
    if (target.ambiguous) {
      setError(ambiguousText(target));
      return;
    }
    const op = connectOp(source, target, sheet.layout, viaGrid);
    if (!op) return setError(attachmentNotice);
    connect(op);
  }

  /** While a clicked terminal waits, only empty grid clicks extend the draft. */
  function onPointerStart(event) {
    // Right-click opens commands such as AC sweep, which must still check refused drafts.
    if (event.button === 0 && activePartEdit.current?.id) void activePartEdit.current.dismiss("close");
    backgroundClick.current = false;
    symbolClick.current.down = null;
    const active = drawing.current;
    if (event.button !== 0 || space.current) return;
    if (ac.hit(event)) return;
    if (active?.mode !== "click") return;
    const at = sceneFromClient(event.clientX, event.clientY);
    const target = at && wireTarget(sheet.layout, at, active.source, zoom);
    if (target) {
      event.stopPropagation();
      finishWire(target);
      return;
    }
    // The transparent part hit box also covers empty grid corners (e.g. Q1).
    const bounds = sheet.layout.symbols.find(s => s.id === event.target.dataset.part)?.bounds;
    const corner = at && bounds && gridOf(at).every((n, i) => n * GRID === bounds.min[i] || n * GRID === bounds.max[i]);
    if (at && (event.target.hasAttribute("data-background") || corner)) {
      event.stopPropagation();
      const point = gridOf(at);
      active.viaGrid = [...active.viaGrid, point];
      active.end = point.map(n => n * GRID);
      active.target = null;
      showWire();
      return;
    }
    // A second click on the waiting terminal cancels it; elsewhere the press does what it always did.
    if (event.target.dataset?.pin === active.source.pin) event.stopPropagation();
    clearWire();
  }

  function onPinDown(id, event) {
    if (space.current || event.button !== 0) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    setHoverSegment(null);
    beginWire(wireSource(sheet.layout, { pin: id }), event);
  }

  function selectPart(id) {
    if (selected.parts.includes(id)) return selected.parts;
    const ids = [id];
    setSelected({ ...EMPTY_SELECTION, parts: ids });
    return ids;
  }

  function onSymbolDown(id, event) {
    if (activePartEdit.current && !activePartEdit.current.id) activePartEdit.current.leave = true;
    if (space.current || event.button !== 0) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    symbolClick.current.down = id;
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    if (additive(event)) {
      setSelected(current => ({ ...current, parts: toggle(current.parts, id) }));
      return;
    }
    const ids = selectPart(id);
    if (busy || activePartEdit.current) return;
    const start = sceneFromClient(event.clientX, event.clientY);
    if (!start) return;
    drag.current = { id, ids, start, revision: sheet.revision, moved: false, dx: 0, dy: 0 };
    svgRef.current.setPointerCapture(event.pointerId);
  }

  function selectWire(wire) {
    setSelected(wire ? { ...EMPTY_SELECTION, wires: [wire] } : EMPTY_SELECTION);
  }

  function onSegmentDown(event) {
    if (space.current || event.button !== 0) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    const at = sceneFromClient(event.clientX, event.clientY);
    const { source, wire } = at ? wireSelectionAt(sheet.layout, at, zoom) : {};
    const add = additive(event);
    const handle = at && !add && !busy && !activePartEdit.current && !contextNet
      && handleAt(handles, at, zoom);
    if (add) {
      if (wire) setSelected(current => ({ ...current, wires: toggle(current.wires, wire) }));
    } else {
      selectWire(wire);
    }
    clearWire();
    setSuggestion(null);
    setHoverSegment(wire ? source.segment : null);
    // A click selects the wire; dragging past a few pixels pulls a new wire out of its net.
    if (handle) {
      drag.current = { handle, start: at, sheet, branchTie: source?.branchTie };
      svgRef.current.setPointerCapture(event.pointerId);
    } else if (source && !add) {
      beginWire({ ...source, selected: handles.length > 0 && selected.wires[0].netId === source.netId }, event);
    } else if (source?.branchTie) setError(branchTieNotice);
  }

  function onBackgroundDown(event) {
    scrollRef.current.focus({ preventScroll: true });
    if (event.button === 1 || (event.button === 0 && space.current)) {
      event.preventDefault();
      startPan(event);
      setHoverSegment(null);
      return;
    }
    if (event.button !== 0) return;
    setSelected(EMPTY_SELECTION);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    event.preventDefault();
    const start = sceneFromClient(event.clientX, event.clientY);
    if (!start) return;
    area.current = { start, background: event.target.hasAttribute("data-background") && !additive(event) };
    svgRef.current.setPointerCapture(event.pointerId);
  }

  function onDrawingMenu(event) {
    void leavePartValues();
    const scene = event.clientX || event.clientY ? sceneFromClient(event.clientX, event.clientY) : null;
    const part = event.target.closest("[data-part]")?.dataset.part;
    const data = event.target.dataset;
    // An open menu takes the next pointerdown, but contextmenu still reaches the drawing.
    // The keyboard trigger sends a contextmenu with coordinates but no right button.
    const rightClick = event.button === 2;
    let targetWire = wire;
    if (rightClick) {
      const hit = scene && (data.segment !== undefined || data.handle !== undefined)
        ? wireSelectionAt(sheet.layout, scene, zoom) : null;
      targetWire = hit?.wire;
      clearWire();
      setSuggestion(null);
      setHoverSegment(targetWire ? hit.source.segment : null);
      if (part) selectPart(part);
      else selectWire(targetWire);
      if (hit?.source?.branchTie) setError(branchTieNotice);
    }
    menuGrid.current = scene ? gridOf(scene) : undefined;
    extractAnchor.current = part;
    mapMenu.check(part);
    ac.menuTarget(targetWire ? { net: targetWire.netId } : data);
    loadWaveMenu(rightClick ? part : part ?? selectedId);
    setMenuWire(targetWire);
  }

  function onPointerMove(event) {
    const moving = pan.current;
    if (moving) {
      scrollRef.current.scrollLeft = moving.left - (event.clientX - moving.x);
      scrollRef.current.scrollTop = moving.top - (event.clientY - moving.y);
      return;
    }
    const at = sceneFromClient(event.clientX, event.clientY);
    pointer.current = at;
    const active = drawing.current;
    if (active) {
      if (active.mode === "press") {
        if (!startsWireDrag(active.client, [event.clientX, event.clientY])) return;
        if (active.source.ambiguous) {
          clearWire();
          setSelected(EMPTY_SELECTION);
          setError(`${active.source.nets.join(", ")} 배선이 같은 자리에 있어 시작 배선을 정할 수 없습니다. 한 배선 위에서 끄세요.`);
          return;
        }
        active.mode = "drag";
        showWire();
        // The pressed wire was selected by the press; pulling a branch out of it is not a selection.
        if (active.source.segment !== undefined) setSelected(EMPTY_SELECTION);
        setHoverSegment(null);
      }
      if (at) aimWire(at);
      return;
    }
    if (area.current) {
      if (!at || (!area.current.box && Math.hypot(at[0] - area.current.start[0], at[1] - area.current.start[1]) < 4)) return;
      const box = selectionBox(area.current.start, at);
      area.current.box = box;
      setMarquee(box);
      setSelected(selectInBox(sheet.layout, box));
      return;
    }
    const dragged = drag.current;
    if (!dragged) {
      const hit = at && event.target.dataset?.segment !== undefined && wireSelectionAt(sheet.layout, at, zoom);
      setHoverSegment(hit?.wire ? hit.source.segment : null);
      return;
    }
    if (!at) return;
    const [dx, dy] = [0, 1].map(axis => Math.round((at[axis] - dragged.start[axis]) / GRID) * GRID);
    if (!dragged.moved && Math.hypot(at[0] - dragged.start[0], at[1] - dragged.start[1]) < 4) return;
    dragged.moved = true;
    if (dx === dragged.dx && dy === dragged.dy && dragged.ops) return;
    Object.assign(dragged, { dx, dy });
    if (dragged.handle) {
      const op = handleOp(dragged.handle, dx, dy);
      dragged.ops = op && [op];
      setPreview(op && { handle: dragged.handle, ops: dragged.ops });
      return;
    }
    dragged.ops = dragged.ids.map(id => {
      const { center } = sheet.layout.symbols.find(item => item.id === id);
      return { op: "move", id, grid: gridOf([center[0] + dx, center[1] + dy]) };
    });
    // Moving a port may affect a fixed wire in a different sheet.
    const fixed = sheet.layout.fixedNetIds?.length || (sheet.scope && (sheet.rootDocument.routes ||
      Object.values(sheet.rootDocument.subcircuits).some(definition => definition.routes)));
    setPreview({ ids: dragged.ids, dx, dy, ops: fixed ? dragged.ops : null });
    if (dragged.ids.length === 1) setSuggestion(nearestPair(sheet.layout, dragged.id, [dx, dy]));
  }

  async function onPointerUp(event) {
    backgroundClick.current = Boolean(area.current?.background && !area.current.box
      && document.elementFromPoint(event.clientX, event.clientY)?.hasAttribute("data-background"));
    // A drag can end without a click event, so invalidate the sequence here.
    if (!backgroundClick.current) firstBackgroundClick.current = false;
    if (pan.current) {
      pan.current = null;
      if (!space.current) setPanning(false);
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      return;
    }
    if (area.current) {
      area.current = null;
      setMarquee(null);
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      return;
    }
    const drawn = drawing.current;
    if (drawn && drawn.mode !== "click") {
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      if (drawn.mode === "drag") {
        const at = sceneFromClient(event.clientX, event.clientY);
        finishWire(at && wireTarget(sheet.layout, at, drawn.source, zoom));
      } else if (drawn.source.pin !== undefined) {
        // A terminal clicked without dragging waits for the terminal or wire clicked next.
        drawn.mode = "click";
        showWire();
      } else {
        clearWire();
        if (drawn.source.branchTie) setError(branchTieNotice);
      }
      return;
    }
    const active = drag.current;
    if (!active) return;
    drag.current = null;
    if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
    setPreview(null);
    setSuggestion(null);
    if (active.handle) {
      if (active.sheet !== latest.current.sheet || waiting.current || activePartEdit.current) return;
      if (!active.ops) {
        if (active.branchTie) setError(branchTieNotice);
        return;
      }
      // The pointer release can commit the already drawn route in this frame.
      // These two operations cannot change scope or require a connection review.
      if (check?.ok && active.ops === preview?.ops) {
        const { document, layout, receipt } = check.response;
        setError("");
        acceptEdit(sheet, editorSheet(document, layout, sheet.trail), receipt, latest.current.history,
          { kind: active.ops[0].op, scope: sheet.scope });
      } else await edit(active.ops, { trialResult });
      return;
    }
    if (active.revision !== sheet.revision) return;
    if (active.moved) {
      if (active.dx || active.dy) {
        const next = await edit(active.ops, { trialResult });
        if (next && active.ids.length === 1) setSuggestion(nearestPair(next.layout, active.id));
      }
      symbolClick.current.down = null;
      return;
    }
    setSelected({ ...EMPTY_SELECTION, parts: [active.id] });
  }

  function onPointerCancel() {
    backgroundClick.current = false;
    firstBackgroundClick.current = false;
    pan.current = null;
    area.current = null;
    drag.current = null;
    if (drawing.current?.mode !== "click") clearWire();
    setMarquee(null);
    setPreview(null);
    setSuggestion(null);
    setPanning(space.current);
  }

  function onSchematicClick(event) {
    const pressed = symbolClick.current;
    if (event.detail === 1) {
      firstBackgroundClick.current = backgroundClick.current;
      pressed.first = pressed.down;
    }
    if (event.detail !== 2) return;
    if (pressed.down && pressed.down === pressed.first) {
      const id = pressed.down;
      pressed.first = null;
      if (activePartEdit.current) {
        const session = activePartEdit.current;
        session.dismiss("other").then(() => {
          if (!activePartEdit.current) editSymbol(id);
        });
      } else editSymbol(id);
      return;
    }
    function editSymbol(id) {
      const type = sheet.document.parts[id]?.type;
      if (opensNamePopover(type)) {
        const anchor = partAnchor(id);
        if (anchor) openNameEdit(id, anchor);
      } else if (type === "transferFunction") {
        openTransferEdit(id);
      } else if (type === "subcircuit") enterBlock(id);
      else openPartEdit(id, {});
    }
    const eligible = firstBackgroundClick.current && backgroundClick.current;
    firstBackgroundClick.current = false;
    if (!eligible) return;
    const scene = sceneFromClient(event.clientX, event.clientY);
    if (!scene) return;
    const box = scrollRef.current.getBoundingClientRect();
    setQuickInsert({
      grid: gridOf(scene), x: event.clientX - stageRef.current.getBoundingClientRect().left, y: event.clientY - box.top, query: "", index: 0,
    });
  }

  function partAnchor(id) {
    return svgRef.current?.querySelector(`[data-part="${CSS.escape(id)}"]`);
  }

  function openPartEdit(id, focus) {
    if (activePartEdit.current || switchingCircuit || nameEdit || transferEditId) return;
    // Let a list edit reach the same shared draft or the document before taking the Esc snapshot.
    if (valueDrafts.hasInline()) {
      valueDrafts.submitInline().then(() => openPartEdit(id, focus));
      return;
    }
    if (id && !canEditPartValues(latest.current.sheet.document.parts[id]?.type, focus ? 1 : selectedCount, focus ? null : suggestion)) return;
    const anchor = id ? partAnchor(id) : settingsButton.current;
    if (!anchor) return;
    // A preceding edit or redo can still be in flight. Esc must keep that result,
    // while discarding only edits submitted after this popover opened.
    const session = partValueSession({ id, anchor, partAnchor, initialFocus: focus, commits: fieldCommits(countEdit) },
      closePartEdit, restorePartEdit);
    session.baseline = queue.current.then(() => {
      const { sheet, history, redoHistory } = latest.current;
      return { sheet, history, redoHistory, id: session.id };
    });
    activePartEdit.current = session;
    clearWire();
    setQuickInsert(null);
    setPartEdit(session);
  }

  function toggleEdit(id) {
    if (activePartEdit.current && activePartEdit.current.id === id) return activePartEdit.current.dismiss("other");
    afterPartValues(() => {
      if (id) setSelected({ ...EMPTY_SELECTION, parts: [id] });
      openPartEdit(id, id ? {} : undefined);
    });
  }

  function closePartEdit(session, outsideField, message) {
    if (activePartEdit.current !== session) return;
    activePartEdit.current = null;
    if (message) setExtractNotice({ sheet: latest.current.sheet, message });
    valueDrafts.resumeInline(session.nextInputs);
    setPartEdit(null);
    setTyping(false);
    requestAnimationFrame(() => {
      if (activePartEdit.current || document.activeElement?.closest('[role="dialog"], [data-left-view]')) return;
      const next = outsideField?.isConnected && ownsEditingKeys(outsideField)
        && outsideField.closest("[data-left-view='variables']")
        ? outsideField : scrollRef.current;
      next?.focus({ preventScroll: true });
    });
  }

  async function restorePartEdit(session) {
    // Blur and selects enqueue through the field registry's microtask.
    await Promise.resolve();
    session.restoring = true;
    let restored = false;
    try {
      restored = await perform(async () => {
        if (activePartEdit.current !== session) return false;
        const { sheet: before, history, redoHistory, id } = await session.baseline;
        const current = latest.current.sheet;
        if (current !== before) {
          const response = await adapter.call("undo", {
            document: current.rootDocument, previous: before.rootDocument,
            expectedAfter: current.revision, expectedBefore: before.revision,
          });
          const next = await restoreSheet(response.document, current, response.layout);
          if (session.id !== id) {
            session.id = id;
            setSelected({ ...EMPTY_SELECTION, parts: [session.id] });
          }
          commit(next, history, redoHistory);
        }
        return true;
      });
      return restored;
    } finally {
      // A queued field edit can run before the dismiss caller closes the restored session.
      if (!restored) session.restoring = false;
    }
  }

  function openNameEdit(id, anchor) {
    if (waiting.current || activePartEdit.current) return;
    anchor.focus({ preventScroll: true });
    clearWire();
    setSuggestion(null);
    setSelected({ ...EMPTY_SELECTION, parts: [id] });
    const { type, parameters } = sheet.document.parts[id];
    setNameEdit({ id, anchor, type, revision: sheet.revision, value: type === "label" ? parameters.text : id,
      side: PORT_TYPES.includes(type) ? parameters.side : undefined });
  }

  function openTransferEdit(id) {
    if (circuitSwitches.current || activePartEdit.current) return;
    // An earlier edit may still be queued when the dialog opens.
    perform(() => {
      const current = latest.current;
      const [target] = queuedFieldOps([{ id }], sheet.rootDocument, history, current, sheet.scope) ?? [];
      if (circuitSwitches.current || !target || current.sheet.document.parts[target.id]?.type !== "transferFunction") return;
      setTransferNotice(null);
      setTransferEditId(target.id);
    }, { clearError: false });
  }

  function closeQuickInsert() {
    scrollRef.current.focus({ preventScroll: true });
    setQuickInsert(null);
  }

  function insertQuickPart(part) {
    if (!part) return;
    closeQuickInsert();
    place(part, quickInsert.grid);
  }

  function onQuickInsertKey(event) {
    event.stopPropagation();
    if (isComposing(event)) return;
    if (event.key === "Escape") closeQuickInsert();
    else if (event.key === "Enter") insertQuickPart(quickParts[quickInsert.index]);
    else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      const step = event.key === "ArrowUp" ? -1 : 1;
      const index = Math.max(0, Math.min(quickParts.length - 1, quickInsert.index + step));
      setQuickInsert(current => ({ ...current, index }));
      event.currentTarget.querySelector(`[data-quick-index="${index}"]`)?.scrollIntoView({ block: "nearest" });
    } else return;
    event.preventDefault();
  }

  function onLibraryDown(part, event) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    libraryDrag.current = { part, x: event.clientX, y: event.clientY, moved: false };
  }

  function onLibraryMove(event) {
    const active = libraryDrag.current;
    if (!active || (!active.moved && Math.hypot(event.clientX - active.x, event.clientY - active.y) < 5)) return;
    active.moved = true;
    const at = sceneFromClient(event.clientX, event.clientY);
    setGhost(at ? {
      at: gridOf(at).map(value => value * GRID), label: active.part.label, symbol: previews[tileId(active.part)]?.symbol,
    } : null);
  }

  function onLibraryUp(event) {
    const active = libraryDrag.current;
    libraryDrag.current = null;
    setGhost(null);
    if (!active) return;
    if (!active.moved) {
      place(active.part, freeSpot(sheet.layout, visibleCenter()));
      return;
    }
    const at = sceneFromClient(event.clientX, event.clientY);
    if (at) place(active.part, gridOf(at));
  }

  // Tells the core whether a fragment is pasted where its sampling PWM is. The
  // key goes to the system clipboard, so it does not spell out the path.
  function clipboardFile() {
    const { file } = latest.current.storage;
    if (file) return circuitStorageKey("circuit", file);
    return unsavedClipboardId.current ??= "draft:" + crypto.randomUUID();
  }

  function copySelection(partIds, cut = false) {
    const clipboard = circuitClipboard.current;
    const pending = perform(async () => {
      const { text } = await adapter.call("copy", { ...scopedRequest(latest.current.sheet), partIds, documentId: clipboardFile() });
      clipboard.copied = text;
      try {
        await navigator.clipboard.writeText(text);
        clipboard.local = null;
      } catch {
        clipboard.local = text;
      }
      // Delete only once the fragment is held. A refused delete keeps the parts and the copy.
      if (cut) {
        try {
          await applyNow(deleteSelection({ parts: partIds, wires: [] }));
        } catch (failure) {
          setError(failureText(failure));
        }
      }
      return text;
    });
    clipboard.pending = pending;
    pending.then(() => {
      if (clipboard.pending === pending) clipboard.pending = null;
    });
  }

  function pasteFragment(source, grid) {
    return pasteClipboard(source, async text => {
      const input = { text, grid, documentId: clipboardFile() };
      const paste = clocks => applyEdit("paste", { ...input, clocks }, {
        kind: "paste",
        review: response => {
          setError("");
          return confirmShortedSources(response);
        },
      });
      try {
        return await paste();
      } catch (failure) {
        // Only the sheet the parts were copied from has the PWMs they follow.
        if (failure.reason !== "clockPasteTarget") throw failure;
        const before = latest.current.sheet;
        const opened = await chooseClocks({
          mark: markAt(grid ?? visibleCenter()),
          title: "붙여넣을 소자가 따를 PWM",
          note: "복사한 도면의 PWM 대신 이 도면에서 고르세요.",
          action: "붙여넣기",
          rows: failure.relatedIds.map(key => ({ key, label: `${clockTargetName(key)} 대신` })),
          send: clocks => adapter.call("paste", { ...scopedRequest(before), expectedRevision: before.revision, ...input, clocks }),
          submit: paste,
        });
        if (!opened) throw failure;
        setError("");
      }
    });
  }

  function onPaste(event) {
    if (!sheet || variablesCoverCanvas || ownsEditingKeys(event.target)) return;
    const systemText = event.clipboardData?.getData("text/plain");
    const { pending, local } = circuitClipboard.current;
    if (!systemText && !pending && !local) return;
    event.preventDefault();
    const grid = pointer.current ? gridOf(pointer.current) : undefined;
    perform(() => pasteFragment({ pending, systemText, localText: local }, grid), { clearError: false });
  }

  function pasteFromMenu(grid) {
    const clipboard = circuitClipboard.current;
    const { pending } = clipboard;
    // Read while the menu click still counts as a user gesture.
    const read = pending ? null : navigator.clipboard.readText().then(text => ({ text }), () => ({ blocked: true }));
    perform(async () => {
      const { text: systemText, blocked } = (await read) ?? {};
      const localText = blocked ? clipboard.local ?? clipboard.copied : clipboard.local;
      if (await pasteFragment({ pending, systemText, localText }, grid)) return;
      setError(blocked ? "브라우저가 클립보드 읽기를 막았고 화면에 보관한 회로 조각도 없습니다. 도면에서 Ctrl+V로 붙여넣으세요."
        : "붙여넣을 회로 조각이 없습니다. 먼저 소자를 복사하거나 잘라내세요.");
    }, { clearError: false });
  }

  function onKeyDown(event) {
    if (event.key === "Escape") setDiagnosticParts(null);
    const panel = sheet && panelShortcut(event);
    if (panel) {
      event.preventDefault();
      toggleView(panel);
      return;
    }
    if (helpOpen && event.key === "Escape") {
      // The help may not hold the focus yet. Esc closes it and keeps the selection.
      setHelpOpen(null);
      return;
    }
    if (!sheet || activePartEdit.current || ownsEditingKeys(event.target)) return;
    if (event.key === " " && event.target.closest("button")) return;
    if ((variablesCoverCanvas || event.target.closest("[data-editor-rail], [data-left-panel-resize], [data-left-view='variables'], [data-left-view='measurements'], [data-left-view='sweep'], [data-left-view='ac']"))
      && (!(event.ctrlKey || event.metaKey) || !["s", "z", "y"].includes(event.key.toLowerCase()))) return;
    const stateAction = !marquee && partStateShortcut(event, menu);
    if (stateAction) {
      event.preventDefault();
      stateAction.run();
      return;
    }
    const clipboard = clipboardShortcut(event);
    if ((clipboard === "copy" || clipboard === "cut") && selected.parts.length) {
      event.preventDefault();
      if (clipboard === "copy") copySelection(selected.parts);
      else if (!marquee) copySelection(selected.parts, true);
      return;
    }
    const modifier = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();
    let handled = true;
    if (event.key === " ") {
      space.current = true;
      setPanning(true);
    } else if (modifier && !event.altKey && key === "z") restoreEdit(event.shiftKey ? "redo" : "undo");
    else if (modifier && !event.altKey && !event.shiftKey && key === "y") restoreEdit("redo");
    else if (modifier && key === "s") save();
    else if (event.ctrlKey && !event.shiftKey && !event.altKey && key === "'") setShowGrid(show => !show);
    else if (event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey && key === ";") {
      if (!event.repeat) setShowRecording(show => !show);
    }
    else if (event.ctrlKey && !event.metaKey && event.shiftKey && !event.altKey && event.code === "Semicolon") {
      if (!event.repeat) setShowNames(show => !show);
    }
    else if (event.ctrlKey && !event.metaKey && event.shiftKey && !event.altKey && event.code === "Quote") {
      if (!event.repeat) setShowValues(show => !show);
    }
    else if (event.key === "Home" || (modifier && key === "0")) fitAll();
    else if (!modifier && (event.key === "+" || event.key === "=")) zoomCenter(ZOOM.step);
    else if (!modifier && event.key === "-") zoomCenter(1 / ZOOM.step);
    else if (event.key === "Escape") {
      onPointerCancel();
      clearWire();
      setHoverSegment(null);
      setSelected(EMPTY_SELECTION);
    } else if (event.key === "Enter" && suggestion) acceptSuggestion();
    else if (event.key === "Enter" && event.target === scrollRef.current && selectedId
      && !modifier && !event.altKey && !event.shiftKey && !isComposing(event)) {
      if (!event.repeat) {
        if (opensNamePopover(selection.type)) openNameEdit(selectedId, partAnchor(selectedId));
        else if (selection.type === "transferFunction") openTransferEdit(selectedId);
        else openPartEdit(selectedId);
      }
    }
    else if ((event.key === "Delete" || event.key === "Backspace") && selectedCount) {
      if (!busy && !marquee) edit(deleteSelection(selected));
    } else {
      const shortcut = shortcutOf(event);
      const transformSelection = canTransform && !marquee;
      if (shortcut === ROTATE_SHORTCUT && transformSelection) rotateSelection();
      else if (shortcut === "F" && transformSelection) mirrorSelection("horizontal");
      else if (shortcut === "Shift+F" && transformSelection) mirrorSelection("vertical");
      else if (shortcuts.byKey.has(shortcut)) {
        const part = shortcuts.byKey.get(shortcut);
        if (!part.compact || sheet.scope) place(part);
        else handled = false;
      }
      else handled = false;
    }
    if (handled) event.preventDefault();
  }

  function onKeyUp(event) {
    if (event.key !== " ") return;
    space.current = false;
    if (!pan.current) setPanning(false);
  }

  function rotateSelection() {
    return edit([{ op: "rotateGroup", ids: selected.parts }]);
  }

  function mirrorSelection(axis) {
    return edit([{ op: "mirrorGroup", ids: selected.parts, axis }]);
  }

  const settingsTrigger = usePopoverToggle(!!partEdit && !partEdit.id, () => toggleEdit());
  const circuitActionPending = switchingCircuit || (busy && !partEdit);
  const circuitActions = <>
    <ui.Button variant={sheet ? "ghost" : "default"} disabled={circuitActionPending} onClick={() => createCircuit()}>새 회로…</ui.Button>
    <ui.Button disabled={circuitActionPending} onClick={openCircuit}>열기…</ui.Button>
    <ui.Button disabled={circuitActionPending} onClick={showExamples}>예제…</ui.Button>
  </>;

  if (!sheet) {
    if (fileOpenRequest(fileOpen, null) && finishedOpen !== openRequest) {
      return <ui.ScreenLayout fillHeight>
        <div role="status" style={{ display: "grid", placeContent: "center", gap: "var(--space-2)",
          height: "100%", textAlign: "center", overflowWrap: "anywhere" }}>
          <strong>{fileName(openPath)}</strong>
          <span style={{ color: "var(--id-color-text-muted)" }}>회로 여는 중…</span>
        </div>
      </ui.ScreenLayout>;
    }
    return <StartScreen ui={ui} adapter={adapter} examplesRequest={examplesRequest} pending={circuitActionPending} openError={error?.message}
      collapsedExamples={panels.collapsedExamples}
      toggleExample={category => updatePanels(view => ({ collapsedExamples: toggleGroup(view.collapsedExamples, category) }))}
      createCircuit={createCircuit} openCircuit={openCircuit} openCircuitTab={openCircuitTab} showWaveform={showWaveform}
      notices={<ui.Notifications items={editorNotices(error, run, start, language)} />} />;
  }

  const drawnSheet = check?.ok ? editorSheet(check.response.document, check.layout, sheet.trail) : sheet;
  const view = sheetView(sheet.layout, canvasSize.map(value => value / zoom));
  geometry.current = { view, zoom };
  const scaled = value => value * zoom;
  const transferPart = transferEditId && sheet.document.parts[transferEditId];
  const count = code => sheet.layout.issues.filter(issue => issue.code === code).length;
  const issues = [count("overlap") && `겹침 ${count("overlap")}`, count("routeFailed") && `배선 실패 ${count("routeFailed")}`]
    .filter(Boolean).join(" · ");
  const selection = selectedId && sheet.document.parts[selectedId];
  const wire = selectedCount === 1 ? selected.wires[0] : undefined;
  const contextNet = wire && menuWire === wire ? wire.netId : null;
  const handles = wire && !wiring && !preview ? routeHandles(sheet.layout, wire.netId) : [];
  const runReason = running || sweep.active || ac.active ? null : runBlockReason(hasParts);
  const appliedStep = integrationStepText(run?.integrationStep, run?.timeStepFormula);

  const library = { ...sheet.layout, definitions: sheet.rootDocument.subcircuits ?? {}, scope: sheet.scope, shortcuts };
  const categories = libraryGroups(libraryCategories(library, query), collapsedGroups, query);
  const info = ownEntry(definitionInfo, sheet.scope);
  const errorPart = run?.state === "failed" ? run.error?.targetId?.split(".", 1)[0] : undefined;
  const warningParts = warningPartIds(run, errorPart);
  const resolved = sheet.layout.resolvedSimulation ?? currentInspection?.resolvedSimulation;
  const searching = Boolean(query.trim());
  const allFolded = categories.every(group => !group.open && (group.subgroups ?? []).every(subgroup => !subgroup.open));
  const foldAllLabel = allFolded ? "모두 펼치기" : "모두 접기";
  const helpInfo = type => partHelp(type) ? ownEntry(catalog, type) : undefined;
  function renderLibraryTile(part) {
    const tile = <PartTile part={part} preview={previews[tileId(part)]} style={styles.libraryTile}
      data-library={tileId(part)} data-definition={part.definition}
      title={tileTitle(part, ownEntry(catalog, part.type))}
      onPointerDown={event => onLibraryDown(part, event)} onPointerMove={onLibraryMove} onPointerUp={onLibraryUp}
      onClick={event => { if (event.detail === 0) place(part, freeSpot(sheet.layout, visibleCenter())); }} />;
    const actions = part.definition ? [
      { id: "export-definition", label: "파일로 저장…", icon: null, disabled: commandPending || switchingCircuit,
        run: () => exportSubcircuit(part.definition) },
      { id: "remove-definition", label: "정의 삭제", icon: null, danger: true, disabled: busy,
        run: () => removeDefinition(part.definition) },
    ] : helpInfo(part.type) ? [
      { id: "help", label: "도움말", icon: <Icon name="help" size={16} />, run: () => setHelpOpen({ type: part.type, tile: tileId(part), scope: sheet.scope, side: "right",
        anchor: leftPanelRef.current?.querySelector(`[data-library="${CSS.escape(tileId(part))}"]`) }) },
    ] : [];
    return actions.length ? <ui.ContextMenu trigger={tile} actions={actions} /> : tile;
  }

  function renderLibraryGroup(group, nested = false) {
    const Heading = nested ? "h5" : "h4";
    return <div key={group.id} ref={nested ? undefined : node => { groups.current[group.id] = node; }}
      style={styles.group} data-library-group={group.id}>
      <Heading style={{ ...styles.groupTitle, display: "flex", alignItems: "center", gap: "var(--space-1)", marginInlineStart: nested ? "var(--space-2)" : 0 }}>
        <button type="button" style={{ ...styles.groupToggle, cursor: searching ? "default" : "pointer" }}
          aria-expanded={group.open} aria-controls={`litzsim-library-${group.id}`} aria-disabled={searching || undefined}
          title={searching ? undefined : group.open ? `${group.label} 접기` : `${group.label} 펼치기`}
          onClick={() => {
            if (!searching) updatePanels(view => ({ collapsedGroups: toggleGroup(view.collapsedGroups, group.id) }));
          }}>
          <Icon name={group.open ? "unfolded" : "folded"} size={14} />
          <span>{group.label}</span>
          <span style={styles.groupCount} aria-label={`부품 ${group.parts.length}개`}>{group.parts.length}</span>
        </button>
        {group.id === "subcircuits" && <ui.Button size="sm" disabled={busy} onClick={() => startImport()}>가져오기…</ui.Button>}
      </Heading>
      {group.open && <div id={`litzsim-library-${group.id}`} style={group.subgroups ? undefined : styles.libraryGrid}>
        {group.subgroups ? group.subgroups.map(subgroup => renderLibraryGroup(subgroup, true)) : group.parts.map(part =>
          <React.Fragment key={part.definition ?? tileId(part)}>{renderLibraryTile(part)}
          {part.source && <ui.Button size="sm" variant="ghost" disabled={busy} aria-label={part.label + " 다시 가져오기"} onClick={() => startImport(part.definition)}>다시 가져오기</ui.Button>}
          </React.Fragment>)}
      </div>}
    </div>;
  }

  const quickParts = quickInsert ? libraryCategories(library, quickInsert.query).flatMap(group => group.parts) : [];
  const quickWidth = Math.min(256, canvasSize[0]);
  const quickHeight = Math.min(240, canvasSize[1]);

  const selectionName = selection?.type === "label" ? `${selection.parameters.text} 라벨`
    : selection?.type === "ground" ? "GND" : selectedId;
  const canTransform = selected.parts.length > 0;
  const pendingYield = preview && check?.ok ? yieldNotice(check.response.receipt, true) : null;
  const notice = pendingYield ?? (routeNotice?.sheet === sheet && routeNotice.selection === selectionVersion.current ? routeNotice : null);
  const resistorKey = shortcuts.byId.get("resistor").key;
  const editHint = opensNamePopover(selection?.type) ? "이름 변경"
    : selection?.type === "transferFunction" ? "전달함수 편집" : selection?.type === "ground" ? null : "속성";
  const transformHint = `${ROTATE_SHORTCUT} 회전 · F 좌우 반전 · Shift+F 상하 반전`;
  const partHint = editHint ? ` · 더블클릭 또는 Enter ${editHint}` : "";
  const placementHint = editHint && canvasSize[0] < 600 ? "" : ` · ${transformHint} · Delete 삭제 · 끌어서 이동`;
  const hint = contextNet ? `${contextNet} 전체 · 자동 배선은 연결 유지 · 도선 삭제는 선택한 가지만`
    : preview && check && !check.ok ? (check.reason === "routeConflict" ? `${check.targetId} 배선과 충돌 · 이동할 수 없습니다`
      : check.reason === "routeFailed" ? `${check.targetId} 배선에 연결할 수 없습니다 · 다른 위치로 옮기세요` : check.message)
    : preview?.handle ? `${preview.handle.netId} · ${preview.handle.segment ? "선분" : "분기점"} 이동 · 놓으면 적용 · Esc 취소`
    : marquee ? `영역 선택 · 소자 ${selected.parts.length} · 도선 ${selected.wires.length}`
    : suggestion && !preview ? `연결 추천: ${suggestion.a} ↔ ${suggestion.b} · Enter 연결 · Esc 취소`
    : preview ? (suggestion ? `놓으면 ${suggestion.a} ↔ ${suggestion.b} 연결을 추천합니다` : "놓을 위치로 끌어 옮기세요")
      : wiring && wiring.mode !== "press" ? wireHint(wiring, aimedCheck)
        : wire ? `도선 선택 · ${wire.terminals.join(" – ")} · 원은 분기점, 사각형은 선분 이동 · 선을 끌면 새 가지 · Delete 삭제`
          : selectedCount > 1 ? `소자 ${selected.parts.length} · 도선 ${selected.wires.length} 선택${canTransform ? ` · ${transformHint}` : ""} · Delete 삭제 · Esc 해제`
            : selection?.type === "subcircuit" ? `${selectionName} 선택 · 더블클릭 안으로 · Enter 속성`
            : selection ? `${selectionName} 선택${partHint}${placementHint}`
              : `빈 곳 끌기 영역 선택 · 가운데 버튼 또는 Space+끌기 이동${resistorKey ? ` · ${resistorKey} 저항` : ""} · Ctrl+' 격자 보기 · Ctrl+Z 되돌리기`;

  const block = selection?.type === "subcircuit";
  const showGears = !preview && !wiring && !marquee && !panning && !ghost && selectedCount <= 1;
  const expandReason = block ? expandBlockReason(sheet, selection) : undefined;
  const blockActions = block ? [
    { id: "enter-block", label: "내부 보기", icon: null, group: "subcircuit", disabled: busy, run: () => enterBlock(selectedId) },
    { id: "export-block", label: "파일로 저장…", icon: null, group: "subcircuit", disabled: commandPending || switchingCircuit,
      run: () => exportSubcircuit(selection.definition, selectedId) },
    { id: "detach-block", label: "링크 끊기…", icon: null, group: "subcircuit", disabled: busy,
      run: () => openSubcircuitName({ op: "detachSubcircuit", id: selectedId }, selectedId) },
    { id: "expand-block", label: "펼치기", icon: null, group: "subcircuit", disabled: busy || Boolean(expandReason), disabledReason: expandReason,
      run: () => edit([{ op: "expandSubcircuit", id: selectedId }], { review: confirmShortedSources }) },
  ] : [];
  const selectionHelp = Boolean(selection && helpInfo(selection.type));
  // Without an anchor of its own, the help stays clear of the part drawn on the sheet.
  const openHelp = anchor => setHelpOpen({ id: selectedId, type: selection.type, scope: sheet.scope, side: "left", anchor });
  // Whatever deselects or replaces the part ends its help, so it cannot come back on a later selection.
  // The help of a library tile ends with the library view.
  if (helpOpen && !(helpOpen.scope === sheet.scope && (helpOpen.id
    ? helpOpen.id === selectedId && helpOpen.type === selection.type : leftView === "library"))) setHelpOpen(null);
  const menu = [
    ...ac.actions,
    ...mapMenu.actions,
    ...blockActions,
    ...partStateActions(sheet.document.parts, selected.parts, catalog, busy, edit),
    ...recordingActions(sheet, selectedId, busy, edit),
    { id: "create-subcircuit", label: "서브회로로 만들기…", group: "subcircuit", visible: selected.parts.length > 0, disabled: busy, run: () => {
      const id = selected.parts.includes(extractAnchor.current) ? extractAnchor.current : selected.parts[0];
      openSubcircuitName({ op: "createSubcircuit", ids: selected.parts }, id);
    } },
    { id: "rotate", label: `회전 (${ROTATE_SHORTCUT})`, icon: null, group: "transform", visible: canTransform, disabled: busy, run: rotateSelection },
    { id: "mirror-h", label: "좌우 반전 (F)", icon: null, group: "transform", visible: canTransform, disabled: busy, run: () => mirrorSelection("horizontal") },
    { id: "mirror-v", label: "상하 반전 (Shift+F)", icon: null, group: "transform", visible: canTransform, disabled: busy, run: () => mirrorSelection("vertical") },
    { id: "cut", label: "잘라내기 (Ctrl+X)", icon: null, group: "clipboard", visible: selected.parts.length > 0, disabled: busy,
      run: () => afterPartValues(() => copySelection(selected.parts, true)) },
    { id: "copy", label: "복사 (Ctrl+C)", icon: null, group: "clipboard", visible: selected.parts.length > 0,
      run: () => copySelection(selected.parts) },
    { id: "paste", label: "붙여넣기 (Ctrl+V)", icon: null, group: "clipboard", disabled: busy,
      run: () => pasteFromMenu(menuGrid.current) },
    { id: "extract-variable", label: extractLabel, icon: null, group: "variables", visible: extraction.ids.length > 0,
      disabled: busy || Boolean(extraction.disabledReason), disabledReason: extraction.disabledReason, run: () => {
        const anchorId = extraction.ids.includes(extractAnchor.current) ? extractAnchor.current : extraction.ids[0];
        const anchor = svgRef.current?.querySelector(`[data-part="${CSS.escape(anchorId)}"]`);
        if (anchor) setExtractEdit({ ...extraction, anchor, anchorId, sheet });
      } },
    { id: "help", label: "도움말", icon: <Icon name="help" size={16} />, group: "help", visible: selectionHelp, run: () => openHelp() },
    { id: "auto-route", label: "이 네트 자동 배선으로 되돌리기", icon: null, group: "route", visible: Boolean(wire), disabled: busy,
      run: () => { setMenuWire(null); edit([{ op: "clearNetRoute", netId: wire.netId }]); } },
    { id: "delete", label: wire ? "도선 삭제" : "삭제 (Delete)", icon: null, group: "delete", danger: true, visible: selectedCount > 0, disabled: busy, run: () => { setMenuWire(null); edit(deleteSelection(selected)); } },
    { id: "grid", label: "격자 보기 (Ctrl+')", icon: <span aria-label={showGrid ? "켜짐" : "꺼짐"}>{showGrid ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowGrid(show => !show) },
    { id: "names", label: `이름 표시 (${NAME_VIEW_SHORTCUT})`, icon: <span aria-label={showNames ? "켜짐" : "꺼짐"}>{showNames ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowNames(show => !show) },
    { id: "values", label: `값 표시 (${VALUE_VIEW_SHORTCUT})`, icon: <span aria-label={showValues ? "켜짐" : "꺼짐"}>{showValues ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowValues(show => !show) },
    { id: "recording", label: `기록 표시 (${RECORDING_VIEW_SHORTCUT})`, icon: <span aria-label={showRecording ? "켜짐" : "꺼짐"}>{showRecording ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowRecording(show => !show) },
    // The run lookup can finish after the menu opens. Keep the editing actions in place.
    ...signalActions(sameFile(waveMenu?.file, file) ? waveMenu : null,
      (name, graphId) => perform(() => addCircuitSignal(adapter, waveMenu, name, graphId))),
  ];

  const markActivity = () => reportActivity.current?.();
  const sweepStatus = !ac.active && sweep.result && (sweep.active || !run) ? sweep.status : null;
  const footerHint = extractNotice?.sheet === sheet ? extractNotice.message
    : ac.picking ?? ac.previewHint ?? (ac.active ? "AC 스윕 · " + ac.hint
    : sweep.active ? (sweep.result.running.length ? "스윕 · 조건 " + (sweep.result.running[0] + 1) + "의 진행률" : "스윕")
    : sweepPanel && sweepWide ? "파라미터 스윕" : variablesCoverCanvas ? "변수 · Enter 적용 · Shift+Enter 줄바꿈 · Esc 취소"
    : partEdit?.id ? `${partEdit.id} 편집 중 · Enter나 닫기로 적용, Esc로 취소` : hint);
  const clearRouteNotice = () => { if (routeNotice) setRouteNotice(null); };
  const clearExtractionNotice = () => { clearRouteNotice(); if (extractNotice) setExtractNotice(null); };
  return <FieldCommits.Provider value={inputCommits}><RefusedDrafts.Provider value={valueDrafts}><ui.ScreenLayout fillHeight
    details={`${fileName(file)}${dirty ? " · 저장하지 않은 변경" : ""}`}
    status={runReason?.label ? <ui.Status tone="warning" label={runReason.label} /> : undefined}
    actions={<div onPointerDownCapture={clearRouteNotice} onKeyDownCapture={clearRouteNotice} onFocus={markActivity} onPointerDown={markActivity} onKeyDown={markActivity}
      style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-1)", minWidth: 0 }}>
      {circuitActions}
      <ui.Button disabled={commandPending || switchingCircuit || Boolean(pendingDisk)} onClick={save}>저장</ui.Button>
      {/* Leaving a refused field submits it again. That must not disable the button under the click. */}
      <ui.Button disabled={!valueDrafts.last() && (busy || (!partEdit && !history.length))} title="Ctrl+Z"
        onPointerDown={() => {
          // Leaving an unsubmitted field applies it first. A second click undoes that edit.
          submittingUndo.current = !!partEdit && !valueDrafts.last() && document.activeElement?.hasAttribute("data-circuit-draft");
        }}
        onClick={event => { if (!event.detail || !submittingUndo.current) restoreEdit("undo"); }}>되돌리기</ui.Button>
      <ui.Button disabled={(busy && !partEdit) || !redoHistory.length} title="Ctrl+Y / Ctrl+Shift+Z" onClick={() => restoreEdit("redo")}>다시 실행</ui.Button>
      <ui.Button disabled={busy || !file} onClick={() => withCommittedInputs(() => ac.open("step"))}>계단 응답</ui.Button>
      <div style={{ display: "flex", alignItems: "center" }}>
        <ui.Button ref={settingsButton} aria-label="실행 설정" aria-haspopup="dialog" {...settingsTrigger}
          title={currentInspection?.stepGuidance?.coarse ? "해석 간격이 큽니다" : "해석 간격 · 종료 시각"}
          style={{ borderStartEndRadius: 0, borderEndEndRadius: 0, fontVariantNumeric: "tabular-nums",
            ...(currentInspection?.stepGuidance?.coarse && { color: "var(--id-color-warning)", borderColor: "currentColor" }) }}>
          <Icon name="clock" size={15} />
          {resolved ? ["timeStep_s", "stopTime_s"].map(key => formatSI(resolved[key], { unit: "s" })).join(" · ") : "실행 설정"}
        </ui.Button>
        <RunButton ui={ui} display={display}
          disabled={commandPending || switchingCircuit || (running || sweep.active || ac.active ? !display.visible || display.stopping : Boolean(pendingDisk || runReason))}
          title={runReason?.detail} aria-describedby={runReason ? "litzsim-run-reason" : undefined}
          onPointerDown={event => {
            beginPress(event);
            valueField.current = document.activeElement?.closest("[data-left-view='variables'] [data-variable-field='value']");
          }}
          onKeyDown={beginPress}
          onClick={runFromValue} />
      </div>
      <span style={{ ...ellipsis, flex: "0 0 7rem", fontVariantNumeric: "tabular-nums" }}
        title={blocked?.text ?? sweepStatus?.label ?? display.finish}>
        {blocked ? <span aria-hidden="true"><ui.Status tone="warning" label={blocked.action + " 안 함"} /></span>
          : sweepStatus && <ui.Status {...sweepStatus} label={sweep.active
            ? sweep.result.completed + " / " + sweep.result.values.length : sweepStatus.label} />}
        <RunStatus ui={ui} run={shownRun} display={{ ...display, finish: !blocked && !sweepStatus && display.finish &&
          <span data-run-finish="" style={{ ...ellipsis, maxWidth: "calc(7rem - 2 * var(--space-3))" }}>{display.finish}</span> }} />
      </span>
      <ui.Button title="파형 화면을 옆에 엽니다. 실행이 끝나면 그 화면이 새 결과로 바뀝니다. 탭 메뉴에서 새 창으로 옮길 수 있습니다."
        data-open-waveform="" style={{ width: "5.25rem" }} onClick={() => perform(() => showWaveform(latest.current.storage.file))}>
        {run?.state === "completed" || sweep.result?.rows.some(row => row.runId) ? "파형 보기" : "파형"}</ui.Button>
    </div>}>
    <ui.Notifications items={[...editorNotices(error, run, start, language), ...[pasteInfo, transferNotice, movedNotice].filter(Boolean)]} />
    {diskProblem && <ui.InPlaceStatus tone="error">{diskProblem}</ui.InPlaceStatus>}
    {pendingDisk && <ui.InPlaceStatus>
      <div>디스크의 회로가 바뀌었습니다. 어느 버전을 사용할까요?</div>
      <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-2)" }}>
        <ui.Button disabled={circuitActionPending}
          onClick={() => afterPartValues(() => perform(() => refreshDisk({ reload: true })))}>다시 불러오기</ui.Button>
        <ui.Button disabled={busy} onClick={() => perform(() => {
          const current = latest.current.storage;
          if (current.pendingDisk === pendingDisk) {
            updateStorage({ ...current, disk: { ...pendingDisk, confirmOverwrite: true }, pendingDisk: null });
          }
        })}>내 변경 유지</ui.Button>
      </div>
    </ui.InPlaceStatus>}
    <section ref={screenRoot} aria-label="LitzSim 회로 편집기" style={styles.body}
        onPointerDownCapture={clearExtractionNotice} onKeyDownCapture={clearExtractionNotice}
        onKeyDown={onKeyDown} onKeyUp={onKeyUp} onPaste={onPaste}>
        <div ref={frameRef} style={styles.frame} onScroll={() => {
          if (shown.current && scrollRef.current?.clientWidth) shown.current.left = scrollRef.current.getBoundingClientRect().left;
        }}>
          <nav aria-label="편집기 보기" style={styles.rail} data-editor-rail="">
            {Object.entries(LEFT_VIEWS).map(([id, label]) => <ui.Button key={id} type="button" variant="ghost"
              className="activity-bar-item" aria-label={label} aria-pressed={leftView === id}
              data-selected={leftView === id || undefined} title={id === "library" ? label + " (" + PANEL_SHORTCUTS.library + ")" : label}
              style={leftView === id ? { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" } : undefined}
              onClick={() => toggleView(id)}>
              <span className="activity-bar-icon"><Icon name={id} /></span>
              <span className="activity-bar-label">{label}</span>
            </ui.Button>)}
          </nav>
          {leftView === "library" && <aside ref={leftPanelRef} id={leftPanelId} aria-label="부품 라이브러리" data-left-view="library" data-panel="library"
            style={{ ...leftPanelStyle, overflow: "hidden" }}>
            <div style={{ ...styles.libraryHead, justifyContent: "space-between" }}>
              <h3 style={{ margin: 0 }}>부품</h3>
              <ui.Button type="button" size="sm" variant="ghost" aria-pressed={settingKeys}
                onClick={() => {
                  if (!settingKeys) loadKeys();
                  setSettingKeys(value => !value);
                }}>{settingKeys ? "설정 닫기" : "단축키 설정"}</ui.Button>
            </div>
            {settingKeys ? <>
              {keyError && <div role="alert">{keyError}</div>}
              <ShortcutList ui={ui} table={shortcuts} save={saveKeys} status={keyStatus} />
            </> : <>
            <div style={styles.libraryHead}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <ui.Input value={query} placeholder="부품 검색" aria-label="부품 검색" onChange={event => setQuery(event.target.value)} />
              </div>
              <button type="button" style={{ ...styles.iconButton, opacity: searching ? 0.4 : 1, cursor: searching ? "default" : "pointer" }}
                disabled={searching} aria-label={foldAllLabel} data-library-fold-all=""
                title={searching ? "검색 중에는 맞는 분류를 모두 펼쳐 보여 줍니다." : foldAllLabel}
                onClick={() => updatePanels(view => ({ collapsedGroups: toggleAllGroups(categories, view.collapsedGroups) }))}>
                <Icon name={allFolded ? "unfoldAll" : "foldAll"} size={16} />
              </button>
            </div>
            <nav aria-label="부품 분류 바로가기" style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-1)" }}>
              {CATEGORIES.map(group => <ui.Button key={group.id} type="button" size="sm" variant="ghost"
                style={{ paddingInline: "var(--space-1)" }} aria-label={group.label + " 분류로 이동"} title={group.label}
                onClick={() => showGroup(group.id)}><Icon name={group.id} /></ui.Button>)}
            </nav>
            <div style={{ ...styles.group, overflow: "auto", minHeight: 0 }}>
              {categories.map(group => renderLibraryGroup(group))}
              {!categories.length && <span style={{ fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" }}>맞는 부품이 없습니다.</span>}
            </div>
            </>}
          </aside>}
          {leftView === "measurements" && <aside ref={leftPanelRef} id={leftPanelId} aria-label="측정 신호" data-left-view="measurements"
            style={leftPanelStyle}>
            <MeasurementView key={file} ui={ui} sheet={sheet} recordings={recordings} busy={busy}
              jumpToPart={jumpToPart} edit={edit} setHover={setRecordingHover}
              loadSignals={path => Promise.all([queryPartWaves(path),
                adapter.call("inspect", { document: sheet.rootDocument, only: "recordedMeasurements" })])}
              addSignal={(targets, name, graphId) => perform(() => addCircuitSignal(adapter, targets, name, graphId))}
              configuredRecordings={configuredRecordings} revealTarget={revealTarget} />
          </aside>}
          {leftView === "variables" && <section ref={leftPanelRef} id={leftPanelId} aria-label="변수" data-left-view="variables"
            onFocusCapture={leavePartValues}
            style={{ ...leftPanelStyle, ...(variablesWide && { minWidth: variableWidth, flex: 1, borderRight: "none" }) }}>
            <VariablePanel key={JSON.stringify([file, sheet.scope])} ui={ui} sheet={sheet} adapter={adapter} wide={variablesWide}
              blockFields={{ history: scopeHistory, editValue, restoreVersion, partEdit, selectedId, save, restoreEdit }}
              drafts={variableDrafts} changeDraft={changeVariableDraft} history={history}
              panels={panels} updatePanels={updatePanels} selection={variableSelection} setSelection={setVariableSelection}
              returning={variableReturn} returned={() => setVariableReturn(null)}
              togglePlacement={() => { setWidthPreview(null); setVariablesWide(wide => !wide); }}
              disabled={switchingCircuit} edits={variableEdits} jumpToPart={jumpToPart} />
          </section>}
          {leftView === "ac" && <section ref={leftPanelRef} id={leftPanelId} aria-label="AC 스윕" data-left-view="ac"
            style={{ ...leftPanelStyle, minWidth: 200, fontSize: "var(--font-size-sm)" }}>
            <AcLoops key={file} {...{ ui, adapter, sheet, ac }} start={startAcSweep} open={() => ac.open("bode")}
              disabled={running || sweep.active || commandPending || switchingCircuit || Boolean(pendingDisk || runReason)} />
          </section>}
          {sweepPanel && <section ref={leftPanelRef} id={leftPanelId} aria-label="스윕" data-left-view="sweep"
            style={{ ...leftPanelStyle, minWidth: 392, fontSize: "var(--font-size-sm)",
              ...(sweepWide && { flex: 1, borderRight: "none" }) }}>
            <SweepPanel key={file} ui={ui} adapter={adapter} sheet={sheet} file={file} sweep={sweep} wide={sweepWide}
              togglePlacement={() => { setWidthPreview(null); setSweepWide(wide => !wide); }}
              disabled={running || ac.active || commandPending || switchingCircuit || Boolean(pendingDisk || runReason)}
              start={startSweep} apply={applySweep} open={showWaveform} runId={run?.runId} />
          </section>}
          {leftView && !variablesCoverCanvas && <LeftPanelResize key={leftView} label={LEFT_VIEWS[leftView]} panelId={leftPanelId}
            panelRef={leftPanelRef} frameRef={frameRef} stageRef={stageRef} previewWidth={setWidthPreview}
            saveWidth={width => updatePanels(() => ({ [widthKey]: width }))} />}
          <div ref={stageRef} style={variablesCoverCanvas ? { display: "none" } : { ...styles.stage,
            ...sheet.scope && { flexDirection: "column" }, ...leftView === "ac" && { minWidth: 245 } }}>
          {sheet.scope && <CircuitPath ui={ui} trail={sheet.trail} onNavigate={navigate} />}
          <ui.ContextMenu actions={menu} trigger={
            <div ref={scrollRef} tabIndex={0} role="application" aria-label="회로도 편집 영역"
              style={{ ...styles.canvas, cursor: panning ? "grab" : undefined }}
              onContextMenuCapture={onDrawingMenu}
              onPointerOver={event => {
                const id = event.target.dataset.part;
                if (id && sheet.document.parts[id]?.type === "subcircuit") setHoverBlock(id);
              }}
              onPointerOut={event => { if (event.target.dataset.part === hoverBlock) setHoverBlock(null); }}
              onScroll={event => {
                const last = shown.current;
                if (last && last.scrollLeft !== event.currentTarget.scrollLeft) {
                  last.scrollLeft = event.currentTarget.scrollLeft;
                  last.fraction = 0;
                }
              }}
              onPointerLeave={() => { pointer.current = null; setHoverSegment(null); }}>
              <div style={{ position: "relative", width: scaled(view.width), height: scaled(view.height) }}>
                <Schematic acMarkers={!ac.markers?.preview && tuning?.site && tuning.revision === sheet.revision
                  ? { trail: sheet.trail, selection: { site: tuning.site, signals: {}, selected: {} } }
                  : marker} layout={drawnSheet.layout} handles={handles} contextNet={contextNet} check={check}
                  tuningId={tuning && tuning.revision === sheet.revision && sameFile(tuning.file, file)
                    ? tuningPart(tuning.blockId, sheet.trail) : undefined}
                  limitedIds={limitedSymbols(limitedBlocks(limitedRun).filter(item => limitsOpen || item.untilEnd), sheet.trail)}
                  helpId={helpOpen && !helpOpen.anchor ? helpOpen.id : undefined} helpRef={setHelpTarget}
                  selectedLabelId={selection?.type === "label" ? selectedId : undefined} variableBlock={variableBlock}
                  view={view} zoom={zoom} svgRef={svgRef} selectedIds={selected.parts} diagnosticParts={diagnosticParts} pendingPin={wiring?.source.pin}
                  hoverSegment={preview || wiring ? null : hoverSegment} selectedWires={selectedWires} showGrid={showGrid} showNames={showNames} showValues={showValues} marquee={marquee}
                  recordings={recordings} recordingHover={recordingHover} showRecording={showRecording}
                  yielding={pendingYield?.changes.filter(c => c.scope === (sheet.scope ?? null)).map(c => c.netId)}
                  preview={preview} ghost={ghost} suggestion={check ? null : suggestion}
                  wiring={wiring?.mode === "press" ? null : wiring} verdict={aimedCheck && (aimedCheck.ok ? "ok" : "refused")} joined={aimedCheck?.ok ? aimedCheck : null}
                  onSegmentDown={onSegmentDown}
                  onSymbolDown={onSymbolDown} onPinDown={onPinDown}
                  onBackgroundDown={onBackgroundDown} onPointerStart={onPointerStart}
                  onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={onPointerCancel}
                  onClick={onSchematicClick} onEditLabel={openNameEdit} />
                {showGears && sheet.layout.symbols.filter(symbol => sheet.document.parts[symbol.id]?.type === "subcircuit")
                  .map(symbol => <BlockGear key={symbol.id} symbol={symbol} scaled={scaled} view={view} open={partEdit?.id === symbol.id}
                    visible={hoverBlock === symbol.id || selectedId === symbol.id} enter={() => setHoverBlock(symbol.id)} leave={() => setHoverBlock(null)} toggle={() => toggleEdit(symbol.id)} />)}
                {suggestion && !preview && <div style={{ ...styles.hint, left: scaled(suggestion.to[0] - view.x) + 12, top: scaled(suggestion.to[1] - view.y) + 12 }}>
                  <ui.Button size="sm" disabled={busy} onClick={acceptSuggestion}>{`${suggestion.a} ↔ ${suggestion.b} 연결 (Enter)`}</ui.Button>
                </div>}
              </div>
            </div>} />
            {quickInsert && <div role="dialog" aria-label="빠른 소자 삽입" style={{
              ...styles.quickInsert, width: quickWidth, maxWidth: "100%", maxHeight: quickHeight,
              left: `clamp(0px, ${quickInsert.x}px, 100% - ${quickWidth}px)`,
              top: Math.max(0, Math.min(quickInsert.y, canvasSize[1] - quickHeight)),
            }} onKeyDown={onQuickInsertKey} onBlur={event => {
              if (!event.currentTarget.contains(event.relatedTarget)) setQuickInsert(null);
            }}>
              <input autoFocus aria-label="삽입할 소자 검색" placeholder="소자 검색" value={quickInsert.query}
                onChange={event => setQuickInsert(current => ({ ...current, query: event.target.value, index: 0 }))} />
              <div style={{ ...styles.libraryGrid, overflow: "auto" }}>
                {quickParts.map((part, index) => <PartTile key={part.definition ?? tileId(part)} part={part} preview={previews[tileId(part)]}
                  tabIndex={-1} data-quick-index={index} aria-pressed={index === quickInsert.index}
                  style={{ cursor: "pointer", outline: index === quickInsert.index ? "2px solid var(--id-color-interaction)" : undefined,
                    outlineOffset: -2 }} onMouseDown={event => event.preventDefault()} onClick={() => insertQuickPart(part)} />)}
              </div>
              {!quickParts.length && <span role="status">검색 결과 없음</span>}
            </div>}
            {clockChoice?.mark && <span key={clockChoice.mark.join()} ref={setClockMark} aria-hidden="true"
              style={{ position: "absolute", left: clockChoice.mark[0], top: clockChoice.mark[1], width: 1, height: 1 }} />}
            <div role="toolbar" aria-label="확대" style={styles.zoom}>
              <ui.Button size="sm" variant="ghost" aria-label="축소" title="축소 (-)" onClick={() => zoomCenter(1 / ZOOM.step)}>−</ui.Button>
              <span style={styles.zoomValue} data-zoom={zoom}>{`${Math.round(zoom * 100)}%`}</span>
              <ui.Button size="sm" variant="ghost" aria-label="확대" title="확대 (+)" onClick={() => zoomCenter(ZOOM.step)}>+</ui.Button>
              <ui.Button size="sm" variant="ghost" title="전체 보기 (Home, Ctrl+0)" onClick={fitAll}>전체 보기</ui.Button>
            </div>
          </div>
        </div>
        <footer style={styles.status} aria-live={blocked ? undefined : "polite"}>
          {info && <strong>이 정의를 쓰는 곳 {info.usedBy.length}개</strong>}
          {blocked ? <span role="status" data-run-blocked="" style={styles.shortHint} title={blocked.text}>{blocked.text}</span>
          : notice ? <span data-hint="" style={{ display: "flex", minWidth: 0, whiteSpace: "pre" }}>
            {pendingYield && "놓으면 "}<span title={notice.label} style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{notice.label}</span>{notice.action}
          </span> : <span data-hint="" style={styles.shortHint} title={footerHint}>{footerHint}</span>}
          {appliedStep && <span style={ellipsis} title={appliedStep}>{appliedStep}</span>}
          <span style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
            {issues && <span style={{ color: "var(--id-color-warning)" }}>{issues}</span>}
            {runReason && <span id="litzsim-run-reason" style={{ overflowWrap: "anywhere" }}>{runReason.detail}</span>}
            {locatedPart(sheet.rootDocument, errorPart) &&
              <ui.Button size="sm" variant="ghost" onClick={() => revealTarget(errorPart)}>{run.error.targetId} 보기</ui.Button>}
            {warningParts.map(id => locatedPart(sheet.rootDocument, id) &&
              <ui.Button key={id} size="sm" variant="ghost" onClick={() => revealTarget(id)}>{id} 보기</ui.Button>)}
          </span>
          <LimitLine ui={ui} run={limitedRun} open={limitsOpen} setOpen={setLimitsOpen} reveal={revealTarget} />
          <RunTime run={shownRun} display={display} />
          <ConnectionWarnings ui={ui} layout={sheet.layout} parts={sheet.document.parts} jump={jumpToPart} />
        </footer>
    </section>
    {leftView === "library" && definitionInUse?.anchor.isConnected && <DefinitionInUsePopover ui={ui} problem={definitionInUse}
      onClose={() => setDefinitionInUse(null)} />}
    {subcircuitNameEdit && <SubcircuitNamePopover ui={ui} session={subcircuitNameEdit}
      onApply={name => applySubcircuitName(subcircuitNameEdit, name)} onClose={focus => closePopover(setSubcircuitNameEdit, focus)} />}
    {clockChoice && <ClockTargetPopover ui={ui} session={clockChoice}
      anchor={clockChoice.mark ? clockMark : svgRef.current?.querySelector(`[data-part="${CSS.escape(clockChoice.part)}"]`)}
      onClose={focus => closePopover(setClockChoice, focus)} />}
    {importSubcircuit && <ImportSubcircuitDialog ui={ui} session={importSubcircuit}
      onApply={name => confirmImport(importSubcircuit, name)} onClose={() => setImportSubcircuit(null)} onPick={pickReplacement} />}
    {nameEdit && <NamePopover key={nameEdit.id} ui={ui} anchor={nameEdit.anchor} drawing={scrollRef.current}
      part={sheet.document.parts[nameEdit.id]} type={nameEdit.type} value={nameEdit.value} side={nameEdit.side}
      count={sheet.layout.labelCounts?.[nameEdit.id]}
      checkMerge={text => adapter.call("labelRenameMerges", { ...scopedRequest(sheet), partId: nameEdit.id, text })}
      rename={(value, all, side, showName) => nameEdit.type === "label" ? editLabelText(nameEdit.id, value, nameEdit.revision, all)
        // The side applies under the old name, so one undo restores both.
        : rename(nameEdit.id, value, [
          ...side === nameEdit.side ? [] : [{ op: "setParameter", id: nameEdit.id, key: "side", value: side }],
          ...showName === (sheet.document.parts[nameEdit.id].showName !== false) ? [] : [{ op: "setShowName", id: nameEdit.id, show: showName }],
        ])}
      close={() => setNameEdit(current => current === nameEdit ? null : current)} />}
    {transferPart && <TransferFunctionDialog key={transferEditId} ui={ui} id={transferEditId}
      variables={sheet.layout.variables}
      part={transferPart} display={sheet.layout.transferFunctions[transferEditId]}
      context={{ adapter, ...scopedRequest(sheet), revision: sheet.revision }} disabled={busy}
      commit={editTransferDraft} onClose={() => setTransferEditId(null)} />}
    {extractEdit && <ExtractVariablePopover ui={ui} session={extractEdit} canvas={scrollRef.current}
      anchor={sheet.document.parts[extractEdit.anchorId] ? extractEdit.anchor : scrollRef.current}
      stale={extractEdit.sheet !== sheet} apply={(field, name) => editExtraction(extractEdit, field, name)}
      close={restoreFocus => closeExtraction(extractEdit, restoreFocus)} />}
    {helpOpen && <PartHelpPopover ui={ui} anchor={helpOpen.anchor ?? helpTarget} side={helpOpen.side} type={helpOpen.type}
      info={helpInfo(helpOpen.type)} preview={previews[helpOpen.tile ?? helpOpen.type]}
      onClose={() => setHelpOpen(null)} />}
    {partEdit && <PartValuePopover session={partEdit} setTyping={setTyping} save={save}
      fields={{ ui, sheet, history: scopeHistory, restoreVersion, undoPending: pendingUndos > 0, busy: switchingCircuit, adapter, catalog,
        instances: currentInspection?.instances, onNewInput: startClockInput, stepGuidance: currentInspection?.stepGuidance, resolved,
        rename: (id, text) => rename(id, text, [], partEdit),
        edit: ops => trackAction(partEdit.commits, perform(() =>
          applyField(ops, { partSession: partEdit, fileLevel: !partEdit.id }))),
        editValue: (id, operations, onApplied) => editValue(id, operations, onApplied, partEdit),
      }} />}
  </ui.ScreenLayout></RefusedDrafts.Provider></FieldCommits.Provider>;
}
