// The image that goes with one message (`src-tauri/src/images.rs`): the bytes go to the Rust side, which checks them and keeps
// them in memory until the message is sent. The small picture beside the question is drawn from the file itself.

import { invoke } from "@tauri-apps/api/core";
import type { HostAttachments } from "lumi";

/** The same number as `MAX_BYTES` of `images.rs`. */
export const MAX_IMAGE_BYTES = 5 * 1024 * 1024;

/** The file as a `data:` address, the only kind of inline picture the window's content policy draws. */
function picture(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error ?? new Error("the file could not be read"));
    reader.readAsDataURL(file);
  });
}

export const attachments: HostAttachments = {
  maxBytes: MAX_IMAGE_BYTES,
  read: async (file) => {
    const preview = await picture(file);
    const id = await invoke<string>("image_read", new Uint8Array(await file.arrayBuffer()));
    return { id, preview };
  },
  forget: (id) => invoke("image_forget", { id }),
};
