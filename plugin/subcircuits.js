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
    variables: definition.variables ?? {},
  } : rootDocument;
  return { rootDocument, document, revision: layout.revision, layout, trail, scope };
}

export function scopedRequest(sheet) {
  return { document: sheet.rootDocument, in: sheet.scope };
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
