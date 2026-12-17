import { button, checkTrace, composeHangul, start, waitForRun } from "../ui-actions.mjs";

export const feature = "예제 실행과 파형 확대·이동";
export const expected = "첫 그래프에 VC_V 선이 그려지고 확대와 이동마다 새 구간의 응답이 그려진다";
export const files = [
  "plugin/start-screen.jsx", "plugin/editor.jsx", "plugin/run-progress.jsx", "plugin/run-progress.js",
  "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js", "plugin/rules.js",
];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await button(circuit, "전체 보기").click();
  log(await checkTrace(page, wave, log));

  const graph = wave.getByLabel(/^그래프 1:/);
  const box = await graph.boundingBox();
  const x = box.x + box.width / 2, y = box.y + box.height / 2;
  const picture = () => graph.evaluate(canvas => canvas.toDataURL());

  // The canvas redraws cached samples at once, so a new picture alone proves nothing.
  // Hold the gesture's wave request until that picture settles. Only the reply can change it again.
  let holding = false, held;
  await page.route("**/api/plugins*", async route => {
    const request = route.request().postDataJSON();
    if (!holding || !request?.operation?.endsWith(".wave")) return route.continue();
    holding = false;
    held = { view: [request.input.from_s, request.input.to_s], send: () => route.continue() };
  });
  async function redraw(name, gesture) {
    await expect(button(wave, "그래프 1 그림 복사")).toBeEnabled();
    const before = await picture();
    held = undefined;
    holding = true;
    await gesture();
    await expect.poll(() => Boolean(held), `${name} 구간의 파형 요청`).toBe(true);
    let cached;
    await expect.poll(async () => {
      const previous = cached;
      cached = await picture();
      return cached !== before && cached === previous;
    }, { message: `${name} 직후의 그림`, intervals: [200] }).toBe(true);
    await held.send();
    await expect.poll(async () => await picture() !== cached, `${name} 구간의 응답으로 다시 그린 그림`).toBe(true);
    log(`${name} ${held.view.join("–")} s`);
    return held.view;
  }

  const width = ([from, to]) => to - from;
  const zoomed = await redraw("확대", async () => {
    await page.mouse.move(x, y);
    await page.mouse.wheel(0, -240);
  });
  const moved = await redraw("이동", async () => {
    await page.mouse.down();
    await page.mouse.move(x + box.width / 10, y);
    await page.mouse.up();
  });
  expect(moved[0], "오른쪽으로 끌면 앞 시각으로 이동").toBeLessThan(zoomed[0]);
  expect(width(moved) / width(zoomed), "이동한 구간의 폭").toBeCloseTo(1, 9);
  const full = await redraw("전체 보기", () => button(wave, "전체 보기").click());
  expect(full[0]).toBeLessThan(moved[0]);
  expect(full[1]).toBeGreaterThan(zoomed[1]);
  await button(wave, "파형 도구").click();
  const from = page.getByLabel("X축 시작 (s)");
  await composeHangul(from, expect);
  expect(await from.getAttribute("aria-invalid"), "조합 중 X축 검사").toBeNull();
  await from.press("Enter");
  await expect(from).toHaveAttribute("aria-invalid", "true");
  await from.press("Escape");
}
