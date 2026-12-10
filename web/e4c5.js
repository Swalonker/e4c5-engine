// JavaScript wrapper for the e4c5 WebAssembly build.
//
//   import { loadEngine } from "./e4c5.js";
//   const engine = await loadEngine("e4c5.wasm");
//   const move = engine.coachMove({ moves: ["e2e4"], elo: 1200, profile });
//
// Every method takes and returns plain objects (see src/api.rs). Searches run
// synchronously, so in a page run them in a Web Worker (see worker.js).

export async function loadEngine(source) {
  const imports = { env: { now_ms: () => performance.now() } };
  let instance;
  if (typeof source === "string" || source instanceof URL) {
    const resp = await fetch(source);
    ({ instance } = await WebAssembly.instantiate(await resp.arrayBuffer(), imports));
  } else {
    ({ instance } = await WebAssembly.instantiate(source, imports));
  }
  return new E4C5(instance);
}

export class E4C5 {
  constructor(instance) {
    this.x = instance.exports;
  }

  call(request) {
    const enc = new TextEncoder().encode(JSON.stringify(request));
    const ptr = this.x.e4c5_alloc(enc.length);
    new Uint8Array(this.x.memory.buffer, ptr, enc.length).set(enc);
    const packed = this.x.e4c5_call(ptr, enc.length);
    this.x.e4c5_free(ptr, enc.length);
    const outPtr = Number(packed >> 32n);
    const outLen = Number(packed & 0xffffffffn);
    const text = new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, outPtr, outLen).slice());
    this.x.e4c5_free(outPtr, outLen);
    const result = JSON.parse(text);
    if (result && result.error) throw new Error(result.error);
    return result;
  }

  coachMove(o) { return this.call({ cmd: "coach_move", ...o }); }
  analyse(o) { return this.call({ cmd: "analyse", ...o }); }
  moment(o) { return this.call({ cmd: "moment", ...o }); }
  insight(o) { return this.call({ cmd: "insight", ...o }); }
  checkMoment(o) { return this.call({ cmd: "check_moment", ...o }); }
  review(o) { return this.call({ cmd: "review", ...o }); }
  recordGame(o) { return this.call({ cmd: "record_game", ...o }); }
}
