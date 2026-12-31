import { join } from "node:path";
import { checkResponseZoom, button, checkCurves, start, stableFields } from "../ui-actions.mjs";

export const feature = "AC 스윕을 고르면 바로 측정하고 응답 탭에서 결과를 본다";
export const expected = "주기 부하는 멈춰 고정할 값을 묻고, 고정하면 고주파, 전체 곡선, 교차점 확인을 거쳐 여유가 확정된다. 전체 곡선 뒤에는 측정하는 동안에도 응답과 보상기 값을 바꾸며, 중지한 측정과 지난 측정을 기록에서 다시 본다";
export const files = [
  "plugin/ac-drawing.js", "plugin/response-conditions.jsx",
  "plugin/response-zoom.jsx",
  "plugin/response.js", "plugin/response-screen.jsx", "plugin/response-session.jsx", "plugin/response-bode.jsx",
  "plugin/response-chart.jsx", "plugin/response-compensator.jsx", "plugin/response-records.jsx", "plugin/response-parts.jsx", "plugin/ac-editor.jsx", "plugin/ac-sweep.js", "plugin/ac-markers.jsx",
  "plugin/editor.jsx", "plugin/screen.jsx",
];

const wait = { timeout: 60_000 };

export async function run(page, work, log, expect, evidence) {
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const drawing = await start(page, work, "디지털 PWM 동기 벅 컨버터 사본 만들기");
  await button(page, "전체 보기").click();
  const circuit = page.getByRole("tabpanel", { name: /^digital-pwm-buck\.litzsim/ });
  const response = page.getByRole("tabpanel", { name: /^응답/ });
  const metric = name => response.locator(`[data-metric="${name}"]`);
  const field = name => response.getByRole("textbox", { name });
  const trust = response.locator(".litzsim-response-trust");
  const chart = response.locator(".litzsim-response-chart > svg");
  const crossings = status => chart.locator(`[data-crossing][data-status="${status}"]`);
  const wholeCurve = () => expect(field("Kp"), "전체 곡선 뒤의 Kp").toBeEnabled(wait);
  const finished = () => expect(trust).toContainText(/^(완료|△)/, wait);

  // Choosing the menu item starts the sweep. This load switches at 200 Hz, so it stops after the startup.
  await drawing.locator('[data-part="PI_V"]').click({ button: "right" });
  await expect(page.locator("[data-preview] [data-ac-marker]")).toHaveCount(3);
  await expect(page.locator("[data-preview] polyline")).toHaveCount(4);
  await expect(page.locator("[data-preview] polyline").last().locator("..").locator("path")).toHaveCount(0);
  await shot("digital-preview");
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  await expect(response.getByText(/^기동 · VC 전압$/)).toBeVisible();
  await expect(field("Kp"), "측정 전 회로의 값").toHaveValue("0.08");
  await expect(field("Kp")).toBeDisabled();
  await expect(circuit.getByText(/^AC 스윕 · 기동/)).toBeVisible();
  await shot("1-startup");
  const notice = response.getByRole("group", { name: "부하가 200 Hz로 변함" });
  await stableFields(response, expect, {
    selector: ".litzsim-response-chart, .litzsim-response-trust, .litzsim-response-compensator input",
    actions: [["기동에서 부하 경고", () => expect(notice).toBeVisible(wait)]],
  });
  await expect(notice).toContainText("LOAD 출력이 RLOAD 저항을 5 Ω과 2.5 Ω 사이에서 바꿔");
  await expect(notice, "멈춘 기동 파형").toContainText(/VC 전압 .*–.* V/);
  await expect(trust).toContainText("△ 멈춤 · 운전점이 주기적으로 변함");
  await expect(button(response, "다시 측정")).toBeDisabled();
  await expect(button(circuit, "실행"), "멈춘 뒤 실행 단추").toBeEnabled();
  await shot("2-periodic");

  // High band, whole curve, then the crossings one by one.
  await button(notice, "5 Ω").click();
  await expect(chart.getByText("저주파 측정 중")).toHaveCount(2, wait);
  await checkCurves(chart, expect, "고주파 곡선");
  await expect(metric("위상 여유").locator("span")).toHaveText("—");
  await expect(button(response, "전력단")).toBeDisabled();
  await shot("3-high");
  await wholeCurve();
  await expect(chart.getByText("저주파 측정 중")).toHaveCount(0);
  await expect(crossings("estimated"), "확인 전 교차").not.toHaveCount(0);
  await expect(chart.getByText(/◇ 교차 · 점 사이 계산/)).toBeVisible();
  await expect(metric("위상 여유")).toContainText("위상 여유 · 확인 중");
  await shot("4-curve");
  // The measured curve is already there to read as another response while the crossings are checked.
  await button(response, "전력단").click();
  await expect(response.locator(".litzsim-response-pair")).toContainText(/전력단 =\s*분자\s*VC 전압 \(V\)\s*÷\s*분모\s*PI_V 듀티 \(0–1\)/);
  await expect(response.locator("[data-metric]")).toHaveCount(0);
  await expect(button(response, "■ 중지")).toBeEnabled();
  await checkCurves(chart, expect, "측정하는 동안의 전력단 곡선");
  await button(response, "루프 이득").click();
  await expect(crossings("confirmed")).not.toHaveCount(0, wait);
  await shot("5-crossings");
  await response.screenshot({ path: join(evidence, "crossings-panel.png") });
  await finished();
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 확정9.0°");
  await expect(metric("이득 여유")).toHaveText("이득 여유 · 확정4.0 dB · ×1.6");
  await expect(metric("0 dB 교차")).toHaveText("0 dB 교차 · 3곳 중 여유 최소10.3 kHz");
  await expect(trust).toContainText("완료 · 측정점 21개 + 교차점 확인 10개부하 5 Ω 고정 · 10 ms · 출력 5.01 V");
  await expect(crossings("confirmed")).toHaveCount(4);
  await expect(chart.locator("[data-margin]")).toHaveCount(2);
  await expect(field("Kp")).toHaveValue("0.08");
  await expect(drawing.locator("[data-ac-marker]"), "도면의 AC 주입·분자·분모 표시").toHaveCount(3);
  await shot("6-done");
  const abs = button(response, "abs");
  await expect(button(response, "dB")).toHaveAttribute("aria-pressed", "true");
  const paths = () => chart.locator("[data-curve]").evaluateAll(nodes => nodes.map(n => n.getAttribute("d")));
  const initial = await paths();
  await stableFields(response, expect, {
    selector: ".litzsim-response-chart, button, .litzsim-response-trust",
    actions: [["이득 표시", () => abs.press("Enter")]],
  });
  await expect(abs).toHaveAttribute("aria-pressed", "true");
  expect(await paths()).toEqual(initial);
  await expect(chart.locator('[data-margin="gain"]')).toHaveText("×1.6");
  const plot = response.locator(".litzsim-response-chart");
  await plot.press("+");
  await expect.poll(paths).not.toEqual(initial);
  const zoomed = await paths();
  await button(response, "dB").click();
  expect(await paths()).toEqual(zoomed);
  await abs.click();
  expect(await paths()).toEqual(zoomed);
  await plot.press("Home");
  await checkResponseZoom(page, response, expect, shot, false);
  const points = button(response, "측정점 21개 + 교차점 확인 10개");
  await points.click();
  await expect(response.getByRole("row")).toHaveCount(32);
  await expect(response.getByRole("columnheader")).toHaveText(["주파수 (Hz)", "이득 (dB)", "이득 (abs)", "위상 (°)", "상태"]);
  await shot("table");
  await points.click();

  await button(response, "계단 응답").click();
  await button(response, "보드선도").click();
  await expect(abs).toHaveAttribute("aria-pressed", "true");

  // A signal can also be picked on the drawing.
  await button(response, "직접 선택").click();
  await button(response, "분자 도면에서 선택").click();
  await expect(circuit.getByText("도면에서 분자 신호를 누르세요.")).toBeVisible();
  await drawing.locator('[data-part="ERR"]').first().click();
  await expect(response.getByRole("combobox", { name: "분자 신호" }).or(response.getByRole("button", { name: "분자 신호" }))).toContainText("ERR");
  await shot("6-signals");
  await button(response, "루프 이득").click();
  await expect(metric("위상 여유")).toContainText("9.0°");

  // The other load is measured over the curve of the first. Stopping keeps what was confirmed.
  const load = value => button(response.getByRole("group", { name: "고정할 부하" }), value);
  await load("2.5 Ω").click();
  await expect(chart.locator('[data-curve="base"]')).toHaveCount(2, wait);
  await expect(chart.getByText(/┄ 이전 · Kp 0\.08 · Ki 80 · 부하 5 Ω/)).toBeVisible();
  await wholeCurve();
  await shot("7-compare");
  await button(response, "■ 중지").click();
  await expect(trust).toContainText("중지됨 · 측정점 21개", wait);
  await expect(trust).toContainText("부하 2.5 Ω 고정");
  await expect(button(circuit, "실행")).toBeEnabled();
  await chart.hover();
  await expect(response.getByRole("tooltip")).toContainText(/이전.*dB · [0-9]/);
  await shot("8-canceled");

  // Conditions: a refused value stays in the form with the reason, a corrected one starts.
  await response.getByRole("button", { name: /^100 Hz–25 kHz · 자동/ }).click();
  const form = page.getByRole("dialog", { name: "측정 조건" });
  const typed = (name, value) => form.getByRole("textbox", { name }).fill(value);
  await shot("9-conditions");
  await stableFields(form, expect, { input: form.getByRole("textbox", { name: "끝 주파수" }) });
  await typed("끝 주파수", "60000");
  await expect(form.getByRole("status")).toHaveText(/^△ 권장 대역보다 높은 점 \d+개 · /);
  await shot("9-band");
  await typed("끝 주파수", "");
  await expect(form.getByRole("status")).toHaveCount(0);
  await typed("측정점 수", "0");
  await expect(button(form, "이 조건으로 측정")).toBeDisabled();
  await typed("측정점 수", "20000");
  await button(form, "이 조건으로 측정").click();
  await expect(form.getByRole("alert")).toContainText("측정점 수로 나눌 수 없습니다");
  await typed("측정점 수", "11");
  await button(form, "이 조건으로 측정").click();
  await expect(form).toBeHidden();

  // Closing the tab does not end the sweep, and reopening shows where it is.
  await page.getByRole("button", { name: /^응답.* 닫기$/ }).click();
  await expect(response).toBeHidden();
  await button(circuit, "AC 스윕").click();
  const loop = circuit.getByRole("region", { name: "AC 스윕" }).getByRole("group", { name: "PI_V" });
  await expect(button(loop, "측정")).toBeDisabled();
  await loop.getByRole("button", { name: /^측정 중/ }).click();
  await expect(trust).toBeVisible();
  await wholeCurve();

  // New values can be tried on the whole curve. Applying them ends this sweep and measures anew.
  await field("Kp").fill("0.02");
  await expect(metric("위상 여유")).toContainText("위상 여유 · 예상");
  await expect(chart.locator('[data-curve="predicted"]')).toHaveCount(2);
  await expect(abs).toHaveAttribute("aria-pressed", "true");
  await chart.hover();
  await expect(response.getByRole("tooltip")).toContainText(/예상.*dB · [0-9]/);
  await shot("10-predicted");
  await response.screenshot({ path: join(evidence, "predicted-panel.png") });
  await button(response, "적용하고 다시 측정").click();
  await expect(chart.locator('[data-curve="base"]')).toHaveCount(2, wait);
  await expect(chart.getByText(/┄ 이전 · Kp 0\.08 · Ki 80 · 부하 2\.5 Ω/)).toBeVisible();
  await wholeCurve();
  await finished();
  await expect(field("Kp")).toHaveValue("0.02");
  await expect(trust).toContainText("측정점 11개");
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  await shot("10-remeasured");

  // Every sweep is a record. One can lie behind the newest, or take its place.
  const records = page.getByRole("dialog", { name: "측정 기록" });
  const record = i => records.getByRole("row").nth(i + 1);
  await response.getByRole("button", { name: /^측정 기록 5/ }).click();
  await expect(records.getByRole("row")).toHaveCount(6);
  await expect(record(0)).toContainText("Kp 0.08 → 0.02");
  await expect(record(2)).toContainText("부하만");
  await expect(record(4)).toContainText(/처음.*멈춤/);
  await expect(record(4).getByRole("checkbox")).toBeDisabled();
  await record(3).getByRole("checkbox").click();
  await expect(chart.getByText(/┄ 이전 · Kp 0\.08 · Ki 80 · 부하 5 Ω/)).toBeVisible();
  await shot("11-records");
  await record(3).getByRole("button").click();
  await expect(trust).toContainText("이전 결과");
  await expect(trust).toContainText("부하 5 Ω 고정");
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 확정9.0°");
  await record(4).getByRole("button").click();
  await expect(notice, "기록에서 연 멈춘 측정").toContainText(/VC 전압 .*–.* V/);
  await record(0).getByRole("button").click();
  await expect(trust).not.toContainText("이전 결과");
  await page.keyboard.press("Escape");

  // The periodic load can be measured as it is. Its curve says so, and stopping leaves the part measured.
  await load("그대로").click();
  await expect(trust).toContainText(/고주파 [1-9] \/ 6점/, wait);
  await shot("12-periodic-running");
  await button(response, "■ 중지").click();
  await expect(trust).toContainText("△ 운전점이 5 ms 주기로 변해 곡선 전체를 믿기 어려움", wait);
  await expect(trust).toContainText("중지됨");
  await shot("12-periodic");

  // A window opened later reads the newest record again.
  await button(circuit, "저장").click();
  await expect(circuit.getByText("저장하지 않은 변경")).toHaveCount(0);
  await page.reload();
  await page.getByRole("treeitem", { name: "digital-pwm-buck.litzsim" }).click();
  // The panel that was open is open again.
  await loop.getByRole("button", { name: /^최근 / }).click();
  await expect(trust).toContainText("△ 운전점이 5 ms 주기로 변해 곡선 전체를 믿기 어려움");
  await expect(trust).not.toContainText("이전 결과");
  await response.getByRole("button", { name: /^측정 기록 6/ }).click();
  await record(4).getByRole("button").click();
  await expect(metric("위상 여유")).toHaveText("위상 여유 · 확정9.0°");
  await expect(abs).toHaveAttribute("aria-pressed", "true");
  await shot("13-reopened");
}
