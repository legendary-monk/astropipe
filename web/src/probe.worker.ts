import init, { memory_bytes, probe } from "./pkg/astro_wasm.js";

export type ProbeRequest = { kind: "decode"; file: File } | { kind: "reserve"; bytes: number };
export type ProbeReply =
  | { kind: "ready" }
  | { kind: "reserved"; bytes: number }
  | { kind: "decoded"; info: unknown; readMs: number; decodeMs: number; wasmBytes: number }
  | { kind: "failed"; error: string };

const reply = (m: ProbeReply) => postMessage(m);
const held: Uint8Array[] = [];

onmessage = async ({ data }: MessageEvent<ProbeRequest>) => {
  try {
    if (data.kind === "reserve") {
      // Written with a nonzero value so the system commits real memory.
      const block = 32 * 1024 * 1024;
      for (let n = 0; n < data.bytes; n += block) held.push(new Uint8Array(block).fill(1));
      return reply({ kind: "reserved", bytes: held.length * block });
    }
    const t0 = performance.now();
    const bytes = new Uint8Array(await data.file.arrayBuffer());
    const t1 = performance.now();
    const info: unknown = JSON.parse(probe(bytes));
    reply({ kind: "decoded", info, readMs: t1 - t0, decodeMs: performance.now() - t1, wasmBytes: memory_bytes() });
  } catch (e) {
    reply({ kind: "failed", error: e instanceof Error ? e.message : String(e) });
  }
};

await init();
reply({ kind: "ready" });
