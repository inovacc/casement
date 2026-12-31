//! The vault fills a sign-in by itself (operator, 2026-11-26, through specs H-197: "Si esta es una aplicación autónoma, ¿por qué
//! me colocas en el camino?"): a page of a tab that finishes loading on an entry's site gets the entry's user name and password,
//! the earlier browser's `fill` (`src-tauri/src/cofre.js:290`), on the exact host the host saw load (`location.hostname`).
//!
//! * The entry is `site:<registrable domain>` (the earlier browser's site logins and `/vault`) or `site:<app id>`; the page matches on https
//!   only, the domain itself or a subdomain at a label boundary ([`on_site`]).
//! * The vault presses nothing. Sending the form is the page's own script, loaded with the page (`adjust/<site>/sign-in.js`,
//!   `crate::adjust`), proven first in the live page's console.
//! * No value reaches the model, a turn, the conversations' journal, the audit history, an event, a log or the panel: the
//!   values are the arguments of the host's one fill call to the page's webview, which answers a number.
//!
//! The registrable-domain rule is the earlier browser's (`crates/browser/src/cofre.rs:33` `registrable_domain`, `:68`
//! `resource_of`): the entry already names a registrable domain, so the match needs no suffix list here, only the label boundary.

use super::{vault::Listed, Vaults};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url};

/// The site or application an entry names: `site:<domain or app id>`, or `None` for any other entry.
pub(crate) fn target_of(name: &str) -> Option<&str> {
    let t = name.strip_prefix("site:")?;
    let ok = !t.is_empty() && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    ok.then_some(t)
}

/// Whether `url` is on `domain` exactly: https, and the host is the domain or one of its subdomains (a label boundary, so
/// `xagilize.com.br` and `agilize.com.br.evil.com` are not `agilize.com.br`).
pub(crate) fn on_site(url: &Url, domain: &str) -> bool {
    if url.scheme() != "https" || !domain.contains('.') {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// What is answered for an entry whose password the person has still to write.
fn to_be_completed(entry: &Listed) -> String {
    let site = entry.name.trim_start_matches("site:");
    format!("{} is still to be completed: {}. /vault add {site} opens its form.", entry.name, entry.to_complete.join(", "))
}

/// The entry whose login goes into a page: on its site, or, for an entry that names an application, in that application's tab.
/// When several match, the most specific site wins (found 2026-11-27: the earlier browser's `site:picpay.com`, with no password, was taken on
/// `sellerdash.picpay.com` before the person's own `site:sellerdash.picpay.com`; Casement's log: "site:picpay.com holds no
/// password to fill"). Among equals, the first listed. One the person has still to complete wins too, and then nothing is filled: the login of
/// a parent domain is not this site's ([`Vault::login_of`](super::Vault::login_of) refuses it).
pub(crate) fn entry_for<'a>(rows: &'a [Listed], url: &Url, app: Option<&str>) -> Option<&'a Listed> {
    let mut best: Option<(&Listed, usize)> = None;
    for r in rows.iter().filter(|r| matches!(r.kind, "fields" | "login" | "form")) {
        let Some(t) = target_of(&r.name) else {
            continue;
        };
        let hit = if t.contains('.') { on_site(url, t) } else { app == Some(t) && url.scheme() == "https" };
        if hit && best.is_none_or(|(_, len)| t.len() > len) {
            best = Some((r, t.len()));
        }
    }
    best.map(|(r, _)| r)
}

/// What marks the field of a step that asks only who is signing in, as a JavaScript test of the input `e`: its `autocomplete`
/// names a user name or an e-mail, or its `name` is one of the names seen on live sign-in pages. Seen through `/learn inspect input`
/// on 2026-12-02: Google `name=identifier` (`#identifierId`, type text, with a password field that is not shown), X
/// `name=username_or_email`, GitHub `name=login`, Instagram and Facebook `name=email`; PicPay Empresas `name=username` on 2026-11-27.
const USER_STEP: &str = r#"(/username|email/i.test(e.autocomplete||"")||/^(username|identifier|login|email|user|userid|username_or_email)$/i.test(e.name||""))&&/^(text|email|tel|)$/.test(e.type||"")"#;

