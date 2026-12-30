// Answers the AC sweep operations of one page in place of the core, with whatever the flow shows.
// It is only for results that cannot be measured at will. Everything else reaches the Host.
const operations = ["acSweepStart", "readAcSweep", "tuningCandidates", "runs"];

export async function fakeAcCore(page, first) {
  const core = { starts: [], reads: 0, sweep: null };
  let envelope, startedAt;
  const answers = {
    acSweepStart(input) {
      core.starts.push(input);
      startedAt = Date.now() - 100;
      core.show(first);
      return { ok: true, sweepId: core.sweep.sweepId };
    },
    readAcSweep() {
      core.reads++;
      return { ok: true, sweep: core.sweep, snapshot: core.starts.at(-1)?.snapshot };
    },
    tuningCandidates: ({ expectedRevision }) => ({ ok: true, revision: expectedRevision, candidates: [], excluded: [] }),
    runs: () => ({ ok: true, sweeps: [] }),
  };
  await page.route("**/api/plugins*", async route => {
    const data = route.request().postDataJSON?.();
    const name = operations.find(name => data?.operation?.endsWith("." + name));
    // Other screens list the runs of a circuit with the same operation.
    if (!name || name === "runs" && !data.input.sweeps) return route.fallback();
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
  core.show = sweep => {
    const { expectedRevision, settings: { target } } = core.starts.at(-1);
    core.sweep = { ...sweep, sweepId: String(core.starts.length), startedAt, target, baseRevision: expectedRevision, simulationRevision: null };
  };
  return core;
}
