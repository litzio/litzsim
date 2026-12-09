// Local preview at the same sub-path GitHub Pages uses: http://127.0.0.1:4173/litzsim/
//
//   node tools/site/serve.mjs [port]
import { createReadStream, existsSync, statSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SITE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../site");
const BASE = "/litzsim/";
const PORT = Number(process.argv[2] ?? 4173);
const TYPES = {
  ".html": "text/html; charset=utf-8", ".css": "text/css; charset=utf-8", ".js": "text/javascript; charset=utf-8",
  ".json": "application/json", ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".webp": "image/webp",
  ".avif": "image/avif", ".woff2": "font/woff2", ".txt": "text/plain; charset=utf-8", ".md": "text/markdown; charset=utf-8",
};

createServer((request, response) => {
  const url = new URL(request.url, "http://localhost");
  if (!url.pathname.startsWith(BASE)) {
    response.writeHead(url.pathname === "/" ? 302 : 404, url.pathname === "/" ? { Location: BASE } : {}).end();
    return;
  }
  let file = path.join(SITE, decodeURIComponent(url.pathname.slice(BASE.length)));
  if (!file.startsWith(SITE)) { response.writeHead(403).end(); return; }
  if (existsSync(file) && statSync(file).isDirectory()) {
    if (!url.pathname.endsWith("/")) { response.writeHead(301, { Location: url.pathname + "/" }).end(); return; }
    file = path.join(file, "index.html");
  }
  if (!existsSync(file)) { response.writeHead(404, { "Content-Type": "text/plain" }).end("Not found"); return; }
  response.writeHead(200, { "Content-Type": TYPES[path.extname(file)] ?? "application/octet-stream", "Cache-Control": "no-store" });
  createReadStream(file).pipe(response);
}).listen(PORT, "127.0.0.1", () => console.log(`http://127.0.0.1:${PORT}${BASE}`));
