//! Brought from the earlier browser (`crates/browser/src/cofre.rs`, the domain rules only). The Cofre's rules about sites: which site a page belongs to, which entry is the site's, and when a fill may be offered.
//!
//! A site is its **registrable domain** (`example.com`, `example.co.uk`, `person.github.io`), and the Cofre keeps the site's login under
//! `site:<registrable domain>`. The comparison is exact: a page is offered the entry only when its own registrable domain is the entry's,
//! so a lookalike (`example.com.evil.net`, `examp1e.com`, `notexample.com`) never is. Nothing here holds a value.

use std::net::IpAddr;

/// The longest id the Cofre accepts for a resource (`[a-z0-9_:.-]{1,48}`), less the `site:` prefix.
#[allow(dead_code, reason = "not used by the application: BUGS.md B-sitemap-unwired")]
const MAX_DOMAIN: usize = 43;

/// The prefix of a site's entry in the Cofre.
#[allow(dead_code, reason = "not used by the application: BUGS.md B-sitemap-unwired")]
pub const SITE_PREFIX: &str = "site:";

/// Public suffixes of more than one label, and the hosting domains where every subdomain is another person's site. A partial list of the
/// commonest: a host under none of them is read as `last two labels`. (The full Public Suffix List is in BACKLOG.)
const SUFFIXES: &[&str] = &[
    "co.uk",
    "org.uk",
    "ac.uk",
    "gov.uk",
    "ltd.uk",
    "plc.uk",
    "me.uk",
    "net.uk",
    "com.br",
    "net.br",
    "org.br",
    "gov.br",
    "edu.br",
    "mil.br",
    "ac.gov.br",
    "al.gov.br",
    "am.gov.br",
    "ap.gov.br",
    "ba.gov.br",
    "ce.gov.br",
    "df.gov.br",
    "es.gov.br",
    "go.gov.br",
    "ma.gov.br",
    "mg.gov.br",
    "ms.gov.br",
    "mt.gov.br",
    "pa.gov.br",
    "pb.gov.br",
    "pe.gov.br",
    "pi.gov.br",
    "pr.gov.br",
    "rj.gov.br",
    "rn.gov.br",
    "ro.gov.br",
    "rr.gov.br",
    "rs.gov.br",
    "sc.gov.br",
    "se.gov.br",
    "sp.gov.br",
    "to.gov.br",
    "com.au",
    "net.au",
    "org.au",
    "edu.au",
    "gov.au",
    "co.jp",
    "ne.jp",
    "or.jp",
    "ac.jp",
    "go.jp",
    "co.nz",
    "org.nz",
    "net.nz",
    "co.in",
    "net.in",
    "org.in",
    "co.za",
    "org.za",
    "com.mx",
    "org.mx",
    "gob.mx",
    "com.ar",
    "org.ar",
    "gob.ar",
    "com.co",
    "com.cn",
    "net.cn",
    "org.cn",
    "com.tr",
    "org.tr",
    "com.sg",
    "com.hk",
    "co.kr",
    "or.kr",
    "co.id",
    "com.pt",
    "com.es",
    "com.pe",
    "com.ve",
    "com.uy",
    "com.ec",
    "com.ua",
    "com.pl",
    "com.ru",
    "co.il",
    "co.th",
    "com.my",
    "com.ph",
    "com.vn",
    "com.tw",
    "com.eg",
    "com.sa",
    "com.ng",
    "github.io",
    "gitlab.io",
    "blogspot.com",
    "herokuapp.com",
    "vercel.app",
    "netlify.app",
    "pages.dev",
    "workers.dev",
    "web.app",
    "firebaseapp.com",
    "azurewebsites.net",
    "cloudfront.net",
    "appspot.com",
    "onrender.com",
    "fly.dev",
    "myshopify.com",
    "webflow.io",
    "repl.co",
    "glitch.me",
    "surge.sh",
    "s3.amazonaws.com",
    "wordpress.com",
    "tumblr.com",
    "weebly.com",
    "wixsite.com",
    "squarespace.com",
    "notion.site",
    "framer.app",
    "streamlit.app",
    "ngrok.io",
    "ngrok-free.app",
    "trycloudflare.com",
];

/// The registrable domain of `host`: the public suffix and one label more. `None` for an address, a single label (`localhost`), a host with an
/// empty label, a public suffix by itself, or anything that is not a plain hostname.
#[must_use]
pub fn registrable_domain(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.parse::<IpAddr>().is_ok() || host.starts_with('[') {
        return None;
    }
    if !host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.') {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty() || l.starts_with('-') || l.ends_with('-')) {
        return None;
    }
    // the longest listed suffix the host ends with (at most three labels long), else the last label alone
    let suffix_len =
        (2..=labels.len().min(3)).rev().find(|&k| SUFFIXES.contains(&labels[labels.len() - k..].join(".").as_str())).unwrap_or(1);
    if labels.len() <= suffix_len {
        return None;
    }
    Some(labels[labels.len() - suffix_len - 1..].join("."))
}

/// The registrable domain of an https address; `None` for any other scheme or an address with no site.
#[must_use]
pub fn site_of(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    registrable_domain(url.host_str()?)
}
