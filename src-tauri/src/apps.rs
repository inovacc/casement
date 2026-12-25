//! The applications Home offers. Each one runs in a tab of its own with a browser profile of its own (its scope: cookies,
//! sign-in and storage live in `<app data>/profiles/<profile>`), so two applications never share a session.
//!
//! The list is the starting set, not the final one. Job Search starts on LinkedIn's jobs page with a profile of its own
//! until the job-search logic is brought in.

use serde::Serialize;

/// The profile of a tab opened through the Browser application: a typed address, a tile or a search.
pub(crate) const WEB_PROFILE: &str = "web";

/// What an application is: the browser (a bar, a start page, any address) or a site (one web application, no bar).
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Browser,
    Site,
}

/// What a page of an application may be granted, each one a kind of WebView2 `PermissionRequested` (docs/BACKLOG.md B-110, slice 3).
/// The six are the reference shell's closed list (`crates/os/webview2/src/permissions.rs:49-60`, `DECLARABLE`), in its order, and the same
/// words as its manifests' `permissions` (`services/README.md:35`): notifications, microphone, camera, downloads (more than one per
/// page: `MULTIPLE_AUTOMATIC_DOWNLOADS`), files (`FILE_READ_WRITE`, the File System Access API) and autoplay. Every other kind is
/// refused (`watchers.rs`, `decide`), as the reference shell's `NEVER` list (`permissions.rs:63-70`) is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Permission {
    Notifications,
    Microphone,
    Camera,
    Downloads,
    Files,
    Autoplay,
}

/// How a tab presents its browser to the site (the reference shell's manifest `browser`, `services/README.md:28`): `Edge` keeps the engine's own
/// user agent; `Chrome` drops its trailing ` Edg/<version>` token so the site sees a plain Chrome of the same Chromium version
/// (Google refuses sign-in from the embedded Edge/WebView2 form, `services/README.md:63-68`). See [`chrome_user_agent`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Browser {
    Edge,
    Chrome,
}

/// the reference shell's manifest permission sets (`services/manifests.json`), named by what they hold. Each application below says which one it has.
/// Calls, chat and mail clients: all six (WhatsApp, Teams, Slack, Discord, Outlook, Telegram, Google Chat, Gmail, Zoom, X, Instagram,
/// Facebook, LinkedIn, Notion).
const ALL_SIX: &[Permission] = &[
    Permission::Notifications,
    Permission::Microphone,
    Permission::Camera,
    Permission::Downloads,
    Permission::Files,
    Permission::Autoplay,
];
/// Sites with sound or video but no calls (Pinterest, Reddit, Twitch, Medium): no microphone, no camera.
const NO_CALLS: &[Permission] = &[Permission::Notifications, Permission::Downloads, Permission::Files, Permission::Autoplay];
/// File sites (Google Drive, OneDrive, Google Calendar, Outlook Calendar, TradingView): notices and files, no media.
const NOTICES_AND_FILES: &[Permission] = &[Permission::Notifications, Permission::Downloads, Permission::Files];
/// B3 Investidor and Status Invest: downloads and files only.
const FILES_ONLY: &[Permission] = &[Permission::Downloads, Permission::Files];

pub(crate) struct App {
    /// What this application's own top page may be granted; every other kind and every other origin is refused (`watchers.rs`).
    /// Empty for an application the reference shell does not host and for its manifests that list none (Google Finance, Flightradar24).
    pub permissions: &'static [Permission],
    /// How the tab presents its browser (see [`Browser`]); applied to every account (profile) of the application's family.
    pub browser: Browser,
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// One Home category, also used to filter the fixed app grid.
    pub category: &'static str,
    /// What this application is, in one sentence Lumi is told while its tab is the open one (`engine.rs`, the context facts):
    /// whose account, of what, and what lives there. An application is a defined context, not a page (operator, 2026-12-02).
    pub context: &'static str,
    /// The address a site opens on; the browser has none (it starts on its own start page).
    pub start: Option<&'static str>,
    pub profile: &'static str,
    /// The domain whose runtime this application needs (`supervisor.rs`); opening the application starts it. None: no runtime yet.
    pub domain: Option<&'static str>,
    /// The packs whose scripts may read this application's pages for its domain's runtime (`pack_host.rs`;
    /// docs/designs/packs-and-page-scripts.md, R-7). A pack no application names is not loaded.
    pub packs: &'static [&'static str],
}

