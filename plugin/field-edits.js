import { duplicateVariableName, pruneVariableDrafts, renamedIds, sameVariableValue, updateVariableDraft } from "./rules.js";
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

export function opensNamePopover(type) {
  return ["label", "voltageProbe", "voltmeter", "ammeter"].includes(type);
}

export function canEditPartValues(type, selectionCount, suggestion, hasValues) {
  return selectionCount === 1 && !suggestion && hasValues && type !== "label" && type !== "transferFunction";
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
