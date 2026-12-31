export const RUN_POLL_MS = 250;
export const RUN_REVEAL_MS = 300;
export const RUN_COMPLETE_MS = 500;
const ESTIMATE_MS = 1000;
// A status normally arrives several times a second.
export const RUN_LATE_MS = 3000;
export const lateText = "계산 프로그램 응답 대기 중";

export const activeRun = run => run?.state === "running" || run?.state === "stopping";

export function elapsedLabel(duration) {
  return duration < 100 ? `${Math.max(1, Math.round(duration))} ms` : `${(duration / 1000).toFixed(1)}초`;
}

// The action is decided at activation time, including before React paints the next state.
export function runAction({ run, now, lockedUntil, pending, switching, repeat }) {
  if (pending || switching || repeat || now < lockedUntil || run?.state === "stopping") return null;
  return activeRun(run) ? "stop" : "start";
}

/**
 * A press on the run button, from its start to the click its release makes. The run can end
 * or another can start in between, and the click would do something else than the button said.
 * `target` is what the button does: "start", or what it stops (the run's ID or an analysis).
 */
export function runPress() {
  let began = null;
  return {
    begin(event, target) {
      if (event.type === "keydown") {
        if (event.key !== "Enter" && event.key !== " ") return;
        if (event.repeat) {
          // A held Enter would click again and again.
          if (event.key === "Enter") event.preventDefault();
          return;
        }
      }
      began = target;
    },
    accepts(target) {
      const same = began === null || began === target;
      began = null;
      return same;
    },
  };
}

export function observeRun(previous, status, at, requestedAt = at) {
  if (previous && (previous.runId !== status.runId || !activeRun(previous)
    || (previous.state === "stopping" && status.state === "running"))) return previous;
  const startedAt = status.startedAt ?? previous?.timing.startedAt ?? requestedAt;
  const revealAt = previous?.timing.revealAt ?? at + RUN_REVEAL_MS;
  const timed = Number.isFinite(status.simulatedTime) && status.stopTime > 0;
  const elapsedMs = Math.max(0, at - startedAt);
  let samples = previous?.samples ?? [];
  let remaining = previous?.timing.remaining ?? null;
  let estimatedAt = previous?.estimatedAt ?? at;
  if (status.state === "running" && timed && status.simulatedTime > 0) {
    samples = [...samples.filter(sample => at - sample.at < 2 * ESTIMATE_MS),
      { at, time: status.simulatedTime }];
    const first = samples[0];
    if (at - first.at >= ESTIMATE_MS && at - estimatedAt >= ESTIMATE_MS) {
      estimatedAt = at;
      const middle = samples[Math.floor(samples.length / 2)];
      const early = (middle.time - first.time) / (middle.at - first.at);
      const recent = (status.simulatedTime - middle.time) / (at - middle.at);
      const slow = Math.min(early, recent);
      const rate = (status.simulatedTime - first.time) / (at - first.at);
      remaining = slow > 0 && Math.max(early, recent) <= 1.5 * slow && rate > 0
        ? Math.max(1, Math.round((status.stopTime - status.simulatedTime) / rate / 1000)) : null;
    }
  }
  if (status.state !== "running" || at - estimatedAt >= 2 * ESTIMATE_MS) remaining = null;
  const attempt = previous?.attempt ?? status.attempt;
  const outside = previous?.outside ?? status.outside;
  return { ...status, ...(attempt ? { attempt } : {}), ...(outside ? { outside } : {}), samples, estimatedAt, timing: {
    at, startedAt, revealAt, elapsedMs, remaining,
    simulatedTime: timed ? status.simulatedTime : null, stopTime: timed ? status.stopTime : null,
  } };
}

/** A run that no screen started (see `watchLatestRun`), in the form of a screen's own run. */
export function outsideRun(status, at) {
  return observeRun(null, { ...status, outside: true }, status.endedAt ?? at, status.startedAt);
}

export function runDisplay(run, now, stopPending = false) {
  const active = activeRun(run);
  const timing = run?.timing;
  const progress = timing?.stopTime > 0 ? Math.min(1, Math.max(0, timing.simulatedTime / timing.stopTime))
    : run?.progress ?? undefined;
  const visible = active && now >= (timing?.revealAt ?? 0);
  const stopping = active && (stopPending || run.state === "stopping");
  const percent = progress === undefined ? "" : ` ${Math.round(progress * 100)}%`;
  const terminal = { completed: "완료", failed: "실행 실패", canceled: "중지됨" }[run?.state];
  const duration = timing?.elapsedMs;
  const finish = terminal && Number.isFinite(duration)
    ? `${terminal} · ${elapsedLabel(duration)}`
    : terminal;
  return {
    active, visible, stopping, terminal, finish,
    fill: visible ? progress : undefined,
    button: !visible ? "실행" : stopping ? "중지하는 중" : `■ 중지${percent}`,
    wave: stopping ? "중지하는 중" : `실행 중${percent}`,
    announcement: finish ?? (visible ? stopping ? "중지하는 중" : "실행 중" : ""),
    late: visible && now - timing?.at >= RUN_LATE_MS,
    remaining: !stopping && active ? timing?.remaining ?? null : null,
  };
}

// One automatic list read per screen and file. A newer request invalidates
// the reply immediately, even when its own read has to wait.
export function runListReader(adapter, file, setListing) {
  let generation = 0;
  let refreshing;
  let pending;
  let selection;
  let attached = false;

  // Effect cleanup runs both on unmount and immediately before a new
  // revision reads the same result. No preparation may open while detached.
  function cancel({ keepSelection = false } = {}) {
    ++generation;
    pending = undefined;
    attached = false;
    if (!keepSelection) selection = undefined;
  }

  async function read(key, open, available = () => true) {
    const seq = ++generation;
    attached = true;
    // A progress refresh can resume the same selection across revisions.
    const resultId = key.resultId ?? key;
    if (selection?.resultId !== resultId) selection = undefined;
    if (open) selection = { resultId, open, available };
    if (!open && refreshing) {
      pending = key;
      return;
    }
    // Opening a waveform always checks the source afresh and supersedes
    // any earlier focus or progress refresh.
    pending = undefined;
    let runs;
    try {
      const request = adapter.call("runs", { file });
      if (!open) refreshing = request;
      const reply = await request;
      if (seq !== generation) return;
      runs = new Map(reply.runs.map(r => [r.runId, r]));
      setListing({ file, key, runs });
    } catch (error) {
      if (seq === generation) {
        selection = undefined;
        setListing({ file, key, error });
      }
      return;
    } finally {
      if (!open) {
        refreshing = undefined;
        if (pending) read(pending);
      }
    }

    // A newer refresh can verify the click. Consume it once, but keep
    // checking its source until the asynchronous tab preparation finishes.
    const click = selection;
    if (!click) return;
    if (!click.available(runs)) {
      selection = undefined;
      return;
    }
    const launch = click.open;
    if (!launch) return;
    click.open = undefined;
    const isCurrent = () => attached && selection === click;
    function pendingRefresh() {
      // Ignore reads older than this validation. read handles errors and
      // may start a trailing refresh before the opener resumes.
      if (seq !== generation) return refreshing?.catch(() => {});
    }
    try {
      await launch(runs, { isCurrent, pendingRefresh });
    } catch (error) {
      if (isCurrent() && seq === generation) setListing({ file, key, runs, error });
    } finally {
      if (isCurrent()) selection = undefined;
    }
  }
  return { read, cancel };
}
