// Answers the AC sweep operations of one page in place of the core. Everything else reaches the Host.
const url = "**/api/plugins*";
const operations = ["acSweepStart", "acSweepStop", "readAcSweep", "tuningCandidates", "tuningPreview", "tuningPlan", "acResponse", "runs", "acSweepPreview"];

export async function fakeAcCore(page, first) {
  const core = { first, starts: [], stops: 0, reads: 0, sweep: null, snapshot: null, refuse: null, project: null, preview: null, plan: null, candidates: { candidates: [] },
    band: [], records: new Map() };
  let envelope;
  const answers = {
    acSweepStart(input) {
      if (core.refuse) return { ok: false, error: core.refuse };
      core.starts.push(input);
      core.snapshot = input.snapshot;
      // The core answers from the moment it takes the request, before anything is solved.
      core.show({ ...core.first, operating: null, event: null });
      return { ok: true, sweepId: String(core.starts.length) };
    },
    acSweepStop() {
      core.stops++;
      return { ok: true };
    },
    readAcSweep(input) {
      core.reads++;
      if (core.sweep && input.file.toLowerCase() !== core.starts.at(-1).file.toLowerCase()) return { ok: true, sweep: null };
      return { ok: true, sweep: core.sweep, ...core.snapshot && { snapshot: core.snapshot } };
    },
    tuningCandidates: ({ expectedRevision }) => ({ ok: true, revision: expectedRevision, ...core.candidates }),
    tuningPreview: input => ({ ok: true, revision: input.expectedRevision, ...core.preview(input) }),
    tuningPlan: () => ({ ok: true, ops: core.plan }),
    acResponse: input => core.project(input),
    // The proposed list of records. The present core answers with sweep IDs only.
    runs: ({ file, sweepId }) => sweepId ? { ok: true, sweep: core.records.get(sweepId).sweep }
      : { ok: true, sweeps: [...core.records.values()].filter(r => r.file === file).map(r => r.item).reverse() },
    acSweepPreview: () => ({ ok: true, aboveRecommendedBand: core.band }),
  };
  await page.route(url, async route => {
    const data = route.request().postDataJSON?.();
    const name = operations.find(name => data?.operation?.endsWith("." + name));
    // Other screens list the runs of a circuit with the same operation.
    if (!name || name === "runs" && !data.input.sweeps && !data.input.sweepId) return route.fallback();
    // Keep the Host's own envelope around the plugin's reply.
    if (!envelope) {
      const response = await route.fetch({ postData: JSON.stringify({ ...data, operation: data.operation.slice(0, -name.length) + "readAcSweep",
        input: { file: data.input.file } }) });
      envelope = await response.json();
    }
    const reply = answers[name](data.input);
    const key = Object.keys(envelope).find(key => envelope[key] && typeof envelope[key] === "object" && "ok" in envelope[key]);
    await route.fulfill({ json: key ? { ...envelope, [key]: reply } : reply });
  });
  /** Publishes a recorded status as the state of the sweep started last. */
  core.show = (sweep, change = {}) => {
    const { expectedRevision, settings } = core.starts.at(-1);
    core.startedAt = core.of === core.starts.length ? core.startedAt : Date.now() - 100;
    core.of = core.starts.length;
    const { fixedLoad = null, periodic = "stop", target } = settings;
    core.sweep = { ...sweep, sweepId: String(core.starts.length), startedAt: core.startedAt, target, baseRevision: expectedRevision,
      simulationRevision: null, ...change, settings: { ...sweep.settings, fixedLoad, periodic, ...change.settings } };
    if (!core.sweep.done) return;
    const { state, startedAt, summary, selection, sweepId, settings: { fixedLoad: load, periodic: choice } } = core.sweep;
    const { document, file } = core.starts.at(-1);
    const { kp, ki } = document.parts[selection?.blockId]?.parameters ?? {};
    core.records.set(sweepId, { file, sweep: core.sweep, item: { sweepId, startedAt, state, blockId: selection?.blockId, summary,
      gains: kp == null ? null : { Kp: String(kp), Ki: String(ki) }, settings: { fixedLoad: load, periodic: choice } } });
  };
  return core;
}
