// Checks the landing page before it is published.
//
//   node tools/site/check.mjs            local checks
//   node tools/site/check.mjs --online   also requests every external link once
//
// Local checks: every file the pages load exists and is addressed relatively, nothing is loaded
// from another server, links into this repository point at files and headings that exist, the
// Korean and English pages have the same structure and links, the web font covers every
// character on the pages, no other simulator is named, and no local path or address leaked in.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SITE = path.join(ROOT, "site");
const REPO = "https://github.com/litzio/litzsim";
const PAGES = ["index.html", "en/index.html"];
const problems = [];
const fail = (where, message) => problems.push(`${where}: ${message}`);
const read = file => readFileSync(file, "utf8");
const walk = folder => readdirSync(folder).flatMap(name => {
  const file = path.join(folder, name);
  return statSync(file).isDirectory() ? walk(file) : [file];
});
const relative = file => path.relative(ROOT, file).replaceAll("\\", "/");

/** GitHub's heading anchors: lower case, punctuation dropped, spaces to hyphens. */
const slug = heading => heading.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replace(/\s/g, "-");
const headings = file => read(file).split("\n").filter(line => /^#{1,6}\s/.test(line))
  .map(line => slug(line.replace(/^#+\s+/, "").replace(/`/g, "").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")));

const attributes = (html, tag) => [...html.matchAll(new RegExp(`<${tag}\\b([^>]*)>`, "g"))].map(match =>
  Object.fromEntries([...match[1].matchAll(/([\w:-]+)(?:="([^"]*)")?/g)].map(([, name, value = ""]) => [name, value])));
const visibleText = html => html.replace(/<!--[\s\S]*?-->/g, "").replace(/<(script|style)\b[\s\S]*?<\/\1>/g, "")
  .replace(/<[^>]*\b(?:alt|aria-label|content)="([^"]*)"[^>]*>/g, " $1 ").replace(/<[^>]+>/g, " ");

const external = new Set();
const shape = {};

for (const page of PAGES) {
  const file = path.join(SITE, page);
  const html = read(file);
  const folder = path.dirname(file);
  const local = reference => {
    const target = path.resolve(folder, decodeURIComponent(reference.split("#")[0].split("?")[0]));
    if (!target.startsWith(SITE)) fail(page, `${reference} points outside site/`);
    else if (!existsSync(target)) fail(page, `${reference} does not exist`);
  };

  // Things the browser loads must be relative files inside site/.
  const loaded = [
    ...attributes(html, "script").map(tag => tag.src),
    ...attributes(html, "link").filter(tag => !["canonical", "alternate"].includes(tag.rel)).map(tag => tag.href),
    ...attributes(html, "img").flatMap(tag => [tag.src, ...(tag.srcset ?? "").split(",").map(item => item.trim().split(/\s+/)[0])]),
    ...attributes(html, "source").flatMap(tag => (tag.srcset ?? "").split(",").map(item => item.trim().split(/\s+/)[0])),
    ...[...html.matchAll(/data-schematic="([^"]*)"/g)].map(match => match[1]),
  ].filter(Boolean);
  for (const reference of loaded) {
    if (/^(?:[a-z]+:)?\/\//i.test(reference) || reference.startsWith("/")) fail(page, `${reference} is not a relative address`);
    else local(reference);
  }

  // Links: in-page anchors, relative files, this repository, and other sites.
  const ids = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(match => match[1]));
  const links = attributes(html, "a").map(tag => tag.href).filter(Boolean);
  for (const href of links) {
    if (href.startsWith("#")) { if (!ids.has(href.slice(1))) fail(page, `${href} has no target on the page`); }
    else if (!/^https?:/.test(href)) local(href.endsWith("/") ? `${href}index.html` : href);
    else if (href.startsWith(REPO)) {
      const [address, anchor] = decodeURIComponent(href.slice(REPO.length)).split("#");
      const blob = address.match(/^\/(?:blob|tree)\/main\/(.+)$/);
      const target = blob ? path.join(ROOT, blob[1]) : address === "" ? path.join(ROOT, "README.md") : null;
      if (!target) external.add(href);
      else if (!existsSync(target)) fail(page, `${href}: no such file in this repository`);
      else if (anchor && !headings(target).includes(anchor)) fail(page, `${href}: no heading "${anchor}" in ${relative(target)}`);
    } else external.add(href);
  }

  if (/\b(?:src|href)="https?:\/\/[^"]*\.(?:js|css|woff2?|png|jpe?g|webp|avif|svg)"/i.test(html.replace(/<meta[^>]*>/g, "")))
    fail(page, "loads a file from another server");
  const named = visibleText(html).match(/\b(?:psim|plecs|simulink|ltspice|pspice|simba|saber|matlab)\b/i);
  if (named) fail(page, `names another tool ("${named[0]}"); the page calls it the reference tool`);

  shape[page] = {
    ids: [...ids].sort().join(" "),
    tags: ["section", "article", "figure", "picture", "h2", "h3", "li", "tr", "td", "a", "code", "canvas"].map(tag => `${tag}:${attributes(html, tag).length}`).join(" "),
    links: links.filter(href => /^https?:/.test(href)).sort().join("\n"),
    numbers: (visibleText(html.slice(html.indexOf("<main"))).match(/\d[\d,.]*\d|\d/g) ?? []).map(number => number.replace(/,/g, ""))
      .filter(number => number.length > 1).sort().join(" "), // one digit may be a word in the other language ("2상", "two-phase")
    characters: new Set(visibleText(html)),
  };
}

// The two languages carry the same structure, links, and numbers.
const [korean, english] = PAGES.map(page => shape[page]);
for (const key of ["ids", "tags", "links", "numbers"]) {
  if (korean[key] === english[key]) continue;
  const [a, b] = [korean[key], english[key]].map(value => value.split(/[\n ]/));
  fail("en/index.html", `${key} differ from index.html: only Korean [${a.filter(item => !b.includes(item)).join(", ")}], only English [${b.filter(item => !a.includes(item)).join(", ")}]`);
}

// Stylesheets and scripts load nothing from elsewhere.
for (const file of walk(SITE).filter(file => /\.(?:css|js|svg)$/.test(file))) {
  const text = read(file).replace(/xmlns(?::\w+)?="[^"]*"/g, "");
  for (const match of text.matchAll(/url\(\s*["']?([^"')]+)/g)) {
    if (/^(?:https?:)?\/\//.test(match[1])) fail(relative(file), `loads ${match[1]}`);
    else if (!match[1].startsWith("data:") && !match[1].startsWith("#") && !existsSync(path.resolve(path.dirname(file), match[1]))) fail(relative(file), `${match[1]} does not exist`);
  }
  if (/\.js$/.test(file) && /(?:fetch|import)\s*\(\s*["'`]https?:/.test(text)) fail(relative(file), "requests another server");
  if (/\.svg$/.test(file) && /<script|\bhref="https?:/.test(text)) fail(relative(file), "has a script or an outside reference");
}

// The sans font has every character the pages show (rerun tools/site/fonts.py after editing copy).
const fonts = read(path.join(SITE, "fonts/fonts.css"));
const covered = new Set();
for (const range of fonts.slice(0, fonts.indexOf("}")).match(/unicode-range:([^;]+)/)[1].split(",")) {
  const [from, to = from] = range.trim().slice(2).split("-").map(value => parseInt(value, 16));
  for (let code = from; code <= to; code++) covered.add(code);
}
const missing = new Set();
for (const page of PAGES) for (const character of shape[page].characters) {
  const code = character.codePointAt(0);
  if (code > 0x20 && !covered.has(code)) missing.add(character);
}
if (missing.size) fail("fonts/fonts.css", `the sans font lacks ${[...missing].join(" ")}; rerun tools/site/fonts.py`);

// Nothing from the machine that built the page.
const LEAKS = [/[A-Za-z]:\\(?:Users|Projects|Windows)/, /\/(?:Users|home)\/[A-Za-z]/, /AppData/, /[\w.+-]+@[\w-]+\.(?:com|net|org|io|kr)\b/, /\\\\[A-Za-z0-9-]+\\/];
for (const file of walk(SITE).filter(file => /\.(?:html|css|js|json|svg|md|txt)$/.test(file))) {
  const text = read(file);
  for (const pattern of LEAKS) { const hit = text.match(pattern); if (hit) fail(relative(file), `contains "${hit[0]}"`); }
}

// Sizes, as a visitor's browser would fetch them.
const size = files => files.reduce((sum, file) => sum + statSync(file).size, 0);
const all = walk(SITE).filter(file => !/README\.md$/.test(file));
const group = pattern => all.filter(file => pattern.test(relative(file)));
const kib = bytes => `${(bytes / 1024).toFixed(1)} KiB`;
const largest = all.reduce((a, b) => (statSync(a).size > statSync(b).size ? a : b));
console.log(`site/: ${all.length} files, ${kib(size(all))} on disk (html ${kib(size(group(/\.html$/)))}, css ${kib(size(group(/\.css$/)))}, js ${kib(size(group(/\.js$/)))}, data ${kib(size(group(/\.json$/)))}, fonts ${kib(size(group(/\.woff2$/)))}, images ${kib(size(group(/\.(?:avif|webp|jpg|png|svg)$/)))})`);
console.log(`largest file: ${relative(largest)} ${kib(statSync(largest).size)}`);

if (process.argv.includes("--online")) {
  for (const href of [...external].sort()) {
    try {
      const response = await fetch(href, { method: "GET", redirect: "follow", headers: { "user-agent": "litzsim-site-check" } });
      if (!response.ok) fail("online", `${href} answered ${response.status}`);
      else console.log(`${response.status} ${href}`);
    } catch (error) {
      const reason = error.cause?.code ?? error.cause?.message ?? error.message;
      fail("online", `${href}: ${reason}`);
    }
  }
} else console.log(`${external.size} external links not requested (use --online): ${[...external].sort().join(", ")}`);

if (problems.length) { console.error(`\n${problems.length} problem(s):\n- ${problems.join("\n- ")}`); process.exit(1); }
console.log("ok");
