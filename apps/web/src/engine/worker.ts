// Analysis worker: hosts the moodwave-wasm core off the main thread so the
// PSP-style UI stays at 60 fps while channels update (UI_SPEC §4).
import init, { psp_analyze_and_classify, contract_meta } from "moodwave-wasm";
import wasmUrl from "moodwave-wasm/moodwave_wasm_bg.wasm?url";

type Req =
  | { type: "init" }
  | { type: "analyze"; id: number; label: string; bytes: Uint8Array };

let ready = false;

async function ensureReady(): Promise<void> {
  if (!ready) {
    await init({ module_or_path: wasmUrl });
    ready = true;
  }
}

self.onmessage = async (e: MessageEvent<Req>) => {
  const msg = e.data;
  if (msg.type === "init") {
    await ensureReady();
    postMessage({ type: "ready", meta: contract_meta() });
    return;
  }
  if (msg.type === "analyze") {
    try {
      await ensureReady();
      // The frozen PSP SensMe engine is the only production analyzer.
      const result = psp_analyze_and_classify(msg.label, msg.bytes);
      postMessage({ type: "analyzed", id: msg.id, result });
    } catch (err) {
      postMessage({ type: "error", id: msg.id, message: String(err) });
    }
  }
};
