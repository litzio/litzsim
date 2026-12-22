import { execFileSync, fork } from "node:child_process";
import { randomInt } from "node:crypto";
import { once } from "node:events";
import { appendFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { affectedFlows, flows } from "./ui-flows.mjs";

const revision = "5467e728aaaf334b589bae3634ad2a1e8c4c9ce4";
const root = resolve(import.meta.dirname, "..");
const tmp = join(root, "tmp");
const source = join(tmp, "lz-" + revision.slice(0, 10));
const cli = join(source, "packages/cli/dist/cli.mjs");

function select(args) {
  if (args.length === 1 && args[0] === "--list") {
    for (const [id, flow] of flows) console.log(`${id}  ${flow.feature} — ${flow.expected}\n  ${flow.files.join(", ")}`);
    return [];
  }
  if (args.length === 1 && args[0] === "--all") return [...flows.keys()];
  if (args.length === 1 && args[0] === "--changed") {
    const paths = args => execFileSync("git", [...args, "-z", "--", "plugin"], { cwd: root, encoding: "utf8" }).split("\0");
    const changed = [...paths(["diff", "--name-only", "--no-renames", "origin/main"]),
      ...paths(["ls-files", "--others", "--exclude-standard"])]
      .filter(file => file && !file.endsWith(".test.mjs"));
    const { selected, uncovered } = affectedFlows(changed);
    for (const file of uncovered) console.log("No flow covers " + file);
    console.log("Selected: " + (selected.join(", ") || "(none)"));
    return selected;
  }
  for (const id of args) {
    if (!flows.has(id)) throw new Error("Choose --list, --all, --changed or " + [...flows.keys()].join(", "));
  }
  return args.length ? [...new Set(args)] : ["waveform"];
}

const selected = select(process.argv.slice(2));
if (!selected.length) process.exit(0);

mkdirSync(tmp, { recursive: true });
const output = mkdtempSync(join(tmp, "verify-ui-"));
const log = message => {
  console.log(message);
  appendFileSync(join(output, "verify.log"), message + "\n");
};
const start = performance.now();
let interrupted = false;
let browser, host, identity, origin, runtime;
process.on("SIGINT", () => {
  interrupted = true;
  process.exitCode = 130;
  void browser?.close().catch(error => log(error.message));
});

async function step(name, action) {
  const at = performance.now();
  log(name);
  try {
    if (interrupted) throw new Error("Ctrl+C");
    return await action();
  } finally {
    log(`${name} ${Math.round(performance.now() - at)} ms`);
  }
}

function run(cwd, command, args, env = process.env) {
  execFileSync(command, args, { cwd, env, stdio: "inherit" });
}

async function prepare() {
  await step("cargo xtask plugin", () => run(root, "cargo", ["xtask", "plugin"],
    { ...process.env, RUSTUP_TOOLCHAIN: "stable-x86_64-pc-windows-gnu" }));
  const repo = source + ".git";
  const ready = join(repo, "ready-" + revision);
  if (!existsSync(source)) {
    await step("Litzio checkout", () => {
      run(tmp, "git", ["init", "--bare", repo]);
      run(repo, "git", ["fetch", "--depth=1", "https://github.com/litzio/litzio.git", revision + ":refs/remotes/origin/master"]);
      run(repo, "git", ["worktree", "add", "--detach", source, "origin/master"]);
    });
  }
  const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: source, encoding: "utf8" }).trim();
  if (head !== revision) throw new Error("Unexpected Litzio checkout " + head);
  if (existsSync(ready) && existsSync(cli)) return log("Reusing Litzio " + revision);
  await step("pnpm install", () => run(source, "cmd.exe", ["/d", "/c", "pnpm install --frozen-lockfile"]));
  await step("CLI + Editor", () => run(source, "cmd.exe", ["/d", "/c", "pnpm --filter @litzio/cli build"]));
  writeFileSync(ready, revision);
}

async function launch(work, env) {
  // Above Litzio's 20000–44575 range. Only the child's own ready message permits installation.
  const port = randomInt(49152, 65536);
  origin = "http://127.0.0.1:" + port;
  host = fork(cli, ["daemon", "run", "--root", work, "--port", String(port)],
    { cwd: runtime, env, stdio: ["ignore", "pipe", "pipe", "ipc"] });
  for (const stream of [host.stdout, host.stderr]) {
    stream.on("data", chunk => appendFileSync(join(output, "host.log"), chunk));
  }
  log(`Host PID ${host.pid} ${origin}`);
  const [message] = await Promise.race([
    once(host, "message", { signal: AbortSignal.timeout(30000) }),
    once(host, "exit").then(() => { throw new Error("Host exited before ready. See host.log"); }),
  ]);
  if (!message.ready || message.identity.pid !== host.pid) throw new Error("Unexpected Host identity");
  identity = message.identity;
}

