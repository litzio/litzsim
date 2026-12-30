import { repeatSettings } from "./compensator.js";
import { failureText, hasUnsavedWork, isDiskDirty, openCircuitWaveform, postSignal, readSignal, runInProgressText, sameFile, startNotice, WAVEFORM_SCREEN } from "./rules.js";
import { activeRun, observeRun, outsideRun, RUN_REVEAL_MS } from "./run-progress.js";

// File-bound tabs keep the Host's exact spelling of the path.
export function circuitTab(file) {
  return ["main", { file }];
}

// The start screen is the circuit screen's one tab without a file.
export function startTab() {
  return ["main"];
}

export const EXAMPLES_REQUEST_KEY = "showExamples";
// A start tab that is still loading takes the request later; an older one is left behind.
export const EXAMPLES_REQUEST_MS = 120_000;

/**
 * 예제… in a circuit tab: the start tab, open or not yet, shows its example cards. The
 * request waits in the storage for a start tab that mounts later; an open one hears the
 * signal. Resolves to whether the Host took the tab request.
 */
export async function openExamples(adapter, now = Date.now()) {
  try {
    await adapter.storage?.set(EXAMPLES_REQUEST_KEY, { at: now });
  } catch { /* an open start tab still hears the signal */ }
  postSignal(adapter.channel, { type: "showExamples" });
  if (adapter.openStart()) return true;
  await dropExamplesRequest(adapter.storage);
  return false;
}

async function dropExamplesRequest(storage) {
  try {
    await storage?.delete?.(EXAMPLES_REQUEST_KEY);
  } catch { /* the request expires on its own */ }
}

/**
 * Calls `show` for a request made just before this start tab mounted and for each later
 * one. Each request is taken once, so a start tab opened another time keeps its own view.
 */
export function watchExamplesRequests({ storage, channel }, show, now = Date.now) {
  let live = true;
  (async () => {
    let stored;
    try {
      stored = await storage?.get(EXAMPLES_REQUEST_KEY);
    } catch {
      return;
    }
    if (!live || !stored) return;
    const age = now() - stored.at;
    await dropExamplesRequest(storage);
    if (live && age >= 0 && age < EXAMPLES_REQUEST_MS) show();
  })();
  let unsubscribe;
  try {
    unsubscribe = channel?.subscribe?.(message => {
      if (readSignal(message)?.type !== "showExamples") return;
      dropExamplesRequest(storage);
      show();
    });
  } catch { /* without the channel, only a newly opened start tab follows the button */ }
  return () => {
    live = false;
    if (typeof unsubscribe === "function") unsubscribe();
  };
}

export function waveformTab(file, { ifAbsent, preserveFocus } = {}) {
  return [WAVEFORM_SCREEN, { beside: true, file, ifAbsent, preserveFocus }];
}

// Pickers start in the open circuit's folder or, on the start screen, in the last used
// circuit's folder. `name` comes back unused in that folder. Litzio's default applies otherwise.
export async function pickerStart(adapter, file, request = {}) {
  try {
    return await adapter.call("pickLocation", { ...file && { file }, ...request });
  } catch {
    return { directory: null, name: request.name };
  }
}

export function fileCommands({ adapter, perform, setError, currentFile }) {
  function openCircuit() {
    perform(async () => {
      const path = await adapter.pickCircuit((await pickerStart(adapter, currentFile())).directory);
      if (path) openCircuitTab(path);
    }, { switchCircuit: true });
  }

  function openCircuitTab(path) {
    if (!adapter.openCircuit(path)) setError("회로 탭을 열 수 없습니다. 탐색기에서 회로를 열어 주세요.");
  }

  return { openCircuit, openCircuitTab };
}

export async function saveCircuit({ withCommittedInputs, refreshDisk, latest, adapter, updateStorage, waiting, rememberRecentCircuit }) {
  const saved = await withCommittedInputs(async () => {
    if (!(await refreshDisk())) return;
    const { sheet: current, storage } = latest.current;
    const { file, disk } = storage;
    if (disk.confirmOverwrite && isDiskDirty(current.revision, storage) && !(await adapter.confirm({
      title: "디스크의 회로를 덮어쓸까요?",
      message: "다른 곳에서 저장한 변경을 화면의 회로로 덮어씁니다.",
      confirmLabel: "덮어쓰기",
    }))) return;
    try {
      const saved = await adapter.call("save", {
        file, document: current.rootDocument, expectedDiskRevision: disk.diskRevision,
      });
      updateStorage({ file, disk: { diskRevision: saved.diskRevision, revision: current.revision }, pendingDisk: null });
      rememberRecentCircuit(file);
      return true;
    } catch (failure) {
      if (failure.code === "diskRevisionConflict") await refreshDisk();
      throw failure;
    }
  }, "저장");
  // A queued edit may have arrived while the core was writing the saved snapshot.
  const { sheet: current, storage, variableDrafts, hasRefused } = latest.current;
  return Boolean(saved && waiting.current === 0 && !hasUnsavedWork(current.revision, storage, { variableDrafts, hasRefused }));
}

