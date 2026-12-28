// Writes finished pictures in full size and gives them to the browser as downloads.
import { element } from "./dom";
import { Remote } from "./rpc";
import type { Result } from "./store";
import type { Look } from "./tools";

const FILES = { jpeg: ["jpg", "image/jpeg"], tiff: ["tif", "image/tiff"], tiff32: ["tif", "image/tiff"], fits: ["fits", "application/fits"] } as const;
export type FileKind = keyof typeof FILES;

/** The full picture as a file. `tiff32` and `fits` are the stack without any edit. */
export async function develop(r: Result, kind: FileKind, look: Look): Promise<File> {
  // A fresh worker, because the memory of a worker never shrinks.
  const worker = new Remote();
  try {
    const bytes = await worker.call("develop", r.dir, r.master, kind, JSON.stringify(look));
    const [extension, type] = FILES[kind];
    return new File([bytes], `astro-pipe-${kind === "tiff32" ? "linear-" : ""}${new Date().toISOString().slice(0, 10)}.${extension}`, { type });
  } finally {
    worker.close();
  }
}

export function download(file: File) {
  const link = element("a", { href: URL.createObjectURL(file), download: file.name });
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}
