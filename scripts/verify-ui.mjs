import { execFileSync, fork } from "node:child_process";
import { randomInt } from "node:crypto";
import { once } from "node:events";
import { appendFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { flows } from "./ui-flows.mjs";

const revision = "2d3835b9217a7d641b0601a5b008a4f051e46910";
const root = resolve(import.meta.dirname, "..");
const tmp = join(root, "tmp");
const source = join(tmp, "lz-" + revision.slice(0, 10));
const cli = join(source, "packages/cli/dist/cli.mjs");
const flow = process.argv[2] ?? "waveform";
if (!Object.hasOwn(flows, flow)) throw new Error("Choose " + Object.keys(flows).join(", "));
mkdirSync(tmp, { recursive: true });
const output = mkdtempSync(join(tmp, flow + "-"));
const log = message => {
  console.log(message);
  appendFileSync(join(output, "verify.log"), message + "\n");
};
const start = performance.now();
let interrupted = false;
let browser, page, host, identity, origin, runtime;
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
  await step("Plugin", () => {
    const plugin = join(env.LITZIO_DATA_DIR, "plugins/litzsim");
    cpSync(join(root, "target/plugin/litzsim"), plugin, { recursive: true });
    const result = execFileSync(process.execPath, [cli, "plugins", "install", plugin, "--host", origin, "--json"],
      { cwd: runtime, env, encoding: "utf8" });
    writeFileSync(join(output, "install.json"), result);
  });
  await step("Edge", async () => {
    process.env.TEMP = process.env.TMP = runtime;
    const { chromium } = createRequire(join(source, "package.json"))("@playwright/test");
    browser = await chromium.launchPersistentContext(join(runtime, "profile"), {
      channel: "msedge", headless: false, locale: "ko-KR", colorScheme: "light",
      viewport: { width: 1440, height: 900 }, handleSIGINT: false,
    });
    page = browser.pages()[0];
    page.setDefaultTimeout(10000);
    const errors = join(output, "console.log");
    writeFileSync(errors, "");
    page.on("console", msg => {
      if (msg.type() === "error") appendFileSync(errors, msg.text() + "\n");
    });
    page.on("pageerror", error => appendFileSync(errors, error.stack + "\n"));
    await page.goto(origin);
  });
  const result = await step(flow, () => flows[flow](page, work, log));
  if (result) log(result);
  await step("Capture", () => page.screenshot({ path: join(output, "screen.png") }));
}

try {
  await verify();
} catch (error) {
  process.exitCode = interrupted ? 130 : 1;
  log(interrupted ? "Ctrl+C" : error.stack);
  if (page && !page.isClosed()) {
    for (const alert of await page.getByRole("alert").allTextContents().catch(() => [])) log(alert);
    const snapshot = await page.locator("body").ariaSnapshot().catch(() => "");
    writeFileSync(join(output, "failure.txt"), snapshot);
    await page.screenshot({ path: join(output, "failure.png") }).catch(() => {});
  }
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