export async function runTuningCommand(message, {
  latest, screenRoot, withCommittedInputs, refreshDisk, adapter, file, ac, applyNow, latestRun, sweep, updateRun,
}) {
  const hasDraft = () => latest.current.tuningDraftPending || !!screenRoot.current?.querySelector("[data-circuit-draft]");
  const notice = "회로 탭에 입력 중인 값이 있습니다. 확정하거나 취소한 뒤 다시 적용하세요.";
  if (hasDraft()) return notice;
  const ok = await withCommittedInputs(async () => {
    if (hasDraft() || !await refreshDisk({ hasDraft })) return;
    const { sheet: current, storage } = latest.current;
    const { token, sweepId, revision } = message;
    if (!sameFile(storage.file, message.file) || current.revision !== revision) return;
    const needsSweep = message.type !== "applyTuning" || sweepId != null;
    if (needsSweep && (!ac.result?.done || sweepId !== ac.result.sweepId)) return;
    const plan = message.mapId
      ? await adapter.call("mapPlan", { file, revision, mapId: message.mapId, caseId: message.caseId })
      : await adapter.call("tuningPlan", { file, token, sweepId, revision });
    if (hasDraft()) return;
    if (message.type === "applyTuning") {
      return applyNow(plan.ops, { fileLevel: !plan.in, editScope: plan.in, hasDraft });
    }
    if (activeRun(latestRun.current) || sweep.job.current || ac.active) return;
    if (await ac.start(current, { revision, settings: repeatSettings(ac.result.settings, ac.result.target), comparison: { token, sweepId } })) {
      updateRun(null);
      return true;
    }
  });
  return ok ? null : hasDraft() ? notice : "회로 탭에서 편집 상태와 실행 결과를 확인하세요.";
}

/**
 * Takes over a run of the shown circuit that this screen did not start: the assistant's, the
 * CLI's, or its own from before the tab was reopened. The answer is called with the last run
 * of `file`, over and over (see `watchLatestRun`), so one refused now is taken later. A
 * reading can arrive late: one older than the run tracked here or heard of before is dropped.
 * A run that had ended when the circuit was first looked at is taken only if it has a result
 * no circuit screen showed yet. `readResult` answers the last one shown, which the Host keeps.
 */
export function followOutsideRuns({ file, isBusy, latestRun, runFile, updateRun, setStart, readResult }, now = Date.now) {
  let known;
  const isNews = run => {
    const tracked = latestRun.current;
    return !isBusy() && !activeRun(tracked)
      && !(tracked && sameFile(runFile.current, file) && run.startedAt <= tracked.timing.startedAt);
  };
  function take(run) {
    setStart(null);
    updateRun(outsideRun(run, now()), file);
  }
  return async run => {
    if (isBusy()) return;
    const first = known === undefined;
    if (!run) {
      known ??= null;
      return;
    }
    const same = latestRun.current?.runId === run.runId && sameFile(runFile.current, file);
    if (!same && !isNews(run)) return;
    if (known && run.startedAt <= known.startedAt) return;
    known = run;
    if (same || (!activeRun(run) && run.own)) return;
    if (!first || activeRun(run)) return take(run);
    if (run.state !== "completed") return;
    try {
      const shown = await readResult();
      if (known !== run || shown?.runId === run.runId) return;
      if (isNews(run)) return take(run);
    } catch { /* the next reading asks again */ }
    // Neither shown now nor before, for example while a save runs.
    if (known === run) known = undefined;
  };
}

export function runCommands({
  adapter, withCommittedInputs, refreshDisk, latest, lockedUntil, setStart, updateRun,
  setError, latestRun, runFile, waveformRequestedFor,
}) {
  function startRun() {
    withCommittedInputs(async () => {
      if (!(await refreshDisk())) return;
      const { sheet: current, storage: { file } } = latest.current;
      const requestedAt = Date.now();
      const attempt = { id: Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-"), at: requestedAt };
      try {
        const layout = current.scope ? await adapter.call("layout", { document: current.rootDocument }) : current.layout;
        const started = await adapter.call("start", { file, document: current.rootDocument, expectedRevision: current.revision });
        const at = Date.now();
        lockedUntil.current = at + RUN_REVEAL_MS;
        setStart(startNotice(started.runId, layout.labelWarnings));
        updateRun(observeRun(null, { ...started, attempt }, at, requestedAt), file);
      } catch (error) {
        lockedUntil.current = Date.now() + RUN_REVEAL_MS;
        if (error?.code === "runInProgress") return setError(runInProgressText(error, file));
        setStart(null);
        updateRun(observeRun(null, { state: "failed", error, attempt }, Date.now(), requestedAt), file);
      }
    }, "실행");
  }

  function acceptRunStatus(status, revealAt, { fromPoll = false } = {}) {
    const current = latestRun.current;
    if (!current || current.runId !== status.runId || current.timing.revealAt !== revealAt) return;
    const next = observeRun(current, status, Date.now());
    if (next === current) return;
    updateRun(next);
    if (fromPoll && next.attempt && waveformRequestedFor.current !== next.attempt
        && next.state !== "failed" && (next.state === "completed" || Number.isFinite(next.writtenTime))) {
      waveformRequestedFor.current = next.attempt;
      showWaveform(runFile.current, undefined, { ifAbsent: true, preserveFocus: true });
    }
  }

  function showWaveform(file, runId, options, selection = {}) {
    const { isCurrent = () => true } = selection;
    const opening = options ? adapter.openScreen(file, options) : openCircuitWaveform(adapter, file, runId, undefined, selection);
    return opening.then(opened => {
      if (isCurrent() && opened === false && !options?.preserveFocus) setError("파형 화면을 열 수 없습니다. Litzio가 SDK 0.65.0 이상을 포함하는지 확인하세요.");
    }, failure => { if (isCurrent()) setError(failureText(failure)); });
  }

  return { startRun, acceptRunStatus, showWaveform };
}
