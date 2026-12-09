# Itaú (application `itau`)
<!-- rev:003 (RFC 3339) 2026-12-09T17:39:42Z -->

**State: has an open defect (`docs/BUGS.md`, `B-app-itau`).** The sign-in's first step works from the vault; the map of the
signed-in bank does not. Everything below was read from the running application on 2026-12-02 through `casement --lumi`,
on the operator's machine. Nothing here is a value of the account: the document holds field names, counts and addresses.

## What the application is

| | |
|---|---|
| Id, name | `itau`, "Itaú" (`src-tauri/src/apps.rs`) |
| Category | `banking` |
| Session | its own profile, `itau`. `itau-pj` (company account) has another; `itau-open` (Open Finance) shares `itau` |
| Start | `https://www.itau.com.br/` |
| Context told to Lumi | "Itaú: the internet banking of the person's own account (pessoa física)." |
| Vault entry | `site:itau`: `agency`, `account`, and when typed `password` (the password's digits) and `verification` |

## What works

1. **The vault offers its form.** A bank's page that loads with no `site:itau` entry opens the bank form in Lumi's panel:
   agency, account, password digits, verification key (`src/vault-login.tsx`, `vault_bank_save`). `/vault add Itaú` opens it by
   hand. Log: `vault: bank form offered in Lumi: site:itau`. The operator saved an entry with it (`/vault find itau` lists
   `site:itau · sites · form`).
2. **The vault puts the agency and the account.** On `www.itau.com.br` the header has `#idl-menu-agency` (label "Agência")
   and `#idl-menu-account` (label "Conta"). When the page loads and both are empty, the vault writes them
   (`vault/fill.rs`, `bank_script`). Log: `vault: bank fill on site:itau answered 2` (both fields kept the same digits).
   Nothing is pressed.
3. **"entra" signs in up to the password.** Typing `entra`, `entrar` or `acessar` in Lumi with the application open writes
   the two fields again from the vault and presses the page's own `#idl-btn-login-ok` once, only if the page has enabled it
   (`enter_bank`, `press_script`). Log: `bank sign-in press on site:itau answered pressed`; the tab then read
   `https://internetpf4.itau.com.br/router-app/router#30horas`. With `input` and `change` events alone the page kept that
   button disabled; the fill also sends a key event and leaves each field, after which it read `disabled: false`.
4. **Lumi does not type in a bank.** `page_search` and `/learn search` are refused in every banking application.

## What does not

- **The password step is the person's.** `www.itau.com.br` has no password field (count 0); the bank asks it on its next
  screen. Casement does not type it, and that screen has not been read: by the time it was inspected the operator had
  signed in. The `password` and `verification` fields stay in the vault, unused.
- **The map of the signed-in bank is not a map of the bank** (`B-sitemap-leaves-signed-in-app`). `/sitemap itau`, started
  on `internetpf4.itau.com.br/router-app/router`, mapped 60 pages (its limit): 3 entries of its `sitemap.json` are on
  `internetpf4.itau.com.br`, 1959 on `www.itau.com.br`. The bank's sections open by presses and script-drawn menus, not by
  address links, so the crawl followed the footer into the public site. It ended with the tab on `https://www.itau.com.br/`:
  the map sends the tab back to its start address, so the bank no longer held the session there. Since 2026-12-03 a banking
  application's map stays on the host it started on (fixed, not observed on a signed-in bank).
  It pressed nothing and skipped the links named `sair`, `pagar`, `enviar`, `emitir` and the downloads.
  The map is in `D:\casement\apps\itau\sitemap\3MwPrOpKBcDO8HEPgfeZwxHDbR1\`.
- **Only this page of this bank is known.** `BANK_PAGES` holds one row. `itau-pj` and every other bank answer that Casement
  does not know the page's fields yet, and write and press nothing.

## The signed-in page, as counted

Read with `/learn script` (counts and attributes, never a value) on `internetpf4.itau.com.br/router-app/router#30horas`:
45 inputs, 0 password inputs, 1 iframe, 23 buttons, 82 links, 19 forms, 13 `[role=button]`, 17 headings. Forms by id include
`formPesquisa`, `formTrocaConta`, `frmBoxExtratoContaCorrente`, `frmBoxCarteiraInvestimentos`, `formVerFaturaRedesenho`,
`formPaginaConsultaFatura`. The search field is `#input-busca` (`name=valorPesquisa`); the sign-out link is `#linkSairHeader`.

## Unproven

- Any of the above seen on screen: no capture was taken (the desktop hand was not loaded in the session that did this work).
- A second load of the page, and the fill when the header is folded into a menu at a narrow width.
- Whether the bank's session survived the map.