/// The browser is always first: it is the tile Home puts first.
pub(crate) const APPS: &[App] = &[
    App { id: "browser", name: "Browser", kind: Kind::Browser, category: "browser", context: "Casement's browser: any address, with a bar and a start page; the person's general web session.", start: None, profile: WEB_PROFILE, domain: Some("browser"), packs: &[], permissions: &[], browser: Browser::Edge },
    App {
        id: "instagram",
        name: "Instagram",
        kind: Kind::Site,
        category: "social",
        context: "The person's Instagram account: feed, saved posts and messages.",
        start: Some("https://www.instagram.com/"),
        profile: "instagram",
        domain: None,
        packs: &[],
        permissions: ALL_SIX,
        browser: Browser::Edge,
    },
    App {
        id: "linkedin",
        name: "LinkedIn",
        kind: Kind::Site,
        category: "work",
        context: "The person's LinkedIn account: profile, network, messages and jobs.",
        start: Some("https://www.linkedin.com/"),
        profile: "linkedin",
        // LinkedIn is an application of the `jobs` domain too (operator, 2026-11-25: one LinkedIn application with
        // Lumi in it): its jobs pages are read by the same pack as Job Search's, as they load (`page_context.rs`).
        domain: Some(jobs_contract::DOMAIN),
        packs: &[jobs_contract::LISTING_PACK],
        permissions: ALL_SIX,
        browser: Browser::Edge,
    },
    App {
        id: "x",
        name: "X",
        kind: Kind::Site,
        category: "social",
        context: "The person's X account: timeline, posts and messages.",
        start: Some("https://x.com/"),
        profile: "x",
        domain: None,
        packs: &[],
        permissions: ALL_SIX,
        browser: Browser::Chrome,
    },
    App {
        id: "medium",
        name: "Medium",
        kind: Kind::Site,
        category: "social",
        context: "The person's Medium account: reading and their own stories.",
        start: Some("https://medium.com/"),
        profile: "medium",
        domain: None,
        packs: &[],
        permissions: NO_CALLS,
        browser: Browser::Chrome,
    },
    App {
        id: "facebook",
        name: "Facebook",
        kind: Kind::Site,
        category: "social",
        context: "The person's Facebook account.",
        start: Some("https://www.facebook.com/"),
        profile: "facebook",
        domain: None,
        packs: &[],
        permissions: ALL_SIX,
        browser: Browser::Edge,
    },
    App {
        id: "picpay",
        name: "PicPay",
        kind: Kind::Site,
        category: "finance",
        context: "PicPay: the person's loans and account pages at PicPay.",
        start: Some("https://meus-emprestimos.picpay.com/"),
        profile: "picpay",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "govbr",
        name: "GOV.BR",
        kind: Kind::Site,
        category: "government",
        context: "GOV.BR: the Brazilian federal government's services portal, with the person's gov.br sign-in.",
        start: Some("https://www.gov.br/pt-br"),
        profile: "govbr",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "agilize",
        name: "Agilize",
        kind: Kind::Site,
        category: "business",
        context: "Agilize: the online accounting firm of the person's company; its client area holds taxes, invoices and payroll.",
        start: Some("https://apps.agilizecontabilidade.com.br/cliente/"),
        profile: "agilize",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "reclame-aqui",
        name: "Reclame Aqui",
        kind: Kind::Site,
        category: "consumer",
        context: "Reclame Aqui: consumer complaints about companies and the companies' answers.",
        start: Some("https://www.reclameaqui.com.br/"),
        profile: "reclame-aqui",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    // Four sites the operator asked for on 2026-12-10 ("Quiero adicionar Serasa … consumidor positivo. Vivo. Quinto
    // andar"): a profile each, no pack, no permission. Their sign-in hosts are not listed in `sign_in_hosts` yet: not read.
    App {
        id: "serasa",
        name: "Serasa",
        kind: Kind::Site,
        category: "finance",
        context: "The person's Serasa account: their credit score, debts under their tax number and offers to settle them.",
        start: Some("https://www.serasa.com.br/"),
        profile: "serasa",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "consumidor-positivo",
        name: "Consumidor Positivo",
        kind: Kind::Site,
        category: "finance",
        context: "The person's Consumidor Positivo account: their Boa Vista credit score, debts and the positive credit record.",
        start: Some("https://www.consumidorpositivo.com.br/"),
        profile: "consumidor-positivo",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "vivo",
        name: "Vivo",
        kind: Kind::Site,
        category: "consumer",
        context: "The person's Vivo account: their phone and internet plans, bills and usage.",
        start: Some("https://www.vivo.com.br/"),
        profile: "vivo",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "quintoandar",
        name: "QuintoAndar",
        kind: Kind::Site,
        category: "consumer",
        context: "The person's QuintoAndar account: homes to rent or buy, visits, their rental contract and its bills.",
        start: Some("https://www.quintoandar.com.br/"),
        profile: "quintoandar",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "msn",
        name: "MSN",
        kind: Kind::Site,
        category: "news",
        context: "MSN: news.",
        start: Some("https://www.msn.com/pt-br/?ocid=msedgntp"),
        profile: "msn",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    // The person's live mail (2026-11-29, BUGS.md B-mail-not-live): `/mail` only holds a Takeout export, so a week of mail
    // was out of reach. A profile of its own, signed in once by the person; nothing is read from it yet.
    App {
        id: "gmail",
        name: "Gmail",
        kind: Kind::Site,
        category: "work",
        context: "The person's Gmail: the mail of their Google account.",
        start: Some("https://mail.google.com/"),
        profile: "gmail",
        domain: None,
        packs: &[],
        permissions: ALL_SIX,
        browser: Browser::Chrome,
    },
    // Google Chat and Google Calendar (operator, 2026-12-04: "abra una aplicación Gmail, otra Google Chat, otra Google Calendar,
    // porque necesito hacer esa sinergia de una búsqueda masiva y completa"). Both share Gmail's profile: one Google sign-in serves
    // the three, as the bank apps share theirs.
    App {
        id: "google-chat",
        name: "Google Chat",
        kind: Kind::Site,
        category: "work",
        context: "The person's Google Chat: spaces and direct messages of their Google account.",
        start: Some("https://chat.google.com/"),
        profile: "gmail",
        domain: None,
        packs: &[],
        permissions: ALL_SIX,
        browser: Browser::Chrome,
    },
    App {
        id: "google-calendar",
        name: "Google Calendar",
        kind: Kind::Site,
        category: "work",
        context: "The person's Google Calendar: events, attendees and Meet links of their Google account.",
        start: Some("https://calendar.google.com/"),
        profile: "gmail",
        domain: None,
        packs: &[],
        permissions: NOTICES_AND_FILES,
        browser: Browser::Chrome,
    },
    // Jira (operator, 2026-12-04: "vamos a crear un app Jira y crear una cuenta gratuita"). It starts on Atlassian's own start page,
    // which lists the account's sites once signed in and offers the sign-in and the sign-up otherwise.
    App {
        id: "jira",
        name: "Jira",
        kind: Kind::Site,
        category: "work",
        context: "The person's Atlassian account: their Jira sites (<name>.atlassian.net), projects and issues.",
        start: Some("https://start.atlassian.com/"),
        profile: "jira",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    App {
        id: "chatgpt",
        name: "ChatGPT",
        kind: Kind::Site,
        category: "ai",
        context: "The person's ChatGPT account: its conversations and projects.",
        start: Some("https://chatgpt.com/"),
        profile: "chatgpt",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    // Claude, Kimi, Gemini and Qwen beside ChatGPT (operator, 2026-12-16, BACKLOG B-142). Gemini shares Gmail's profile: one Google
    // sign-in serves both. Each of the others is signed in once by the person, in a profile of its own.
    App { id: "claude", name: "Claude", kind: Kind::Site, category: "ai", context: "The person's Claude account: its conversations and projects.", start: Some("https://claude.ai/"), profile: "claude", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "kimi", name: "Kimi", kind: Kind::Site, category: "ai", context: "The person's Kimi account: its conversations.", start: Some("https://www.kimi.com/"), profile: "kimi", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "gemini", name: "Gemini", kind: Kind::Site, category: "ai", context: "The person's Gemini: the conversations of their Google account.", start: Some("https://gemini.google.com/app"), profile: "gmail", domain: None, packs: &[], permissions: &[], browser: Browser::Chrome },
    App { id: "qwen", name: "Qwen", kind: Kind::Site, category: "ai", context: "The person's Qwen account: its conversations.", start: Some("https://chat.qwen.ai/"), profile: "qwen", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App {
        id: "cloudflare-dashboard",
        name: "Cloudflare Dashboard",
        kind: Kind::Site,
        category: "cloud",
        context: "The person's Cloudflare account: zones, Workers and analytics.",
        start: Some("https://dash.cloudflare.com/"),
        profile: "cloudflare-dashboard",
        domain: None,
        packs: &[],
        permissions: &[],
        browser: Browser::Edge,
    },
    // Job Search is LinkedIn's session in a profile of its own. It is the first
    // application of the `jobs` domain: opening it starts that domain's runtime, and `/postings` reads through it.
    App {
        id: "jobs",
        name: "Job Search",
        kind: Kind::Site,
        category: "work",
        context: "Job Search: job postings read on LinkedIn's jobs pages and kept by Casement.",
        start: Some("https://www.linkedin.com/jobs/"),
        profile: "jobs",
        domain: Some(jobs_contract::DOMAIN),
        packs: &[jobs_contract::LISTING_PACK],
        permissions: &[],
        browser: Browser::Edge,
    },
    // The job boards (operator, 2026-12-03: "aquel repositorio tenía una cantidad innúmera de sitios web para búsqueda de trabajo;
    // en ningún momento vi que utilizaste ninguno"): the twelve sites the earlier application has packs for beside LinkedIn
    // (`B:\platform\inovaccagaluz\sites\<id>.json`, `start_url`), each an application with its own session. Their packs are not
    // brought yet (BACKLOG B-07): these open and search the board; reading its postings into Job Search is the next step.
    App { id: "indeed", name: "Indeed", kind: Kind::Site, category: "jobs", context: "Indeed (Brazil): a job board; its search lists postings by terms and place.", start: Some("https://br.indeed.com/"), profile: "indeed", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "glassdoor", name: "Glassdoor", kind: Kind::Site, category: "jobs", context: "Glassdoor (Brazil): job postings, and reviews and salaries of companies.", start: Some("https://www.glassdoor.com.br/"), profile: "glassdoor", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "catho", name: "Catho", kind: Kind::Site, category: "jobs", context: "Catho: a Brazilian job board.", start: Some("https://www.catho.com.br/"), profile: "catho", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "gupy", name: "Gupy", kind: Kind::Site, category: "jobs", context: "Gupy: the candidate portal of the hiring system many Brazilian companies use; its search lists their postings.", start: Some("https://portal.gupy.io/"), profile: "gupy", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "infojobs", name: "InfoJobs", kind: Kind::Site, category: "jobs", context: "InfoJobs Brasil: a job board.", start: Some("https://www.infojobs.com.br/"), profile: "infojobs", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "vagas", name: "Vagas.com", kind: Kind::Site, category: "jobs", context: "Vagas.com: a Brazilian job board.", start: Some("https://www.vagas.com.br/"), profile: "vagas", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bumeran", name: "Bumeran", kind: Kind::Site, category: "jobs", context: "Bumeran: a job board of Argentina and other Latin American countries.", start: Some("https://www.bumeran.com.ar/"), profile: "bumeran", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "remoteok", name: "RemoteOK", kind: Kind::Site, category: "jobs", context: "RemoteOK: a board of remote jobs, mostly in technology.", start: Some("https://remoteok.com/"), profile: "remoteok", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "weworkremotely", name: "We Work Remotely", kind: Kind::Site, category: "jobs", context: "We Work Remotely: a board of remote jobs.", start: Some("https://weworkremotely.com/"), profile: "weworkremotely", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "greenhouse", name: "Greenhouse", kind: Kind::Site, category: "jobs", context: "Greenhouse: the job boards companies host on Greenhouse; a board is opened by the company's address.", start: Some("https://job-boards.greenhouse.io/"), profile: "greenhouse", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "lever", name: "Lever", kind: Kind::Site, category: "jobs", context: "Lever: the job boards companies host on Lever; a board is opened by the company's address.", start: Some("https://jobs.lever.co/"), profile: "lever", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "github-vagas", name: "GitHub vagas", kind: Kind::Site, category: "jobs", context: "GitHub vagas: Brazilian job postings published as issues of community repositories such as backend-br/vagas.", start: Some("https://github.com/backend-br/vagas/issues"), profile: "github-vagas", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    // Sites that were pages of the Browser until 2026-12-02 (`/app youtube`, `/app google`): applications now, each with its session.
    App { id: "youtube", name: "YouTube", kind: Kind::Site, category: "media", context: "YouTube: videos, and the person's subscriptions and history when signed in.", start: Some("https://www.youtube.com/"), profile: "youtube", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "google", name: "Google", kind: Kind::Site, category: "search", context: "Google Search: the web search and its results.", start: Some("https://www.google.com/"), profile: "google", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    // The banks of Brazil (operator, 2026-12-02: "apps bancarias ... la cuenta bancaria, cuenta PJ y Open Bank si está disponible en cada
    // uno"). Per bank: the personal account, the company account (PJ) with a profile of its own so both stay signed in, and the
    // bank's Open Finance page in the personal account's profile. Each address was opened in the running app through
    // `casement --lumi` on 2026-12-02 and `/tab url` read back that address or the bank's own redirect of it; a row is left out
    // where the bank has no such page on the web or its address did not load (Safra's company page answered an error page).
    App { id: "bb", name: "Banco do Brasil", kind: Kind::Site, category: "banking", context: "Banco do Brasil: the internet banking of the person's own account (pessoa física).", start: Some("https://www2.bb.com.br/aapf/login.html"), profile: "bb", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bb-pj", name: "Banco do Brasil PJ", kind: Kind::Site, category: "banking", context: "Banco do Brasil: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://autoatendimento.bb.com.br/apf-apj-acesso/"), profile: "bb-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bb-open", name: "Banco do Brasil Open Finance", kind: Kind::Site, category: "banking", context: "Banco do Brasil: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://www.bb.com.br/site/open-finance/"), profile: "bb", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "itau", name: "Itaú", kind: Kind::Site, category: "banking", context: "Itaú: the internet banking of the person's own account (pessoa física).", start: Some("https://www.itau.com.br/"), profile: "itau", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "itau-pj", name: "Itaú PJ", kind: Kind::Site, category: "banking", context: "Itaú: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://www.itau.com.br/empresas"), profile: "itau-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "itau-open", name: "Itaú Open Finance", kind: Kind::Site, category: "banking", context: "Itaú: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://www.itau.com.br/open-finance"), profile: "itau", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "santander", name: "Santander", kind: Kind::Site, category: "banking", context: "Santander: the internet banking of the person's own account (pessoa física).", start: Some("https://www.santander.com.br/"), profile: "santander", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "santander-pj", name: "Santander PJ", kind: Kind::Site, category: "banking", context: "Santander: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://www.santander.com.br/empresas"), profile: "santander-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "santander-open", name: "Santander Open Finance", kind: Kind::Site, category: "banking", context: "Santander: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://www.santander.com.br/open-finance"), profile: "santander", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bradesco", name: "Bradesco", kind: Kind::Site, category: "banking", context: "Bradesco: the internet banking of the person's own account (pessoa física).", start: Some("https://banco.bradesco/html/classic/index.shtm"), profile: "bradesco", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bradesco-pj", name: "Bradesco PJ", kind: Kind::Site, category: "banking", context: "Bradesco: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://banco.bradesco/html/pessoajuridica/index.shtm"), profile: "bradesco-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "bradesco-open", name: "Bradesco Open Finance", kind: Kind::Site, category: "banking", context: "Bradesco: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://banco.bradesco/open-finance/"), profile: "bradesco", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "caixa", name: "Caixa", kind: Kind::Site, category: "banking", context: "Caixa: the internet banking of the person's own account (pessoa física).", start: Some("https://internetbanking.caixa.gov.br/"), profile: "caixa", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "caixa-pj", name: "Caixa PJ", kind: Kind::Site, category: "banking", context: "Caixa: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://gerenciador.caixa.gov.br/"), profile: "caixa-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "caixa-open", name: "Caixa Open Finance", kind: Kind::Site, category: "banking", context: "Caixa: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://www.caixa.gov.br/open-finance/Paginas/default.aspx"), profile: "caixa", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "nubank", name: "Nubank", kind: Kind::Site, category: "banking", context: "Nubank: the internet banking of the person's own account (pessoa física).", start: Some("https://app.nubank.com.br/"), profile: "nubank", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "nubank-open", name: "Nubank Open Finance", kind: Kind::Site, category: "banking", context: "Nubank: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://nubank.com.br/open-finance"), profile: "nubank", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "inter", name: "Inter", kind: Kind::Site, category: "banking", context: "Inter: the internet banking of the person's own account (pessoa física).", start: Some("https://contadigital.inter.co/"), profile: "inter", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "inter-pj", name: "Inter PJ", kind: Kind::Site, category: "banking", context: "Inter: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://contadigitalpro.inter.co/"), profile: "inter-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "inter-open", name: "Inter Open Finance", kind: Kind::Site, category: "banking", context: "Inter: the bank's Open Finance page (consents and data sharing between institutions), in the session of the personal account.", start: Some("https://inter.co/open-finance/"), profile: "inter", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "btg", name: "BTG Pactual", kind: Kind::Site, category: "banking", context: "BTG Pactual: the internet banking of the person's own account (pessoa física).", start: Some("https://app.btgpactual.com/"), profile: "btg", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "btg-pj", name: "BTG Pactual PJ", kind: Kind::Site, category: "banking", context: "BTG Pactual: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://empresas.btgpactual.com/"), profile: "btg-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "c6", name: "C6 Bank", kind: Kind::Site, category: "banking", context: "C6 Bank: the internet banking of the person's own account (pessoa física).", start: Some("https://www.c6bank.com.br/"), profile: "c6", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "c6-pj", name: "C6 Bank PJ", kind: Kind::Site, category: "banking", context: "C6 Bank: the internet banking of the person's company account (pessoa jurídica, PJ), with a session of its own.", start: Some("https://www.c6bank.com.br/empresas/"), profile: "c6-pj", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "safra", name: "Safra", kind: Kind::Site, category: "banking", context: "Safra: the internet banking of the person's own account (pessoa física).", start: Some("https://www.safra.com.br/"), profile: "safra", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "sicoob", name: "Sicoob", kind: Kind::Site, category: "banking", context: "Sicoob: the internet banking of the person's own account (pessoa física).", start: Some("https://www.sicoob.com.br/web/sicoob/internet-banking"), profile: "sicoob", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "sicredi", name: "Sicredi", kind: Kind::Site, category: "banking", context: "Sicredi: the internet banking of the person's own account (pessoa física).", start: Some("https://www.sicredi.com.br/home/"), profile: "sicredi", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "banrisul", name: "Banrisul", kind: Kind::Site, category: "banking", context: "Banrisul: the internet banking of the person's own account (pessoa física).", start: Some("https://www.banrisul.com.br/"), profile: "banrisul", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "mercado-pago", name: "Mercado Pago", kind: Kind::Site, category: "banking", context: "Mercado Pago: the internet banking of the person's own account (pessoa física).", start: Some("https://www.mercadopago.com.br/"), profile: "mercado-pago", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "pagbank", name: "PagBank", kind: Kind::Site, category: "banking", context: "PagBank: the internet banking of the person's own account (pessoa física).", start: Some("https://pagbank.com.br/"), profile: "pagbank", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    App { id: "original", name: "Banco Original", kind: Kind::Site, category: "banking", context: "Banco Original: the internet banking of the person's own account (pessoa física).", start: Some("https://www.original.com.br/"), profile: "original", domain: None, packs: &[], permissions: &[], browser: Browser::Edge },
    // Brought from the reference shell (docs/BACKLOG.md B-110, slice 1): its services/manifests.json at 77fc50b.
    // Google Drive shares Gmail's profile, as the reference shell's `GOOGLE_SERVICES` share one Google session; the Microsoft services and the rest
    // keep a profile each, as the reference shell's slots do. No donor yet: the session import is slice 2.
    App { id: "whatsapp", name: "WhatsApp", kind: Kind::Site, category: "messaging", context: "The person's WhatsApp: chats and groups of their phone number, linked to this window.", start: Some("https://web.whatsapp.com"), profile: "whatsapp", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "teams", name: "Teams", kind: Kind::Site, category: "messaging", context: "The person's Microsoft Teams: chats, teams, channels and meetings of their Microsoft account.", start: Some("https://teams.microsoft.com"), profile: "teams", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "slack", name: "Slack", kind: Kind::Site, category: "messaging", context: "The person's Slack: the channels and direct messages of the workspaces they are signed in to.", start: Some("https://app.slack.com/client"), profile: "slack", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "discord", name: "Discord", kind: Kind::Site, category: "messaging", context: "The person's Discord: servers, channels and direct messages of their account.", start: Some("https://discord.com/app"), profile: "discord", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "outlook", name: "Outlook", kind: Kind::Site, category: "work", context: "The person's Outlook: the mail of their Microsoft account.", start: Some("https://outlook.office.com/mail"), profile: "outlook", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "telegram", name: "Telegram", kind: Kind::Site, category: "messaging", context: "The person's Telegram: chats, groups and channels of their phone number.", start: Some("https://web.telegram.org"), profile: "telegram", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Edge },
    App { id: "zoom", name: "Zoom", kind: Kind::Site, category: "messaging", context: "The person's Zoom: meetings, chat and recordings of their Zoom account.", start: Some("https://app.zoom.us/wc?source=pwa"), profile: "zoom", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Chrome },
    App { id: "pinterest", name: "Pinterest", kind: Kind::Site, category: "social", context: "The person's Pinterest account: boards and saved pins.", start: Some("https://www.pinterest.com/"), profile: "pinterest", domain: None, packs: &[], permissions: NO_CALLS, browser: Browser::Edge },
    App { id: "reddit", name: "Reddit", kind: Kind::Site, category: "social", context: "The person's Reddit account: communities, posts and messages.", start: Some("https://www.reddit.com/"), profile: "reddit", domain: None, packs: &[], permissions: NO_CALLS, browser: Browser::Edge },
    App { id: "twitch", name: "Twitch", kind: Kind::Site, category: "media", context: "The person's Twitch account: followed channels, live streams and chat.", start: Some("https://www.twitch.tv/"), profile: "twitch", domain: None, packs: &[], permissions: NO_CALLS, browser: Browser::Edge },
    App { id: "notion", name: "Notion", kind: Kind::Site, category: "work", context: "The person's Notion: workspaces, pages and databases.", start: Some("https://www.notion.so/"), profile: "notion", domain: None, packs: &[], permissions: ALL_SIX, browser: Browser::Chrome },
    App { id: "google-drive", name: "Google Drive", kind: Kind::Site, category: "work", context: "The person's Google Drive: files and folders of their Google account.", start: Some("https://drive.google.com/"), profile: "gmail", domain: None, packs: &[], permissions: NOTICES_AND_FILES, browser: Browser::Chrome },
    App { id: "onedrive", name: "OneDrive", kind: Kind::Site, category: "work", context: "The person's OneDrive: files and folders of their Microsoft account.", start: Some("https://onedrive.live.com/"), profile: "onedrive", domain: None, packs: &[], permissions: NOTICES_AND_FILES, browser: Browser::Edge },
    App { id: "outlook-calendar", name: "Outlook Calendar", kind: Kind::Site, category: "work", context: "The person's Outlook Calendar: events and attendees of their Microsoft account.", start: Some("https://outlook.office.com/calendar"), profile: "outlook-calendar", domain: None, packs: &[], permissions: NOTICES_AND_FILES, browser: Browser::Edge },
    App { id: "b3-investidor", name: "B3 Investidor", kind: Kind::Site, category: "finance", context: "B3 Investidor: the person's holdings and statements at the Brazilian stock exchange (B3).", start: Some("https://www.investidor.b3.com.br/"), profile: "b3-investidor", domain: None, packs: &[], permissions: FILES_ONLY, browser: Browser::Edge },
    App { id: "google-finance", name: "Google Finance", kind: Kind::Site, category: "finance", context: "Google Finance: quotes, markets and the person's watchlists.", start: Some("https://www.google.com/finance/"), profile: "google-finance", domain: None, packs: &[], permissions: &[], browser: Browser::Chrome },
    App { id: "tradingview", name: "TradingView", kind: Kind::Site, category: "finance", context: "The person's TradingView account: charts, watchlists and alerts.", start: Some("https://www.tradingview.com/"), profile: "tradingview", domain: None, packs: &[], permissions: NOTICES_AND_FILES, browser: Browser::Chrome },
    App { id: "status-invest", name: "Status Invest", kind: Kind::Site, category: "finance", context: "Status Invest: Brazilian stocks, funds and indicators, and the person's portfolio.", start: Some("https://statusinvest.com.br/"), profile: "status-invest", domain: None, packs: &[], permissions: FILES_ONLY, browser: Browser::Chrome },
    App { id: "flightradar24", name: "Flightradar24", kind: Kind::Site, category: "media", context: "Flightradar24: live air traffic and flight status.", start: Some("https://www.flightradar24.com/"), profile: "flightradar24", domain: None, packs: &[], permissions: &[], browser: Browser::Chrome },
];

/// `<app data>/profiles`: the one place the tabs open their webview data directories and the importer copies into, so the two
/// can never disagree on the path.
pub(crate) fn profiles_root(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    use tauri::Manager;
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("profiles"))
}

/// The other sites an application's account lives on, beside the one it starts on: Atlassian signs in on `id.atlassian.com`, signs
/// up on `www.atlassian.com` and keeps each Jira site at `<name>.atlassian.net` (2026-12-04: the Jira tab refused the sign-up page).
pub(crate) fn also(id: &str) -> &'static [&'static str] {
    match id {
        "jira" => &["https://atlassian.com/", "https://atlassian.net/"],
        // Google's sign-in page is on accounts.google.com, another host than the app's own
        "gmail" | "google-chat" | "google-calendar" | "google-drive" | "gemini" => &["https://accounts.google.com/"],
        _ => &[],
    }
}

/// Microsoft's sign-in hosts, as the reference shell's manifests list them for Teams, Outlook, OneDrive and Outlook Calendar
/// (`services/manifests.json`: `login.microsoftonline.com`, `login.live.com`, `login.microsoft.com`, `account.live.com`,
/// `login.windows.net`).
const MICROSOFT_SIGN_IN: &[&str] =
    &["login.microsoftonline.com", "login.live.com", "login.microsoft.com", "account.live.com", "login.windows.net"];
/// Google's sign-in hosts for the Google applications (`accounts.google.com`, `workspace.google.com`).
const GOOGLE_SIGN_IN: &[&str] = &["accounts.google.com", "workspace.google.com"];
/// The sign-in hosts of the identity providers a site offers as "continue with …" (Google, Apple, Microsoft, Facebook): a sized
/// popup to one of them is a sign-in popup from any application, listed or not. Live page, 2026-12-12: Glassdoor's "Entrar com
/// Google" asked for a sized window on accounts.google.com and 0.3.9 refused it as "a popup that is not a sign-in", because
/// Glassdoor has no list of its own (`docs/BUGS.md` B-federated-button-opens-nothing-on-indeed).
pub(crate) const FEDERATED_SIGN_IN: &[&str] =
    &["accounts.google.com", "appleid.apple.com", "login.microsoftonline.com", "login.live.com", "www.facebook.com"];
/// The hosts of Outlook on the web, shared by Outlook and Outlook Calendar.
const OUTLOOK_OWN: &[&str] = &["outlook.office.com", "outlook.office365.com", "outlook.live.com", "outlook.cloud.microsoft"];

/// The domains an application's own pages live under, each covering its subdomains: the `own_hosts` of the reference shell's manifest of the same
/// service (`services/README.md:31`, `services/manifests.json`), empty for an application the reference shell does not host (those use their start
/// host alone, see [`holds`]). Data keyed by the application's id, as [`desktop_tokens`] and [`unread_of`] are, so no row of `APPS`
/// grows a field; `own_hosts_are_reference_shell_s_manifests` holds the table against the manifests file when it is on this machine.
///
/// What the lists decide in Casement: which pages may be granted a permission (`watchers::answer`), which address of an application a
/// page's new window or a Lumi `/tab` address stays in (`tabs::of_app`), and which application a `casement://open?url=` link opens in
/// ([`app_for_host`]).
pub(crate) fn own_hosts(id: &str) -> &'static [&'static str] {
    match id {
        "whatsapp" => &["web.whatsapp.com"],
        "teams" => &["teams.microsoft.com", "teams.live.com", "teams.cloud.microsoft"],
        "slack" => &["slack.com"],
        "discord" => &["discord.com"],
        "outlook" | "outlook-calendar" => OUTLOOK_OWN,
        "telegram" => &["web.telegram.org"],
        "google-chat" => &["chat.google.com", "mail.google.com"],
        "gmail" => &["mail.google.com"],
        "zoom" => &["zoom.us", "zoom.com"],
        "x" => &["x.com", "twitter.com"],
        "instagram" => &["instagram.com"],
        "facebook" => &["facebook.com", "fb.com", "messenger.com"],
        "linkedin" => &["linkedin.com", "lnkd.in"],
        "pinterest" => &["pinterest.com", "pinimg.com", "pin.it"],
        "reddit" => &["reddit.com", "redd.it", "redditstatic.com", "redditmedia.com"],
        "twitch" => &["twitch.tv", "twitchcdn.net", "jtvnw.net", "ttvnw.net"],
        "notion" => &["notion.so", "notion.com", "notion.site", "notionusercontent.com"],
        "medium" => &["medium.com"],
        "google-drive" => &["drive.google.com", "docs.google.com", "googleusercontent.com"],
        "onedrive" => &["onedrive.live.com", "onedrive.com", "1drv.ms", "sharepoint.com", "live.com"],
        "google-calendar" => &["calendar.google.com", "meet.google.com"],
        "b3-investidor" => &["b3.com.br"],
        "google-finance" => &["www.google.com"],
        "tradingview" => &["tradingview.com"],
        "status-invest" => &["statusinvest.com.br"],
        "flightradar24" => &["flightradar24.com"],
        _ => &[],
    }
}

/// The domains of an application's sign-in (the reference shell's manifest `sign_in_hosts`, `services/README.md:32`): a popup or a link to one stays
/// in the application. Never own: a permission is not granted to a sign-in page (`watchers::decide`), as the reference shell's `is_own` is
/// `own_hosts` only.
pub(crate) fn sign_in_hosts(id: &str) -> &'static [&'static str] {
    match id {
        "teams" | "outlook" | "onedrive" | "outlook-calendar" => MICROSOFT_SIGN_IN,
        "slack" => &[
            "accounts.google.com",
            "appleid.apple.com",
            "login.microsoftonline.com",
            "okta.com",
            "oktapreview.com",
            "okta-emea.com",
            "onelogin.com",
            "auth0.com",
            "duosecurity.com",
            "pingone.com",
            "pingidentity.com",
            "jumpcloud.com",
        ],
        "telegram" => &["oauth.telegram.org"],
        "google-chat" | "gmail" | "google-drive" | "google-calendar" | "gemini" => GOOGLE_SIGN_IN,
        "zoom" => &["accounts.google.com", "appleid.apple.com", "login.microsoftonline.com", "facebook.com"],
        "x" => &["accounts.google.com", "appleid.apple.com"],
        "instagram" => &["facebook.com"],
        "linkedin" => &["accounts.google.com", "login.live.com", "login.microsoft.com", "login.microsoftonline.com", "signup.live.com"],
        "pinterest" | "tradingview" | "status-invest" => &["accounts.google.com", "appleid.apple.com", "www.facebook.com"],
        "reddit" => &["accounts.google.com", "appleid.apple.com"],
        "notion" => &["accounts.google.com", "appleid.apple.com", "login.microsoftonline.com", "login.live.com"],
        "medium" => &["accounts.google.com", "appleid.apple.com", "www.facebook.com", "x.com"],
        "b3-investidor" => &["acesso.gov.br", "sso.acesso.gov.br", "contas.acesso.gov.br", "challenges.cloudflare.com"],
        "google-finance" => &["accounts.google.com", "consent.google.com"],
        "flightradar24" => &["accounts.google.com", "appleid.apple.com", "www.facebook.com", "challenges.cloudflare.com"],
        _ => &[],
    }
}

/// Whether `host` is `domain` or a name under it (`a.slack.com` under `slack.com`; never `notslack.com`, never `slack.com.evil.example`),
/// compared without regard to case. the reference shell's `leaving::under` (`src-tauri/src/leaving.rs:28-35`), with two guards the reference shell leaves to its
/// caller: an empty host or domain is under nothing, and a host that still carries a port (`teams.live.com:443`) is not a host, so it
/// is under nothing (callers pass `Url::host_str`, which has none).
pub(crate) fn under_host(host: &str, domain: &str) -> bool {
    !host.is_empty() && !domain.is_empty() && crate::watchers::under(&host.to_ascii_lowercase(), &domain.to_ascii_lowercase())
}

/// How specifically `host` belongs to `app`: the length of the longest of the application's own domains that holds it (its start
/// host, `www.` aside as `tabs::same_site` has it, and [`own_hosts`]); `None` when none does. Sign-in hosts do not count.
pub(crate) fn holds(app: &App, host: &str) -> Option<usize> {
    let start = app.start.and_then(crate::watchers::start_host).map(|h| h.trim_start_matches("www."));
    start.into_iter().chain(own_hosts(app.id).iter().copied()).filter(|domain| under_host(host, domain)).map(str::len).max()
}

/// Whether `host` is one of `app`'s hosts or its sign-in hosts: where a link or a new window stays inside the application's tab
/// (the reference shell's `Hosts::is_known`, `leaving.rs:54-56`).
pub(crate) fn knows(app: &App, host: &str) -> bool {
    holds(app, host).is_some() || sign_in_hosts(app.id).iter().any(|domain| under_host(host, domain))
}

/// The site application whose own hosts hold `host`, the most specific one winning (`teams.live.com` is Teams', not OneDrive's
/// `live.com`); on a tie the earlier in the catalogue (`mail.google.com` is Gmail's before Google Chat's). Sign-in hosts do not count.
pub(crate) fn app_for_host(host: &str) -> Option<&'static App> {
    APPS.iter()
        .filter(|a| a.kind == Kind::Site)
        .fold(None, |best: Option<(usize, &'static App)>, app| match (holds(app, host), best) {
            (Some(len), Some((held, _))) if len <= held => best,
            (Some(len), _) => Some((len, app)),
            (None, _) => best,
        })
        .map(|(_, app)| app)
}

pub(crate) fn find(id: &str) -> Option<&'static App> {
    APPS.iter().find(|a| a.id == id)
}

/// The application a browser profile belongs to, by its family (`accounts::family_of`: an added account `<family>--<id>` is its
/// family's): the first application of the catalogue that uses the profile. Applications that share a profile (the four Google ones)
/// agree on their [`Browser`] (a test holds that), so the first one speaks for all.
pub(crate) fn app_of_profile(profile: &str) -> Option<&'static App> {
    let family = crate::accounts::family_of(profile);
    APPS.iter().find(|a| a.profile == family)
}

/// The most a user agent may be: the reference shell's `MAX_USER_AGENT_BYTES` (`src-tauri/src/host.rs:1679`).
const MAX_USER_AGENT_BYTES: usize = 512;

/// `engine` (the engine's own `navigator.userAgent`) with its trailing Edge token removed, so a site sees a plain Chrome of the same
/// Chromium version. Ported exactly from the reference shell's `manifests::as_chrome` (`src-tauri/src/manifests.rs:214-219`): the string is cut at
/// the FIRST ` Edg/` (a space, then `Edg/`), and everything from there on is dropped, whatever follows it; a string with no such token
/// (not a WebView2 agent, or an empty one) is returned unchanged. `Sec-CH-UA` client hints are NOT touched: the reference shell does not touch them
/// either (nothing in `host.rs` or `manifests.rs` sets them), so a site that reads the hints still sees the engine's "Microsoft Edge" brand.
pub(crate) fn chrome_user_agent(engine: &str) -> String {
    match engine.find(" Edg/") {
        Some(cut) => engine[..cut].to_owned(),
        None => engine.to_owned(),
    }
}

/// What the site's own desktop client adds to the user agent, appended after the engine's (the reference shell's manifest `user_agent_tokens`,
/// `services/README.md:27`, ROADMAP A15). Only LinkedIn has one among the applications brought: its Windows app appends
/// `@linkedin/windows-native-app/edge-webview2` (`services/manifests.json:390`; README `:69-72` says the site then stops offering
/// "Open the app"). the reference shell's field is in its manifest; here it is a match on the application's id, so no row of `APPS` carries it.
/// The `jobs` application, which opens LinkedIn's pages in a profile of its own, has none: the reference shell has no such row.
pub(crate) fn desktop_tokens(app_id: &str) -> Option<&'static str> {
    match app_id {
        "linkedin" => Some(" @linkedin/windows-native-app/edge-webview2"),
        _ => None,
    }
}

