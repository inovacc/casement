// What an `@` in the question offers (Lumi `spec/32` CON-018): Casement's applications. The word that goes into the question is the
// application's id, the one the commands take (`/teams chats @teams`). The panel filters by what was typed.

import type { Mention } from "lumi";

/** An application, as `app_list` gives it. */
export type NamedApp = { id: string; name: string; category: string };

export const appMentions = (apps: NamedApp[]): Mention[] =>
  apps.map((app) => ({ id: `app:${app.id}`, kind: "resource", name: app.name, insert: app.id, origin: app.category }));
