import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, settings, start, submit } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "블록 톱니와 소자 속성·회로 전체 실행 설정·미접속 목록";
export const expected = "블록에 고정 크기 톱니가 나타나고 팝업 이동, 내부에서 전체 설정 변경과 복원, 경고 대상 이동이 된다";
export const files = ["plugin/editor.jsx", "plugin/properties.jsx", "plugin/field-commit.jsx"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "PFC와 CLLC 충전 시스템 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^pfc-cllc-system\.litzsim/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const form = page.locator("[data-edit-fields]");
  const gear = button(canvas, "X2 속성 (Enter)");
  const runSettings = button(circuit, "실행 설정");
  const step = form.locator('[data-parameter="timeStep_s"]');
  const close = async () => {
    await button(form, "닫기").click();
    await expect(form).toBeHidden();
  };
  const top = async () => {
    await button(circuit, "회로").click();
    await expect(part("X2")).toBeVisible();
  };
  const shots = async (name, show) => {
    for (const width of [1440, 1920]) {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 1080 });
      for (const mode of ["light", "dark"]) {
        if (await page.locator("html").getAttribute("data-theme") !== mode) {
          await page.getByRole("button", { name: /^색상 모드/ }).click();
          await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
        }
        if (show) await show();
        if (name !== "gear" && name !== "warnings") await expect(form).toBeVisible();
        await page.screenshot({ path: join(evidence, `${name}-${width}-${mode}.png`) });
        if (show && (width !== 1920 || mode !== "dark")) {
          if (name === "warnings") await page.keyboard.press("Escape");
          else await close();
        }
      }
    }
  };
  await button(circuit, "부품").click();
  await button(circuit, "전체 보기").click();
  await expect(runSettings).toHaveText("40 ns · 2 ms");
  await part("X2").hover();
  await expect(gear).toHaveCSS("width", "26px");
  await expect(gear).toBeVisible();
  await part("X2").click();
  await page.mouse.move(10, 10);
  await expect(form).toHaveCount(0);
  await button(circuit, "확대").click();
  await expect(gear).toHaveCSS("height", "26px");
  await shots("gear");
  await gear.dblclick();
  await expect(part("X2")).toBeVisible();
  await expect(form).toHaveCount(0);
  await canvas.press("Enter");
  await expect(form.locator('[data-parameter="Coss"]')).toBeFocused();
  const title = form.locator("[data-edit-title]");
  const drag = async () => {
    const box = await title.boundingBox();
    await page.mouse.move(box.x + 30, box.y + 10);
    await page.mouse.down();
    await page.mouse.move(box.x - 170, box.y + 90, { steps: 8 });
    await page.mouse.up();
    await expect.poll(async () => (await title.boundingBox()).x).toBeCloseTo(box.x - 200, -1);
  };
  await drag();
  const pane = await canvas.boundingBox();
  await page.mouse.move(pane.x + 40, pane.y + 60);
  await page.mouse.wheel(0, 200);
  await expect(gear).toHaveCSS("width", "26px");
  await page.setViewportSize({ width: 760, height: 720 });
  await expect(form.locator('[data-parameter="Coss"]')).toBeInViewport();
  await page.keyboard.press("Escape");
  await expect(canvas).toBeFocused();
  await page.setViewportSize({ width: 1920, height: 1080 });
  await button(circuit, "전체 보기").click();
  await shots("block", async () => {
    await gear.click();
    await expect(form).toContainText("CLLC");
    const clipped = await form.locator("input[placeholder]").evaluateAll(inputs => {
      const context = document.createElement("canvas").getContext("2d");
      return inputs.filter(input => {
        const style = getComputedStyle(input);
        context.font = getComputedStyle(input, "::placeholder").font;
        const available = input.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
        return context.measureText(input.placeholder).width > available;
      }).map(input => input.placeholder);
    });
    expect(clipped, "블록 기본값을 끝까지 표시").toEqual([]);
  });
  await page.setViewportSize({ width: 760, height: 720 });
  await expect(form.locator('[data-parameter="Coss"]')).toBeInViewport();
  await page.setViewportSize({ width: 1920, height: 1080 });
  await close();
  await part("X2").dblclick();
  await expect(part("PI")).toBeVisible();
  await shots("settings", async () => {
    await settings(circuit);
    await expect(form).toContainText("회로 전체");
    await expect(form.getByText("해석 25회마다", { exact: true })).toBeVisible();
  });
  await drag();
  await runSettings.click();
  await expect(form).toBeHidden();
  await settings(circuit);
  await submit(step, "1u");
  await expect(runSettings).toHaveAttribute("title", "해석 간격이 큽니다");
  await shots("coarse", async () => {
    await settings(circuit);
    await expect(button(form, "20.4082 ns 적용")).toBeVisible();
  });
  await button(form, "20.4082 ns 적용").click();
  await expect(step).toHaveValue("20.4082n");
  await expect(form.getByText("해석 49회마다", { exact: true })).toBeVisible();
  await close();
  await button(circuit, "되돌리기").click();
  await expect(runSettings).toHaveText("1 µs · 2 ms");
  await button(circuit, "다시 실행").click();
  await expect(runSettings).not.toHaveText("1 µs · 2 ms");
  await settings(circuit);
  await step.fill("20n");
  await button(circuit, "저장").click();
  const file = join(work, "pfc-cllc-system.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file)).simulation.timeStep_s).toBe(2e-8);
  await expect(part("PI")).toBeVisible();
  await shots("pi", async () => {
    await part("PI").click();
    await expect(circuit.locator("[data-hint]")).toContainText("PI 선택 · 더블클릭 또는 Enter 속성");
    await part("PI").dblclick();
    await expect(form.locator("[data-name]")).toHaveValue("PI");
    await expect(circuit.locator("[data-hint]")).toHaveText("PI 편집 중 · Enter나 닫기로 적용, Esc로 취소");
  });
  await close();
  await top();
  await part("X1").dblclick();
  await expect(part("X2")).toHaveCount(0);
  await part("X1").dblclick();
  await shots("comparator", async () => {
    await part("Cmp1H_inner").dblclick();
    await expect(form.getByRole("textbox")).toHaveCount(1);
    await expect(form.getByRole("checkbox")).toHaveCount(1);
  });
  await close();
  await button(page, "pfc-cllc-system.litzsim 닫기").click();
  await expect(circuit).toHaveCount(0);
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await expect(runSettings).toHaveText("20 ns · 2 ms");
  const rc = JSON.parse(readFileSync("examples/rc.litzsim"));
  rc.parts.Tag = { type: "label", parameters: { text: "aux" } };
  rc.layout.Tag = { x: 12, y: 8 };
  delete rc.nets.input;
  writeFileSync(join(work, "warnings.litzsim"), JSON.stringify(rc));
  const warnings = await openCase(page, work, circuit, "warnings");
  await shots("warnings", async () => {
    await warnings.getByRole("button", { name: /미접속 단자 .*짝 없는 라벨 1/ }).click();
    const list = page.getByRole("dialog", { name: "회로 경고" });
    await expect(button(list, "aux.p")).toBeVisible();
    await expect(list).not.toContainText("Tag");
    await expect(button(list, "aux")).toBeVisible();
  });
  const list = page.getByRole("dialog", { name: "회로 경고" });
  await button(list, "aux").click();
  const tag = warnings.locator('[data-part="Tag"]');
  await expect(tag).toHaveAttribute("data-selected", "true");
  await expect.poll(() => tag.evaluate(element => {
    const box = element.getBoundingClientRect();
    const pane = element.closest('[role="application"]').getBoundingClientRect();
    return Math.max(Math.abs(box.left + box.width / 2 - pane.left - pane.width / 2),
      Math.abs(box.top + box.height / 2 - pane.top - pane.height / 2));
  }), { message: "목록에서 고른 라벨을 도면 가운데로 이동" }).toBeLessThan(16);
}