/// the reference shell's `checked_user_agent` (`src-tauri/src/host.rs:1689-1710`) as a yes or no: 1 to 512 bytes, only spaces and visible ASCII (a
/// line break would end the header), and starting like a browser's (`Mozilla/5.0 (`).
fn user_agent_is_sane(ua: &str) -> bool {
    !ua.is_empty()
        && ua.len() <= MAX_USER_AGENT_BYTES
        && ua.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
        && ua.starts_with("Mozilla/5.0 (")
}

/// The user agent `app`'s tabs send, composed as the reference shell's `manifests::user_agent` does (`src-tauri/src/manifests.rs:198-209`): the
/// engine's own, presented as the application's [`Browser`] and with its desktop tokens appended. `None` keeps the engine's own: when
/// the application asks for neither (an Edge application with no tokens), when the engine's string is not known yet, or when the
/// composed string fails the reference shell's check ([`user_agent_is_sane`]).
///
/// Deviation from the reference shell: its `hosting` refuses to make the tab when the check fails (`host.rs:1823`, `HostError::UserAgent`); here
/// the tab is made with the engine's own agent, because a page that opens with the wrong agent is better than a tab that does not open.
pub(crate) fn user_agent_for(app: &App, engine: Option<&str>) -> Option<String> {
    let engine = engine?;
    let tokens = desktop_tokens(app.id);
    let composed = match app.browser {
        Browser::Chrome => Some(format!("{}{}", chrome_user_agent(engine), tokens.unwrap_or(""))),
        Browser::Edge => tokens.map(|t| format!("{engine}{t}")),
    }?;
    user_agent_is_sane(&composed).then_some(composed)
}

