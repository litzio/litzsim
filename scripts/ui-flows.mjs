import { readdirSync } from "node:fs";

export const flows = new Map();
for (const file of readdirSync(new URL("./ui-flows/", import.meta.url)).sort()) {
  if (!file.endsWith(".mjs")) continue;
  const id = file.slice(0, -4);
  flows.set(id, await import(`./ui-flows/${file}`));
}

export function affectedFlows(changed) {
  const uncovered = new Set(changed);
  const selected = [];
  for (const [id, { files }] of flows) {
    const matches = files.filter(file => changed.includes(file));
    if (matches.length) selected.push(id);
    for (const file of matches) uncovered.delete(file);
  }
  return { selected, uncovered };
}
