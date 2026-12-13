import { pruneVariableDrafts, renamedIds, sameVariableValue, updateVariableDraft } from "./rules.js";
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
      if ((op.op === "setVariable" || op.op === "removeVariable") && Object.hasOwn(variablesOf(document), op.name)
        && intervening.some(({ next }) => !Object.hasOwn(variablesOf(next), op.name))) return null;
      resolved.push(op);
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
    || (ownEdit && previous.restoreVersion === current.restoreVersion));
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

/** Recalculation can happen while the user types or the row's edit waits in the queue. */
export function pruneVariableDraftsAfterEdit(drafts, variables, activeName) {
  let rebased = drafts;
  for (const [name, draft] of drafts) {
    if (name === undefined || (name !== activeName && !draft.pending)) continue;
    const current = ownEntry(variables, name);
    if (current && Object.is(draft.base.source, current.source) && !sameVariableValue(draft.base, current)) {
      rebased = updateVariableDraft(rebased, name, current, previous => ({ ...previous }));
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
  if (event.key !== "Enter") return;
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
