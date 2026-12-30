import { join } from "node:path";
import { button, checkCurves, start } from "../ui-actions.mjs";
import { fakeAcCore } from "../ui-fixtures/ac-core.mjs";
import { boostSweep, canceledSweep, digitalSteps, periodicSweep } from "../ui-fixtures/ac-response.mjs";

export const feature = "AC 스윕을 고르면 바로 재고 응답 탭에서 결과를 본다";
export const expected = "기동, 고역, 전체 곡선, 교차 확인을 거쳐 여유가 확정되고 주기 부하는 멈춰 고정할 값을 묻는다";
export const files = [
  "plugin/response.js", "plugin/response-screen.jsx", "plugin/response-session.jsx", "plugin/response-bode.jsx",
  "plugin/response-chart.jsx", "plugin/response-compensator.jsx", "plugin/ac-editor.jsx", "plugin/ac-sweep.js", "plugin/ac-markers.jsx",
  "plugin/editor.jsx", "plugin/screen.jsx",
];

const target = (path, value) => ({ definition: null, path: `/parts/PI_V/parameters/${path}`, source: value, value, uses: [] });
const candidates = { excluded: [], candidates: [{ blockId: "PI_V", before: ["ERR"], after: ["DPWM1"], source: { kp: 0.08, ki: 80 },
  block: { type: "pi", values: { kp: 0.08, ki: 80 } }, targets: [target("kp", 0.08), target("ki", 80)],
  measuredTargets: [target("kp", 0.08), target("ki", 80)] }] };

// The recorded settled startup with a made-up 200 Hz step, to draw the wave of a stopped sweep.
function periodicTrace({ trace }) {
  const samples = Array.from({ length: 200 }, (_, i) => {
    const t = (i + 0.5) * 1e-4, inside = t % 0.0025;
    return [t, 5 + (t % 0.005 < 0.0025 ? 1 : -0.5) * Math.exp(-inside / 4e-4) * Math.cos(inside * 2.5e4)];
  });
  return { ...trace, samples };
}