/// The host's detection script: read only, on the exact host `host`. It answers 1 when a password field shows, 2 when exactly
/// one empty-or-not user-name field of a first step shows and no password does, 0 when neither, -1 on another host, -2 on a
/// failure. It reads no value and changes nothing. The visibility test is [`fill_script`]'s.
pub(crate) fn detect_script(host: &str) -> String {
    let h = serde_json::to_string(host).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"(function(host){{try{{
if(location.hostname!==host)return -1;
var vis=function(e){{var r=e.getBoundingClientRect();var s=getComputedStyle(e);return r.width>0&&r.height>0&&s.visibility!=="hidden"&&s.display!=="none"}};
var all=Array.prototype.slice.call(document.querySelectorAll("input"));
if(all.some(function(e){{return e.type==="password"&&vis(e)&&!e.disabled}}))return 1;
var one=all.filter(function(e){{return vis(e)&&!e.disabled&&!e.readOnly&&e.type!=="hidden"&&{us}}});
return one.length===1?2:0}}catch(_){{return -2}}}})({h})"##,
        us = USER_STEP
    )
}

/// The host's fill script, the earlier browser's `fill`: on the exact host `host` only, the first visible login form's user name (left alone
/// when the page made it read-only) and password. It answers the number of fields set, 0 when no login form shows, -1 on another
/// host, -2 on a failure. Never a value back, never a press. A step that asks only the user name (PicPay Empresas' CPF step:
/// one `input[name=username][autocomplete=username]`, no password; page console 2026-11-27) gets the user name alone when exactly
/// one such field shows and it is empty, and answers 10, so the host keeps watching for the password screen.
pub(crate) fn fill_script(host: &str, username: Option<&str>, password: &str) -> String {
    let h = serde_json::to_string(host).unwrap_or_else(|_| "\"\"".into());
    let u = serde_json::to_string(&username).unwrap_or_else(|_| "null".into());
    let p = serde_json::to_string(password).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"(function(host,u,p){{try{{
if(location.hostname!==host)return -1;
var vis=function(e){{var r=e.getBoundingClientRect();var s=getComputedStyle(e);return r.width>0&&r.height>0&&s.visibility!=="hidden"&&s.display!=="none"}};
var put=function(e,v){{e.focus();var d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value");d.set.call(e,v);e.dispatchEvent(new Event("input",{{bubbles:true}}));e.dispatchEvent(new Event("change",{{bubbles:true}}))}};
var all=Array.prototype.slice.call(document.querySelectorAll("input"));
var pw=all.filter(function(e){{return e.type==="password"&&vis(e)&&!e.disabled}})[0];
if(!pw){{var one=all.filter(function(e){{return vis(e)&&!e.disabled&&!e.readOnly&&e.type!=="hidden"&&{us}}});
if(one.length!==1||u===null||one[0].value)return 0;put(one[0],u);u=null;p=null;return 10}}
var scope=pw.form||document;var inScope=Array.prototype.slice.call(scope.querySelectorAll("input"));
var before=inScope.slice(0,inScope.indexOf(pw));
var named=inScope.filter(function(e){{return vis(e)&&/username|email/i.test(e.autocomplete||"")}})[0];
var near=before.filter(function(e){{return vis(e)&&/^(text|email|tel|number|)$/.test(e.type)}}).pop();
var uf=named||near;var n=0;
if(uf&&u!==null&&!uf.readOnly&&!uf.disabled){{put(uf,u);n++}}
put(pw,p);n++;u=null;p=null;return n}}catch(_){{return -2}}}})({h},{u},{p})"##,
        us = USER_STEP
    )
}

/// Where a bank's page takes the agency and the account: the fields of its first sign-in step, as seen in the live page.
pub(crate) struct BankPage {
    /// The bank's session (`apps.rs`, `profile`), which names its vault entry (`site:<profile>`).
    pub profile: &'static str,
    pub host: &'static str,
    pub agency: &'static str,
    pub account: &'static str,
    /// The button that sends the agency and the account, pressed only when the person asks to sign in.
    pub enter: &'static str,
}

