import { type HostLocale } from "./host-texts";

/** The words of the key card (`setup-form.tsx`), in the languages of the panel. No model writes any of them. */
type SetupTexts = {
  mark: string;
  needs: string;
  title: string;
  absent: string;
  unreadable: string;
  noRoute: string;
  statusUnread: string;
  whence: string;
  check: string;
  close: string;
  save: string;
  checking: string;
  checkingLong: string;
  saved: string;
  said: { rejected: string; malformed: string; unreachable: string; store_failed: string };
};

export const SETUP: Record<HostLocale, SetupTexts> = {
  en: {
    mark: "From the app, not from the AI",
    needs: "Lumi needs a platform key",
    title: "Platform key",
    absent: "No platform key is stored on this computer.",
    unreadable: "The platform key stored on this computer cannot be read.",
    noRoute: "The platform lists no route this key may use.",
    statusUnread: "The status could not be read.",
    whence: "The key comes from the InovaCC platform console, under “AI services”: create a service (or open yours), turn on “Chat” and “Knowledge”, and copy the key when it is shown; it is shown only once. Then paste it below with Ctrl+V.",
    check: "Checking it sends one request with no model and no message. The key is saved in the Windows Credential Manager only when the platform accepts it, and it is never sent to Lumi, the chat or a log.",
    close: "Close",
    save: "Check and save",
    checking: "Checking…",
    checkingLong: "Checking the key with the platform…",
    saved: "The key was saved.",
    said: {
      rejected: "The platform refused this key. Check that you copied all of it, or create a new one, and paste it again.",
      malformed: "This is not a key: it is empty, too long, or has a space inside. Copy it again and paste it here.",
      unreachable: "The platform could not be reached, so the key was not checked and was not saved. Check the network and try again.",
      store_failed: "The platform accepted the key, but Windows did not save it in the Credential Manager. Try again.",
    },
  },
  es: {
    mark: "De la aplicación, no de la IA",
    needs: "Lumi necesita una clave de la plataforma",
    title: "Clave de la plataforma",
    absent: "No hay ninguna clave de la plataforma guardada en este equipo.",
    unreadable: "No se puede leer la clave de la plataforma guardada en este equipo.",
    noRoute: "La plataforma no ofrece ninguna ruta que esta clave pueda usar.",
    statusUnread: "No se pudo leer el estado.",
    whence: "La clave sale de la consola de la plataforma InovaCC, en “AI services”: crea un servicio (o abre el tuyo), activa “Chat” y “Knowledge” y copia la clave cuando aparezca; se muestra una sola vez. Después pégala aquí abajo con Ctrl+V.",
    check: "Al comprobarla se envía una sola petición, sin modelo y sin ningún mensaje. La clave se guarda en el Administrador de credenciales de Windows solo si la plataforma la acepta, y nunca se envía a Lumi, al chat ni a un registro.",
    close: "Cerrar",
    save: "Comprobar y guardar",
    checking: "Comprobando…",
    checkingLong: "Comprobando la clave con la plataforma…",
    saved: "La clave se guardó.",
    said: {
      rejected: "La plataforma rechazó esta clave. Mira si la copiaste entera, o crea una nueva, y pégala otra vez.",
      malformed: "Esto no es una clave: está vacía, es demasiado larga o tiene un espacio dentro. Cópiala otra vez y pégala aquí.",
      unreachable: "No se pudo llegar a la plataforma, así que la clave no se comprobó ni se guardó. Revisa la red e inténtalo de nuevo.",
      store_failed: "La plataforma aceptó la clave, pero Windows no la guardó en el Administrador de credenciales. Inténtalo de nuevo.",
    },
  },
  "pt-BR": {
    mark: "Do aplicativo, não da IA",
    needs: "A Lumi precisa de uma chave da plataforma",
    title: "Chave da plataforma",
    absent: "Não há nenhuma chave da plataforma guardada neste computador.",
    unreadable: "Não é possível ler a chave da plataforma guardada neste computador.",
    noRoute: "A plataforma não oferece nenhuma rota que esta chave possa usar.",
    statusUnread: "Não foi possível ler o estado.",
    whence: "A chave vem do console da plataforma InovaCC, em “AI services”: crie um serviço (ou abra o seu), ative “Chat” e “Knowledge” e copie a chave quando ela aparecer; ela é mostrada uma vez só. Depois cole-a aqui embaixo com Ctrl+V.",
    check: "A verificação envia um único pedido, sem modelo e sem nenhuma mensagem. A chave só é guardada no Gerenciador de Credenciais do Windows se a plataforma a aceitar, e nunca é enviada à Lumi, ao chat nem a um registro.",
    close: "Fechar",
    save: "Verificar e guardar",
    checking: "Verificando…",
    checkingLong: "Verificando a chave com a plataforma…",
    saved: "A chave foi guardada.",
    said: {
      rejected: "A plataforma recusou esta chave. Veja se você a copiou inteira, ou crie uma nova, e cole-a de novo.",
      malformed: "Isto não é uma chave: está vazia, é longa demais ou tem um espaço dentro. Copie-a de novo e cole-a aqui.",
      unreachable: "Não foi possível chegar à plataforma, então a chave não foi verificada nem guardada. Confira a rede e tente de novo.",
      store_failed: "A plataforma aceitou a chave, mas o Windows não a guardou no Gerenciador de Credenciais. Tente de novo.",
    },
  },
};
