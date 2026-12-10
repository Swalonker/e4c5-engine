// Smoke test for the WebAssembly build: node web/test.mjs
import { readFile } from "node:fs/promises";
import { loadEngine } from "./e4c5.js";

const wasm = await readFile(new URL("../target/wasm32-unknown-unknown/release/e4c5_engine.wasm", import.meta.url));
const engine = await loadEngine(wasm);

const a = engine.analyse({ fen: "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", depth: 5 });
if (a.best !== "b5c7") throw new Error(`expected the fork Nc7+, got ${a.best}`);

const m = engine.coachMove({ moves: ["e2e4"], elo: 900, seed: 3 });
if (!m.san) throw new Error("coach move missing");

const profile = { name: "me", rating: 1200, puzzles: [
  { id: "fork-1", fen: "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", moves: ["b5c7"], themes: ["fork"] } ] };
const moment = engine.moment({ fen: "4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1", profile });
if (!moment || moment.puzzle_id !== "fork-1") throw new Error("puzzle moment not found");

const ins = engine.insight({ fen: "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", depth: 4 });
if (!ins.crucial || ins.crucial.answer_uci !== "b5c7") throw new Error("crucial fork not found");

const review = engine.review({ moves: ["e4", "e5", "Nf3", "Qh4"], color: "black", depth: 5 });
console.log(review.moves.at(-1).explanation);
console.log("wasm ok:", a.san, m.san, moment.announcement);
