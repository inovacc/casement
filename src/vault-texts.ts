import { type HostLocale } from "./host-texts";

/** The words of the vault's card (`vault-login.tsx`), in the languages of the panel. */
type VaultTexts = {
  mark: string;
  bankTitle: string;
  loginTitle: string;
  bank: string;
  page: string;
  pageHint: string;
  kept: string;
  agency: string;
  account: string;
  digits: string;
  verification: string;
  user: string;
  password: string;
  notNow: string;
  cancel: string;
  save: string;
  needsBank: string;
  needsPage: string;
  needsPassword: string;
};

export const VAULT: Record<HostLocale, VaultTexts> = {
  en: {
    mark: "From the app, not from the AI",
    bankTitle: "Vault: save this bank's access",
    loginTitle: "Vault: add a login",
    bank: "Bank",
    page: "Page",
    pageHint: "address of the site",
    kept: "Typed here, kept by Casement's vault: never sent to Lumi, the model, the chat or a log.",
    agency: "Agency",
    account: "Account",
    digits: "Password digits",
    verification: "Verification key",
    user: "User name",
    password: "Password",
    notNow: "Not now",
    cancel: "Cancel",
    save: "Save in the vault",
    needsBank: "Write the agency and the account.",
    needsPage: "Write the page: the address of the site.",
    needsPassword: "Write the password.",
  },
  es: {
    mark: "De la aplicación, no de la IA",
    bankTitle: "Baúl: guardar el acceso a este banco",
    loginTitle: "Baúl: agregar un acceso",
    bank: "Banco",
    page: "Página",
    pageHint: "dirección del sitio",
    kept: "Se escribe aquí y lo guarda el baúl de Casement: nunca va a Lumi, al modelo, al chat ni a un registro.",
    agency: "Agencia",
    account: "Cuenta",
    digits: "Dígitos de la clave",
    verification: "Clave de verificación",
    user: "Usuario",
    password: "Contraseña",
    notNow: "Ahora no",
    cancel: "Cancelar",
    save: "Guardar en el baúl",
    needsBank: "Escribe la agencia y la cuenta.",
    needsPage: "Escribe la página: la dirección del sitio.",
    needsPassword: "Escribe la contraseña.",
  },
  "pt-BR": {
    mark: "Do aplicativo, não da IA",
    bankTitle: "Cofre: salvar o acesso deste banco",
    loginTitle: "Cofre: adicionar um acesso",
    bank: "Banco",
    page: "Página",
    pageHint: "endereço do site",
    kept: "Digitado aqui e guardado no cofre do Casement: nunca vai para a Lumi, o modelo, o chat ou um registro.",
    agency: "Agência",
    account: "Conta",
    digits: "Dígitos da senha",
    verification: "Chave de verificação",
    user: "Usuário",
    password: "Senha",
    notNow: "Agora não",
    cancel: "Cancelar",
    save: "Salvar no cofre",
    needsBank: "Escreva a agência e a conta.",
    needsPage: "Escreva a página: o endereço do site.",
    needsPassword: "Escreva a senha.",
  },
};