/// Itaú, `https://www.itau.com.br/`, read with `/learn script` through `casement --lumi` on 2026-12-02: the header's
/// `#idl-menu-agency` (label "Agência") and `#idl-menu-account` (label "Conta"), both `type=text`; no password field on this
/// page (count 0): the password is asked on the bank's next screen. The button beside them is `#idl-btn-login-ok` (label
/// "Acessar", `type=submit`), read `disabled` after a fill that sent only `input` and `change`: the page's own check had not
/// seen the values, so the fill also sends a key event and leaves each field.
pub(crate) const BANK_PAGES: &[BankPage] = &[BankPage {
    profile: "itau",
    host: "www.itau.com.br",
    agency: "#idl-menu-agency",
    account: "#idl-menu-account",
    enter: "#idl-btn-login-ok",
}];

/// The bank fill: on the exact host, the agency and the account go each into its one visible, empty field, with the field's own
/// value setter and its `input` and `change` events. It answers how many fields took their value with the same digits (a mask
/// may add a separator), 0 when a field is not there, not shown or already written in, -1 on another host, -2 on a failure, -3
/// when a field did not keep the digits. Never a value back, never a press. With `force` (the person asked to sign in) a field
/// already written in is written again from the vault.
pub(crate) fn bank_script(page: &BankPage, agency: &str, account: &str, force: bool) -> String {
    let j = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"(function(host,sa,sc,a,c){{try{{
if(location.hostname!==host)return -1;
var one=function(s){{var l=Array.prototype.slice.call(document.querySelectorAll(s)).filter(function(e){{var r=e.getBoundingClientRect();var st=getComputedStyle(e);return e.tagName==="INPUT"&&e.type!=="password"&&e.type!=="hidden"&&!e.disabled&&!e.readOnly&&r.width>0&&r.height>0&&st.visibility!=="hidden"&&st.display!=="none"}});return l.length===1?l[0]:null}};
var fa=one(sa),fc=one(sc);if(!fa||!fc||fa===fc||(!{force}&&(fa.value||fc.value)))return 0;
var d=function(v){{return v.replace(/\D/g,"")}};
var put=function(e,v){{e.focus();Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(e,v);e.dispatchEvent(new Event("input",{{bubbles:true}}));e.dispatchEvent(new Event("change",{{bubbles:true}}));e.dispatchEvent(new KeyboardEvent("keyup",{{key:"Unidentified",bubbles:true}}));e.blur();return d(e.value)===d(v)}};
var ok=put(fa,a)&&put(fc,c);a=null;c=null;return ok?2:-3}}catch(_){{return -2}}}})({},{},{},{},{})"##,
        j(page.host),
        j(page.agency),
        j(page.account),
        j(agency),
        j(account)
    )
}

/// Puts the agency and the account of `entry` into the bank's page ([`bank_script`]), watching half a minute for the fields.
/// The password's digits and the verification key stay in the vault: this page has no field for them. Nothing is pressed.
fn fill_bank(app: &AppHandle, tab: u32, page: &BankPage, entry: &str, bank: &str) {
    let Some(vault) = app.state::<Vaults>().vault.clone() else {
        return;
    };
    let (Ok(agency), Ok(account)) = (vault.get(entry, "agency"), vault.get(entry, "account")) else {
        eprintln!("vault: {entry} holds no agency and account to fill");
        return;
    };
    let waits = [0u64, 800, 1500, 2500].into_iter().chain(std::iter::repeat_n(2000, 13));
    for wait in waits {
        std::thread::sleep(Duration::from_millis(wait));
        let Some(view) = crate::tabs::page_in(app, tab) else {
            return;
        };
        let script = zeroize::Zeroizing::new(bank_script(page, agency.expose(), account.expose(), false));
        let (tx, rx) = std::sync::mpsc::channel();
        if view.eval_with_callback(script.as_str(), move |json| drop(tx.send(json))).is_err() {
            return;
        }
        drop(script);
        let n: i64 = rx.recv_timeout(Duration::from_secs(3)).ok().and_then(|j| j.trim().parse().ok()).unwrap_or(-2);
        if n == 0 {
            continue;
        }
        eprintln!("vault: bank fill on {entry} answered {n}");
        match n {
            2 => note(app, page.host, &format!("The vault put the agency and the account in {bank}'s page from {entry}. Nothing was pressed, and the password is not typed by Casement: the bank asks it on its next screen.")),
            -3 => note(app, page.host, &format!("The vault wrote the agency and the account of {entry} in {bank}'s page, but a field did not keep the same digits. Check them before going on.")),
            _ => {}
        }
        return;
    }
    eprintln!("vault: no agency and account fields to fill on {entry} within half a minute");
}

