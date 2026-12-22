import { duplicateVariableName, pruneVariableDrafts, renamedIds, sameVariableValue, updateVariableDraft, variableEdit } from "./rules.js";
import { ownEntry } from "./subcircuits.js";

/** Resolve queued field edits through accepted edits to the same working copy. */
export function queuedFieldOps(ops, document, history, current, scope) {
  if (scope !== current.sheet.scope) return null;
  const variablesOf = snapshot => (scope === undefined ? snapshot : ownEntry(snapshot.subcircuits, scope))?.variables ?? {};
  const before = history.at(-1) ?? document;
  const base = history.length ? current.history[history.length - 1]
    : current.history[0]?.previous ?? current.sheet.rootDocument ?? current.sheet.document;
  if (before !== base) return null;
  const intervening = current.history.slice(history.length).filter(entry => entry.scope === scope);
  const resolved = [];
  for (const op of ops) {
    let { id } = op;
    if (id === undefined) {
      let name = op.name;
      if (["setVariable", "removeVariable", "renameVariable"].includes(op.op) && Object.hasOwn(variablesOf(document), name)) {
        for (const { next, variableRename } of intervening) {
          if (variableRename?.name === name) name = variableRename.newName;
          if (!Object.hasOwn(variablesOf(next), name)) return null;
        }
      } else if (op.op === "setVariable" && Object.hasOwn(variablesOf(current.sheet.rootDocument ?? current.sheet.document), name)) {
        // The new row is an insertion even though the core operation can also update.
        throw Object.assign(new Error(duplicateVariableName), { reason: "duplicateVariable" });
      }
      resolved.push(name === op.name ? op : { ...op, name });
      continue;
    }
    for (const { receipt } of intervening) {
      if (receipt.deleted.includes(id)) return null;
      [id] = renamedIds([id], receipt.renamed);
    }
    if (typeof op.value === "function") {
      resolved.push({ ...op, id, value: op.value(current.sheet.document.parts[id]?.parameters[op.key]) });
    } else resolved.push(id === op.id ? op : { ...op, id });
  }
  return resolved;
}

/** A confirmation from this field can arrive after the user has typed another draft. */
export function keepValueDraft(previous, current, ownEdit) {
  return previous.owner === current.owner && (Object.is(previous.value, current.value)
    || !!current.variableRename || (ownEdit && previous.restoreVersion === current.restoreVersion));
}

/** Keep a selected part's field instances through a rename. */
export function partFieldOwner(id, history) {
  for (let index = history.length - 1; index >= 0; index -= 1) {
    const { receipt } = history[index];
    if (receipt.created.includes(id)) return JSON.stringify([index, id]);
    id = Object.entries(receipt.renamed).find(([, to]) => to === id)?.[0] ?? id;
  }
  return id;
}

// Keep the input nodes (including focus and selection) when sorting moves a renamed row.
export function variableRowKeys(history, scope) {
  const keys = new Map();
  history.forEach(({ variableRename, scope: owner }, index) => {
    if (!variableRename || owner !== scope) return;
    const { name, newName } = variableRename;
    keys.set(newName, keys.get(name) ?? name);
    keys.set(name, "vacated-" + index);
  });
  return keys;
}

function moveVariableDraft(drafts, { name, newName }) {
  if (!drafts.has(name)) return drafts;
  const updated = new Map(drafts);
  const { base, draft, attempted, pending } = drafts.get(name);
  updated.delete(name);
  // Re-preview the value at its new path instead of carrying an error for the old name.
  if (draft !== undefined) updated.set(newName, { base, draft, attempted, pending });
  return updated;
}

/** Recalculation can happen while the user types or the row's edit waits in the queue. */
export function pruneVariableDraftsAfterEdit(drafts, variables, activeName, variableRename) {
  const moved = variableRename ? moveVariableDraft(drafts, variableRename) : drafts;
  let rebased = moved;
  for (const [name, draft] of moved) {
    if (name === undefined || (!variableRename && name !== activeName && !draft.pending)) continue;
    const current = ownEntry(variables, name);
    if (!current || sameVariableValue(draft.base, current)) continue;
    if (variableRename && Object.is(draft.base.value, current.value)) {
      // A rewritten reference is still the same value. Preview the untouched draft against the new names.
      rebased = updateVariableDraft(rebased, name, current, previous => ({ ...previous, failure: null, previewFailure: null }));
    } else if (Object.is(draft.base.source, current.source)) {
      rebased = updateVariableDraft(rebased, name, current, previous => ({ ...previous }));
    } else if (draft.rename !== undefined && draft.rename !== name) {
      // The value's blur can finish after typing has already begun in the name field.
      rebased = updateVariableDraft(rebased, name, current, ({ rename, renameError }) => ({ rename, renameError }));
    }
  }
  return pruneVariableDrafts(rebased, variables);
}
// Edits made during a merge lookup invalidate the submitted label draft.
export function labelDraftSubmission() {
  let version = 0;
  return {
    invalidate() { version += 1; },
    async check(preview, warningVisible) {
      const submitted = version;
      const result = (await preview) ?? {};
      if (version !== submitted || (result.merges && !warningVisible)) return null;
      return result;
    },
  };
}

