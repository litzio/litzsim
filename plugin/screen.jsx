import { Editor } from "./editor.jsx";
import { WAVEFORM_SCREEN, coreCall } from "./rules.js";

// The circuit screen (`main`). This is the only layer of it that touches Litzio: file
// pickers, confirmation, UI parts, the plugin invoke channel, the plugin storage that
// remembers the view (folded library groups, hidden panels) and the last result, the
// channel to the waveform screen and the file Litzio asked to open. A standalone shell
// can supply the same adapter.
export default function Screen({ React, ui, invoke, storage, pickPath, confirm, openScreen, channel, fileOpen }) {
  const adapter = React.useMemo(() => ({
    call: coreCall(invoke),
    async pickCircuit() {
      return (await pickPath({ kind: "file", extensions: [".litzsim"] }))?.path ?? null;
    },
    async pickNewCircuit(options) {
      return (await pickPath({ ...options, kind: "newFile", extension: ".litzsim" }))?.path ?? null;
    },
    confirm,
    storage,
    channel,
    /** Resolves false when this Litzio cannot open the waveform screen. */
    async openScreen() {
      return typeof openScreen === "function" && openScreen(WAVEFORM_SCREEN, { beside: true });
    },
  }), [invoke, pickPath, confirm, storage, channel, openScreen]);
  return <Editor ui={ui} adapter={adapter} fileOpen={fileOpen} />;
}
