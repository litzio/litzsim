import { Editor } from "./editor.jsx";
import { coreCall } from "./rules.js";
import { circuitTab, startTab, waveformTab } from "./editor-commands.js";

// The circuit screen (`main`). This is the only layer of it that touches Litzio: file
// pickers, confirmation, UI parts, the plugin invoke channel, the plugin storage that
// remembers the view (folded library groups, hidden panels) and the last result, the
// channel to the waveform screen, the file Litzio asked to open, and unsaved state.
// A standalone shell can supply the same adapter.
export default function Screen({ React, ui, invoke, storage, pickPath, confirm, openScreen, channel, fileOpen, setUnsaved }) {
  const adapter = React.useMemo(() => ({
    call: coreCall(invoke),
    // Without a start folder Litzio chooses its own starting place.
    async pickCircuit(initialPath) {
      return (await pickPath({ kind: "file", extensions: [".litzsim"], ...initialPath && { initialPath } }))?.path ?? null;
    },
    async pickFolder(initialPath) {
      return (await pickPath({ kind: "folder", ...initialPath && { initialPath } }))?.path ?? null;
    },
    async pickWave(initialPath) {
      return (await pickPath({ kind: "file", extensions: [".litzwave"], ...initialPath && { initialPath } }))?.path ?? null;
    },
    async pickNewCircuit({ initialPath, ...options }) {
      return (await pickPath({ ...options, kind: "newFile", extension: ".litzsim", ...initialPath && { initialPath } }))?.path ?? null;
    },
    confirm,
    storage,
    channel,
    openCircuit: file => openScreen?.(...circuitTab(file)) === true,
    openStart: () => openScreen?.(...startTab()) === true,
    async openScreen(file, options) {
      return typeof openScreen === "function" && openScreen(...waveformTab(file, options));
    },
    openStep: file => openScreen?.("step", { file }),
    openBode: (file, auto) => openScreen?.("bode", auto
      ? { file, beside: true, ifAbsent: true, preserveFocus: true }
      : { file, beside: true }) || (!auto && openScreen?.("bode", { file })),
    setUnsaved,
  }), [invoke, pickPath, confirm, storage, channel, openScreen, setUnsaved]);
  return <Editor ui={ui} adapter={adapter} fileOpen={fileOpen} />;
}
