// The login form inside Lumi's panel (B-vault-form-in-lumi, specs LIB-72, spec/10 R-10.56..R-10.58): `/vault add <site>` opens it
// with the site filled; the person types the user name and the password and presses Save. The values go from these boxes
// straight to `vault_login_save` and nowhere else: not to the message list, the panel's state, a note or a log. After one save, or
// Cancel, the boxes are emptied and the form closes; the panel shows only the entry's name.
//
// A banking application has its own shape (operator, 2026-12-02: "ofréceme el baúl para guardar agencia, cuenta y después los
// dígitos de clave y otro campo más que sería la clave de verificación"): agency, account, the password's digits and the
// verification key, saved by `vault_bank_save`. Casement offers it by itself when a bank's page loads and the vault holds
// nothing for that bank (`vault-bank-offer`, `src-tauri/src/vault/fill.rs`), and `/vault add <bank>` opens it by hand.
import { useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

const OPEN = "casement-vault-login";

/** A banking application, as the form names it. */
export type Bank = { id: string; name: string };
type Asked = { site: string; bank?: Bank };

/** Opens the form for `site`; called by the `/vault add <site>` command. */
export function openVaultLogin(site: string): void {
  window.dispatchEvent(new CustomEvent<Asked>(OPEN, { detail: { site } }));
}

/** Opens the bank form for one banking application. */
export function openVaultBank(bank: Bank): void {
  window.dispatchEvent(new CustomEvent<Asked>(OPEN, { detail: { site: bank.name, bank } }));
}

export function VaultLogin() {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [info, setInfo] = useState("");
  const [busy, setBusy] = useState(false);
  const page = useRef<HTMLInputElement>(null);
  const user = useRef<HTMLInputElement>(null);
  const pass = useRef<HTMLInputElement>(null);
  const agency = useRef<HTMLInputElement>(null);
  const account = useRef<HTMLInputElement>(null);
  const check = useRef<HTMLInputElement>(null);
  const site = asked?.site ?? null;
  const bank = asked?.bank;

  useEffect(() => {
    const on = (e: Event) => { setAsked((e as CustomEvent<Asked>).detail); setInfo(""); };
    window.addEventListener(OPEN, on);
    return () => window.removeEventListener(OPEN, on);
  }, []);
  useEffect(() => {
    if (asked === null) return;
    if (page.current) page.current.value = asked.site;
    (asked.bank ? agency : asked.site ? user : page).current?.focus();
    // The command's own answer is added to the list after the form, and the list then scrolls to it, leaving the form below the
    // visible part (seen 2026-11-27 in the panel's console: form top 866, height 328, window 973). Keep the form in view while the
    // list changes in the next two seconds; `scrollIntoView({ block: "end" })` after the answer was proven there to show it whole.
    const form = page.current?.closest("form");
    const list = document.querySelector(".lumi-messages");
    if (!form || !list) return;
    const show = () => form.scrollIntoView({ block: "end" });
    show();
    const watch = new MutationObserver(show);
    watch.observe(list, { childList: true, subtree: true });
    const stop = window.setTimeout(() => watch.disconnect(), 2000);
    return () => { watch.disconnect(); window.clearTimeout(stop); };
  }, [asked]);

  // Drawn as the last card of the message list, styled as an app note, so it reads as part of the chat.
  const list = document.querySelector(".lumi-messages");
  const place = (node: ReactElement) => (list ? createPortal(node, list) : node);
  if (site === null) return info ? place(<div className="lumi-msg lumi-msg--lumi vault-login"><span className="lumi-local__mark">From the app, not from the AI</span><p className="lumi-local__text">{info}</p></div>) : null;
  const secrets = [user, pass, agency, account, check];
  const close = () => {
    for (const box of secrets) if (box.current) box.current.value = "";
    setAsked(null);
  };
  const send = async (command: string, args: Record<string, string>) => {
    setBusy(true);
    try {
      const said = await invoke<string>(command, args);
      close();
      setInfo(said);
      window.setTimeout(() => setInfo(""), 6000);
    } catch (error) {
      for (const box of [pass, check]) if (box.current) box.current.value = "";
      setInfo(inWords(error));
    } finally {
      setBusy(false);
    }
  };
  const save = async () => {
    if (bank) {
      const a = agency.current?.value.trim() ?? "";
      const c = account.current?.value.trim() ?? "";
      if (!a || !c) { setInfo("Write the agency and the account."); return; }
      await send("vault_bank_save", { bank: bank.id, agency: a, account: c, digits: pass.current?.value ?? "", verification: check.current?.value ?? "" });
      return;
    }
    const where = page.current?.value.trim() ?? "";
    if (!where) { setInfo("Write the page: the address of the site."); return; }
    const password = pass.current?.value ?? "";
    if (!password) { setInfo("Write the password."); return; }
    await send("vault_login_save", { site: where, username: user.current?.value ?? "", password });
  };

  return (
    place(<form className="lumi-msg lumi-msg--lumi vault-login" autoComplete="off" onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <span className="lumi-local__mark">From the app, not from the AI</span>
      <div className="vault-login__title">{bank ? "Vault: save this bank's access" : "Vault: add a login"}</div>
      <label>{bank ? "Bank" : "Page"} <input ref={page} className="vault-login__field" type="text" autoComplete="off" spellCheck={false} readOnly={!!bank} placeholder="address of the site" /></label>
      <div className="vault-login__note">Typed here, kept by Casement's vault: never sent to Lumi, the model, the chat or a log.</div>
      {bank ? (<>
        <label>Agency (agência) <input ref={agency} className="vault-login__field" type="text" inputMode="numeric" autoComplete="off" spellCheck={false} /></label>
        <label>Account (conta) <input ref={account} className="vault-login__field" type="text" inputMode="numeric" autoComplete="off" spellCheck={false} /></label>
        <label>Password digits (dígitos da senha) <input ref={pass} className="vault-login__field" type="password" inputMode="numeric" autoComplete="new-password" /></label>
        <label>Verification key (chave de verificação) <input ref={check} className="vault-login__field" type="password" autoComplete="new-password" /></label>
      </>) : (<>
        <label>User name <input ref={user} className="vault-login__field" type="text" autoComplete="off" spellCheck={false} /></label>
        <label>Password <input ref={pass} className="vault-login__field" type="password" autoComplete="new-password" /></label>
      </>)}
      {info && <div className="vault-login__info">{info}</div>}
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={close} disabled={busy}>{bank ? "Not now" : "Cancel"}</button>
        <button type="submit" className="lumi-btn lumi-btn--accent" disabled={busy}>Save in the vault</button>
      </div>
    </form>)
  );
}
