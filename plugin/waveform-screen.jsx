import { coreCall } from "./rules.js";
import { Waveform } from "./waveform.jsx";

// The waveform screen (`waveform`). Like the circuit screen's adapter, this is the only
// layer of it that touches Litzio: the plugin invoke channel, confirmation, the plugin
// storage (last result, remembered graphs), the channel from the circuit screen and
// the way back to it.
export default function WaveformScreen({ React, ui, invoke, storage, confirm, openScreen, channel, fileOpen }) {
  const adapter = React.useMemo(() => ({
    call: coreCall(invoke),
    confirm,
    storage,
    channel,
    /** Resolves false when this Litzio cannot open the circuit screen. */
    async openCircuit(file) {
      return typeof openScreen === "function" && openScreen("main", file ? { file } : undefined);
    },
  }), [invoke, confirm, storage, channel, openScreen]);
  const waveOpen = /\.litzwave$/i.test(fileOpen?.path ?? "") ? fileOpen : null;
  return <Waveform ui={ui} adapter={adapter} circuitFile={waveOpen ? undefined : fileOpen?.path}
    circuitRequest={fileOpen?.request} waveOpen={waveOpen} />;
}
