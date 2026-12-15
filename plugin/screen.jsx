import { Editor } from "./editor.jsx";
import { WAVEFORM_SCREEN, coreCall } from "./rules.js";

// The circuit screen (`main`). This is the only layer of it that touches Litzio: file
// pickers, confirmation, UI parts, the plugin invoke channel, the plugin storage that
// remembers the view (folded library groups, hidden panels) and the last result, the
// channel to the waveform screen, the file Litzio asked to open, and unsaved state.
// A standalone shell can supply the same adapter.
export default function Screen({ React, ui, invoke, storage, pickPath, confirm, openScreen, channel, fileOpen, setUnsaved }) {
  const adapter = React.useMemo(() => ({
    call: coreCall(invoke),
    async pickCircuit() {
      return (await pickPath({ kind: "file", extensions: [".litzsim"] }))?.path ?? null;
    },
    async pickWave() {
      return (await pickPath({ kind: "file", extensions: [".litzwave"] }))?.path ?? null;
    },
    async pickNewCircuit(options) {
      return (await pickPath({ ...options, kind: "newFile", extension: ".litzsim" }))?.path ?? null;
    },
    confirm,
    storage,
    channel,
    openCircuit: file => openScreen?.("main", { file }) === true,
    openStep: file => openScreen?.("step", { file }),
    openBode: (file, auto) => openScreen?.("bode", auto
      ? { file, beside: true, ifAbsent: true, preserveFocus: true }
      : { file, beside: true }) || (!auto && openScreen?.("bode", { file })),
    setUnsaved,
    /** Resolves false when this Litzio cannot open the waveform screen. */
    async openScreen(file, { ifAbsent, preserveFocus } = {}) {
      return typeof openScreen === "function" && openScreen(WAVEFORM_SCREEN, { beside: true, file, ifAbsent, preserveFocus });
    },
  }), [invoke, pickPath, confirm, storage, channel, openScreen, setUnsaved]);
  return <Editor ui={ui} adapter={adapter} fileOpen={fileOpen} />;
}