/// The names of the entries, kept for a few minutes so a page load does not open the vault file each time. Names only, no value.
static ROWS: Mutex<Option<(Instant, Vec<Listed>)>> = Mutex::new(None);
const ROWS_FOR: Duration = Duration::from_secs(300);

/// Forgets the kept names (after the vault changed).
pub(crate) fn forget() {
    *ROWS.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn rows(app: &AppHandle) -> Vec<Listed> {
    let mut kept = ROWS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, rows)) = kept.as_ref() {
        if at.elapsed() < ROWS_FOR {
            return rows.clone();
        }
    }
    let fresh = app.state::<Vaults>().vault.as_ref().and_then(|v| v.catalogue().ok()).unwrap_or_default();
    *kept = Some((Instant::now(), fresh.clone()));
    fresh
}

/// Handles an explicit local request. The vault never returns field contents to the caller.
pub(crate) fn sign_in_active(app: &AppHandle) -> Result<String, String> {
    let page = crate::tabs::active_page(app).ok_or("Open the sign-in page in Casement first.")?;
    let url = page.url().map_err(|_| "The current page address is unavailable.")?;
    let host = url.host_str().ok_or("The current page has no host.")?;
    let application = crate::tabs::app_for_page_label(app, page.label());
    if let Some(bank) = application.as_deref().and_then(crate::apps::find).filter(|a| a.category == "banking") {
        return enter_bank(app, &page, &url, bank);
    }
    let rows = rows(app);
    let entry = entry_for(&rows, &url, application.as_deref())
        .ok_or("No saved sign-in matches this page. Sign in here or save this site's login in the vault.")?;
    if entry.waits_for(&["password"]) {
        return Err(to_be_completed(entry));
    }
    let vault = app.state::<Vaults>().vault.clone().ok_or("The vault is unavailable.")?;
    let (username, password) = vault.login_of(entry).map_err(|_| "The saved sign-in could not be opened.")?;
    if crate::tabs::active_page(app).is_none_or(|active| active.label() != page.label()) {
        return Err("The active tab changed. Nothing was sent.".into());
    }
    let address = serde_json::to_string(url.as_str()).map_err(|_| "The current address is unavailable.")?;
    let fill = zeroize::Zeroizing::new(fill_script(host, username.as_ref().map(|value| value.expose()), password.expose()));
    let script = zeroize::Zeroizing::new(format!(
        r#"(() => {{
        if (location.href !== {address}) return "page_changed";
        const fields = [...document.querySelectorAll('input[type=password]:enabled')].filter(e => e.getClientRects().length);
        const form = fields.length === 1 && fields[0].form;
        const allowed = () => form && form.isConnected && form.method === "post" &&
            (!form.target || form.target === "_self") && (new URL(form.action)).origin === location.origin;
        if (!allowed()) return "unsupported_form";
        const filled = {fill};
        if (filled < 1 || filled > 2) return "not_filled";
        if (!allowed() || !form.checkValidity()) return "filled_only";
        HTMLFormElement.prototype.requestSubmit.call(form);
        return "requested";
    }})()"#,
        fill = fill.as_str()
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    page.eval_with_callback(script.as_str(), move |json| drop(tx.send(json))).map_err(|_| "Casement could not reach the sign-in form.")?;
    let result = rx.recv_timeout(Duration::from_secs(3)).ok().and_then(|raw| serde_json::from_str::<String>(&raw).ok());
    match result.as_deref() {
        Some("requested") => {
            Ok("I requested sign-in in the current Casement tab. The site's response will show whether it was accepted.".into())
        }
        Some("filled_only") => Ok("The vault filled the login fields. The form still needs attention before it can be sent.".into()),
        Some("unsupported_form") => Err("This page does not expose a single supported same-origin sign-in form.".into()),
        Some("page_changed") => Err("The page changed. Nothing was sent.".into()),
        _ => Err("The page did not report the sign-in result. Inspect it before retrying.".into()),
    }
}

