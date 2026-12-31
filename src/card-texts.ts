import { type HostLocale } from "./host-texts";

/** The words of the PIN card (`lock-form.tsx`) and of the source picker (`action-picker.tsx`), in the languages of the panel. */
type CardTexts = {
  mark: string;
  cancel: string;
  lock: {
    titles: { pin: string; clear: string; off: string; unlock: string };
    kept: string;
    current: string;
    fresh: string;
    again: string;
    differ: string;
    needsPin: string;
    unlock: string;
    done: string;
  };
  action: { pick: string; start: string };
};

export const CARDS: Record<HostLocale, CardTexts> = {
  en: {
    mark: "From the app, not from the AI",
    cancel: "Cancel",
    lock: {
      titles: { pin: "Lock: set or change the PIN", clear: "Lock: remove the PIN", off: "Lock: take the lock off", unlock: "Lock: unlock for this run" },
      kept: "Typed here, checked by Casement: never sent to Lumi, the model, the chat or a log. A new PIN is 6 to 12 digits. It opens what you locked and approves the changes Lumi proposes; one set earlier only opens, until you set it again.",
      current: "Current PIN",
      fresh: "New PIN",
      again: "New PIN again",
      differ: "The two new PINs are not the same.",
      needsPin: "Type the PIN.",
      unlock: "Unlock",
      done: "Done",
    },
    action: { pick: "Mark what you want read; it is only read, nothing is changed.", start: "Start" },
  },
  es: {
    mark: "De la aplicación, no de la IA",
    cancel: "Cancelar",
    lock: {
      titles: { pin: "Bloqueo: poner o cambiar el PIN", clear: "Bloqueo: quitar el PIN", off: "Bloqueo: quitar el bloqueo", unlock: "Bloqueo: abrir hasta cerrar Casement" },
      kept: "Se escribe aquí y lo comprueba Casement: nunca va a Lumi, al modelo, al chat ni a un registro. Un PIN nuevo tiene de 6 a 12 dígitos. Abre lo que bloqueaste y aprueba los cambios que propone Lumi; uno puesto antes solo abre, hasta que lo pongas de nuevo.",
      current: "PIN actual",
      fresh: "PIN nuevo",
      again: "PIN nuevo otra vez",
      differ: "Los dos PIN nuevos no son iguales.",
      needsPin: "Escribe el PIN.",
      unlock: "Abrir",
      done: "Listo",
    },
    action: { pick: "Marca lo que quieres recorrer; solo se lee, nada se cambia.", start: "Empezar" },
  },
  "pt-BR": {
    mark: "Do aplicativo, não da IA",
    cancel: "Cancelar",
    lock: {
      titles: { pin: "Bloqueio: definir ou trocar o PIN", clear: "Bloqueio: remover o PIN", off: "Bloqueio: tirar o bloqueio", unlock: "Bloqueio: abrir até fechar o Casement" },
      kept: "Digitado aqui e conferido pelo Casement: nunca vai para a Lumi, o modelo, o chat ou um registro. Um PIN novo tem de 6 a 12 dígitos. Ele abre o que você bloqueou e aprova as mudanças que a Lumi propõe; um definido antes só abre, até você definir de novo.",
      current: "PIN atual",
      fresh: "PIN novo",
      again: "PIN novo outra vez",
      differ: "Os dois PINs novos não são iguais.",
      needsPin: "Digite o PIN.",
      unlock: "Abrir",
      done: "Pronto",
    },
    action: { pick: "Marque o que quer percorrer; só é lido, nada é alterado.", start: "Começar" },
  },
};
