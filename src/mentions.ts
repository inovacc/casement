// What an `@` in the question offers (Lumi `spec/32` CON-018): Casement's applications. The word that goes into the question is the
// application's id, the one the commands take (`/teams chats @teams`). The panel filters by what was typed.

import type { Mention } from "lumi";
import { hostLocale, type HostLocale } from "./host-texts";

/** An application, as `app_list` gives it. */
export type NamedApp = { id: string; name: string; category: string };

/** The kinds of application in the panel's language; the kind's own word is the English one. */
const KINDS: Record<Exclude<HostLocale, "en">, Record<string, string>> = {
  es: {
    ai: "IA", banking: "banco", browser: "navegador", business: "empresa", cloud: "nube", consumer: "consumidor", finance: "finanzas",
    government: "gobierno", jobs: "empleo", media: "multimedia", messaging: "mensajes", news: "noticias", search: "búsqueda", social: "redes sociales", work: "trabajo",
  },
  "pt-BR": {
    ai: "IA", banking: "banco", browser: "navegador", business: "empresa", cloud: "nuvem", consumer: "consumidor", finance: "finanças",
    government: "governo", jobs: "emprego", media: "mídia", messaging: "mensagens", news: "notícias", search: "busca", social: "redes sociais", work: "trabalho",
  },
};

const kindWord = (category: string): string => {
  const locale = hostLocale();
  return (locale === "en" ? undefined : KINDS[locale][category]) ?? category;
};

export const appMentions = (apps: NamedApp[]): Mention[] =>
  apps.map((app) => ({ id: `app:${app.id}`, kind: "resource", name: app.name, insert: app.id, origin: kindWord(app.category) }));
