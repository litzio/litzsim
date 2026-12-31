import { execFileSync } from "node:child_process";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkCurves, chooseFile, start, stableFields } from "../ui-actions.mjs";

export const feature = "루프와 전송비의 AC 스윕과 여러 회로";
export const expected = "이미 놓인 AC 주입 블록에서 루프를 측정하고 여유를 확정한다. 이득을 낮출 때의 이득 여유는 그렇다고 적는다. 듀티에서 전류까지의 응답은 PWM이 읽은 값으로 나누고 여유 없이 보인다. 한 회로를 측정하는 동안 다른 회로를 열어도 측정이 이어지며 좁은 창에서도 같은 내용이 보인다";
export const files = [
  "plugin/response-screen.jsx", "plugin/response-session.jsx", "plugin/response-bode.jsx", "plugin/response-chart.jsx",
  "plugin/ac-editor.jsx", "plugin/ac-sweep.js", "plugin/editor.jsx",
];

const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
const wait = { timeout: 60_000 };

/** A boost converter whose duty is a signal, so its wire can carry the perturbation. */
function boost() {
  const document = JSON.parse(readFileSync(new URL("../../examples/boost-dcm.litzsim", import.meta.url)));
  delete document.routes;
  const { parts, nets, layout, variables } = document;
  parts.PWM = { type: "dutyPwm", parameters: { frequency_Hz: "fsw" }, record: { output: true } };
  parts.DUTY = { type: "constant", parameters: { value: "D" } };
  nets.duty = ["DUTY.out", "PWM.duty"];
  layout.DUTY = { x: layout.PWM.x - 8, y: layout.PWM.y };
  Object.assign(variables, { D: 0.5, L: "47uH", Cout: "100uF", Rload: 10, Vinit: "48V" });
  return JSON.stringify(document);
}

/** Two nested loops measured at the current sensor. Its gain margin is how far the gain can fall. */
function nested() {
  const document = JSON.parse(readFileSync(new URL("../../examples/buck-dual-loop.litzsim", import.meta.url)));
  delete document.routes;
  const { parts, nets, layout } = document;
  parts.INJ = { type: "acInjection", parameters: {} };
  nets.current_sample_2 = ["Tag_iL_2.p", "INJ.in"];
  nets.injected = ["INJ.out", "ZOH_I.in"];
  layout.INJ = { x: layout.ZOH_I.x, y: Math.max(...Object.values(layout).map(at => at.y)) + 6 };
  return JSON.stringify(document);
}

