import {
  duplicateVariableName, editsVariable, pruneVariableDrafts, renamedIds, sameVariableValue, updateVariableDraft, variableEdit,
} from "./rules.js";
import { formulaNames, formulaProblem, refusedName, variableNameProblem } from "./formula.js";
import { scalarInput } from "./parts.js";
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
  if (draft !== undefined || pending) updated.set(newName, { base, draft, attempted, pending });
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
    } else if (draft.pending || Object.is(draft.base.source, current.source)) {
      // An edit of this variable was accepted while its draft waits or has moved on. The text stays
      // until `variableSubmissions` sees that edit's outcome, now against the new value.
      rebased = updateVariableDraft(rebased, name, current, previous => ({ ...previous }));
    } else if (draft.rename !== undefined && draft.rename !== name) {
      // The value's blur can finish after typing has already begun in the name field.
      rebased = updateVariableDraft(rebased, name, current, ({ rename, renameError }) => ({ rename, renameError }));
    }
  }
  return pruneVariableDrafts(rebased, variables);
}

/**
 * Submits variable drafts. `pending` in a draft holds its edits still waiting for the core, so the
 * outcome reaches the draft after a rename, a view change or more typing in the same field.
 * `store` is the circuit's drafts, `snapshot` what the edit was typed against, `apply` resolves to
 * `{ variables }` or `{ problem }`, and `track` makes toolbar commands wait for the outcome.
 */
