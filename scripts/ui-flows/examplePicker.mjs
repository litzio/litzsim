import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { button, start, submit } from "../ui-actions.mjs";

// Spike #973 only: pick an example while a circuit is open and come back. Not a regression flow.
export const feature = "시안 #973: 편집 화면에서 예제 고르기";
export const expected = "같은 예제를 고르고 원래 회로로 돌아오며 장면마다 캡처한다";
export const files = [];

const plan = () => process.env.PICKER_PLAN || "now";

export async function run(page, work, log) {
  const dir = join(process.env.SPIKE_OUT, "973-" + plan());
  mkdirSync(dir, { recursive: true });
  const shot = async name => {
    await delay(500);
    await page.screenshot({ path: join(dir, name + ".png") });
    log("shot " + name);
  };
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim/ });
  await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  await circuit.getByRole("button", { name: "전체 보기" }).click();
  // An unsaved change that must survive the trip.
  await button(circuit, "변수").click();
  await submit(circuit.getByRole("textbox", { name: "Imax 수식 또는 값" }), "9");
  await shot("1-editing");
  const clicks = [];
  const dialog = page.getByRole("dialog");

  if (plan() === "now") {
    const select = await circuit.getByRole("combobox", { name: "예제…" }).elementHandle();
    const box = await select.boundingBox();
    const labels = await select.evaluate(node => [...node.options].map(o => o.text));
    log(`select ${Math.round(box.width)} px, ${labels.length - 1} items, longest ${Math.max(...labels.map(l => l.length))} chars`);
    // The OS draws the open list outside the page. Show the same options in place for the capture.
    await select.evaluate(node => {
      node.size = Math.min(node.options.length, 40);
      Object.assign(node.style, { position: "fixed", zIndex: 9999, width: "auto", height: "auto", maxHeight: "960px",
        top: node.getBoundingClientRect().bottom + "px", left: node.getBoundingClientRect().left + "px",
        background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)" });
    });
    await shot("2-list");
    await select.evaluate(node => { node.size = 0; node.removeAttribute("style"); });
    clicks.push("예제… 상자 열기", "목록에서 항목 고르기");
    await select.selectOption("clllc-current-loop.litzsim");
  } else {
    if (process.env.PICKER_CLOSE_START) {
      // The start tab may already be closed.
      await page.getByRole("tab", { name: /^LitzSim/ }).hover();
      await page.getByRole("button", { name: /LitzSim.*닫기|닫기.*LitzSim/ }).first().click();
      await delay(500);
      await shot("1b-start-closed");
    }
    await button(circuit, "예제…").click();
    clicks.push("예제…");
    const card = page.getByRole("button", { name: "CLLLC 배터리 충전 전류 제어 사본 만들기" });
    await card.waitFor();
    // Wait until the first row of previews has drawn.
    await page.getByText("도면 불러오는 중…").first().waitFor({ state: "detached", timeout: 8000 }).catch(() => log("미리보기 대기 시간 초과"));
    await shot("2-cards");
    if (plan() === "b") {
      await page.getByRole("textbox", { name: "예제 검색" }).fill("충전");
      await shot("2b-search");
    } else {
      await card.scrollIntoViewIfNeeded();
      await shot("2b-scrolled");
    }
    await card.click();
    clicks.push("카드");
  }
  await button(dialog, "만들기").click();
  clicks.push("저장 위치 대화상자의 만들기");
  const copy = page.getByRole("tabpanel", { name: /^clllc-current-loop\.litzsim/ });
  await copy.getByRole("application", { name: "회로도 편집 영역" }).waitFor({ timeout: 20_000 });
  await shot("3-copy-open");
  await page.getByRole("tab", { name: /^buck-dual-loop\.litzsim/ }).click();
  clicks.push("원래 회로 탭");
  await circuit.getByRole("textbox", { name: "Imax 수식 또는 값" }).waitFor();
  log("Imax after return: " + await circuit.getByRole("textbox", { name: "Imax 수식 또는 값" }).inputValue());
  await shot("4-back");
  log(`clicks ${clicks.length}: ${clicks.join(" → ")}`);
}
