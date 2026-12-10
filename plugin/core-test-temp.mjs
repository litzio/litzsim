import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

export function coreTestTemp() {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-core-test-"));
  return {
    env(inherited = process.env) {
      const env = { ...inherited };
      // Windows treats differently cased keys as the same environment variable.
      for (const key of Object.keys(env)) {
        if (/^(TMP|TEMP|TMPDIR)$/i.test(key)) delete env[key];
      }
      return { ...env, TMP: folder, TEMP: folder, TMPDIR: folder };
    },
    remove() {
      rmSync(folder, { recursive: true, force: true });
    },
  };
}
