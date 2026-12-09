import React from "react";

export const FieldCommits = React.createContext(null);
export const PartValueDrafts = React.createContext(null);

/** A host close request can arrive before React delivers the input's blur. */
export function usePartValueDraft(input, commit) {
  const drafts = React.useContext(PartValueDrafts);
  React.useLayoutEffect(() => {
    const element = input.current;
    if (!drafts || !element) return;
    drafts.set(element, commit);
    return () => drafts.delete(element);
  });
}

export function useFieldCommit() {
  const commits = React.useContext(FieldCommits);
  const field = React.useId();
  const clear = React.useCallback(() => commits.clear(field), [commits, field]);
  const run = React.useCallback(commit => commits.run(field, commit), [commits, field]);
  React.useLayoutEffect(() => clear, [clear]);
  return { run, clear };
}