/// How an application's unread count is read (docs/BACKLOG.md B-110, slice 5): the reference shell's manifest field `unread`
/// (`services/README.md:29`, `src-tauri/src/manifests.rs:108-116`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unread {
    /// Nothing is read: the application has no rule, its tab shows no count.
    None,
    /// The page title's leading `(3)` or `(99+)`, or Gmail's `Inbox (12)` (`unread::count_from_title`), read each time the engine
    /// reports a new title (`on_document_title_changed`), never by polling.
    Title,
    /// The page itself, through the injector's `unread` action, for a service whose title never carries a count (the reference shell's Slack and
    /// Outlook, `src-tauri/src/page_unread.rs`). NOT brought: Casement has no injector, so these two read as no count until a slice
    /// reads them (docs/BUGS.md); the rule is kept so the table says what the reference shell says.
    Page,
}

/// The applications whose unread rule the reference shell's manifests give as `title` (`services/manifests.json`, the `"unread"` of each entry, read
/// 2026-12-09: whatsapp :13, teams :41, discord :116, telegram :183, google-chat :213, gmail :244, zoom :272, x :305, instagram :335,
/// facebook :363, linkedin :391, pinterest :424, reddit :456, twitch :487, notion :514, medium :550, google-drive :581, onedrive :609,
/// google-calendar :643, outlook-calendar :670, b3-investidor :702, google-finance :730, tradingview :753, status-invest :781,
/// flightradar24 :807).
const UNREAD_BY_TITLE: &[&str] = &[
    "whatsapp",
    "teams",
    "discord",
    "telegram",
    "google-chat",
    "gmail",
    "zoom",
    "x",
    "instagram",
    "facebook",
    "linkedin",
    "pinterest",
    "reddit",
    "twitch",
    "notion",
    "medium",
    "google-drive",
    "onedrive",
    "google-calendar",
    "outlook-calendar",
    "b3-investidor",
    "google-finance",
    "tradingview",
    "status-invest",
    "flightradar24",
];