export function labelSubmitKey(event) {
  if (event.key !== "Enter" || isComposing(event)) return;
  if (!event.repeat && event.target.type !== "checkbox") return;
  event.preventDefault();
  if (!event.repeat) event.currentTarget.requestSubmit();
}

export const PORT_TYPES = ["port", "inputPort", "outputPort"];

export function opensNamePopover(type) {
  return ["label", "voltageProbe", "voltmeter", "ammeter", ...PORT_TYPES].includes(type);
}

export function canEditPartValues(type, selectionCount, suggestion, hasValues) {
  return selectionCount === 1 && !suggestion && hasValues && type !== "label" && type !== "transferFunction";
}

// A second Enter submits the latest field even when it shares the first close
// request. Escape supersedes that request and ignores input while restoring.
export function partDismissals() {
  let pending;
  return (reason, submit, settle, finish) => {
    if (pending?.reason === "escape") return pending.result;
    if (reason !== "escape") {
      submit();
      if (pending) return pending.result;
    }
    const closing = { reason };
    pending = closing;
    closing.result = Promise.resolve().then(async () => {
      const accepted = await settle();
      return pending === closing && finish(accepted);
    }).finally(() => {
      if (pending === closing) pending = null;
    });
    return closing.result;
  };
}

export async function dismissPartValues(reason, apply, restore) {
  // A close with no specific reason still needs to preserve the user's draft.
  return reason === "escape" ? restore() : apply();
}

export function isComposing(event) {
  return event.nativeEvent.isComposing || event.keyCode === 229;
}

export function fieldKeys(submit, cancel) {
  return event => {
    if (isComposing(event)) return;
    if (event.key === "Enter") { event.preventDefault(); submit(event); }
    if (event.key === "Escape") cancel?.();
  };
}

// Tab in the new variable row's value field adds a filled row. An empty row keeps the usual
// Tab order. Shift+Tab returns to the name, and a key that ends a composition only ends it.
export function addRowKeys(submit, cancel, filled) {
  const keys = fieldKeys(submit, cancel);
  return event => {
    if (event.key === "Tab" && !event.ctrlKey && !event.altKey && !event.metaKey) {
      if (isComposing(event)) return event.preventDefault();
      if (filled && !event.shiftKey) {
        event.preventDefault();
        return submit(event);
      }
    }
    keys(event);
  };
}

/** Tab-separated name and value rows copied from a spreadsheet. A single row pastes as text. */
export function pastedVariableRows(text) {
  const rows = [];
  text.split(/\r\n|\n|\r/).forEach((row, index) => {
    if (!row.trim()) return;
    const cells = row.split("\t").map(cell => cell.trim());
    while (cells.length > 2 && !cells.at(-1)) cells.pop();
    rows.push({ line: index + 1, name: cells[0], value: cells[1] ?? "", extra: cells.length > 2 });
  });
  return rows.length > 1 ? rows : null;
}

/** Check every pasted row against the table and the rows above it before anything is added. */
export function pastedVariableEdits(variables, rows) {
  const names = { ...variables };
  const problems = [];
  const ops = [];
  for (const { line, name, value, extra } of rows) {
    const { op, nameError, valueError } = variableEdit(names, undefined, name, value);
    const message = extra ? "이름과 수식/값 두 칸만 붙여넣으세요." : nameError || valueError;
    if (message || !op) problems.push({ line, name, message: message || "변수 이름을 입력하세요." });
    else {
      names[op.name] = {};
      ops.push(op);
    }
  }
  return { ops, problems };
}

export function pastedRowsText(problems) {
  return ["붙여넣은 변수를 추가하지 않았습니다.",
    ...problems.map(({ line, name, message }) => `${line}번째 줄${name ? ` (${name})` : ""}: ${message}`)].join("\n");
}

/** The value of a cleared field, or the reason it needs one. `null` restores an optional value. */
export function clearedValue({ optional, auxiliary, default: value }) {
  if (optional) return null;
  if (auxiliary && value !== undefined) return value;
  throw Object.assign(Error("값이 비어 있습니다."), { blank: true });
}

