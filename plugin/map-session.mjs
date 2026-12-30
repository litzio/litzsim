import { CORE_STOPPED } from "./rules.js";

// serve releases a map on the first terminal read. Serialize reads and navigation
// with the owner's queue so switching tabs never loses that one response.
export function mapSessions({ enqueue, request, askJob, current: currentCore }, interactive, tuningState) {
  async function collect(session) {
    if (session.result?.done) return session.result;
    const status = await askJob(session, "tuningMapStatus", { mapId: session.mapId },
      "진행 중이던 응답 지도가 중단되었습니다. 다시 측정하세요.");
    if (status.error?.code === CORE_STOPPED) {
      session.result = { ok: true, done: true, rows: [], cells: { total: 0 }, state: "failed", stage: "done",
        error: { message: status.error.message } };
      session.elapsed = Date.now() - session.started;
      return session.result;
    }
    if (status.ok) {
      session.result = status;
      if (status.done) session.elapsed = Date.now() - session.started;
    }
    return status;
  }

  function current(file, mapId) {
    const session = tuningState(file).map;
    if (!session || session.mapId !== mapId) throw Error("지도가 바뀌었습니다. 다시 확인하세요.");
    return session;
  }

  function start({ file, document, expectedRevision, blockId, settings, mapId, chosen }) {
    return enqueue(async () => {
      const state = tuningState(file);
      const previous = mapId ? current(file, mapId) : state.map;
      if (previous && !previous.result?.done) {
        const status = await collect(previous);
        if (!status.ok) return status;
        if (!status.done) throw Error("진행 중인 응답 지도를 먼저 중지하세요.");
      }
      document ??= state.revision === expectedRevision ? state.document : null;
      if (!document) throw Error("회로가 바뀌었습니다. 도면에서 다시 시작하세요.");
      const check = await interactive.invoke("tuningMapCheck", { document, blockId });
      if (!check.ok) return check;
      const location = await interactive.invoke("acTarget", { document, target: { blockId } });
      const reply = await request("tuningMapStart", { file, document, expectedRevision, blockId, settings });
      if (!reply.ok) return reply;
      if (settings?.sweepId && previous) previous.chosen = chosen;
      state.map = { core: currentCore(), mapId: reply.mapId, started: Date.now(), revision: expectedRevision,
        selection: check.selection, site: location.selection?.site, step: settings?.step,
        previous: settings?.sweepId ? previous : null };
      return reply;
    });
  }

  function read({ file }) {
    return enqueue(async () => {
      const session = tuningState(file).map;
      if (!session) return { ok: true };
      const result = await collect(session);
      if (!result.ok) return result;
      const { previous, core, ...map } = session;
      return { ok: true, map: { ...map, back: !!previous } };
    });
  }

  /** Goes back from the closer look to the map it was made from. */
  function leave({ file, mapId }) {
    return enqueue(() => {
      const session = current(file, mapId);
      if (!session.result?.done) throw Error("계산을 먼저 중지하세요.");
      tuningState(file).map = session.previous;
      return { ok: true };
    });
  }

  function plan({ file, mapId, revision, caseId }) {
    const { result } = current(file, mapId);
    const cell = result?.rows.find(r => r.caseId === caseId);
    if (!result?.done || result.baseRevision !== revision || cell?.status !== "completed" ||
        !cell.comparisonReady || cell.settled_s == null || cell.applyOps?.length !== 2) {
      throw Error("적용할 수 없는 칸입니다. 다시 측정하세요.");
    }
    return { ok: true, ops: cell.applyOps, in: cell.in };
  }
  return { start, read, leave, plan };
}
