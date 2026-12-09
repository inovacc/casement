// The startup splash (`spec/04-startup.md` R-4.1): drawn in the window labelled `splashscreen`, which is created hidden. It
// shows its own window once the mark has loaded, so the first frame anyone sees already carries the mark and the text; a
// timer bounds the wait if the image never reports. The main window and the splash's end belong to the Rust side
// (`src-tauri/src/splash.rs`). The startup update check (R-4.4, R-6.8) runs here: `startupUpdate` below.
import "./splash.scss";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { relaunch } from "@tauri-apps/plugin-process";
import { Update } from "@tauri-apps/plugin-updater";
import { startTheme } from "./theme";

/** How long the window waits for its mark before showing itself without it. */
const MARK_WAIT_MS = 400;

let shown = false;

/** Shows the splash window, once. A failure leaves nothing to recover: the Rust side shows the main window by itself. */
function reveal(): void {
  if (shown) return;
  shown = true;
  try {
    getCurrentWindow()
      .show()
      .catch(() => undefined);
  } catch {
    // A plain browser has no Tauri window.
  }
}

const mark = document.createElement("img");
mark.className = "splash__mark";
mark.src = new URL("../src-tauri/icons/128x128.png", import.meta.url).href;
mark.alt = "";
mark.width = 96;
mark.height = 96;
mark.addEventListener("load", reveal);
mark.addEventListener("error", reveal);

const name = document.createElement("h1");
name.textContent = "Casement";

const status = document.createElement("p");
status.textContent = "Starting…";

const spinner = document.createElement("div");
spinner.className = "splash__spinner";
spinner.setAttribute("role", "status");
spinner.setAttribute("aria-label", "Starting");

const root = document.createElement("main");
root.className = "splash";
root.append(mark, name, status, spinner);
document.body.replaceChildren(root);
document.title = "Casement";

// Neither event may ever arrive for a hidden page, so a timer shows the window too.
window.setTimeout(reveal, MARK_WAIT_MS);

// The person's theme (`src/theme.ts`): the splash repaints when it changes while it is open.
void startTheme();

// The startup update (spec/04 R-4.4, spec/06 R-6.5 to R-6.8): the shell's `update_check` asks the control plane
// (`src-tauri/src/updates.rs`); this page bounds the check, offers to skip it, installs what it finds with a stall
// watchdog and a cancel control, relaunches after an install, and always reports an outcome so the shell can reveal the
// main window (`update_outcome`). While it installs, the shell keeps the main window hidden (`update_installing`).

/** R-6.8: how long the startup check may take. */
const CHECK_MS = 5_000;
/** R-6.8: how long an install may go without a progress event. */
const STALL_MS = 60_000;

/** The plugin's handle of an available update, as `update_check` returns it. */
type Available = {
  rid: number;
  currentVersion: string;
  version: string;
  date?: string;
  body?: string;
  rawJson: Record<string, unknown>;
};

/** What `update_check` answers (R-6.6). */
export type Outcome = {
  outcome: "not_configured" | "up_to_date" | "available" | "unavailable" | "portable_available";
  message?: string;
  code?: string;
  update?: Available;
};

/** The sentence the person reads for an outcome (R-6.6); the client's English error text goes to the log only. */
export function outcomeText(result: Outcome | "timed_out" | "skipped"): string {
  if (result === "timed_out") return "Update check took too long; starting.";
  if (result === "skipped") return "Update check skipped; starting.";
  switch (result.outcome) {
    case "up_to_date":
      return "Casement is up to date.";
    case "available":
      return result.update ? `Version ${result.update.version} is available.` : "An update is available.";
    case "portable_available":
      return result.message ?? "A newer version is available; this copy is portable and does not update itself.";
    case "not_configured":
      return "Starting…";
    default:
      switch (result.code) {
        case "update.no_manifest":
          return "No update has been published yet; starting.";
        case "update.unreachable":
        case "update.rate_limited":
          return "The update service could not be reached; starting.";
        default:
          return "The update could not be checked; starting.";
      }
  }
}

const action = document.createElement("button");
action.type = "button";
action.className = "splash__action";
action.hidden = true;
root.append(action);

/** Shows the control with `label` and resolves with `value` when it is pressed. */
function control<T>(label: string, value: T): Promise<T> {
  return new Promise((resolve) => {
    action.textContent = label;
    action.hidden = false;
    action.onclick = () => resolve(value);
  });
}

function after<T>(ms: number, value: T): Promise<T> {
  return new Promise((resolve) => window.setTimeout(() => resolve(value), ms));
}

/** Downloads and installs; answers how it ended. A cancel or a stall stops the waiting, not the download (R-6.8). */
async function install(found: Available): Promise<"installed" | "cancelled" | "stalled"> {
  await invoke("update_installing");
  status.textContent = `Installing version ${found.version}…`;
  const update = new Update(found);
  let total = 0;
  let received = 0;
  let stalled: (value: "stalled") => void = () => undefined;
  const stall = new Promise<"stalled">((resolve) => (stalled = resolve));
  let watchdog = window.setTimeout(() => stalled("stalled"), STALL_MS);
  const download = update
    .downloadAndInstall((event) => {
      window.clearTimeout(watchdog);
      watchdog = window.setTimeout(() => stalled("stalled"), STALL_MS);
      if (event.event === "Started") total = event.data.contentLength ?? 0;
      if (event.event === "Progress") received += event.data.chunkLength;
      if (total > 0) status.textContent = `Installing version ${found.version}… ${Math.min(100, Math.round((received * 100) / total))}%`;
    })
    .then(() => "installed" as const);
  const ended = await Promise.race([download, stall, control("Cancel", "cancelled" as const)]);
  window.clearTimeout(watchdog);
  action.hidden = true;
  return ended;
}

async function startupUpdate(): Promise<void> {
  try {
    status.textContent = "Checking for updates…";
    const result = await Promise.race([
      invoke<Outcome>("update_check", { trigger: "startup" }),
      after(CHECK_MS, "timed_out" as const),
      control("Skip", "skipped" as const),
    ]);
    action.hidden = true;
    if (typeof result === "string" || result.outcome !== "available" || !result.update) {
      status.textContent = outcomeText(result);
      return;
    }
    const ended = await install(result.update);
    if (ended === "installed") {
      status.textContent = "Restarting…";
      await relaunch();
      return;
    }
    status.textContent = ended === "cancelled" ? "Update cancelled; starting." : "The update stopped progressing; starting.";
  } catch (error) {
    console.warn("[update] the startup check failed:", error);
    action.hidden = true;
    status.textContent = "Starting…";
  } finally {
    void invoke("update_outcome").catch(() => undefined);
  }
}

void startupUpdate();