/** Why a command stopped: the parts and the value that has to be fixed first. */
export function refusedText(action, ids, { label, blank }) {
  const shown = ids.length > 3 ? `${ids.slice(0, 3).join(", ")} 외 ${ids.length - 3}개` : ids.join(", ");
  return `${action} 안 함 · ${[shown, label].filter(Boolean).join(" ")}: ${blank ? "비어 있음" : "입력 오류"}`;
}

/** The current parts of a field's owners as `[{ id, values }]`, or null once one is gone. */
export function ownedParts(owners, document, history) {
  if (!owners) return [{ values: document.simulation }];
  const ids = Object.keys(document.parts);
  const found = owners.map(owner => ids.find(id => partFieldOwner(id, history) === owner));
  return found.includes(undefined) ? null : found.map(id => ({ id, values: document.parts[id].parameters }));
}

/**
 * Drafts by field, kept while a submission waits and after it is refused. A refused draft outlives
 * its field, so a command that uses the confirmed values can stop and return to it. `changed` runs
 * after any draft here may have been settled.
 */
export function refusedDrafts(changed = () => {}) {
  const sources = new Map();
  const refused = source => sources.get(source.key) === source && Boolean(source.draft && source.feedback?.problem);
  const list = () => [...sources.values()].filter(refused);
  const discard = source => {
    source.draft = source.feedback = null;
    sources.delete(source.key);
    source.publish?.(null, null);
    changed();
  };
  return {
    open: key => sources.get(key) ?? { key, draft: null, feedback: null, applied: null },
    hold: source => { sources.set(source.key, source); },
    settle(source) {
      if (!source.draft && sources.get(source.key) === source) sources.delete(source.key);
      changed();
    },
    refused, discard,
    first: () => list()[0],
    last: () => list().at(-1),
    clear() { for (const source of [...sources.values()]) discard(source); },
    /** Drops refused drafts whose part is gone or whose confirmed value is no longer the one refused. */
    prune(document, history, variableRename) {
      for (const source of list()) {
        const parts = ownedParts(source.info.owners, document, history);
        const current = parts && source.info.confirm(parts);
        if (parts && (variableRename || source.seen === undefined)) source.seen = current;
        if (current !== source.seen) discard(source);
      }
    },
  };
}

// A field may change owner while its submission is still queued. Only the current
// owner can publish changes to the visible draft and its validation feedback.
// `confirmed.info` describes the field: its owners, name, label and `confirm`, which reads the
// comparable confirmed value.
export function valueDraft(confirmed, fieldCommit, publish, store = refusedDrafts()) {
  const open = ({ owner, info }) => Object.assign(store.open(JSON.stringify([info?.owners ?? owner ?? null, info?.name])), { publish });
  let sourceField = open(confirmed);
  function change(text, value) {
    sourceField.draft = text === null ? null : { text, value };
    sourceField.feedback = null;
    publish(sourceField.draft, null);
    fieldCommit.clear();
    store.settle(sourceField);
  }
  function sync(current, document) {
    const previous = confirmed;
    confirmed = current;
    // A reused panel field gets a new owner. Work already queued retains its original draft record.
    if (previous.owner !== current.owner) {
      sourceField.publish = null;
      sourceField = open(current);
      publish(sourceField.draft, sourceField.feedback);
      fieldCommit.clear();
    } else if (!keepValueDraft(previous, current, sourceField.applied === document)) change(null);
  }

  function submit(editValue, operations) {
    const source = sourceField;
    const { info } = confirmed;
    const requested = source.draft;
    if (!requested) return;
    source.info = info;
    store.hold(source);
    return fieldCommit.run(async () => {
      // Target validation can fail before the edit reads the draft.
      let submitted = requested;
      const result = await editValue((values, id) => {
        submitted = source.draft;
        if (info?.confirm) source.seen = info.confirm(Array.isArray(id) ? id.map((id, index) => ({ id, values: values[index] })) : [{ id, values }]);
        return submitted ? operations(submitted.text, values, id, submitted.value) : [];
      }, document => { source.applied = document; });
      if (submitted && source.draft === submitted) {
        source.feedback = result;
        if (!result?.problem) source.draft = null;
        source.publish?.(source.draft, result);
      }
      if (info) info.blank = Boolean(result?.problem?.blank);
      store.settle(source);
      return !result?.problem;
    }, info);
  }
  return { change, submit, sync, hasDraft: () => sourceField.draft !== null, initial: sourceField };
}