export async function run(page, work, log, expect, evidence) {
  const steps = digitalSteps();
  const core = await fakeAcCore(page, steps[0]);
  core.candidates = candidates;
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const drawing = await start(page, work, "디지털 PWM 동기 벅 컨버터 사본 만들기");
  await button(page, "전체 보기").click();
  const circuit = page.getByRole("tabpanel", { name: /^digital-pwm-buck\.litzsim/ });
  const response = page.getByRole("tabpanel", { name: /^응답/ });
  const metric = name => response.locator(`[data-metric="${name}"]`);
  const trust = response.locator(".litzsim-response-trust");
  const chart = response.locator(".litzsim-response-chart > svg");
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  const setTheme = mode => expect(async () => {
    if (await theme.getAttribute("aria-label") !== `색상 모드: ${mode}`) await theme.click();
    await expect(theme).toHaveAccessibleName(`색상 모드: ${mode}`, { timeout: 500 });
  }).toPass({ timeout: 10000 });
  // Litzio joins the two groups in a narrow window and keeps them joined, so 640 has its own pass.
  let width = 1440;
  async function views(name) {
    await page.mouse.move(2, 2);
    for (const [mode, suffix] of [["다크", "dark"], ["라이트", "light"]]) {
      await setTheme(mode);
      await shot(`${name}-${width}-${suffix}`);
    }
  }

  // Choosing the menu item starts the sweep. There is nothing to set up.
  await drawing.locator('[data-part="PI_V"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  await expect.poll(() => core.starts.length).toBe(1);
  expect(core.starts[0].settings).toEqual({ target: { blockId: "PI_V" } });
  await response.waitFor();
  const { simulationRevision, ...waiting } = steps[0];
  core.show({ ...waiting, operating: null, event: { ...waiting.event, simulated_s: 0.005,
    trace: { ...waiting.event.trace, samples: waiting.event.trace.samples.slice(0, 50) } } });
  await expect(trust.getByText("기동 5 ms째")).toBeVisible();
  await expect(response.getByText(/^기동 · VC 전압$/)).toBeVisible();
  await expect(button(response, "■ 중지")).toBeEnabled();
  await expect(circuit.getByText("AC 스윕 · 기동 5 ms째")).toBeVisible();
  await button(circuit, "부품").click();
  await button(circuit, "전체 보기").click();
  await views("1-startup");

  // A periodic load stops the sweep before anything is measured.
  const stopped = periodicSweep();
  core.show({ ...waiting, event: { ...waiting.event, simulated_s: 0.02, trace: periodicTrace(waiting.event) } });
  await expect(trust.getByText(/^기동 20 ms/)).toBeVisible();
  core.show(stopped);
  const notice = response.getByRole("group", { name: "부하가 200 Hz로 변함" });
  await expect(notice).toBeVisible();
  await expect(trust.getByText("△ 멈춤 · 운전점이 주기적으로 변함")).toBeVisible();
  await expect(button(response, "다시 재기")).toBeDisabled();
  await expect(circuit.getByRole("button", { name: "실행", exact: true }), "멈춘 뒤 실행 단추").toBeEnabled();
  await views("2-periodic");
  await button(notice, "5 Ω").click();
  await expect.poll(() => core.starts.length).toBe(2);
  expect(core.starts[1].settings).toEqual({ target: { blockId: "PI_V" }, fixedLoad: { pin: "RLOAD.r", value: 5 } });
  expect(core.starts[1].document, "회로 원본").toEqual(core.starts[0].document);

  // High band, whole curve, then the crossings one by one.
  core.show(steps[1]);
  await expect(chart.getByText("저역 재는 중")).toHaveCount(2);
  await expect(metric("위상 여유").locator("span")).toHaveText("—");
  await checkCurves(chart, expect, "고역 곡선");
  await views("3-high");
  core.show(steps[2]);
  await expect(chart.getByText("저역 재는 중")).toHaveCount(0);
  await views("4-curve");
  core.show(steps[4]);
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 지금까지 최소9.0°");
  await expect(trust.getByText("교차 확인 1 / 4곳")).toBeVisible();
  await expect(chart.locator("[data-crossing]")).toHaveCount(1);
  await views("5-crossings");
  // An old reply is dropped, and the events in between may never arrive.
  core.show(steps[1]);
  const { reads } = core;
  await expect.poll(() => core.reads).toBeGreaterThan(reads + 4);
  await expect(chart.locator("[data-crossing]"), "늦게 온 응답").toHaveCount(1);
  core.show(steps.at(-1));
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 확정9.0°");
  await expect(metric("이득 여유")).toHaveText("이득 여유 · 확정4.0 dB");
  await expect(metric("0 dB 교차")).toHaveText("0 dB 교차 · 3곳 중 여유 최소10.3 kHz");
  await expect(trust).toHaveText("완료 · 측정점 21개 + 교차 자리 10점부하 5 Ω 고정 · 8 ms · 출력 5.01 V9.0초");
  await expect(chart.locator("[data-crossing]")).toHaveCount(4);
  await expect(chart.locator("[data-margin]")).toHaveCount(2);
  await expect(response.getByRole("textbox", { name: "Kp" })).toHaveValue("0.08");
  await expect(drawing.locator("[data-ac-marker]"), "도면의 교란·출력·기준 표시").toHaveCount(3);
  await views("6-done");
  await button(response, "측정점 21개 + 교차 자리 10점").click();
  await expect(response.getByRole("row")).toHaveCount(32);
  await button(response, "측정점 21개 + 교차 자리 10점").click();

  // Another response comes from the same measurement. A signal can also be picked on the drawing.
  const pairs = [];
  core.project = ({ pair }) => {
    pairs.push(pair);
    const sweep = structuredClone(steps.at(-1)), { selection } = sweep;
    const preset = selection.responses.find(r => r.output === pair.output && r.reference === pair.reference);
    selection.selected = preset ?? { kind: "custom", loopGain: false, sign: 1, ...pair };
    const none = { phaseMarginStatus: "notApplicable", gainMarginStatus: "notApplicable" };
    return { ok: true, sweep: { ...core.sweep, selection, rows: sweep.rows, extra: sweep.extra, crossings: [], summary: none } };
  };
  await button(response, "전력단").click();
  await expect(response.getByText("VC 전압 (V) ÷ PI_V 듀티 (0–1)")).toBeVisible();
  await expect(response.locator("[data-metric]")).toHaveCount(0);
  await expect(button(response, "전력단")).toHaveAttribute("aria-pressed", "true");
  await button(response, "직접 선택").click();
  await button(response, "도면에서").first().click();
  await expect(circuit.getByText("도면에서 출력 신호를 누르세요.")).toBeVisible();
  await drawing.locator('[data-part="ERR"]').first().click();
  await expect.poll(() => pairs.at(-1)).toEqual({ output: "ERR_out", reference: "PI_V_out" });
  await shot("6-signals-1440-light");
  await button(response, "루프 이득").click();
  await expect(metric("위상 여유")).toContainText("9.0°");

  // The other load is measured over the curve of the first. This second curve is made up.
  await button(response.getByRole("group", { name: "고정할 부하" }), "2.5 Ω").click();
  await expect.poll(() => core.starts.length).toBe(3);
  const other = structuredClone(steps.at(-1));
  for (const row of [...other.rows, ...other.extra]) row.gain_dB -= row.frequency_Hz > 4000 ? 3 : 0;
  core.show(other);
  await expect(chart.locator('[data-curve="base"]')).toHaveCount(2);
  await expect(chart.getByText(/┄ 이전 · Kp 0\.08 · Ki 80 · 부하 5 Ω/)).toBeVisible();
  await expect(response.getByRole("textbox", { name: "Kp" })).toHaveValue("0.08");
  await views("7-compare");

  // Stopping keeps what was confirmed and leaves both screens ready.
  await button(response, "다시 재기").click();
  await expect.poll(() => core.starts.length).toBe(4);
  expect(core.starts[3].settings.fixedLoad).toEqual({ pin: "RLOAD.r", value: 2.5 });
  core.show(steps[4]);
  await button(response, "■ 중지").click();
  await expect.poll(() => core.stops).toBe(1);
  core.show(canceledSweep());
  await expect(trust).toContainText("중지됨 · 측정점 21개");
  await expect(metric("위상 여유")).toHaveText(/확인한 곳 중 최소.*9\.0°$/);
  await expect(metric("이득 여유")).toHaveText(/확인 전 중지.*확인 못함$/);
  await expect(button(response, "다시 재기")).toBeEnabled();
  await expect(button(circuit, "실행")).toBeEnabled();
  await views("8-canceled");

  // Conditions: a refused value stays in the form with the reason, a corrected one starts.
  await response.getByRole("button", { name: /^100 Hz–25 kHz · 자동/ }).click();
  const form = page.getByRole("dialog", { name: "측정 조건" });
  await shot("9-conditions");
  await form.getByRole("textbox", { name: "측정점 수" }).fill("0");
  await expect(button(form, "이 조건으로 재기")).toBeDisabled();
  await form.getByRole("textbox", { name: "측정점 수" }).fill("11");
  core.refuse = { code: "invalidSettings", message: "주파수 범위를 확인하세요.", path: "/settings/points" };
  await button(form, "이 조건으로 재기").click();
  await expect(form.getByRole("alert")).toHaveText("주파수 범위를 확인하세요.");
  core.refuse = null;
  await button(form, "이 조건으로 재기").click();
  await expect.poll(() => core.starts.length).toBe(5);
  expect(core.starts[4].settings.points).toBe(11);
  await expect(form).toBeHidden();

  // Closing the tab does not end the sweep, and reopening shows where it is.
  core.show(steps[2]);
  await expect(trust.getByText("교차 확인")).toBeVisible();
  await page.getByRole("button", { name: /^응답.* 닫기$/ }).click();
  await expect(response).toBeHidden();
  await button(circuit, "AC 스윕").click();
  const panel = circuit.getByRole("region", { name: "AC 스윕" });
  const loop = panel.getByRole("group", { name: "PI_V" });
  await expect(button(loop, "재기")).toBeDisabled();
  await loop.getByRole("button", { name: /^측정 중/ }).click();
  await expect(trust.getByText("교차 확인")).toBeVisible();
  const doubtful = structuredClone(steps.at(-1));
  for (const row of doubtful.rows.slice(-4, -1)) row.reasons = ["unsettled"];
  Object.assign(doubtful.rows[3], { status: "failed", gain_dB: null, phase_deg: null, error: { code: "noResponse", message: "No response." } });
  Object.assign(doubtful.crossings[1], { status: "unchecked", frequency_Hz: null, gainMargin_dB: null, marginPointId: null, diagnostic: "uncertain" });
  Object.assign(doubtful.crossings[2], { status: "range", frequency_Hz: null, range_Hz: [560, 680], reasons: ["unsettled"] });
  Object.assign(doubtful.summary, { gainMarginStatus: "unchecked", gainMargin_dB: null, phaseCrossover_Hz: null, gainMarginId: null });
  core.show(doubtful);
  await expect(trust).toContainText("△ 정착하지 않은 점 3개");
  await expect(metric("이득 여유")).toHaveText(/확인 못함$/);
  await expect(loop.getByRole("button", { name: /^최근 10\.3 kHz · 9\.0°/ })).toBeVisible();
  await button(response, "이유").click();
  await expect(page.getByRole("dialog", { name: "믿기 어려운 이유" })).toContainText("−180° 교차 확인 못함");
  const fits = name => expect.poll(() => page.getByRole("dialog", { name }).evaluate(e => e.scrollWidth <= e.clientWidth)).toBe(true);
  await fits("믿기 어려운 이유");
  await shot("10-reasons-1440-light");
  await page.keyboard.press("Escape");
  await views("10-doubtful");
  await response.locator('[data-point] path[stroke="var(--id-color-warning)"]').last().click();
  await expect(page.getByRole("dialog", { name: "측정점" })).toContainText("정착하지 않음");
  await fits("측정점");
  await shot("10-point-1440-light");
  await page.keyboard.press("Escape");

  // New values go into the circuit and are measured at once, over the curve of the old ones.
  core.preview = ({ version, draft }) => ({ version, token: "preview", draftRevision: "next", rows: other.rows,
    ops: Object.keys(draft.values).length ? core.plan : [], draftTargets: [target("kp", 0.02), target("ki", 80)],
    summary: { phaseMarginStatus: "estimated", phaseMargin_deg: 41.2, gainCrossover_Hz: 2510, gainMarginStatus: "none" } });
  core.plan = [{ op: "setParameter", id: "PI_V", key: "kp", value: 0.02 }];
  await response.getByRole("textbox", { name: "Kp" }).fill("0.02");
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 예상9.0° → 41.2°");
  await expect(chart.locator('[data-curve="predicted"]')).toHaveCount(2);
  await shot("10-predicted-1440-light");
  await button(response, "적용하고 다시 재기").click();
  await expect.poll(() => core.starts.length).toBe(6);
  expect(core.starts[5].document.parts.PI_V.parameters.kp).toBe(0.02);
  expect(core.starts[5].settings.points, "직접 정한 조건").toBe(11);
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  core.show(other);
  await expect(chart.getByText(/┄ 이전 · Kp 0\.08 · Ki 80/)).toBeVisible();

  // Without a loop there is no margin to show, and the basis of a held command is named.
  await button(loop, "재기").click();
  await expect.poll(() => core.starts.length).toBe(7);
  core.show(boostSweep());
  await expect(trust).toContainText("유지한 값 기준 · PWM.duty");
  await expect(response.locator("[data-metric]")).toHaveCount(0);
  await checkCurves(chart, expect, "전송비 곡선");
  await views("11-transfer");

  // The same states in a window with room for one group.
  width = 640;
  await page.setViewportSize({ width, height: 900 });
  await button(response, "다시 재기").click();
  await expect.poll(() => core.starts.length).toBe(8);
  for (const [name, sweep, text] of [["1-startup", { ...steps[0], operating: null }, "기동 8 ms째"], ["3-high", steps[1], "고역 11점"],
    ["4-curve", steps[2], "교차 확인"], ["5-crossings", steps[4], "교차 확인 1 / 4곳"], ["6-done", steps.at(-1), "완료"]]) {
    core.show(sweep);
    await expect(trust).toContainText(text);
    await views(name);
  }
  await button(response, "다시 재기").click();
  await expect.poll(() => core.starts.length).toBe(9);
  core.show({ ...steps[0], event: { ...steps[0].event, simulated_s: 0.02, trace: periodicTrace(steps[0].event) } });
  await expect(trust.getByText(/^기동 20 ms/)).toBeVisible();
  core.show(stopped);
  await expect(notice).toBeVisible();
  await views("2-periodic");
  log("Starts " + core.starts.length + ", reads " + core.reads);
}
