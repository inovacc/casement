// Several accounts of one application (operator, 2026-12-09: "quiero traer la feature de multiaplicaciones, perfiles … mi cuenta de
// Gmail personal y mi cuenta de Gmail corporativo"; docs/BACKLOG.md B-111). Two forms follow an app's name in `/app`:
//   /app <name> account [list | add <label> | rename <id> <label> | remove <id>]   manages the app's accounts (`accounts_run`)
//   /app <name> as <account> [address]                                             opens the app in that account (`app_open`)
// The word after the name is the only place `as` or `account` count: `/app youtube cats as pets` is still a search for "cats as pets".
import { pickTarget, splitName, type AppRow, type Target } from "./sites";

/** What `/app` answers to `as` with no account after it. */
export const AS_USAGE = "Usage: /app <name> as <account> [address]. /app <name> account list shows the accounts.";

export type AccountRequest =
  /** `accounts_run`'s `args`: `<app id> account <verb> …`. */
  | { kind: "manage"; label: string; args: string }
  /** The app opens in `account` (an id or a name); `target` is what `/app <name> [address]` would open. */
  | { kind: "open"; target: Target; account: string };

/**
 * Reads what follows an app's name in `/app` (`open` already taken off): an account request, an error text, or `null` when the
 * words are neither (a search, an address, or only the name), which `pickTarget` reads as it always did.
 */
export function parseAccount(input: string, apps: AppRow[]): AccountRequest | string | null {
  const split = splitName(input, apps);
  if (!split) return null;
  const manage = /^account(?:\s+(.*))?$/i.exec(split.rest);
  const open = /^as(?:\s+(\S+))?(?:\s+(.*))?$/i.exec(split.rest);
  if (!manage && !open) return null;
  const named = pickTarget(split.name, apps);
  if (typeof named === "string") return named;
  if (manage) return { kind: "manage", label: named.label, args: `${named.app} account ${manage[1]?.trim() ?? "list"}`.trim() };
  const account = open?.[1];
  if (!account) return AS_USAGE;
  const address = open?.[2]?.trim();
  const target = address ? pickTarget(`${split.name} ${address}`, apps) : named;
  if (typeof target === "string") return target;
  return { kind: "open", target, account };
}
