// LitzSim landing page. Everything here is an enhancement: the page reads without script.
import { examples } from "./examples.js";
import { hero } from "./hero.js";
import { lang } from "./plot.js";
import { scope } from "./scope.js";

const TEXT = lang === "en" ? { copy: "Copy", copied: "Copied" } : { copy: "복사", copied: "복사됨" };
const root = document.documentElement;

// ── Theme: the system setting until the visitor picks one. Stored in this browser only. ──
const systemLight = matchMedia("(prefers-color-scheme: light)");
const currentTheme = () => root.dataset.theme ?? (systemLight.matches ? "light" : "dark");
const announceTheme = () => document.dispatchEvent(new Event("litzsim:theme"));
const toggle = document.querySelector("[data-theme-toggle]");
if (toggle) {
  toggle.hidden = false;
  toggle.setAttribute("aria-pressed", String(currentTheme() === "light"));
  toggle.addEventListener("click", () => {
    const next = currentTheme() === "light" ? "dark" : "light";
    root.dataset.theme = next;
    toggle.setAttribute("aria-pressed", String(next === "light"));
    try { localStorage.setItem("litzsim-theme", next); } catch { /* private mode: the choice lasts for this visit */ }
    announceTheme();
  });
}
systemLight.addEventListener("change", announceTheme);

// ── Header gains a backdrop once the page scrolls under it. ──
const top = document.querySelector("[data-top]");
const stick = () => top?.classList.toggle("stuck", scrollY > 8);
addEventListener("scroll", stick, { passive: true });
stick();

// ── Reveal on scroll. Without motion the stylesheet never hides anything. ──
const revealed = new IntersectionObserver(entries => {
  for (const entry of entries) {
    if (!entry.isIntersecting) continue;
    entry.target.classList.add("in");
    entry.target.querySelector("svg.schem")?.classList.add("draw");
    revealed.unobserve(entry.target);
  }
}, { rootMargin: "0px 0px -12% 0px" });
for (const element of document.querySelectorAll("[data-reveal]")) revealed.observe(element);

// ── Schematics: swap the image for the same SVG inline so it takes page colors and can draw in. ──
async function inlineSchematic(holder) {
  const image = holder.querySelector("img");
  const response = await fetch(new URL(holder.dataset.schematic, document.baseURI));
  if (!response.ok) return;
  const svg = new DOMParser().parseFromString(await response.text(), "image/svg+xml").documentElement;
  if (svg.nodeName !== "svg") return;
  svg.querySelector("style")?.remove();
  svg.querySelector("title")?.remove();
  for (const name of ["stroke", "width", "height"]) svg.removeAttribute(name);
  svg.setAttribute("class", "schem");
  svg.setAttribute("aria-label", image.alt);
  if (holder.closest("[data-bench]") || holder.classList.contains("in")) svg.classList.add("draw");
  image.replaceWith(svg);
}
for (const holder of document.querySelectorAll("[data-schematic]")) inlineSchematic(holder).catch(() => {});

// ── Copy buttons on command blocks. ──
if (navigator.clipboard) {
  for (const block of document.querySelectorAll("[data-copy]")) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = TEXT.copy;
    button.addEventListener("click", async () => {
      await navigator.clipboard.writeText(block.querySelector("pre").textContent.trim());
      button.textContent = TEXT.copied;
      setTimeout(() => { button.textContent = TEXT.copy; }, 1600);
    });
    block.classList.add("has-copy");
    block.append(button);
  }
}

// ── Mobile table: each number carries its column name. ──
for (const table of document.querySelectorAll(".verify-table table")) {
  const heads = [...table.querySelectorAll("thead th")].map(cell => cell.textContent);
  for (const row of table.querySelectorAll("tbody tr")) [...row.children].forEach((cell, index) => { if (index) cell.dataset.k = heads[index]; });
}

hero().catch(() => {}); // on failure the static picture stays
scope();
examples();