export async function run(page, work, log, expect, evidence) {
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const drawing = await start(page, work, "새 회로…");
  const view = name => page.getByRole("tabpanel", { name });
  const parts = panel => ({ panel, trust: panel.locator(".litzsim-response-trust"), chart: panel.locator(".litzsim-response-chart > svg"),
    metric: name => panel.locator(`[data-metric="${name}"]`) });

  // Duty to inductor current. The response has no loop, so there is no margin.
  writeFileSync(join(work, "circuit.litzsim"), boost());
  await drawing.locator('[data-part="DUTY"]').waitFor();
  await button(page, "전체 보기").click();
  await drawing.locator('[data-pin="DUTY.out"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  const transfer = parts(view(/^응답 · circuit\.litzsim/));
  await expect(transfer.trust).toContainText("완료 · 측정점 21개", wait);
  await expect(transfer.panel.locator("[data-metric]")).toHaveCount(0);
  await button(transfer.panel, "직접 선택").click();
  await transfer.panel.getByRole("combobox", { name: "분자 신호" }).selectOption("L1 전류 (A)");
  await expect(transfer.trust).toContainText("분모는 유지한 값 · PWM.duty");
  await checkCurves(transfer.chart, expect, "듀티에서 전류까지의 곡선");
  await button(view(/^circuit\.litzsim/), "전체 보기").click();
  await shot("1-transfer");
  // The next sweep settles for the response on screen.
  await button(transfer.panel, "다시 측정").click();
  await expect(button(transfer.panel, "■ 중지")).toBeVisible();
  await expect(transfer.trust).toContainText("완료 · 측정점 21개", wait);
  await expect(transfer.trust).toContainText("분모는 유지한 값 · PWM.duty");
  await expect(transfer.chart.getByText(/┄ 이전/)).toHaveCount(1);
  await shot("2-transfer-again");

  // Another circuit can be opened while one is measured. It has no sweep of its own, and the measured one goes on.
  await button(transfer.panel, "다시 측정").click();
  await expect(button(transfer.panel, "■ 중지")).toBeVisible();
  const file = join(work, "loop.litzsim");
  copyFileSync(new URL("../../examples/buck-ac-sweep.litzsim", import.meta.url), file);
  await button(view(/^circuit\.litzsim/), "열기…").click();
  await chooseFile(page, file);
  const second = view(/^loop\.litzsim/);
  await expect(button(second, "실행")).toBeEnabled();
  await expect(second.getByText(/^AC 스윕 · /)).toHaveCount(0);
  await expect(transfer.trust).toContainText("완료 · 측정점 21개", wait);

  // The injection block already in this circuit is where its loop is measured.
  await button(second, "AC 스윕").click();
  await button(second.getByRole("region", { name: "AC 스윕" }).getByRole("group", { name: "PI" }), "측정").click();
  const loop = parts(view(/^응답 · loop\.litzsim/));
  await expect(loop.trust).toContainText("완료 · 측정점 21개", wait);
  await expect(loop.metric("위상 여유")).toHaveText("위상 여유 · 확정93.8°");
  await expect(loop.metric("이득 여유")).toHaveText("이득 여유 · 확정4.6 dB · ×1.7");
  await expect(loop.metric("0 dB 교차")).toHaveText("0 dB 교차 · 확정105 Hz");
  await shot("3-loop");
  await button(loop.panel, "abs").click();
  await expect(loop.chart.locator('[data-margin="gain"]')).toHaveText("×1.7");
  await expect(loop.panel.getByRole("tooltip")).toHaveCount(0);
  await shot("3-loop-abs");
  await loop.panel.screenshot({ path: join(evidence, "loop-panel.png") });
  await button(loop.panel, "dB").click();

  await button(loop.panel, "직접 선택").click();
  await loop.panel.getByRole("combobox", { name: "분자 신호" }).selectOption("VC_V");
  await expect(loop.panel.locator("[data-metric]")).toHaveCount(0);
  const denominator = loop.panel.getByRole("combobox", { name: "분모 신호" });
  await stableFields(loop.panel, expect, {
    selector: ".litzsim-response-pair select, input, .litzsim-response-trust button, .litzsim-response-chart",
    actions: [
      ["주입 전단", async () => {
        await denominator.selectOption("INJ_in");
        await expect(button(loop.panel, "주입 후단을 분모로")).toBeVisible();
        await shot("rejected");
      }],
      ["주입 후단", () => button(loop.panel, "주입 후단을 분모로").click()],
    ],
  });
  await expect(loop.panel.getByRole("alert")).toHaveCount(0);
  await button(loop.panel, "루프 이득").click();
  await expect(loop.metric("위상 여유")).toContainText("93.8°");

  // A sweep the command line measured opens too. Its gain margin counts downwards, so the arrow ends on the curve above 0 dB.
  const other = join(work, "nested.litzsim");
  writeFileSync(other, nested());
  execFileSync(cli, ["ac-sweep", other, "--inject", "INJ", "--loop"], { cwd: work });
  await button(second, "열기…").click();
  await chooseFile(page, other);
  const third = view(/^nested\.litzsim/);
  await button(third.getByRole("region", { name: "AC 스윕" }), "최근 6.47 kHz · 53.4°").click();
  const lower = parts(view(/^응답 · nested\.litzsim/));
  await expect(lower.metric("이득 여유")).toHaveText("이득 여유 · 확정16.6 dB · ×6.8이득을 낮출 때", wait);
  await expect(lower.metric("위상 여유")).toHaveText("위상 여유 · 확정53.4°");
  await expect(lower.chart.locator('[data-margin="gain"]')).toContainText("16.6 dB");
  await shot("5-lower-gain");
  await lower.panel.screenshot({ path: join(evidence, "lower-panel.png") });

  // Litzio joins the two groups in a narrow window.
  await page.setViewportSize({ width: 640, height: 900 });
  await page.getByRole("tab", { name: /^응답 · loop/ }).click();
  await button(loop.panel, "다시 측정").click();
  await expect(button(loop.panel, "■ 중지")).toBeVisible();
  await expect(loop.trust).toContainText("완료 · 측정점 21개", wait);
  await expect.poll(() => loop.panel.locator(".litzsim-response").evaluate(e => e.scrollWidth <= e.clientWidth), "가로 넘침").toBe(true);
  await button(loop.panel, "abs").click();
  expect(await loop.metric("이득 여유").locator("span").first().evaluate(e => e.scrollWidth <= e.clientWidth)).toBe(true);
  await shot("4-loop-640");
  await page.getByRole("tab", { name: /^loop\.litzsim/ }).click();
  await button(second, "AC 스윕").click();
  await expect(second.getByRole("region", { name: "AC 스윕" })).toBeHidden();
  await button(second, "전체 보기").click();
  await expect(second.locator("[data-ac-marker] text")).toHaveText(["AC 주입", "INJ", "분자", "주입 전단 (V)", "분모", "주입 후단 (V)"]);
  await shot("4-drawing-640");
}
