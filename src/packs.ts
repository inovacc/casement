// The host command of the packs: `/packs`. The Rust side (`src-tauri/src/pack_host.rs`) holds the packs compiled into the shell, each
// checked by the guard when the application starts. This file asks for them and writes one line per pack. It runs no turn, evaluates
// no script and records no step (docs/designs/packs-and-page-scripts.md, R-23).
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

type Script = { name: string; hash: string };
type Loaded = { id: string; version: string; state: "loaded"; scripts: Script[] };
type Refused = { id: string; state: "refused"; file: string; reason: string; line: number | null };
type Listing = { packs: (Loaded | Refused)[] };

/** One pack as its line: `linkedin-jobs 0.1.0 listing 3f9a61c0b2d4 loaded`, or the file, the construct and the line that refused it. */
export function packLine(pack: Loaded | Refused): string {
  if (pack.state === "refused") {
    const where = pack.line === null ? pack.file : `${pack.file}, line ${pack.line}`;
    return `${pack.id} refused: ${where}: ${pack.reason}`;
  }
  const scripts = pack.scripts.map((script) => `${script.name} ${script.hash}`).join("  ");
  return `${pack.id} ${pack.version} ${scripts} loaded`;
}

/** `/packs`: one line per pack. */
export async function packsCommand(): Promise<string> {
  try {
    const { packs } = await invoke<Listing>("packs_list");
    if (packs.length === 0) return "No pack is compiled into this build.";
    return packs.map(packLine).join("\n");
  } catch (error) {
    return typeof error === "string" ? inWords(error) : `The packs could not be read: ${inWords(error)}`;
  }
}