/// The applications whose count the reference shell reads in the page (`"unread": "page"`, `services/manifests.json:77` Slack, `:150` Outlook).
const UNREAD_BY_PAGE: &[&str] = &["slack", "outlook"];

/// `app_id`'s unread rule: the reference shell's for an application it hosts, [`Unread::None`] for every other. Deviation from "data on `App`": a
/// field would be one more entry in each of the ninety `App` literals, and the application's id already says which row it is, as
/// [`desktop_tokens`] does for the user-agent tokens; `each_application_has_its_reference_shell_unread_rule` holds the table.
pub(crate) fn unread_of(app_id: &str) -> Unread {
    if UNREAD_BY_TITLE.contains(&app_id) {
        Unread::Title
    } else if UNREAD_BY_PAGE.contains(&app_id) {
        Unread::Page
    } else {
        Unread::None
    }
}

impl App {
    /// How this application's unread count is read.
    pub(crate) fn unread(&self) -> Unread {
        unread_of(self.id)
    }
}

/// What Home needs to draw a tile.
#[derive(Serialize)]
pub(crate) struct AppInfo {
    id: &'static str,
    name: &'static str,
    kind: Kind,
    category: &'static str,
    context: &'static str,
}

#[tauri::command]
pub(crate) async fn app_list() -> Vec<AppInfo> {
    APPS.iter().map(|a| AppInfo { id: a.id, name: a.name, kind: a.kind, category: a.category, context: a.context }).collect()
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use Permission::{Autoplay, Camera, Downloads, Files, Microphone, Notifications};

    /// A real-shaped WebView2 agent (the one in the reference shell's `host.rs:3971`).
    const EDGE: &str =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 Edg/141.0.0.0";
    const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

    fn app(id: &str) -> &'static App {
        find(id).unwrap_or_else(|| panic!("{id} is not in the catalogue"))
    }

    #[test]
    fn the_edge_token_is_cut_and_the_rest_is_a_plain_chrome_of_the_same_version() {
        assert_eq!(chrome_user_agent(EDGE), CHROME);
        assert_eq!(chrome_user_agent(CHROME), CHROME, "no Edge token: unchanged");
        assert_eq!(chrome_user_agent(&chrome_user_agent(EDGE)), CHROME, "cutting twice is cutting once");
    }

    #[test]
    fn everything_after_the_first_edge_token_is_dropped_as_reference_shell_does() {
        assert_eq!(chrome_user_agent(&format!("{CHROME} Edg/141.0.0.0 Extra/1.0")), CHROME, "tokens after it go too");
        assert_eq!(chrome_user_agent(&format!("{CHROME} Edg/1 Edg/2")), CHROME, "the first one decides");
        assert_eq!(chrome_user_agent(" Edg/1"), "", "a string that is only the token");
        assert_eq!(chrome_user_agent("Mozilla/5.0 (X) Edg/"), "Mozilla/5.0 (X)", "a token with no version");
    }

    #[test]
    fn only_a_space_then_edg_slash_is_the_token() {
        for untouched in [
            "",
            "Mozilla/5.0 (X)",
            "Mozilla/5.0 (X) Edg",
            "Mozilla/5.0 (X)Edg/1",
            "Mozilla/5.0 (X) EdgA/1",
            "Mozilla/5.0 (X) Edge/18.1",
            "Mozilla/5.0 (X) edg/1",
        ] {
            assert_eq!(chrome_user_agent(untouched), untouched, "{untouched:?}");
        }
    }

    #[test]
    fn an_application_is_presented_as_its_browser_with_its_tokens() {
        assert_eq!(user_agent_for(app("gmail"), Some(EDGE)).as_deref(), Some(CHROME), "Gmail is dressed as Chrome");
        assert_eq!(user_agent_for(app("whatsapp"), Some(EDGE)), None, "WhatsApp keeps the engine's own agent");
        assert_eq!(
            user_agent_for(app("linkedin"), Some(EDGE)),
            Some(format!("{EDGE} @linkedin/windows-native-app/edge-webview2")),
            "an Edge application with tokens: the engine's agent, then the tokens"
        );
        assert_eq!(desktop_tokens("jobs"), None);
        assert_eq!(desktop_tokens("gmail"), None);
        assert_eq!(user_agent_for(app("x"), Some(CHROME)).as_deref(), Some(CHROME), "a Chrome application on an agent with no Edge token");
    }

    #[test]
    fn no_engine_agent_or_one_that_fails_the_check_keeps_the_engine_s_own() {
        assert_eq!(user_agent_for(app("gmail"), None), None, "the engine's agent is not known yet");
        assert_eq!(user_agent_for(app("gmail"), Some("")), None, "empty");
        assert_eq!(user_agent_for(app("gmail"), Some("curl/8.0")), None, "does not start like a browser's");
        assert_eq!(user_agent_for(app("gmail"), Some("Mozilla/5.0 (X)\r\nX-Evil: 1")), None, "a line break would end the header");
        assert_eq!(user_agent_for(app("gmail"), Some("Mozilla/5.0 (Ü)")), None, "not ASCII");
        let long = format!("Mozilla/5.0 ({})", "x".repeat(MAX_USER_AGENT_BYTES));
        assert_eq!(user_agent_for(app("gmail"), Some(&long)), None, "over 512 bytes");
        let cut = format!("Mozilla/5.0 ({}", "x".repeat(MAX_USER_AGENT_BYTES - "Mozilla/5.0 (".len()));
        let engine = format!("{cut} Edg/1");
        assert!(engine.len() > MAX_USER_AGENT_BYTES);
        assert_eq!(user_agent_for(app("gmail"), Some(&engine)), Some(cut), "the check is on the composed string, after the cut");
    }

    #[test]
    fn the_sanity_check_is_reference_shell_s_at_its_edges() {
        let ok = format!("Mozilla/5.0 ({}", "x".repeat(MAX_USER_AGENT_BYTES - "Mozilla/5.0 (".len()));
        assert_eq!(ok.len(), MAX_USER_AGENT_BYTES);
        assert!(user_agent_is_sane(&ok), "exactly 512 bytes");
        assert!(!user_agent_is_sane(&format!("{ok}x")), "513 bytes");
        assert!(!user_agent_is_sane(""));
        assert!(user_agent_is_sane("Mozilla/5.0 ("), "the shortest string that starts like a browser's");
        assert!(!user_agent_is_sane("Mozilla/5.0 "), "one character short of the start");
        assert!(!user_agent_is_sane("Mozilla/5.0 (X)\t"), "a tab is not a space or visible");
    }

    #[test]
    fn a_profile_and_every_account_of_it_find_their_family_s_application() {
        assert_eq!(app_of_profile("gmail").map(|a| a.id), Some("gmail"));
        assert_eq!(app_of_profile("gmail--work").map(|a| a.id), Some("gmail"));
        assert_eq!(app_of_profile("linkedin--second").map(|a| a.id), Some("linkedin"));
        assert_eq!(app_of_profile("jobs").map(|a| a.id), Some("jobs"));
        assert!(app_of_profile("nothing").is_none() && app_of_profile("").is_none());
        assert_eq!(app_of_profile("gmail--work").map(|a| a.browser), Some(Browser::Chrome), "an added account is dressed like its default");
    }

    #[test]
    fn applications_that_share_a_profile_agree_on_the_browser_and_the_permissions_they_hold_alone_are_checked_per_application() {
        for a in APPS {
            for b in APPS.iter().filter(|b| b.profile == a.profile) {
                assert_eq!(a.browser, b.browser, "{} and {} share the profile {}", a.id, b.id, a.profile);
            }
        }
    }

    /// the reference shell's `services/manifests.json` at 77fc50b, `permissions` and `browser` per service, for the applications of the catalogue
    /// that have a manifest there (read 2026-12-09: lines 22-29, 58-65, 99-106, 131-138, 166-173, 194-201, 224-231, 254-261, 287-294,
    /// 317-324, 345-352, 373-380, 405-412, 437-442, 469-474, 497-502, 529-536, 562-567, 593-597, 626-630, 654-658, 686-690, 714-717,
    /// 740, 764-768, 792-795, 819).
    #[test]
    fn each_application_has_what_its_reference_shell_manifest_lists() {
        let six = [Notifications, Microphone, Camera, Downloads, Files, Autoplay];
        let no_calls = [Notifications, Downloads, Files, Autoplay];
        let files_and_notices = [Notifications, Downloads, Files];
        let files = [Downloads, Files];
        let table: &[(&str, &[Permission], Browser)] = &[
            ("whatsapp", &six, Browser::Edge),
            ("teams", &six, Browser::Edge),
            ("slack", &six, Browser::Edge),
            ("discord", &six, Browser::Edge),
            ("outlook", &six, Browser::Edge),
            ("telegram", &six, Browser::Edge),
            ("google-chat", &six, Browser::Chrome),
            ("gmail", &six, Browser::Chrome),
            ("zoom", &six, Browser::Chrome),
            ("x", &six, Browser::Chrome),
            ("instagram", &six, Browser::Edge),
            ("facebook", &six, Browser::Edge),
            ("linkedin", &six, Browser::Edge),
            ("pinterest", &no_calls, Browser::Edge),
            ("reddit", &no_calls, Browser::Edge),
            ("twitch", &no_calls, Browser::Edge),
            ("notion", &six, Browser::Chrome),
            ("medium", &no_calls, Browser::Chrome),
            ("google-drive", &files_and_notices, Browser::Chrome),
            ("onedrive", &files_and_notices, Browser::Edge),
            ("google-calendar", &files_and_notices, Browser::Chrome),
            ("outlook-calendar", &files_and_notices, Browser::Edge),
            ("b3-investidor", &files, Browser::Edge),
            ("google-finance", &[], Browser::Chrome),
            ("tradingview", &files_and_notices, Browser::Chrome),
            ("status-invest", &files, Browser::Chrome),
            ("flightradar24", &[], Browser::Chrome),
        ];
        for (id, permissions, browser) in table {
            assert_eq!(app(id).permissions, *permissions, "{id}: permissions");
            assert_eq!(app(id).browser, *browser, "{id}: browser");
        }
    }

    #[test]
    fn an_application_reference_shell_does_not_host_grants_nothing_and_keeps_the_engine_s_agent() {
        let named: Vec<&str> = [
            "whatsapp",
            "teams",
            "slack",
            "discord",
            "outlook",
            "telegram",
            "google-chat",
            "gmail",
            "zoom",
            "x",
            "instagram",
            "facebook",
            "linkedin",
            "pinterest",
            "reddit",
            "twitch",
            "notion",
            "medium",
            "google-drive",
            "onedrive",
            "google-calendar",
            "outlook-calendar",
            "b3-investidor",
            "google-finance",
            "tradingview",
            "status-invest",
            "flightradar24",
        ]
        .to_vec();
        for a in APPS.iter().filter(|a| !named.contains(&a.id)) {
            assert!(a.permissions.is_empty(), "{} has permissions the reference shell's manifests do not give it", a.id);
            // Gemini lives in the Google session Gmail uses, so it is presented as Gmail is.
            let browser = if a.profile == "gmail" { Browser::Chrome } else { Browser::Edge };
            assert_eq!(a.browser, browser, "{}", a.id);
        }
    }

    #[test]
    fn a_permission_list_has_no_repeat_and_belongs_to_a_site_with_an_https_start() {
        for a in APPS.iter().filter(|a| !a.permissions.is_empty()) {
            assert!(a.kind == Kind::Site && a.start.is_some_and(|s| s.starts_with("https://")), "{}", a.id);
            for (i, p) in a.permissions.iter().enumerate() {
                assert!(!a.permissions[..i].contains(p), "{} lists {p:?} twice", a.id);
            }
        }
    }
}