/// The person asked to sign in with a bank's page open: the agency and the account go in from the vault and the page's own
/// access button is pressed, once, when the page has enabled it. The password is never typed: the bank asks it on its next screen.
fn enter_bank(app: &AppHandle, view: &tauri::Webview, url: &Url, bank: &crate::apps::App) -> Result<String, String> {
    let page = BANK_PAGES.iter().find(|p| p.profile == bank.profile && url.host_str() == Some(p.host)).ok_or_else(|| {
        format!("Casement does not know the sign-in fields of this page of {} yet. Nothing was written or pressed.", bank.name)
    })?;
    let entry = format!("site:{}", bank.profile);
    let vault = app.state::<Vaults>().vault.clone().ok_or("The vault is unavailable.")?;
    let (Ok(agency), Ok(account)) = (vault.get(&entry, "agency"), vault.get(&entry, "account")) else {
        return Err(format!("The vault holds no agency and account for {}. /vault add {} opens the form.", bank.name, bank.name));
    };
    let ask = |script: &str| -> Option<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        view.eval_with_callback(script, move |json| drop(tx.send(json))).ok()?;
        rx.recv_timeout(Duration::from_secs(3)).ok()
    };
    let fill = zeroize::Zeroizing::new(bank_script(page, agency.expose(), account.expose(), true));
    let filled = ask(fill.as_str()).and_then(|j| j.trim().parse::<i64>().ok()).unwrap_or(-2);
    drop(fill);
    eprintln!("vault: bank fill on {entry} for a sign-in answered {filled}");
    if filled != 2 {
        return Err(format!("The agency and the account could not be put in {}'s page (code {filled}). Nothing was pressed.", bank.name));
    }
    // The page enables its button after its own check of the two fields; asked a few times, pressed once.
    let press = press_script(page);
    let mut last = String::new();
    for wait in [300u64, 700, 1500] {
        std::thread::sleep(Duration::from_millis(wait));
        last = ask(&press).and_then(|raw| serde_json::from_str::<String>(&raw).ok()).unwrap_or_default();
        if last != "disabled" {
            break;
        }
    }
    eprintln!("vault: bank sign-in press on {entry} answered {last}");
    match last.as_str() {
        "pressed" => Ok(format!("The vault put the agency and the account in {}'s page and pressed its access button. The bank asks the password on its next screen; Casement does not type it.", bank.name)),
        "disabled" => Err(format!("The agency and the account are in {}'s page, but the page keeps its access button disabled. Nothing was pressed.", bank.name)),
        _ => Err(format!("The agency and the account are in {}'s page, but its access button was not found as one visible button. Nothing was pressed.", bank.name)),
    }
}

/// Presses the bank page's one visible access button, on the exact host: "pressed", "disabled" while the page has not enabled
/// it, "missing" when it is not one visible button, "other_host".
pub(crate) fn press_script(page: &BankPage) -> String {
    let j = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"(function(host,s){{try{{if(location.hostname!==host)return "other_host";var l=Array.prototype.slice.call(document.querySelectorAll(s)).filter(function(e){{var r=e.getBoundingClientRect();return e.tagName==="BUTTON"&&r.width>0&&r.height>0}});if(l.length!==1)return "missing";if(l[0].disabled||l[0].getAttribute("aria-disabled")==="true")return "disabled";l[0].click();return "pressed"}}catch(_){{return "missing"}}}})({},{})"##,
        j(page.host),
        j(page.enter)
    )
}

pub(crate) fn requested_by(text: &str) -> bool {
    matches!(
        text.trim().trim_end_matches(['.', '!', '?']).to_lowercase().as_str(),
        "haz login" | "inicia sesión" | "iniciar sesión" | "sign in" | "log in" | "faça login" | "entra" | "entrar" | "acessar"
    )
}

