import React from "react";

export const FieldCommits = React.createContext(null);

export function useFieldCommit() {
  const commits = React.useContext(FieldCommits);
  const field = React.useId();
  const clear = React.useCallback(() => commits.clear(field), [commits, field]);
  const run = React.useCallback(commit => commits.run(field, commit), [commits, field]);
  React.useLayoutEffect(() => clear, [clear]);
  return { run, clear };
}
