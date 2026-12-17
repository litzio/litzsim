// Release can precede the response, or return to a still-pending point after a detour.
export function previewRequest(sheet, key, pending, send) {
  let request;
  function apply() {
    if (!request) {
      request = pending.get(key) ?? send().finally(() => pending.delete(key));
      pending.set(key, request);
    }
    return request;
  }
  return { sheet, key, apply };
}

// Join a pending preview or reuse its response only for the exact same input.
export function requestEdit(before, scope, input, trialResult, send) {
  return trialResult?.sheet === before && trialResult.key === JSON.stringify([before.revision, scope, input.ops])
    ? trialResult.apply()
    : send({ document: before.rootDocument, in: scope, expectedRevision: before.revision, ...input });
}
