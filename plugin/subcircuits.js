export function ownEntry(map, key) {
  return typeof key === "string" && map && Object.hasOwn(map, key) ? map[key] : undefined;
}

export function subcircuitTrail(document, ids) {
  const trail = [];
  let body = document;
  for (const id of ids) {
    const definition = ownEntry(body.parts, id)?.definition;
    const next = ownEntry(document.subcircuits, definition);
    if (!next) break;
    trail.push({ id, definition });
    body = next;
  }
  return trail;
}

export function editorSheet(rootDocument, layout, trail = []) {
  const scope = trail.at(-1)?.definition;
  const definition = ownEntry(rootDocument.subcircuits, scope);
  const document = definition ? {
    ...rootDocument,
    parts: definition.parts,
    nets: definition.nets,
    layout: definition.layout,
    bends: definition.bends ?? {},
    routes: definition.routes ?? {},
    variables: definition.variables ?? {},
  } : rootDocument;
  return { rootDocument, document, revision: layout.revision, layout, trail, scope };
}

export function scopedRequest(sheet) {
  return { document: sheet.rootDocument, in: sheet.scope };
}

export function expandBlockReason(sheet, block) {
  if (block.state) return "블록을 활성으로 되돌린 뒤 펼치세요.";
  if (sheet.scope) return "회로 최상위의 블록만 펼칠 수 있습니다.";
  const parts = ownEntry(sheet.rootDocument.subcircuits, block.definition)?.parts;
  if (Object.values(parts ?? {}).some(part => part.state && ["port", "inputPort", "outputPort"].includes(part.type))) {
    return "정의 안의 포트를 활성으로 되돌린 뒤 펼치세요.";
  }
}

export function definitionUseLabel(path) {
  const parts = /^\/(?:subcircuits\/([^/]+)\/)?parts\/(.+)$/.exec(path);
  return parts ? parts.slice(1).filter(Boolean).join("/") : path;
}

export function locatedPart(document, partPath) {
  if (!partPath) return null;
  const ids = partPath.split("/");
  const id = ids.pop();
  const trail = subcircuitTrail(document, ids);
  if (trail.length !== ids.length) return null;
  const scope = trail.at(-1)?.definition;
  const body = scope === undefined ? document : ownEntry(document.subcircuits, scope);
  return ownEntry(body?.parts, id) ? { trail, id } : null;
}
