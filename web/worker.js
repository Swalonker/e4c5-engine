// Runs the engine off the main thread. Post {id, request}; get {id, result|error}.
import { loadEngine } from "./e4c5.js";

const ready = loadEngine(new URL("./e4c5.wasm", import.meta.url));

self.onmessage = async (e) => {
  const { id, request } = e.data;
  try {
    const engine = await ready;
    self.postMessage({ id, result: engine.call(request) });
  } catch (err) {
    self.postMessage({ id, error: String(err.message || err) });
  }
};
