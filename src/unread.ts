// What an unread count looks like on a tab: nothing for 0, the number up to 99, `99+` above. The same words as the taskbar's disc and
// another application's profile picker (`src-tauri/src/unread.rs` `badge_label` here). The count is computed in Rust from the
// page title and sent in `TabInfo.unread`; a locked tab's is 0.

/** The label of a count, or an empty string when there is nothing to show. A count that is not a whole number above 0 shows nothing. */
export function badgeLabel(count: number): string {
  if (!Number.isSafeInteger(count) || count <= 0) return "";
  return count > 99 ? "99+" : String(count);
}

/** The words a screen reader says for a tab with `count` unread: "3 unread", "99+ unread"; nothing for 0. */
export function badgeSpeech(count: number): string {
  const label = badgeLabel(count);
  return label ? `${label} unread` : "";
}
