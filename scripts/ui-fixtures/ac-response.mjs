import { readFileSync } from "node:fs";

// Recorded replies of the redesigned AC sweep, without the spectra a status leaves out.
// They stand in for the core in tests only.
const saved = JSON.parse(readFileSync(new URL("ac-response.json", import.meta.url), "utf8"));
const copy = value => structuredClone(value);
const pick = (list, ids) => list.filter(item => ids.includes(item.id));
const unchecked = { ...saved.periodic.summary };

/** One status of the digital buck: everything measured up to that event. */
function step({ state, event, rows, extra, crossings }) {
  const { digital } = saved;
  return copy({ ...digital, state, done: state !== "running", event, rows: pick(digital.rows, rows), extra: pick(digital.extra, extra),
    crossings: pick(digital.crossings, crossings), summary: state === "completed" ? digital.summary : unchecked });
}

/** startup, high band, full curve, then one crossing after another up to completion. */
export const digitalSteps = () => saved.events.map(step);
/** The user stopped after the first confirmed crossing. */
export const canceledSweep = () => step(saved.canceled);
/** A load that switches at 200 Hz: stopped right after the startup, nothing measured. */
export const periodicSweep = () => copy(saved.periodic);
/** Duty to inductor current, divided by the duty the PWM held. No loop and no margins. */
export const boostSweep = () => copy(saved.boost);