#[cfg(test)]
mod banking_tests {
    use super::*;

    /// BACKLOG B-142: the assistants the operator named beside ChatGPT, each on its own host, Gemini in the Google session.
    #[test]
    fn the_assistants_are_chatgpt_claude_kimi_gemini_and_qwen_and_gemini_shares_gmail_s_session() {
        let ai: Vec<(&str, &str)> = APPS.iter().filter(|a| a.category == "ai").map(|a| (a.id, a.profile)).collect();
        assert_eq!(ai, [("chatgpt", "chatgpt"), ("claude", "claude"), ("kimi", "kimi"), ("gemini", "gmail"), ("qwen", "qwen")]);
    }

    #[test]
    fn every_application_has_its_own_id_and_name_and_an_https_start() {
        for (i, a) in APPS.iter().enumerate() {
            assert!(APPS[..i].iter().all(|b| b.id != a.id && b.name != a.name), "{} is listed twice", a.id);
            assert!(a.start.is_none_or(|s| s.starts_with("https://")), "{} does not start on https", a.id);
            assert!(a.context.len() >= 10 && a.context.ends_with('.'), "{} has no context sentence", a.id);
        }
    }

    #[test]
    fn a_bank_s_company_account_has_a_profile_of_its_own_and_its_open_finance_page_shares_the_personal_one() {
        let banks: Vec<&App> = APPS.iter().filter(|a| a.category == "banking").collect();
        assert!(banks.len() >= 16);
        for a in &banks {
            if let Some(base) = a.id.strip_suffix("-pj") {
                assert_eq!(a.profile, a.id);
                assert!(find(base).is_some_and(|p| p.profile != a.profile), "{} has no personal account beside it", a.id);
            } else if let Some(base) = a.id.strip_suffix("-open") {
                assert_eq!(find(base).map(|p| p.profile), Some(a.profile), "{} does not share its bank's profile", a.id);
            } else {
                assert_eq!(a.profile, a.id);
            }
        }
    }

