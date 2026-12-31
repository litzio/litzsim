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
 * Sends every variable edit: a value, a name, an addition, a removal or a paste. `pending` in a
 * draft holds its edits still waiting for the core. They count as unsaved work, toolbar commands
 * wait for them, and a refusal reaches the draft after a rename, a view change or more typing.
 * `store` is the circuit's drafts, `snapshot` what the edit was typed against, `apply` resolves to
 * `{ variables }` or `{ problem }`, and `track` makes toolbar commands wait for the outcome.
 */
export function variableSubmissions({ store, snapshot, apply, track }) {
  const lastText = (name, draft, field) => draft.pending?.findLast(edit => edit.field === field)?.text
    ?? (field === "name" ? name : String(draft.base.source));
  const textOf = (name, draft, field) => field === "name" ? draft.rename ?? name : draft.draft ?? lastText(name, draft, field);
  const currentVariables = () => snapshot().sheet.layout.variables;
  const change = (name, update) => store.update(drafts => updateVariableDraft(drafts, name,
    drafts.get(name)?.base ?? ownEntry(currentVariables(), name), update));

  // What the outcome leaves in the draft. `explained` marks a refusal whose reason the draft shows.
  const settled = {
    name(edit, problem, draft) {
      if (draft.rename !== edit.text) return draft;
      if (!problem) return { ...draft, rename: undefined, renameError: undefined };
      edit.explained = true;
      return { ...draft, renameError: variableNameProblem(problem) };
    },
    value(edit, problem, draft) {
      if (draft.draft !== edit.text) return draft;
      if (problem) {
        edit.explained = true;
        return { ...draft, failure: { problem, action: "edit" } };
      }
      const { rename, renameError } = draft;
      return rename !== undefined ? { rename, renameError } : {};
    },
    // The fields emptied for the next variable. A refused one returns only if they still are.
    add(edit, problem, draft) {
      if (!problem) return draft;
      edit.explained = true;
      const { newName, text, op } = edit;
      if (draft.newName || draft.draft) {
        const notice = `${newName} = ${text}을(를) 추가하지 못했습니다. ${formulaProblem(problem, text, op.name).message}`;
        return { ...draft, notice: [draft.notice, notice].filter(Boolean).join(" ") };
      }
      edit.returned = true;
      // The current variables already supply the duplicate error.
      return { ...draft, newName, draft: text, attempted: true,
        failure: problem.reason === "duplicateVariable" ? null : { problem, action: "edit" } };
    },
    remove(edit, problem, draft) {
      if (!problem) return draft;
      edit.explained = true;
      return { ...draft, failure: { problem, action: "delete" } };
    },
    // The review checks the rows again, against the circuit that refused them.
    paste(edit, problem, draft) {
      const { pasted } = draft;
      if (!problem) return pasted === edit.rows ? { ...draft, pasted: undefined } : draft;
      return pasted && pasted !== edit.rows ? draft : { ...draft, pasted: [...edit.rows] };
    },
  };

  function settle(edit, problem) {
    const found = [...store.get()].find(([, draft]) => draft.pending?.includes(edit));
    if (!found) return;
    [edit.at] = found;
    change(edit.at, ({ pending, ...draft }) => {
      const rest = pending.filter(other => other !== edit);
      // A newer edit of the same name or value owns what the field shows.
      const superseded = ["name", "value"].includes(edit.field) && rest.some(({ field }) => field === edit.field);
      const next = superseded ? draft : settled[edit.field](edit, problem, draft);
      return rest.length ? { ...next, pending: rest } : next;
    });
  }

  // Values submitted together become one edit, so they can refer to each other.
  function send(edits, ops = edits.map(({ op }) => op)) {
    for (const edit of edits) change(edit.name, draft => ({
      ...edit.field === "add" ? { pasted: draft.pasted } : draft,
      ...edit.field === "value" && { attempted: true },
      pending: [...draft.pending ?? [], edit],
    }));
    const outcome = apply(ops, snapshot()).then(result => {
      const { problem } = result;
      const at = problem && /\/variables\/([^/]+)$/.exec(problem.path ?? "")?.[1];
      const refused = problem && (edits.find(({ field, op }) => problem.reason === "duplicateVariable"
        ? field === "add" : op?.name === at) ?? edits[0]);
      for (const edit of edits) {
        // An addition that another edit held back also has to return to its fields.
        if (!problem || edit === refused || edit.field === "add") settle(edit, problem);
        else change(edit.name, ({ pending, ...draft }) => {
          const rest = pending.filter(other => other !== edit);
          return rest.length ? { ...draft, pending: rest } : draft;
        });
      }
      return refused ? { ...result, refused } : result;
    });
    for (const edit of edits) edit.outcome = outcome;
    track(outcome);
    return outcome;
  }

  const valueEdit = (name, text) => ({ name, field: "value", text, op: { op: "setVariable", name, value: scalarInput(text) } });
  /** The complete new variable as an edit, or undefined after marking what is wrong with it. */
  function addition() {
    const { newName = "", draft: text = "" } = store.get().get(undefined) ?? {};
    const { op } = variableEdit(currentVariables(), undefined, newName, text);
    if (op) return { field: "add", newName, text, op };
    return void change(undefined, previous => ({ ...previous, attempted: true }));
  }

  // Each of these resolves to the outcome, or is undefined when there is nothing to send.
  function submit(name, field) {
    const draft = store.get().get(name);
    if (!draft) return undefined;
    const text = textOf(name, draft, field);
    if (text === lastText(name, draft, field)) return undefined;
    if (field === "name") return send([{ name, field, text, op: { op: "renameVariable", name, newName: text } }]);
    if (!text.trim()) return void change(name, previous => ({ ...previous, attempted: true }));
    return send([valueEdit(name, text)]);
  }

  function add() {
    const edit = addition();
    return edit && send([edit]);
  }

  // Pressing the button or Enter again while the edit waits sends nothing.
  function remove(name) {
    if (store.get().get(name)?.pending?.some(({ field }) => field === "remove")) return undefined;
    return send([{ name, field: "remove", op: { op: "removeVariable", name } }]);
  }

  function paste(rows, ops) {
    if (store.get().get(undefined)?.pending?.some(edit => edit.rows === rows)) return undefined;
    return send([{ field: "paste", rows }], ops);
  }

  /**
   * Submits every draft as it reads now, wherever it was left, and waits for the edits already on
   * their way. A new variable counts once it has a name and a value. Resolves to null once all are
   * accepted. Otherwise `name` is the variable to return to: undefined for the new one or a paste,
   * null when no draft is left. `explained` tells whether the reason shows there.
   */
  async function submitAll() {
    const outcomes = [];
    const values = [];
    const renames = [];
    const blocked = [];
    for (const [name, draft] of store.get()) {
      const { pending = [] } = draft;
      outcomes.push(...pending.filter(({ field }) => !["name", "value"].includes(field)).map(({ outcome }) => outcome));
      if (name === undefined) {
        if (!editsVariable(name, draft)) continue;
        const edit = addition();
        if (edit) values.push(edit);
        else blocked.push(name);
        continue;
      }
      if (pending.some(({ field }) => field === "remove")) continue;
      const text = textOf(name, draft, "value");
      if (text !== lastText(name, draft, "value")) {
        if (text.trim()) values.push(valueEdit(name, text));
        else {
          blocked.push(name);
          submit(name, "value");
        }
      } else outcomes.push(pending.findLast(({ field }) => field === "value")?.outcome);
      if (textOf(name, draft, "name") !== lastText(name, draft, "name")) renames.push(name);
      else outcomes.push(pending.findLast(({ field }) => field === "name")?.outcome);
    }
    if (values.length) outcomes.push(send(values));
    const renamed = new Map(renames.map(name => [name, textOf(name, store.get().get(name), "name")]));
    for (const name of renames) outcomes.push(submit(name, "name"));
    const result = (await Promise.all(outcomes)).find(result => result?.problem);
    if (!result) return blocked.length ? { name: blocked[0], explained: true } : null;
    const { problem, refused } = result;
    if (!("at" in refused)) return { name: null, problem };
    // The refused value can belong to a variable that was renamed after it.
    const name = refused.at === undefined || ownEntry(currentVariables(), refused.at) ? refused.at : renamed.get(refused.at) ?? null;
    return { name, explained: !!refused.explained && name !== null, problem };
  }

  /**
   * Where `submitAll` stopped, described like a refused property field: `info` names it for the note,
   * `field` is what to return to and `live` tells whether that draft still stands as it was refused.
   */
  function refusal(name) {
    const held = store.get().get(name);
    const { base, rename, renameError, newName = "", draft = String(base?.source ?? ""), pasted, failure } = held;
    const live = () => {
      const now = store.get().get(name);
      return Boolean(now) && ["draft", "rename", "newName", "pasted"].every(key => now[key] === held[key])
        && now.failure?.action === failure?.action;
    };
    if (pasted) return { info: { label: "붙여넣은 변수" }, field: "review", live };
    const inName = name === undefined
      ? refusedName(failure?.problem) || Boolean(variableEdit(currentVariables(), name, newName, draft).nameError)
      : !failure && Boolean(renameError);
    const label = name === undefined ? `새 변수 ${newName.trim()}` : `변수 ${name}`;
    const text = !inName ? draft : name === undefined ? newName : rename;
    return { info: { label, blank: !text.trim(), reason: failure?.action === "delete" ? "삭제할 수 없음" : undefined },
      field: inName ? "name" : "value", live };
  }

  return { submit, add, remove, paste, submitAll, refusal };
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

export function canEditPartValues(type, selectionCount, suggestion) {
  return selectionCount === 1 && !suggestion && type && type !== "ground" && !opensNamePopover(type) && type !== "transferFunction";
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

// Only explicit close and drawing clicks abandon refusals. Never drop newer, unsubmitted text.
export function finishPartValues(session, reason, accepted) {
  const drafts = [...session.drafts.values()];
  if (reason === "escape") {
    if (accepted) for (const draft of drafts) draft.change(null);
    return { close: accepted, accepted };
  }
  const remaining = drafts.filter(draft => draft.hasDraft());
  if (!remaining.length) return { close: accepted, accepted };
  if (!remaining.every(draft => draft.refused())) return { close: false, accepted: false };
  if (!session.keepPrevious) return { close: !!session.leave, accepted: false };

  const [{ label, shown, draft, isName }] = remaining;
  const subject = [session.id, label].filter(Boolean).join(" ");
  const count = remaining.length > 1 ? ` 외 ${remaining.length - 1}개` : "";
  const what = isName ? "이름" : "값";
  const why = String(draft).trim() ? `쓸 수 없는 ${what}이라` : "비어 있어";
  const previous = shown === "" ? "기본값" : shown;
  const message = `${subject}${count}: ${why} 이전 ${what}(${previous})을 유지했습니다`;
  for (const field of remaining) field.change(null);
  return { close: true, accepted: true, message };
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

/** The value of a cleared field, or the reason it needs one. `null` restores an optional value. */
export function clearedValue({ optional, auxiliary, default: value }) {
  if (optional) return null;
  if (auxiliary && value !== undefined) return value;
  throw Object.assign(Error("값이 비어 있습니다."), { blank: true });
}

/** Why a command stopped: the parts and the value that has to be fixed first. */
export function refusedText(action, ids, { label, blank, reason = blank ? "비어 있음" : "입력 오류" }) {
  const shown = ids.length > 3 ? `${ids.slice(0, 3).join(", ")} 외 ${ids.length - 3}개` : ids.join(", ");
  return `${action} 안 함 · ${[shown, label].filter(Boolean).join(" ")}: ${reason}`;
}

/** The current parts of a field's owners as `[{ id, values, part }]`, or null once one is gone. */
export function ownedParts(owners, document, history) {
  if (!owners) return [{ values: document.simulation }];
  const ids = Object.keys(document.parts);
  const found = owners.map(owner => ids.find(id => partFieldOwner(id, history) === owner));
  return found.includes(undefined) ? null : found.map(id => ({ id, values: document.parts[id].parameters, part: document.parts[id] }));
}

// A block may have a numeric variable named "id" as well as the part's name field.
const draftKey = ({ owner, info }) => JSON.stringify([info?.owners ?? owner ?? null, info?.name, !!info?.block]);

/**
 * Drafts by field, kept while a submission waits and after it is refused. A refused draft outlives
 * its field, so a command that uses the confirmed values can stop and return to it. `changed` runs
 * after any draft here may have been settled.
 */
export function refusedDrafts(changed = () => {}) {
  const sources = new Map();
  const listeners = new Set();
  const notify = () => {
    changed();
    for (const listener of listeners) listener();
  };
  const refused = source => sources.get(source.key) === source && Boolean(source.draft && source.feedback?.problem);
  const list = () => [...sources.values()].filter(refused);
  const inline = () => [...sources.values()].filter(source => source.inlineSubmit && source.draft && !refused(source));
  const discard = source => {
    source.draft = source.feedback = null;
    sources.delete(source.key);
    source.view?.publish(null, null);
    // The field on screen also keeps the refused outcome, which would still stop a command.
    source.view?.clear();
    notify();
  };
  return {
    // Only one editor owns a block value. While the popover is open the list mirrors its text.
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    blockText: (owner, name) => sources.get(draftKey({ info: { owners: [owner], name, block: true } }))?.draft?.text,
    hasInline: () => inline().length > 0,
    submitInline: () => Promise.all(inline().map(source => source.inlineSubmit())),
    resumeInline(nextInputs) {
      const { pending } = nextInputs;
      // The DOM may still show the previous render when the next keystroke arrives.
      // Switch that input back to the live store before publishing anything.
      nextInputs.pending = null;
      for (const source of pending.values()) {
        if (!source.draft) continue;
        sources.set(source.key, source);
        if (source.submitOnClose) source.inlineSubmit();
      }
      if (pending.size) notify();
    },
    open: key => sources.get(key) ?? { key, draft: null, feedback: null, applied: null },
    hold: source => { sources.set(source.key, source); },
    settle(source) {
      if (!source.draft && sources.get(source.key) === source) sources.delete(source.key);
      notify();
    },
    refused, discard,
    first: () => list()[0],
    last: () => list().at(-1),
    clear() { for (const source of [...sources.values()]) discard(source); },
    /** An unsubmitted inline draft can outlive the panel that created it. */
    prune(document, history, variableRename) {
      for (const source of sources.values()) {
        if (!source.info?.block && !refused(source)) continue;
        const parts = ownedParts(source.info.owners, document, history);
        const { block, name } = source.info;
        if (!parts || (block && !parts.every(({ part }) =>
          Object.hasOwn(ownEntry(document.subcircuits, part.definition)?.variables ?? {}, name)))) {
          discard(source);
          continue;
        }
        if (!refused(source)) continue;
        const current = source.info.confirm(parts);
        if (variableRename || source.seen === undefined) source.seen = current;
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
  // Keep the next keystrokes separate from the popover's draft until its edit settles.
  // A click can select the very same field while the popover is still submitting it.
  function open(current) {
    const key = draftKey(current);
    const pending = current.info?.inline && current.nextInputs?.pending;
    const source = pending ? pending.get(key) ?? { key, draft: null } : store.open(key);
    source.view = { publish, clear: fieldCommit.clear };
    return source;
  }
  let sourceField = open(confirmed);
  function change(text, value, inlineSubmit) {
    sourceField.draft = text === null ? null : { text, value };
    sourceField.feedback = null;
    if (confirmed.info?.block && text !== null) {
      const source = sourceField;
      source.info = confirmed.info;
      source.inlineSubmit = inlineSubmit;
      const pending = confirmed.nextInputs?.pending;
      if (pending && confirmed.info.inline) pending.set(source.key, source);
      else {
        // Typing back in the popover supersedes only the earlier input for this field.
        const earlier = pending?.get(source.key);
        if (earlier) {
          pending.delete(source.key);
          earlier.draft = null;
          earlier.view?.publish(null, null);
        }
        store.hold(source);
      }
    }
    publish(sourceField.draft, null);
    fieldCommit.clear();
    store.settle(sourceField);
  }
  function sync(current, document) {
    const previous = confirmed;
    confirmed = current;
    // A reused panel field gets a new owner. Work already queued retains its original draft record.
    if (previous.owner !== current.owner || previous.nextInputs !== current.nextInputs) {
      const next = open(current);
      if (next === sourceField) return;
      if (sourceField.view?.publish === publish) sourceField.view = null;
      sourceField = next;
      publish(sourceField.draft, sourceField.feedback);
      fieldCommit.clear();
    } else if (!(current.info?.inline && current.nextInputs) && !keepValueDraft(previous, current, sourceField.applied === document)) change(null);
  }

  function submit(editValue, operations) {
    const source = sourceField;
    const { info } = confirmed;
    const requested = source.draft;
    if (!requested) return;
    if (info?.inline && confirmed.nextInputs?.pending) {
      source.submitOnClose = true;
      return;
    }
    source.info = info;
    store.hold(source);
    return fieldCommit.run(async () => {
      // Target validation can fail before the edit reads the draft.
      let submitted = requested;
      const result = await editValue((values, id, part) => {
        submitted = source.draft;
        if (info?.confirm) source.seen = info.confirm([{ id, values, part }]);
        return submitted ? operations(submitted.text, values, id, submitted.value) : [];
      }, document => { source.applied = document; });
      if (submitted && source.draft === submitted) {
        source.feedback = result;
        if (!result?.problem) source.draft = null;
        source.view?.publish(source.draft, result);
      }
      if (info) info.blank = Boolean(result?.problem?.blank);
      // A command can submit after the list unmounted (Ctrl+[). Its next field has a new
      // commit id, so keep the refusal only in the shared store that Esc and Undo clear.
      if (info?.inline && result?.problem) fieldCommit.clear();
      store.settle(source);
      return !result?.problem;
    }, info);
  }
  return { change, submit, sync, hasDraft: () => sourceField.draft !== null,
    refused: () => store.refused(sourceField), initial: sourceField };
}