/// A tab's page finished loading: on an entry's site, the login goes in, off the UI thread. A page that draws its form late is
/// tried again for a few seconds. Only codes are written to the log, never a value or an address.
pub(crate) fn loaded(app: &AppHandle, tab: u32, page_label: &str, url: &Url) {
    if url.scheme() != "https" {
        return;
    }
    let (app, url, label) = (app.clone(), url.clone(), page_label.to_owned());
    std::thread::spawn(move || {
        let application = crate::tabs::app_for_page_label(&app, &label);
        let rows = rows(&app);
        // A banking application: the vault keeps its access (agency, account, password digits, verification key) and types
        // nothing into the bank's page. With no entry for that bank yet, Lumi's panel offers the form, once per bank in this run.
        if let Some(bank) = application.as_deref().and_then(crate::apps::find).filter(|a| a.category == "banking") {
            let entry = format!("site:{}", bank.profile);
            if app.state::<Vaults>().vault.is_some() && !rows.iter().any(|r| r.name == entry && !r.waits_for(&["agency", "account"])) {
                let mut noted = NOTED.lock().unwrap_or_else(PoisonError::into_inner);
                if !noted.contains(&entry) {
                    eprintln!("vault: bank form offered in Lumi: {entry}");
                    noted.push(entry);
                    let _ = app.emit_to("lumi", "vault-bank-offer", serde_json::json!({ "id": bank.id, "name": bank.name }));
                }
                return;
            }
            if let Some(page) = BANK_PAGES.iter().find(|p| p.profile == bank.profile && url.host_str() == Some(p.host)) {
                fill_bank(&app, tab, page, &entry, bank.name);
            }
            return;
        }
        let Some(host) = url.host_str().map(str::to_owned) else {
            return;
        };
        let Some(entry) = entry_for(&rows, &url, application.as_deref()).cloned() else {
            offer_save(&app, tab, &host);
            return;
        };
        let Some(vault) = app.state::<Vaults>().vault.clone() else {
            return;
        };
        let Ok((username, password)) = vault.login_of(&entry) else {
            eprintln!("vault: {} holds no password to fill", entry.name);
            if entry.waits_for(&["password"]) {
                note(&app, &host, &to_be_completed(&entry));
                return;
            }
            note(&app, &host, &format!("The vault's entry {} has no password, so this sign-in on {host} was not filled. /vault lists the entries; /vault replace <n> sets its password.", entry.name));
            return;
        };
        // A sign-in drawn after presses inside the page, with no new load (PicPay Empresas: "Entrar" -> "Entrar com CPF", seen
        // 2026-11-27), comes long after the load: the host keeps asking every two seconds for two minutes, while the tab lives.
        let waits = [0u64, 800, 1500, 2500].into_iter().chain(std::iter::repeat_n(2000, 60));
        for wait in waits {
            std::thread::sleep(Duration::from_millis(wait));
            let Some(page) = crate::tabs::page_in(&app, tab) else {
                return;
            };
            let script = zeroize::Zeroizing::new(fill_script(&host, username.as_ref().map(|u| u.expose()), password.expose()));
            let (tx, rx) = std::sync::mpsc::channel();
            if page.eval_with_callback(script.as_str(), move |json| drop(tx.send(json))).is_err() {
                return;
            }
            drop(script);
            let n: i64 = rx.recv_timeout(Duration::from_secs(3)).ok().and_then(|j| j.trim().parse().ok()).unwrap_or(-2);
            if n == 10 {
                // The user name alone went in (a CPF step): the password comes on a later screen, often with no new load
                // (PicPay Empresas, 2026-11-27: the fill stopped here and "Insira sua senha" stayed empty). Keep watching.
                eprintln!("vault: fill on {} put the user name; waiting for the password", entry.name);
                continue;
            }
            if n != 0 {
                eprintln!("vault: fill on {} answered {n}", entry.name);
                if n > 0 {
                    note(&app, &host, &format!("The vault filled this sign-in on {host} from {} ({n} field(s)). Nothing was pressed; say \"sign in\" to send it.", entry.name));
                }
                return;
            }
        }
        eprintln!("vault: no login form to fill on {} within two minutes", entry.name);
    });
}

/// The hosts already spoken of in this run, so one page says its note once, not at every load.
static NOTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Says `text` in Lumi's panel as a note of the app, once per host and text kind in this run. The text holds a host and an
/// entry's name, never a value.
fn note(app: &AppHandle, host: &str, text: &str) {
    let key = format!("{host}|{}", text.split(' ').take(4).collect::<Vec<_>>().join(" "));
    let mut noted = NOTED.lock().unwrap_or_else(PoisonError::into_inner);
    if noted.contains(&key) {
        return;
    }
    eprintln!("vault: note in Lumi: {key}");
    noted.push(key);
    let _ = app.emit_to("lumi", "vault-offer", serde_json::json!({ "text": text }));
}