    /// The applications brought from the reference shell (docs/BACKLOG.md B-110, slice 1).
    const FROM_REFERENCE_SHELL: &[&str] = &[
        "whatsapp",
        "teams",
        "slack",
        "discord",
        "outlook",
        "telegram",
        "zoom",
        "pinterest",
        "reddit",
        "twitch",
        "notion",
        "google-drive",
        "onedrive",
        "outlook-calendar",
        "b3-investidor",
        "google-finance",
        "tradingview",
        "status-invest",
        "flightradar24",
    ];

    fn host_of(app: &App) -> Option<String> {
        let start = app.start?;
        let rest = start.strip_prefix("https://")?;
        Some(rest.split(['/', '?', '#']).next()?.to_owned())
    }

    #[test]
    fn every_application_brought_from_reference_shell_is_found_and_starts_on_an_https_address_with_a_host() {
        for id in FROM_REFERENCE_SHELL {
            let a = find(id).unwrap_or_else(|| panic!("{id} is not in the catalogue"));
            assert!(a.kind == Kind::Site, "{id}");
            let url = url::Url::parse(a.start.unwrap_or_else(|| panic!("{id} has no start"))).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(url.scheme(), "https", "{id}");
            assert!(url.host_str().is_some(), "{id}");
            assert!(a.domain.is_none() && a.packs.is_empty(), "{id}: slice 1 brings no domain or pack");
        }
    }

