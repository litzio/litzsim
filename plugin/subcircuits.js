export function subcircuitTrail(document, ids) {
  const trail = [];
  let body = document;
  for (const id of ids) {
    const definition = body.parts[id]?.definition;
    const next = definition && document.subcircuits?.[definition];
    if (!next) break;
    trail.push({ id, definition });
    body = next;
  }
  return trail;
}

export function editorSheet(rootDocument, layout, trail = []) {
  const scope = trail.at(-1)?.definition;
  const definition = rootDocument.subcircuits?.[scope];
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

export function locatedPart(document, target) {
  if (!target?.includes("/")) return null;
  const ids = target.split("/");
  const [last] = ids.pop().split(".");
  const trail = subcircuitTrail(document, ids);
  if (trail.length !== ids.length) return null;
  const parts = document.subcircuits[trail.at(-1).definition].parts;
  const id = Object.hasOwn(parts, last) ? last : Object.keys(parts).reduce((match, id) =>
    last.startsWith(id + "_") && id.length > (match?.length ?? 0) ? id : match, null);
  return id ? { trail, id, path: [...ids, id].join("/") } : null;
}
