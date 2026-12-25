// The words Casement itself puts in Lumi's panel (the context badge, the names of the tools on a turn's chips, the mark of a
// line a program handed in), in the language the person chose with `/language`. The panel's own words come from the
// library; these are the host's (BUGS B-lumi-panel-speaks-english-to-a-person-who-writes-spanish,
// B-lumi-panel-shows-raw-tool-names).

export type HostLocale = "en" | "es" | "pt-BR";

type Texts = {
  /** The context badge under the panel's header. */
  context: string;
  /** The mark of a note that shows a line a program handed to Lumi. */
  agentLine: string;
  /** A tool's id in words. */
  tools: Record<string, string>;
};

const TEXTS: Record<HostLocale, Texts> = {
  en: {
    context: "Browser: the open page",
    agentLine: "a line a program on this computer handed Lumi through casement --lumi; you did not type it",
    tools: {
      page_read: "Reading the open page",
      platform_read: "Reading an application",
      consult_read: "Reading a consult",
      chatgpt_read: "Reading ChatGPT",
      mail_search: "Searching the mail",
      app_scripts: "Looking for the application's commands",
      "specialist:web-pages": "Web pages specialist",
    },
  },
  es: {
    context: "Navegador: la página abierta",
    agentLine: "una línea que un programa de este equipo le pasó a Lumi con casement --lumi; no la escribiste tú",
    tools: {
      page_read: "Leyendo la página abierta",
      platform_read: "Leyendo una aplicación",
      consult_read: "Leyendo una consulta",
      chatgpt_read: "Leyendo ChatGPT",
      mail_search: "Buscando en el correo",
      app_scripts: "Buscando los comandos de la aplicación",
      "specialist:web-pages": "Especialista en páginas web",
    },
  },
  "pt-BR": {
    context: "Navegador: a página aberta",
    agentLine: "uma linha que um programa deste computador passou para a Lumi com casement --lumi; você não a digitou",
    tools: {
      page_read: "Lendo a página aberta",
      platform_read: "Lendo um aplicativo",
      consult_read: "Lendo uma consulta",
      chatgpt_read: "Lendo o ChatGPT",
      mail_search: "Buscando no e-mail",
      app_scripts: "Buscando os comandos do aplicativo",
      "specialist:web-pages": "Especialista em páginas web",
    },
  },
};

let current: HostLocale = "en";

/** Sets the language the host's own words are said in; the panel calls it when it reads the person's preference. */
export function setHostLocale(locale: HostLocale): void {
  current = locale;
}

/** The host's words in the language in use. */
export function hostTexts(): Texts {
  return TEXTS[current];
}

/** A tool's id in words: its label, or the id with its separators as spaces when it has none yet. */
export function toolWords(id: string): string {
  return TEXTS[current].tools[id] ?? id.replace(/[_:.-]+/g, " ");
}
