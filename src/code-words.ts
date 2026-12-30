// The sentence Lumi's panel shows for the code of a failed call or a failed turn; the panel puts the code after it (its
// `codeLabel`, R-13.41). A code says what happened, not why, so a sentence claims no cause the code does not name. One with no
// sentence of its own takes its family's; a code of a family unknown here is shown alone, as before
// (BUGS B-lumi-panel-shows-raw-tool-names).

import { hostLocale, type HostLocale } from "./host-texts";

type Said = Record<HostLocale, string>;
const say = (en: string, es: string, pt: string): Said => ({ en, es, "pt-BR": pt });

const CODES: Record<string, Said> = {
  "page.none": say("No page is open to read.", "No hay ninguna página abierta que leer.", "Não há nenhuma página aberta para ler."),
  "page.unreadable": say("The page could not be read.", "No se pudo leer la página.", "Não foi possível ler a página."),
  "page.open_failed": say("The page did not open.", "La página no se abrió.", "A página não abriu."),
  "page.stale": say("The page changed while Lumi was working on it.", "La página cambió mientras Lumi trabajaba en ella.", "A página mudou enquanto a Lumi trabalhava nela."),
  "page.node_changed": say("The page changed while Lumi was working on it.", "La página cambió mientras Lumi trabajaba en ella.", "A página mudou enquanto a Lumi trabalhava nela."),
  "page.left_site": say("Lumi stopped because the page went to another site.", "Lumi se detuvo porque la página pasó a otro sitio.", "A Lumi parou porque a página foi para outro site."),
  "page.no_progress": say("Lumi stopped: the page was not changing with its steps.", "Lumi se detuvo: la página no cambiaba con sus pasos.", "A Lumi parou: a página não mudava com os passos dela."),
  "page.budget_actions": say("Lumi stopped at its limit of steps on a page.", "Lumi se detuvo en su límite de pasos en una página.", "A Lumi parou no limite de passos em uma página."),
  "page.budget_decisions": say("Lumi stopped at its limit of steps on a page.", "Lumi se detuvo en su límite de pasos en una página.", "A Lumi parou no limite de passos em uma página."),
  "page.budget_time": say("Lumi stopped at its time limit on a page.", "Lumi se detuvo en su límite de tiempo en una página.", "A Lumi parou no limite de tempo em uma página."),
  "page.typing_not_allowed": say("Lumi may not type in that field.", "Lumi no puede escribir en ese campo.", "A Lumi não pode escrever nesse campo."),
  "page.stopped": say("The work on the page was stopped.", "Se detuvo el trabajo en la página.", "O trabalho na página foi interrompido."),
  "agent.archived": say("That agent is archived. /team brings it back.", "Ese agente está archivado. /team lo trae de vuelta.", "Esse agente está arquivado. /team o traz de volta."),
  "transport.no_credential": say("Lumi has no key for the AI service yet. /setup adds it.", "Lumi todavía no tiene la clave del servicio de IA. /setup la agrega.", "A Lumi ainda não tem a chave do serviço de IA. /setup a adiciona."),
  "platform.unreachable": say("The AI service could not be reached. Check the internet connection.", "No se pudo llegar al servicio de IA. Revisa la conexión a internet.", "Não foi possível acessar o serviço de IA. Verifique a conexão com a internet."),
  "platform.rate_limited": say("The AI service asks to wait before the next question.", "El servicio de IA pide esperar antes de la próxima pregunta.", "O serviço de IA pede para esperar antes da próxima pergunta."),
  "platform.invalid_credentials": say("The AI service did not accept the key. /setup changes it.", "El servicio de IA no aceptó la clave. /setup la cambia.", "O serviço de IA não aceitou a chave. /setup a troca."),
  "platform.credential_unreadable": say("The key of the AI service could not be read from Windows.", "No se pudo leer de Windows la clave del servicio de IA.", "Não foi possível ler do Windows a chave do serviço de IA."),
  "platform.route_forbidden": say("The key in use has no permission for this model.", "La clave en uso no tiene permiso para este modelo.", "A chave em uso não tem permissão para este modelo."),
  "platform.internal_error": say("The AI service failed on its side. Ask again.", "El servicio de IA falló de su lado. Pregunta de nuevo.", "O serviço de IA falhou do lado dele. Pergunte de novo."),
  "platform.capability_unavailable": say("The AI service does not offer this here.", "El servicio de IA no ofrece esto aquí.", "O serviço de IA não oferece isto aqui."),
  "turn.cancelled": say("The answer was stopped.", "La respuesta se detuvo.", "A resposta foi interrompida."),
  "turn.empty_answer": say("The model answered nothing. Ask again.", "El modelo no respondió nada. Pregunta de nuevo.", "O modelo não respondeu nada. Pergunte de novo."),
  "turn.malformed_response": say("The model's answer could not be understood. Ask again.", "No se pudo entender la respuesta del modelo. Pregunta de nuevo.", "Não foi possível entender a resposta do modelo. Pergunte de novo."),
  "turn.session_not_found": say("That conversation is no longer here.", "Esa conversación ya no está aquí.", "Essa conversa não está mais aqui."),
  "gate.locked": say("Approvals are locked. Unlock them to go on.", "Las aprobaciones están bloqueadas. Desbloquéalas para seguir.", "As aprovações estão bloqueadas. Desbloqueie-as para continuar."),
  "gate.not_enrolled": say("Approvals have no PIN yet.", "Las aprobaciones todavía no tienen PIN.", "As aprovações ainda não têm PIN."),
  "gate.wrong": say("The PIN is not that one.", "El PIN no es ese.", "O PIN não é esse."),
  "gate.throttled": say("Too many tries. Wait before the next one.", "Demasiados intentos. Espera antes del próximo.", "Tentativas demais. Espere antes da próxima."),
  "gate.required": say("This needs your approval.", "Esto necesita tu aprobación.", "Isto precisa da sua aprovação."),
  "gate.proposal_expired": say("The proposal expired. Ask for it again.", "La propuesta venció. Pídela de nuevo.", "A proposta expirou. Peça de novo."),
  "gate.action_stale": say("What it would change is no longer the same. Ask for it again.", "Lo que iba a cambiar ya no es igual. Pídelo de nuevo.", "O que ela mudaria já não é igual. Peça de novo."),
  "scripts.unknown_app": say("Casement has no commands for that application.", "Casement no tiene comandos para esa aplicación.", "O Casement não tem comandos para esse aplicativo."),
  "chatgpt.none": say("Nothing of ChatGPT is kept here yet.", "Aquí todavía no hay nada guardado de ChatGPT.", "Ainda não há nada do ChatGPT guardado aqui."),
  "consult.none": say("No consult is kept here yet.", "Aquí todavía no hay ninguna consulta guardada.", "Ainda não há nenhuma consulta guardada aqui."),
  "vault.not_ready": say("The vault is not open.", "La bóveda no está abierta.", "O cofre não está aberto."),
  "vault.unavailable": say("The vault could not be used.", "No se pudo usar la bóveda.", "Não foi possível usar o cofre."),
};

