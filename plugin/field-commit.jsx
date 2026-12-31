import React from "react";

export const FieldCommits = React.createContext(null);
/** The editor keeps refused value drafts here. A field without it keeps its own. */
export const RefusedDrafts = React.createContext(undefined);
export const PartValueDrafts = React.createContext(null);

/** A host close request can arrive before React delivers the input's blur. */
export function usePartValueDraft(input, submission, guidance) {
  const session = React.useContext(PartValueDrafts);
  React.useLayoutEffect(() => {
    const control = input.current;
    const element = control?.matches("input, select") ? control : control?.querySelector("select");
    if (!session || !element) return;
    session.drafts.set(element, { ...submission, guidance });
    session.refreshGuidance?.();
    return () => {
      session.drafts.delete(element);
      session.refreshGuidance?.();
    };
  });
}

export function useFieldCommit() {
  const commits = React.useContext(FieldCommits);
  const field = React.useId();
  const clear = React.useCallback(() => commits.clear(field), [commits, field]);
  const run = React.useCallback((commit, info) => commits.run(field, commit, info), [commits, field]);
  React.useLayoutEffect(() => clear, [clear]);
  return { run, clear };
}