export function variableSubmissions({ store, snapshot, apply, track }) {
  const lastText = (name, draft, field) => draft.pending?.findLast(edit => edit.field === field)?.text
    ?? (field === "name" ? name : String(draft.base.source));
  const textOf = (name, draft, field) => field === "name" ? draft.rename ?? name : draft.draft ?? lastText(name, draft, field);
  const change = (name, update) => store.update(drafts => drafts.has(name)
    ? updateVariableDraft(drafts, name, drafts.get(name).base, update) : drafts);

  function settle(edit, problem) {
    const found = [...store.get()].find(([, draft]) => draft.pending?.includes(edit));
    if (!found) return;
    const [name] = found;
    change(name, ({ pending, ...draft }) => {
      const rest = pending.filter(other => other !== edit);
      const next = rest.length ? { ...draft, pending: rest } : draft;
      // Newer text, or a newer edit of the same field, owns what the field shows.
      if (rest.some(({ field }) => field === edit.field)) return next;
      if (name === undefined) {
        if (draft.newName.trim() !== edit.newName || draft.draft !== edit.text) return next;
        // The current variables already supply the duplicate error.
        return problem ? { ...next, failure: problem.reason === "duplicateVariable" ? null : { problem, action: "edit" } } : undefined;
      }
      if (edit.field === "name") {
        if (draft.rename !== edit.text) return next;
        return problem ? { ...next, renameError: variableNameProblem(problem) } : { ...next, rename: undefined, renameError: undefined };
      }
      if (draft.draft !== edit.text) return next;
      if (problem) return { ...next, failure: { problem, action: "edit" } };
      const { rename, renameError } = draft;
      return { ...(rename !== undefined && { rename, renameError }), ...(next.pending && { pending: next.pending }) };
    });
  }

  // Values submitted together become one edit, so they can refer to each other.
  function send(edits, ops) {
    for (const edit of edits) change(edit.name, draft => ({ ...draft, attempted: edit.field === "value" || draft.attempted,
      pending: [...draft.pending ?? [], edit] }));
    const outcome = apply(ops, snapshot()).then(result => {
      const { problem } = result;
      const at = problem && /\/variables\/([^/]+)$/.exec(problem.path ?? "")?.[1];
      const refused = problem && (edits.find(({ name, newName = name }) => problem.reason === "duplicateVariable"
        ? name === undefined : newName === at) ?? edits[0]);
      for (const edit of edits) {
        if (!problem || edit === refused) settle(edit, problem);
        else change(edit.name, ({ pending, ...draft }) => {
          const rest = pending.filter(other => other !== edit);
          return rest.length ? { ...draft, pending: rest } : draft;
        });
      }
      return result;
    });
    for (const edit of edits) edit.outcome = outcome;
    track(outcome);
    return outcome;
  }

  /** Submits one field. Resolves to the outcome, or undefined when there is nothing new to submit. */
  function submit(name, field) {
    const draft = store.get().get(name);
    if (!draft) return undefined;
    const text = textOf(name, draft, field);
    if (text === lastText(name, draft, field)) return undefined;
    if (field === "name") return send([{ name, field, text }], [{ op: "renameVariable", name, newName: text }]);
    if (!text.trim()) return void change(name, previous => ({ ...previous, attempted: true }));
    return send([{ name, field, text }], [{ op: "setVariable", name, value: scalarInput(text) }]);
  }

  /**
   * Submits every draft as it reads now, wherever it was left. A new variable counts once it has a
   * name and a value. Resolves to null once all are accepted, or to the variable to return to
   * (undefined for the new one) and why. `gone` means that no draft is left to show the reason.
   */
  async function submitAll() {
    const outcomes = [];
    const values = [];
    const renames = [];
    const blocked = [];
    for (const [name, draft] of store.get()) {
      if (name === undefined) {
        if (!editsVariable(name, draft)) continue;
        const { op } = variableEdit(snapshot().sheet.layout.variables, name, draft.newName, draft.draft);
        if (op) values.push({ name, newName: op.name, field: "value", text: draft.draft });
        else {
          blocked.push(name);
          change(name, previous => ({ ...previous, attempted: true }));
        }
        continue;
      }
      const text = textOf(name, draft, "value");
      if (text !== lastText(name, draft, "value")) {
        if (text.trim()) values.push({ name, field: "value", text });
        else {
          blocked.push(name);
          submit(name, "value");
        }
      } else if (draft.pending) outcomes.push(draft.pending.findLast(({ field }) => field === "value")?.outcome);
      if (textOf(name, draft, "name") !== lastText(name, draft, "name")) renames.push(name);
      else if (draft.pending) outcomes.push(draft.pending.findLast(({ field }) => field === "name")?.outcome);
    }
    if (values.length) outcomes.push(send(values, values.map(({ name, newName = name, text }) => ({ op: "setVariable", name: newName, value: scalarInput(text) }))));
    for (const name of renames) outcomes.push(submit(name, "name"));
    const refused = (await Promise.all(outcomes)).find(result => result?.problem);
    if (!refused && !blocked.length) return null;
    if (refused?.problem.reason === "duplicateVariable") blocked.push(undefined);
    const found = [...store.get()].find(([name, draft]) => draft.failure?.action === "edit" || draft.renameError || blocked.includes(name));
    return { name: found?.[0], gone: !found, problem: refused?.problem };
  }

  return { submit, submitAll };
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

// Tab in the value field of a new variable adds it once something is typed. An empty one keeps the
// usual Tab order. Shift+Tab returns to the name, and a key that ends a composition only ends it.
export function addVariableKeys(submit, cancel, filled) {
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

/**
 * `name = formula` lines, or null when the text is an ordinary paste. Text after # and blank
 * lines are ignored. With `cells`, name and value columns copied from a spreadsheet count too.
 */
export function pastedVariableRows(text, cells = false) {
  const lines = text.split(/\r\n|\n|\r/).map((source, index) => ({ line: index + 1, source: source.replace(/#.*/, "") }))
    .filter(({ source }) => source.trim());
  if (!lines.some(({ source }) => /^\s*[^\s=][^=]*=/.test(source)) && !(cells && lines.length > 1)) return null;
  return lines.map(({ line, source }) => {
    const equals = source.indexOf("=");
    if (equals >= 0) return { line, name: source.slice(0, equals).trim(), value: source.slice(equals + 1).trim() };
    const columns = source.split("\t").map(cell => cell.trim());
    while (columns.length > 2 && !columns.at(-1)) columns.pop();
    if (columns.length === 2) return { line, name: columns[0], value: columns[1] };
    return { line, name: columns.length > 2 ? columns[0] : "", value: "", problem: columns.length > 2
      ? "이름과 수식/값 두 칸만 붙여넣으세요." : "‘이름 = 수식’으로 쓰세요." };
  });
}

/** Compare every pasted row with the current variables before anything is applied. */
export function pastedVariableEdits(variables, rows) {
  const lines = new Map();
  const checked = rows.map(row => {
    const { line, name, value } = row;
    const current = ownEntry(variables, name);
    const first = lines.get(name);
    if (name && !first) lines.set(name, line);
    const problem = row.problem ?? (!name ? "변수 이름을 입력하세요." : first ? `${first}번째 줄에 같은 이름이 있습니다.`
      : !value ? "수식 또는 값을 입력하세요." : undefined);
    const op = { op: "setVariable", name, value: scalarInput(value) };
    const change = !current ? "added" : String(current.source) === String(op.value) ? "same" : "changed";
    return { ...row, op, change, problem, previous: current && String(current.source) };
  });
  return { rows: checked, variables, ops: checked.filter(({ problem, change }) => !problem && change !== "same").map(({ op }) => op) };
}

const STAND_IN = 1.2345;

/**
 * Ask the core about the whole paste, since rows can refer to later rows. It names one problem
 * at a time: a refused row gets a stand-in value so that the next refused row can be found.
 * A formula that reads a refused row can fail only because of the stand-in, so it is not blamed.
 * `preview` resolves to the core's problem, or nothing.
 */
export async function checkPastedEdits({ rows, ops, variables = {} }, preview) {
  const problems = new Map(rows.filter(row => row.problem).map(({ line, problem }) => [line, { message: problem }]));
  // References to a row that never reached `ops` would look undefined.
  let trial = [...ops, ...rows.filter(({ line, name, change }) => problems.has(line) && change === "added"
    && /^[A-Za-z_]\w*$/.test(name) && !ops.some(op => op.name === name)).map(({ op }) => ({ ...op, value: STAND_IN }))];
  const replaced = new Set(trial.filter(({ value }) => value === STAND_IN).map(({ name }) => name));
  // Rows whose real value is not known yet: the wrong ones and those that read them.
  const unknown = new Set(rows.filter(({ line }) => problems.has(line)).map(({ name }) => name));
  const sourceOf = name => String(trial.find(op => op.name === name)?.value ?? ownEntry(variables, name)?.source ?? "");
  const readsUnknown = (name, seen = new Set()) => formulaNames(sourceOf(name)).some(read => unknown.has(read)
    || (!seen.has(read) && readsUnknown(read, seen.add(read))));
  while (trial.length) {
    const problem = await preview(trial);
    if (!problem) break;
    const name = /\/variables\/(.*)$/.exec(problem.path ?? "")?.[1];
    const row = rows.find(row => row.name === name && row.change !== "same" && !problems.has(row.line));
    const { start, end } = problem.expression ?? {};
    const caused = name && !replaced.has(name) && readsUnknown(name)
      && (start === undefined || unknown.has(sourceOf(name).slice(start, end)));
    if (!caused && !row) return { problems, other: problems.size ? undefined : problem };
    unknown.add(name);
    if (!caused) {
      problems.set(row.line, refusedName(problem) ? { message: variableNameProblem(problem) }
        : formulaProblem(problem, String(row.op.value), name));
    }
    trial = trial.filter(op => op.name !== name);
    if (caused || !refusedName(problem)) {
      replaced.add(name);
      trial.push({ op: "setVariable", name, value: STAND_IN });
    }
  }
  return { problems };
}

// A field may change owner while its submission is still queued. Only the current
// owner can publish changes to the visible draft and its validation feedback.
export function valueDraft(confirmed, fieldCommit, publish) {
  let sourceField = { draft: null, applied: null };
  function change(text) {
    sourceField.draft = text === null ? null : { text };
    publish(sourceField.draft, null);
    fieldCommit.clear();
  }
  function sync(current, document) {
    const previous = confirmed;
    confirmed = current;
    // A reused panel field gets a new owner. Work already queued retains its original draft record.
    if (previous.owner !== current.owner) sourceField = { draft: null, applied: null };
    if (!keepValueDraft(previous, current, sourceField.applied === document)) change(null);
  }

  function submit(editValue, operations) {
    const source = sourceField;
    const requested = source.draft;
    if (!requested) return;
    return fieldCommit.run(async () => {
      // Target validation can fail before the edit reads the draft.
      let submitted = requested;
      const result = await editValue((values, id) => {
        submitted = source.draft;
        return submitted ? operations(submitted.text, values, id) : [];
      }, document => { source.applied = document; });
      if (submitted && source.draft === submitted) {
        if (!result?.problem) source.draft = null;
        if (sourceField === source) {
          publish(source.draft, result);
        }
      }
      return !result?.problem;
    });
  }
  return { change, submit, sync, hasDraft: () => sourceField.draft !== null };
}
