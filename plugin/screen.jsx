import { Editor } from "./editor.jsx";

// The only layer that touches Litzio: file pickers, confirmation, UI parts, the
// plugin invoke channel and the plugin storage that remembers the view (folded
// library groups, hidden panels). A standalone shell can supply the same adapter.
export default function Screen({ React, ui, invoke, storage, pickPath, confirm }) {
  const adapter = React.useMemo(() => ({
    async call(operation, input = {}) {
      const response = await invoke(operation, input);
      if (response?.ok !== true) {
        const error = new Error(response?.error?.message ?? "LitzSim core did not complete the request.");
        error.code = response?.error?.code;
        error.targetId = response?.error?.targetId;
        error.hint = response?.error?.hint;
        throw error;
      }
      return response;
    },
    async pickCircuit() {
      return (await pickPath({ kind: "file", extensions: [".litzsim"] }))?.path ?? null;
    },
    async pickNewCircuit(options) {
      return (await pickPath({ ...options, kind: "newFile", extension: ".litzsim" }))?.path ?? null;
    },
    confirm,
    storage,
  }), [invoke, pickPath, confirm, storage]);
  return <Editor ui={ui} adapter={adapter} />;
}
