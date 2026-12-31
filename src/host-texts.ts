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
  /** The mail agent's note (`jobs.ts`): what it found, that it could not look, and where it is paused. */
  mailAgent: { found: (count: number, at: string) => string; stopped: (at: string) => string; mark: string };
  /** The right click of a page (`src-tauri/src/page_menu.rs`): why one of its tools did not do its part. */
  pageMenu: { notHanded: (why: string) => string; notCopied: (why: string) => string; mark: string };
  /** What a source of an answer is (`sources.rs`), by the kind the Rust side gives it. */
  sources: Record<string, string>;
  /** A tool's id in words. */
  tools: Record<string, string>;
};

const TEXTS: Record<HostLocale, Texts> = {
  en: {
    context: "Browser: the open page",
    agentLine: "a line a program on this computer handed Lumi through casement --lumi; you did not type it",
    mailAgent: {
      found: (count, at) => (count === 1 ? `The mail agent found 1 new email in Gmail at ${at}.` : `The mail agent found ${count} new emails in Gmail at ${at}.`),
      stopped: (at) => `The mail agent could not look at Gmail at ${at}. It tries again by itself and says so here only once.`,
      mark: "the mail agent looks at Gmail by itself and only reads; /schedule shows its last look and turns it off",
    },
    pageMenu: {
      notHanded: (why) => `Lumi did not get the text: ${why}`,
      notCopied: (why) => `Nothing was copied: ${why}`,
      mark: "from the right click of a page; nothing was sent",
    },
    sources: { page: "Web page", email: "Email", chat: "Chat", document: "Document", post: "Post" },
    tools: {
      page_read: "Reading the open page",
      platform_read: "Reading an application",
      consult_read: "Reading a consult",
      chatgpt_read: "Reading ChatGPT",
      mail_search: "Searching the mail",
      schedule_change: "Preparing a change of the schedule",
      app_scripts: "Looking for the application's commands",
      mail_read: "Reading an email",
      instagram_posts: "Looking through the saved Instagram posts",
      hunter_people: "Looking at who evaluated you",
      hunter_person: "Looking at one person who evaluated you",
      ask_peer: "Asking another Lumi",
      peer_received: "Reading what another Lumi sent",
      page_open_url: "Opening an address",
      page_learn: "Learning how a page works",
      page_search: "Searching in a page",
      agent_answer: "Answering a question",
      "new-mail": "Looking for new email in Gmail",
      "collect-at-start": "Collecting the saved Instagram posts",
      "specialist:web-pages": "Web pages specialist",
    },
  },
  es: {
    context: "Navegador: la página abierta",
    agentLine: "una línea que un programa de este equipo le pasó a Lumi con casement --lumi; no la escribiste tú",
    mailAgent: {
      found: (count, at) => (count === 1 ? `El agente de correo encontró 1 correo nuevo en Gmail a las ${at}.` : `El agente de correo encontró ${count} correos nuevos en Gmail a las ${at}.`),
      stopped: (at) => `El agente de correo no pudo mirar Gmail a las ${at}. Lo intenta de nuevo solo y aquí lo dice una sola vez.`,
      mark: "el agente de correo mira Gmail por su cuenta y solo lee; /schedule muestra su última mirada y lo apaga",
    },
    pageMenu: {
      notHanded: (why) => `El texto no llegó a Lumi: ${why}`,
      notCopied: (why) => `No se copió nada: ${why}`,
      mark: "del clic derecho de una página; no se envió nada",
    },
    sources: { page: "Página web", email: "Correo", chat: "Chat", document: "Documento", post: "Publicación" },
    tools: {
      page_read: "Leyendo la página abierta",
      platform_read: "Leyendo una aplicación",
      consult_read: "Leyendo una consulta",
      chatgpt_read: "Leyendo ChatGPT",
      mail_search: "Buscando en el correo",
      schedule_change: "Preparando un cambio de la programación",
      app_scripts: "Buscando los comandos de la aplicación",
      mail_read: "Leyendo un correo",
      instagram_posts: "Mirando las publicaciones guardadas de Instagram",
      hunter_people: "Mirando quién te evaluó",
      hunter_person: "Mirando a una persona que te evaluó",
      ask_peer: "Preguntando a otra Lumi",
      peer_received: "Leyendo lo que mandó otra Lumi",
      page_open_url: "Abriendo una dirección",
      page_learn: "Aprendiendo cómo funciona una página",
      page_search: "Buscando en una página",
      agent_answer: "Respondiendo una pregunta",
      "new-mail": "Buscando correo nuevo en Gmail",
      "collect-at-start": "Recogiendo las publicaciones guardadas de Instagram",
      "specialist:web-pages": "Especialista en páginas web",
    },
  },
  "pt-BR": {
    context: "Navegador: a página aberta",
    agentLine: "uma linha que um programa deste computador passou para a Lumi com casement --lumi; você não a digitou",
    mailAgent: {
      found: (count, at) => (count === 1 ? `O agente de e-mail encontrou 1 e-mail novo no Gmail às ${at}.` : `O agente de e-mail encontrou ${count} e-mails novos no Gmail às ${at}.`),
      stopped: (at) => `O agente de e-mail não conseguiu olhar o Gmail às ${at}. Ele tenta de novo sozinho e avisa aqui uma vez só.`,
      mark: "o agente de e-mail olha o Gmail por conta própria e só lê; /schedule mostra a última olhada e o desliga",
    },
    pageMenu: {
      notHanded: (why) => `O texto não chegou à Lumi: ${why}`,
      notCopied: (why) => `Nada foi copiado: ${why}`,
      mark: "do clique direito de uma página; nada foi enviado",
    },
    sources: { page: "Página da web", email: "E-mail", chat: "Conversa", document: "Documento", post: "Publicação" },
    tools: {
      page_read: "Lendo a página aberta",
      platform_read: "Lendo um aplicativo",
      consult_read: "Lendo uma consulta",
      chatgpt_read: "Lendo o ChatGPT",
      mail_search: "Buscando no e-mail",
      schedule_change: "Preparando uma mudança da programação",
      app_scripts: "Buscando os comandos do aplicativo",
      mail_read: "Lendo um e-mail",
      instagram_posts: "Olhando as publicações salvas do Instagram",
      hunter_people: "Olhando quem avaliou você",
      hunter_person: "Olhando uma pessoa que avaliou você",
      ask_peer: "Perguntando a outra Lumi",
      peer_received: "Lendo o que outra Lumi enviou",
      page_open_url: "Abrindo um endereço",
      page_learn: "Aprendendo como uma página funciona",
      page_search: "Buscando em uma página",
      agent_answer: "Respondendo a uma pergunta",
      "new-mail": "Buscando e-mail novo no Gmail",
      "collect-at-start": "Recolhendo as publicações salvas do Instagram",
      "specialist:web-pages": "Especialista em páginas web",
    },
  },
};

let current: HostLocale = "en";

/** Sets the language the host's own words are said in; the panel calls it when it reads the person's preference. */
export function setHostLocale(locale: HostLocale): void {
  current = locale;
  document.documentElement.lang = locale;
}

/** The language in use. */
export function hostLocale(): HostLocale {
  return current;
}

/** The host's words in the language in use. */
export function hostTexts(): Texts {
  return TEXTS[current];
}

/** A tool's id in words: its label, or the id with its separators as spaces when it has none yet. */
export function toolWords(id: string): string {
  return TEXTS[current].tools[id] ?? id.replace(/[_:.-]+/g, " ");
}

/** An answer with what each of its sources is said in words (`sources.rs` gives the kind's id). */
export function withSourceWords<T extends object>(answer: T): T {
  const { references } = answer as { references?: { kind?: string }[] };
  if (!references) return answer;
  return { ...answer, references: references.map((r) => ({ ...r, kind: r.kind && (TEXTS[current].sources[r.kind] ?? r.kind) })) };
}