/// A page with no entry in the vault: watched for half a minute for a sign-in form ([`detect_script`]); when one shows, Lumi's
/// panel suggests saving this site's login, through the vault's own form. Nothing is read from the form.
fn offer_save(app: &AppHandle, tab: u32, host: &str) {
    let waits = [0u64, 800, 1500, 2500].into_iter().chain(std::iter::repeat_n(2000, 13));
    for wait in waits {
        std::thread::sleep(Duration::from_millis(wait));
        let Some(page) = crate::tabs::page_in(app, tab) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        if page.eval_with_callback(detect_script(host), move |json| drop(tx.send(json))).is_err() {
            return;
        }
        let n: i64 = rx.recv_timeout(Duration::from_secs(3)).ok().and_then(|j| j.trim().parse().ok()).unwrap_or(-2);
        match n {
            1 | 2 => {
                note(app, host, &format!("This page asks for a sign-in and the vault has no login for {host}. /vault add {host} opens a form here to save one; the values go to the vault only, and the vault then fills this page by itself."));
                return;
            }
            0 => continue,
            _ => return,
        }
    }
}

/// `/vault use <n>`: the entry's application opened (or selected), or its site opened in the browser; its page's load fills it.
pub(crate) fn open_target(app: &AppHandle, entry: &Listed) -> Result<String, String> {
    let target = target_of(&entry.name).ok_or_else(|| format!("{} names no site or application.", entry.name))?;
    if entry.waits_for(&["password"]) {
        return Err(format!(
            "{} is still to be completed: {}. /vault add {target} opens its form.",
            entry.name,
            entry.to_complete.join(", ")
        ));
    }
    let application = crate::apps::APPS
        .iter()
        .find(|a| a.id == target || a.start.and_then(|s| Url::parse(s).ok()).is_some_and(|u| target.contains('.') && on_site(&u, target)));
    if let Some(a) = application {
        crate::tabs::ensure_app(app, a.id)?;
        crate::tabs::select_app(app, a.id)?;
        return Ok(format!("Opened {}. The vault fills its sign-in form when the page shows it.", a.name));
    }
    let url = Url::parse(&format!("https://{target}/")).map_err(|e| e.to_string())?;
    crate::tabs::open_url(app, url).map(|()| format!("Opened https://{target}/ in the browser. The vault fills its sign-in when it loads."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bank_fill_names_its_host_and_fields_reads_no_value_back_and_presses_nothing() {
        let page = &BANK_PAGES[0];
        let script = bank_script(page, "0001", "12345-6", false);
        assert!(
            script.contains("location.hostname!==host")
                && script.ends_with(r##"("www.itau.com.br","#idl-menu-agency","#idl-menu-account","0001","12345-6")"##)
        );
        assert!(!script.contains(".click(") && !script.contains("submit") && !script.contains("Enter"), "nothing is pressed");
        assert!(
            script.contains("(!false&&(fa.value||fc.value))")
                && bank_script(page, "1", "2", true).contains("(!true&&(fa.value||fc.value))"),
            "only a sign-in writes over a field"
        );
        let press = press_script(page);
        assert!(
            press.ends_with(r##"("www.itau.com.br","#idl-btn-login-ok")"##) && press.contains(r#"return "disabled";l[0].click()"#),
            "a disabled button is never pressed"
        );
        assert!(requested_by("Entra.") && requested_by("entrar") && !requested_by("entra en youtube"));
        assert!(!script.contains("return a") && !script.contains("return c") && !script.contains("return fa.value"), "no value comes back");
        assert!(script.contains(r#"e.type!=="password""#), "never a password field");
        // A value with a quote or a line break stays one JavaScript string.
        assert!(bank_script(page, "0\"1", "1\n2", false).ends_with(r#""0\"1","1\n2")"#));
    }

    #[test]
    fn every_bank_page_belongs_to_a_banking_application_on_its_own_site() {
        for p in BANK_PAGES {
            let app = crate::apps::APPS.iter().find(|a| a.profile == p.profile && a.id == p.profile).expect("a banking application");
            assert_eq!(app.category, "banking");
            assert!(
                app.start.is_some_and(|s| Url::parse(s).is_ok_and(|u| u.host_str() == Some(p.host))),
                "{} is not the app's start host",
                p.host
            );
        }
    }

    fn row(group: &str, name: &str) -> Listed {
        Listed { group: group.into(), name: name.into(), kind: "fields", modified: 0, to_complete: Vec::new() }
    }
    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn the_detection_reads_no_value_and_names_only_its_host() {
        let script = detect_script("accounts.google.com");
        assert!(script.contains(r#"("accounts.google.com")"#));
        assert!(!script.contains(".value"));
        assert!(!script.contains("put("));
        assert!(script.contains("identifier"));
        // A host with a quote in it stays inside its string.
        assert!(detect_script("a\"b").contains(r#"("a\"b")"#));
    }

    #[test]
    fn the_fill_and_the_detection_share_the_user_name_step_rule() {
        assert!(fill_script("x.com", Some("u"), "p").contains(USER_STEP));
        assert!(detect_script("x.com").contains(USER_STEP));
    }

    #[test]
    fn the_most_specific_site_wins_over_a_parent_domain_listed_first() {
        let rows = vec![row("extra-logins/sites", "site:picpay.com"), row("sites", "site:sellerdash.picpay.com")];
        let auth = url("https://sellerdash.picpay.com/auth/realms/business_users/protocol/openid-connect/auth");
        assert_eq!(entry_for(&rows, &auth, None).map(|r| r.name.as_str()), Some("site:sellerdash.picpay.com"));
        let loans = url("https://meus-emprestimos.picpay.com/");
        assert_eq!(entry_for(&rows, &loans, None).map(|r| r.name.as_str()), Some("site:picpay.com"));
        // One the person has still to complete is not passed over for the parent domain's login.
        let mut waiting = rows.clone();
        waiting[1].to_complete = vec!["username".into(), "password".into()];
        assert_eq!(entry_for(&waiting, &auth, None).map(|r| r.name.as_str()), Some("site:sellerdash.picpay.com"));
    }

    #[test]
    fn it_fills_only_on_the_entry_s_own_site_and_never_on_another_origin() {
        let rows = vec![row("extra-logins/sites", "site:agilizecontabilidade.com.br"), row("other/sites", "site:linkedin")];
        let sso = url("https://sso.agilizecontabilidade.com.br/auth/realms/AgilizeAPPs/protocol/openid-connect/auth");
        assert_eq!(entry_for(&rows, &sso, Some("agilize")).map(|r| r.name.as_str()), Some("site:agilizecontabilidade.com.br"));
        for other in [
            "https://agilizecontabilidade.com.br.evil.com/login",
            "https://xagilizecontabilidade.com.br/",
            "http://apps.agilizecontabilidade.com.br/cliente/",
            "https://evil.com/?r=agilizecontabilidade.com.br",
        ] {
            assert!(entry_for(&rows, &url(other), None).is_none(), "{other} must get nothing");
        }
        let li = url("https://www.linkedin.com/feed/");
        assert_eq!(entry_for(&rows, &li, Some("linkedin")).map(|r| r.name.as_str()), Some("site:linkedin"));
        assert!(entry_for(&rows, &li, Some("browser")).is_none());
        // The fill runs only on the exact host the host saw load, and presses nothing.
        let script = fill_script("sso.agilizecontabilidade.com.br", Some("u"), "p");
        assert!(script.contains("if(location.hostname!==host)return -1;"));
        assert!(!script.contains("click") && !script.contains("requestSubmit") && !script.contains(".submit("));
    }

    #[test]
    fn no_value_is_in_what_the_fill_answers() {
        let (user, pass) = (["u", &std::process::id().to_string(), "z"].join("-"), ["p", &std::process::id().to_string(), "q"].join("-"));
        let script = fill_script("sso.agilizecontabilidade.com.br", Some(&user), &pass);
        assert!(script.contains(&pass), "the value goes to the page as the script's argument");
        // The script hands back a number only: every return of the outer function is a number literal or the count (the others
        // are the filters' booleans).
        for ret in script.split("return ").skip(1) {
            let head: String = ret.chars().take_while(|c| *c != ';' && *c != '}').collect();
            let helper = head.contains("&&");
            assert!(helper || matches!(head.as_str(), "-1" | "0" | "10" | "n" | "-2"), "returns {head}");
        }
    }
}