async function stop() {
  if (!host?.pid || host.exitCode !== null || host.signalCode !== null) return;
  const exited = once(host, "exit");
  if (identity) {
    await fetch(origin + "/daemon/stop", {
      method: "POST", headers: { Origin: origin, "Content-Type": "application/json", "X-Litzio-Protocol": "4" },
      body: JSON.stringify({ ...identity, confirm: true }), signal: AbortSignal.timeout(3000),
    }).catch(error => log(error.message));
    await Promise.race([exited, delay(5000, null, { ref: false })]);
  }
  if (host.exitCode === null && host.signalCode === null) host.kill();
  await exited;
}

function detachLinks(path) {
  const stat = lstatSync(path);
  if (stat.isSymbolicLink()) unlinkSync(path);
  else if (stat.isDirectory()) for (const name of readdirSync(path)) detachLinks(join(path, name));
}

async function verify() {
  log("Evidence " + output);
  await prepare();
  runtime = mkdtempSync(join(tmp, "session-"));
  const work = join(runtime, "work");
  mkdirSync(work);
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^LITZIO_/i.test(key)));
  Object.assign(env, {
    LITZIO_DATA_DIR: join(runtime, "data"), LITZIO_DAEMON_DIR: join(runtime, "daemon"),
    LITZIO_RESET_DIR: join(runtime, "reset"), LITZIO_ASSISTANT_CWD: join(runtime, "assistant"),
    TEMP: runtime, TMP: runtime,
  });
  await step("Host", () => launch(work, env));
  const pluginCommand = (action, target) =>
    execFileSync(process.execPath, [cli, "plugins", action, target, "--host", origin, "--json"],
      { cwd: runtime, env, encoding: "utf8" });
  await step("Plugin", () => {
    const plugin = join(env.LITZIO_DATA_DIR, "plugins/litzsim");
    cpSync(join(root, "target/plugin/litzsim"), plugin, { recursive: true });
    writeFileSync(join(output, "install.json"), pluginCommand("install", plugin));
  });
  process.env.TEMP = process.env.TMP = runtime;
  const { chromium, expect } = createRequire(join(source, "package.json"))("@playwright/test");
  await step("Edge", async () => {
    browser = await chromium.launch({ channel: "msedge", headless: false, handleSIGINT: false });
  });
  for (const id of selected) {
    if (interrupted) break;
    // Browser contexts isolate tabs and preferences. Plugin storage belongs to the Host.
    pluginCommand("storage-clear", "local.litzsim");
    const folder = join(work, id, "work");
    mkdirSync(folder, { recursive: true });
    await step(id, () => verifyFlow(id, folder, expect));
  }
}

// Spike #972/#973: VERIFY_UI_VIEWPORT=1920x1080, SPIKE_PLAN and PICKER_PLAN pick the window and the mockup.
function spikeViewport() {
  const [width, height] = (process.env.VERIFY_UI_VIEWPORT ?? "1440x900").split("x").map(Number);
  return { width, height };
}

async function verifyFlow(id, work, expect) {
  const evidence = join(output, id);
  mkdirSync(evidence);
  const context = await browser.newContext({
    locale: "ko-KR", colorScheme: "light", viewport: spikeViewport(),
  });
  try {
    await context.addInitScript(([run, picker]) => {
      globalThis.__litzsimSpikePlan = run;
      globalThis.__litzsimPickerPlan = picker;
    }, [process.env.SPIKE_PLAN ?? "", process.env.PICKER_PLAN ?? ""]);
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    const errors = join(evidence, "console.log");
    writeFileSync(errors, "");
    page.on("console", msg => {
      if (msg.type() === "error") appendFileSync(errors, msg.text() + "\n");
    });
    page.on("pageerror", error => appendFileSync(errors, error.stack + "\n"));
    await page.goto(origin);
    const result = await flows.get(id).run(page, work, log, expect);
    if (result) log(result);
    await page.screenshot({ path: join(evidence, "screen.png") });
    log("PASS " + id);
  } catch (error) {
    if (interrupted) throw error;
    process.exitCode = 1;
    log(`FAIL ${id}: ${error.stack}`);
    const page = context.pages()[0];
    if (page) {
      for (const alert of await page.getByRole("alert").allTextContents().catch(() => [])) log(alert);
      const snapshot = await page.locator("body").ariaSnapshot().catch(() => "");
      writeFileSync(join(evidence, "failure.txt"), snapshot);
      await page.screenshot({ path: join(evidence, "failure.png") }).catch(() => {});
    }
  } finally {
    await context.close();
  }
}

try {
  await verify();
} catch (error) {
  process.exitCode = interrupted ? 130 : 1;
  log(interrupted ? "Ctrl+C" : error.stack);
} finally {
  const at = performance.now();
  try {
    await browser?.close();
  } finally {
    await stop();
    if (runtime) {
      detachLinks(runtime);
      rmSync(runtime, { recursive: true, force: true });
    }
  }
  log(`Cleanup ${Math.round(performance.now() - at)} ms, total ${Math.round(performance.now() - start)} ms`);
}
