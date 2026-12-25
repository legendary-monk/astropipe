import type { ProbeReply, ProbeRequest } from "./probe.worker";

const FRAMES = 200;
const STACK_BYTES = 450 * 1024 * 1024; // Working memory a 12.5 MP stack needs.

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const input = $<HTMLInputElement>("files");
const start = $<HTMLButtonElement>("start");
const bar = $<HTMLProgressElement>("bar");
const status = $("status");
let files: File[] = [];

input.onchange = () => {
  files = [...(input.files ?? [])];
  const mb = files.reduce((s, f) => s + f.size, 0) / 1e6;
  $("picked").textContent = files.length ? `${files.length} photos selected, ${mb.toFixed(0)} MB.` : "No photos selected.";
  start.disabled = files.length === 0;
};

const spawn = () => new Worker(new URL("./probe.worker.ts", import.meta.url), { type: "module" });

function next(worker: Worker): Promise<ProbeReply> {
  return new Promise((resolve) => {
    worker.onmessage = (e: MessageEvent<ProbeReply>) => resolve(e.data);
    worker.onerror = (e) => resolve({ kind: "failed", error: e.message || "Worker stopped" });
  });
}

function ask(worker: Worker, request: ProbeRequest): Promise<ProbeReply> {
  const answer = next(worker);
  worker.postMessage(request);
  return answer;
}

const median = (v: number[]) => [...v].sort((a, b) => a - b)[v.length >> 1] ?? 0;

async function run() {
  const pool = Math.max(1, Math.min(3, navigator.hardwareConcurrency - 1));
  const read: number[] = [], decode: number[] = [], errors = new Map<string, number>();
  const wasm = new Array<number>(pool).fill(0);
  let first: unknown = null, issued = 0, done = 0;

  status.textContent = "Reserving stack memory";
  const holder = spawn();
  await next(holder);
  const reserved = await ask(holder, { kind: "reserve", bytes: STACK_BYTES });

  const began = performance.now();
  await Promise.all(wasm.map(async (_, slot) => {
    let worker = spawn();
    await next(worker);
    while (issued < FRAMES) {
      const file = files[issued++ % files.length]!;
      const r = await ask(worker, { kind: "decode", file });
      if (r.kind === "decoded") {
        first ??= { file: file.name, bytes: file.size, ...(r.info as object) };
        read.push(r.readMs);
        decode.push(r.decodeMs);
        wasm[slot] = Math.max(wasm[slot]!, r.wasmBytes);
      } else {
        const error = r.kind === "failed" ? r.error : r.kind;
        errors.set(error, (errors.get(error) ?? 0) + 1);
        // A decoder crash leaves the module unusable.
        worker.terminate();
        worker = spawn();
        await next(worker);
      }
      bar.value = ++done;
      status.textContent = `Frame ${done} of ${FRAMES}`;
    }
    worker.terminate();
  }));
  const seconds = (performance.now() - began) / 1000;
  holder.terminate();

  return {
    frames: done,
    decoded: decode.length,
    errors: Object.fromEntries(errors),
    seconds: +seconds.toFixed(1),
    decodeOnlyMinutesPer1000: +((seconds / done) * 1000 / 60).toFixed(1),
    medianReadMs: Math.round(median(read)),
    medianDecodeMs: Math.round(median(decode)),
    workers: pool,
    wasmMB: wasm.map((b) => Math.round(b / 1048576)),
    stackMemory: reserved.kind === "reserved" ? "ok" : reserved,
    cores: navigator.hardwareConcurrency,
    deviceMemoryGB: (navigator as { deviceMemory?: number }).deviceMemory,
    folderPicker: "showDirectoryPicker" in window,
    browser: navigator.userAgent,
    first,
  };
}

start.onclick = async () => {
  start.disabled = input.disabled = true;
  bar.hidden = false;
  bar.value = 0;
  const lock = await navigator.wakeLock?.request("screen").catch(() => null);
  try {
    $("report").textContent = JSON.stringify(await run(), null, 1);
    $("result").hidden = false;
    status.textContent = "Test finished.";
  } catch (e) {
    status.textContent = `Test stopped: ${e instanceof Error ? e.message : e}`;
  } finally {
    await lock?.release();
    start.disabled = input.disabled = false;
  }
};

$("copy").onclick = async () => {
  try {
    await navigator.clipboard.writeText($("report").textContent ?? "");
    $("copy").textContent = "Copied";
  } catch {
    getSelection()?.selectAllChildren($("report"));
    $("copy").textContent = "Report selected. Use the copy option of the phone.";
  }
};
