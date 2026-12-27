// The link checker and change detection must resolve the same pages and targets.
export const PAGES = ["index.html", "en/index.html"];
const REPO = "https://github.com/litzio/litzsim";

export const attributes = (html, tag) => [...html.matchAll(new RegExp(`<${tag}\\b([^>]*)>`, "g"))].map(match =>
  Object.fromEntries([...match[1].matchAll(/([\w:-]+)(?:="([^"]*)")?/g)].map(([, name, value = ""]) => [name, value])));

export const links = html => attributes(html, "a").map(({ href }) => {
  if (!href?.trim() || href !== href.trim()) throw new Error("Invalid landing page href");
  return href;
});

export function repositoryLink(href) {
  if (!href.startsWith(REPO)) return null;
  const [address, anchor] = decodeURIComponent(href.slice(REPO.length)).split("#");
  const blob = address.match(/^\/(?:blob|tree)\/main\/(.+)$/);
  const file = blob ? blob[1] : address === "" ? "README.md" : null;
  return file ? { file, anchor } : null;
}