const FAMILIES: Record<string, Said> = {
  page: say("The work on the page did not finish.", "El trabajo en la página no terminó.", "O trabalho na página não terminou."),
  platform: say("The AI service could not answer.", "El servicio de IA no pudo responder.", "O serviço de IA não conseguiu responder."),
  turn: say("The answer could not be completed.", "La respuesta no se pudo completar.", "A resposta não pôde ser concluída."),
  gate: say("The approval did not go through.", "La aprobación no se pudo completar.", "A aprovação não pôde ser concluída."),
  tool: say("One of Lumi's steps failed.", "Uno de los pasos de Lumi falló.", "Um dos passos da Lumi falhou."),
  agent: say("An agent did not do what it was asked.", "Un agente no hizo lo que se le pidió.", "Um agente não fez o que foi pedido."),
  scripts: say("The application's commands could not be used.", "No se pudieron usar los comandos de la aplicación.", "Não foi possível usar os comandos do aplicativo."),
  chatgpt: say("ChatGPT could not be read.", "No se pudo leer ChatGPT.", "Não foi possível ler o ChatGPT."),
  consult: say("The consult could not be read.", "No se pudo leer la consulta.", "Não foi possível ler a consulta."),
  vault: say("The vault did not do what it was asked.", "La bóveda no hizo lo que se le pidió.", "O cofre não fez o que foi pedido."),
};

const own = <T>(of: Record<string, T>, key: string): T | undefined => (Object.prototype.hasOwnProperty.call(of, key) ? of[key] : undefined);

/** The sentence of a code in the language in use; nothing for a code of no known family. */
export function codeWords(code: string): string | undefined {
  const family = code.includes(".") ? code.slice(0, code.indexOf(".")) : "";
  return (own(CODES, code) ?? own(FAMILIES, family))?.[hostLocale()];
}
