import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { button, start, submit } from "../ui-actions.mjs";

export const feature = "계산 프로그램이 늦거나 끝났을 때 스윕";
export const expected = "늦는 동안 대기 표시가 나오고 편집할 수 있으며 스윕이 이어진다. 강제 종료하면 이유와 중단된 스윕을 알리고 바로 다시 실행한다";
export const files = [
  "plugin/host.mjs", "plugin/map-session.mjs", "plugin/rules.js", "plugin/run-progress.jsx", "plugin/sweep.jsx", "plugin/editor.jsx",
];

// The first core this Host started runs the jobs. Look only at cores installed under this session.
function core(work, action) {
  const root = resolve(work, "../../..");
  return execFileSync("powershell", ["-NoProfile", "-Command", `
    $core = Get-CimInstance Win32_Process -Filter "Name='litzsim.exe'" |
      Where-Object { $_.CommandLine -match 'serve' -and $_.ExecutablePath -and
        $_.ExecutablePath.StartsWith($env:CORE_ROOT, 'OrdinalIgnoreCase') } |
      Sort-Object CreationDate | Select-Object -First 1
    if (-not $core) { throw 'No core under this session' }
    $process = Get-Process -Id $core.ProcessId
    if ($env:CORE_ACTION -eq 'kill') { $process.Kill() } else {
      $type = Add-Type -PassThru -Name Core -Namespace Flow -MemberDefinition @'
[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);
[DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr process);
'@
      if ($env:CORE_ACTION -eq 'hold') { [void]$type::NtSuspendProcess($process.Handle) }
      else { [void]$type::NtResumeProcess($process.Handle) }
    }
    $core.ProcessId`], { encoding: "utf8", env: { ...process.env, CORE_ROOT: root, CORE_ACTION: action } }).trim();
}

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "실행 설정").click();
  await submit(page.getByRole("textbox", { name: /^종료 시각/ }), "10");
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  await button(circuit, "스윕").click();
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  await button(panel, "바꿀 값").click();
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  await picker.getByRole("textbox", { name: "소자나 변수 검색" }).fill("R1");
  await picker.getByRole("button", { name: /^R1/ }).click();
  await panel.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill("2, 4");
  await button(panel, "측정 채널").click();
  await page.getByRole("dialog", { name: "측정 채널 찾기" }).getByRole("button", { name: /^VC_V/ }).click();
  await button(panel, "2개 실행").click();
  const stop = circuit.getByRole("button", { name: /^■ 중지/ });
  const time = circuit.getByText(/ · 경과 \d+초/);
  await expect(time).toBeVisible();

  const waiting = circuit.getByText(/계산 프로그램 응답 대기 중$/);
  const held = core(work, "hold");
  try {
    await expect(waiting, "응답이 늦는 동안의 표시").toBeVisible();
    log(await waiting.innerText());
    await button(circuit, "실행 설정").click();
  await submit(page.getByRole("textbox", { name: /^종료 시각/ }), "11");
    await button(circuit, "저장").click();
    const saved = () => JSON.parse(readFileSync(resolve(work, "buck.litzsim"), "utf8")).simulation.stopTime_s;
    await expect.poll(saved, { message: "늦는 동안 편집과 저장" }).toBe(11);
    await page.screenshot({ path: resolve(evidence, "waiting.png") });
  } finally {
    core(work, "release");
  }
  await expect(waiting, "응답 재개").toBeHidden();
  await expect(stop, "이어지는 스윕").toBeVisible();
  await expect(time).toBeVisible();

  expect(core(work, "kill"), "같은 코어").toBe(held);
  const lost = page.getByText(/계산 프로그램이 종료되었습니다.*진행 중이던 스윕이 중단되었습니다/);
  await expect(lost.first(), "종료 안내").toBeVisible();
  log(await lost.first().innerText());
  await expect(circuit.getByText("스윕 중단됨", { exact: true })).toBeVisible();
  await button(panel, "2개 다시 실행").click();
  await expect(stop, "화면을 다시 열지 않고 재실행").toBeVisible();
  await stop.click();
  await expect(circuit.getByText("스윕 중지됨", { exact: true })).toBeVisible();
}
