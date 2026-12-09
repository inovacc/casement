// Locking an application's account behind a PIN (operator, 2026-12-09: "yo podría bloquear una aplicación para no ser vista";
// docs/BACKLOG.md B-111, slice S3). `/lock` reads what follows it here; the PIN itself is never part of a command's text: the
// commands that need it open an inline form (`lock-form.tsx`) whose boxes go straight to the Rust side (`src-tauri/src/lock.rs`).
//   /lock <app> [as <account>]           locks that account now (a PIN must exist)
//   /lock off <app> [as <account>]       takes the lock off, with the PIN (form)
//   /lock unlock <app> [as <account>]    opens it for this run, with the PIN (form); closed again 60 s after its tab is left
//   /lock list                           the locked accounts
//   /lock pin                            sets the PIN, or changes it (form)
//   /lock pin off                        removes the PIN, with the PIN (form); refused while an account is locked
import { pickTarget, splitName, type AppRow } from "./sites";

export const LOCK_USAGE =
  "Usage: /lock <app> [as <account>] | /lock off <app> [as <account>] | /lock unlock <app> [as <account>] | /lock list | /lock pin | /lock pin off";

/** What `/lock` answers to `as` with no account after it. */
export const LOCK_AS_USAGE = "Usage: /lock <app> as <account>. /app <name> account list shows an app's accounts.";

export type LockRequest =
  | { kind: "list" }
  /** Opens the form that sets or changes the PIN. */
  | { kind: "pin" }
  /** Opens the form that removes the PIN. */
  | { kind: "clear" }
  /** `lock` locks at once; `off` and `unlock` open the form that asks for the PIN. `account` is an id or a name; none is the default account. */
  | { kind: "lock" | "off" | "unlock"; app: string; label: string; account?: string };

/** The app and the account in `text` (`<app> [as <account>]`), or the text that says why not. */
function parseTarget(kind: "lock" | "off" | "unlock", text: string, apps: AppRow[]): LockRequest | string {
  const split = splitName(text, apps);
  if (!split) return `I couldn't find “${text}” among Casement's apps. /app lists them.`;
  const named = pickTarget(split.name, apps);
  if (typeof named === "string") return named;
  if (named.app === "browser") return "The Browser has no accounts: it opens any address in one session, so it cannot be locked.";
  if (!split.rest) return { kind, app: named.app, label: named.label };
  const as = /^as(?:\s+(.+))?$/i.exec(split.rest);
  if (!as) return `After the app's name only “as <account>” follows. ${LOCK_USAGE}`;
  const account = as[1]?.trim();
  if (!account) return LOCK_AS_USAGE;
  return { kind, app: named.app, label: named.label, account };
}

/** Reads what follows `/lock`: a request, or the text that answers it (usage, an unknown app). */
export function parseLock(input: string, apps: AppRow[]): LockRequest | string {
  const text = input.trim().replace(/\s+/g, " ");
  if (!text) return LOCK_USAGE;
  const [first = "", ...more] = text.split(" ");
  const word = first.toLocaleLowerCase();
  const rest = more.join(" ");
  if (word === "list") return rest ? LOCK_USAGE : { kind: "list" };
  if (word === "pin") {
    if (!rest) return { kind: "pin" };
    return rest.toLocaleLowerCase() === "off" ? { kind: "clear" } : LOCK_USAGE;
  }
  if (word === "off" || word === "unlock") return rest ? parseTarget(word, rest, apps) : LOCK_USAGE;
  return parseTarget("lock", text, apps);
}