    #[test]
    fn an_application_brought_from_reference_shell_shares_a_start_host_only_with_a_profile_that_is_the_same_or_a_listed_pair() {
        // the reference shell keeps these pairs apart on purpose: Outlook and its calendar are two services with a slot each, and Google Finance
        // has a slot of its own beside Google Search's (here `google`).
        const PAIRS: &[(&str, &str)] = &[("outlook", "outlook-calendar"), ("google-finance", "google")];
        for id in FROM_REFERENCE_SHELL {
            let a = find(id).unwrap();
            for b in APPS.iter().filter(|b| b.id != a.id && b.profile != a.profile) {
                if host_of(a).is_some() && host_of(a) == host_of(b) {
                    assert!(
                        PAIRS.iter().any(|(x, y)| (a.id == *x && b.id == *y) || (a.id == *y && b.id == *x)),
                        "{} and {} share a host",
                        a.id,
                        b.id
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod unread_tests {
    use super::*;

    /// the reference shell's `services/manifests.json` at 77fc50b, the `unread` of every service (read 2026-12-09, lines in [`UNREAD_BY_TITLE`]):
    /// twenty-seven services, twenty-five `title` and two `page`.
    const REFERENCE_SHELL: &[(&str, Unread)] = &[
        ("whatsapp", Unread::Title),
        ("teams", Unread::Title),
        ("slack", Unread::Page),
        ("discord", Unread::Title),
        ("outlook", Unread::Page),
        ("telegram", Unread::Title),
        ("google-chat", Unread::Title),
        ("gmail", Unread::Title),
        ("zoom", Unread::Title),
        ("x", Unread::Title),
        ("instagram", Unread::Title),
        ("facebook", Unread::Title),
        ("linkedin", Unread::Title),
        ("pinterest", Unread::Title),
        ("reddit", Unread::Title),
        ("twitch", Unread::Title),
        ("notion", Unread::Title),
        ("medium", Unread::Title),
        ("google-drive", Unread::Title),
        ("onedrive", Unread::Title),
        ("google-calendar", Unread::Title),
        ("outlook-calendar", Unread::Title),
        ("b3-investidor", Unread::Title),
        ("google-finance", Unread::Title),
        ("tradingview", Unread::Title),
        ("status-invest", Unread::Title),
        ("flightradar24", Unread::Title),
    ];

    #[test]
    fn each_application_has_its_reference_shell_unread_rule() {
        assert_eq!(REFERENCE_SHELL.len(), UNREAD_BY_TITLE.len() + UNREAD_BY_PAGE.len(), "the tables hold the same services");
        for (id, rule) in REFERENCE_SHELL {
            let app = find(id).unwrap_or_else(|| panic!("{id} is not in the catalogue"));
            assert_eq!(app.unread(), *rule, "{id}");
        }
    }

    #[test]
    fn an_application_reference_shell_does_not_host_has_no_rule() {
        for app in APPS.iter().filter(|a| !REFERENCE_SHELL.iter().any(|(id, _)| *id == a.id)) {
            assert_eq!(app.unread(), Unread::None, "{}", app.id);
        }
        assert_eq!(unread_of("no-such-app"), Unread::None);
        assert_eq!(unread_of(""), Unread::None);
        assert_eq!(find("browser").map(App::unread), Some(Unread::None), "the Browser has no count");
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;

    fn app(id: &str) -> &'static App {
        find(id).unwrap_or_else(|| panic!("{id} is not in the catalogue"))
    }

    #[test]
    fn an_application_with_hosts_names_a_site_that_starts_on_one_of_them() {
        for app in APPS.iter().filter(|a| !own_hosts(a.id).is_empty()) {
            assert!(app.kind == Kind::Site, "{} is not a site", app.id);
            let start = app.start.and_then(crate::watchers::start_host).unwrap_or_else(|| panic!("{} has no start host", app.id));
            assert!(
                own_hosts(app.id).iter().any(|d| under_host(start, d)),
                "{}: its start host {start} is under none of its own hosts",
                app.id
            );
        }
    }

    #[test]
    fn a_host_is_under_its_domain_and_never_under_a_lookalike() {
        assert!(under_host("teams.live.com", "teams.live.com"), "the host itself");
        assert!(under_host("a.b.teams.live.com", "teams.live.com"), "a subdomain");
        assert!(under_host("TEAMS.Live.COM", "teams.live.com"), "upper case");
        assert!(!under_host("evilteams.live.com", "teams.live.com"), "a look-alike prefix");
        assert!(!under_host("teams.live.com.evil.example", "teams.live.com"), "a look-alike suffix");
        assert!(!under_host("", "teams.live.com"), "an empty host");
        assert!(!under_host("teams.live.com", ""), "an empty domain");
        assert!(!under_host("", ""), "both empty");
        assert!(!under_host("teams.live.com:443", "teams.live.com"), "a host with a port is not a host");
    }

    #[test]
    fn teams_personal_messenger_and_slack_are_own_and_the_sign_in_hosts_are_known_but_not_own() {
        assert!(holds(app("teams"), "teams.live.com").is_some());
        assert!(holds(app("facebook"), "www.messenger.com").is_some());
        assert!(holds(app("slack"), "acme.slack.com").is_some());
        assert!(holds(app("slack"), "evilslack.com").is_none());
        let login = "login.microsoftonline.com";
        assert!(holds(app("teams"), login).is_none(), "a sign-in host is not own (no permission is granted to it)");
        assert!(knows(app("teams"), login) && knows(app("outlook"), login) && knows(app("onedrive"), "login.live.com"));
        assert!(!knows(app("whatsapp"), login), "WhatsApp lists no sign-in host");
        assert!(!knows(app("teams"), "evil.example") && !knows(app("teams"), ""));
        // An application the reference shell does not host keeps its start host alone.
        assert!(holds(app("indeed"), "br.indeed.com").is_some());
        assert!(holds(app("indeed"), "evil.example").is_none());
    }

    #[test]
    fn the_most_specific_application_holds_a_host() {
        let of = |host: &str| app_for_host(host).map(|a| a.id);
        assert_eq!(of("teams.live.com"), Some("teams"), "not OneDrive's live.com");
        assert_eq!(of("onedrive.live.com"), Some("onedrive"));
        assert_eq!(of("example.live.com"), Some("onedrive"), "a host under live.com and nothing more specific");
        assert_eq!(of("outlook.live.com"), Some("outlook"), "the earlier of two applications that list it");
        assert_eq!(of("mail.google.com"), Some("gmail"));
        assert_eq!(of("chat.google.com"), Some("google-chat"));
        assert_eq!(of("web.whatsapp.com"), Some("whatsapp"));
        assert_eq!(of("login.microsoftonline.com"), None, "sign-in hosts hold nothing");
        assert_eq!(of("evil.example"), None);
        assert_eq!(of("evilteams.live.com"), Some("onedrive"), "under live.com, as the reference shell's own list says, and not Teams'");
        assert_eq!(of(""), None);
        assert_eq!(of("browser"), None, "the Browser holds no host");
    }

    #[test]
    fn onedrive_starts_where_reference_shell_starts_it() {
        assert_eq!(app("onedrive").start, Some("https://onedrive.live.com/"), "the reference shell (plugins/onedrive/manifest.json) `url`");
    }
}
