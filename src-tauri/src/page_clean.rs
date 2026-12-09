//! A page with no advertisements (operator, 2026-12-03: "quiero que saques los anuncios en las páginas. No los necesito. Una visión
//! limpia y clara de la página cuando la abras como aplicación, cualquiera"): every page webview refuses the requests that go to an
//! advertising host, so the scripts that fill a page with advertisements never arrive. Done in the engine, through its developer
//! protocol (`Network.setBlockedURLs`), once when the webview is made; it holds for every address the tab goes to afterwards.
//!
//! Seen before it existed, 2026-12-03, `/tab look` on www.vagas.com.br/vagas-de-desenvolvedor: frames from `cm.g.doubleclick.net`
//! and `www.google.com`, four scripts from `tags.refinery89.com`, and three advertisements drawn over the listing
//! (`D:\casement\agent\look-01M8XXYAVF6PS7KJVGR30EZ1AT-b.png`).
//!
//! Only hosts whose business is serving advertisements are named: a site's own scripts, its sign-in, its consent manager and its
//! analytics are let through (refusing analytics breaks pages that wait for it). A page part left out for a diagnostic run:
//! `task run:without WITHOUT=ads`.

use tauri::Webview;

/// The advertising hosts refused, each with its subdomains. The first three were seen on Vagas.com; the others are the exchanges and
/// networks those three load their advertisements from.
pub(crate) const AD_HOSTS: [&str; 24] = [
    "doubleclick.net",
    "refinery89.com",
    "googlesyndication.com",
    "googleadservices.com",
    "googletagservices.com",
    "adservice.google.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "rubiconproject.com",
    "pubmatic.com",
    "openx.net",
    "criteo.com",
    "criteo.net",
    "casalemedia.com",
    "adsrvr.org",
    "smartadserver.com",
    "adform.net",
    "3lift.com",
    "sharethrough.com",
    "bidswitch.net",
    "teads.tv",
    "taboola.com",
    "outbrain.com",
    "media.net",
];

/// The parameters of `Network.setBlockedURLs`: for each host, the host itself and its subdomains, any scheme and any path.
pub(crate) fn blocked() -> String {
    let urls: Vec<String> = AD_HOSTS.iter().flat_map(|h| [format!("*://{h}/*"), format!("*://*.{h}/*")]).collect();
    serde_json::json!({ "urls": urls }).to_string()
}

/// Whether this run leaves the refusal out (`CASEMENT_PAGE_WITHOUT` names `ads`).
fn left_out() -> bool {
    std::env::var("CASEMENT_PAGE_WITHOUT").is_ok_and(|v| v.split(',').any(|n| n.trim() == "ads"))
}

/// Tells the page's engine to refuse the advertising hosts. Windows only; on another system nothing is refused.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn apply(page: &Webview) {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    if left_out() {
        return;
    }
    let label = page.label().to_owned();
    let _ = page.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else { return };
        for (method, params) in [("Network.enable", "{}".to_owned()), ("Network.setBlockedURLs", blocked())] {
            let label = label.clone();
            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _json| {
                if let Err(e) = result {
                    eprintln!("clean: {label}: {method} was refused: {e}");
                }
                Ok(())
            }));
            // SAFETY: as above; the handler is the engine's to keep until it calls it once.
            if let Err(e) = unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params), &handler) } {
                eprintln!("clean: {method} could not be asked: {e}");
            }
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn apply(_page: &Webview) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_host_is_refused_with_its_subdomains_and_no_host_is_named_twice_or_under_another() {
        let v: serde_json::Value = serde_json::from_str(&blocked()).unwrap();
        let urls: Vec<&str> = v["urls"].as_array().unwrap().iter().filter_map(|u| u.as_str()).collect();
        assert_eq!(urls.len(), AD_HOSTS.len() * 2);
        assert!(urls.contains(&"*://doubleclick.net/*") && urls.contains(&"*://*.doubleclick.net/*"));
        for (i, host) in AD_HOSTS.iter().enumerate() {
            assert!(host.contains('.') && !host.contains('/') && !host.contains('*') && *host == host.to_ascii_lowercase(), "{host}");
            for other in &AD_HOSTS[i + 1..] {
                assert!(
                    host != other && !host.ends_with(&format!(".{other}")) && !other.ends_with(&format!(".{host}")),
                    "{host} and {other}"
                );
            }
        }
    }

    #[test]
    fn no_site_s_own_host_a_sign_in_or_a_consent_manager_is_refused() {
        for kept in [
            "google.com",
            "gstatic.com",
            "googleapis.com",
            "googletagmanager.com",
            "linkedin.com",
            "gupy.io",
            "vagas.com.br",
            "privally.io",
            "onetrust.com",
            "cookielaw.org",
            "facebook.com",
            "microsoft.com",
        ] {
            assert!(!AD_HOSTS.iter().any(|h| *h == kept || kept.ends_with(&format!(".{h}"))), "{kept}");
        }
    }
}
