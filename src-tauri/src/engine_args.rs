//! The arguments every web page of Casement starts its engine with.
//!
//! The engine lowers the pages of a window that is covered or minimized: their processes go to Windows' idle priority and their timers
//! are held back. With a build running on the same computer they then get almost no processor. Measured 2026-12-23 with the
//! processor at 100 %: `/tab url` was answered in 39.8 s at idle priority and in 1.2 s at normal priority, and a page that gave no answer
//! in 35 s gave it in 1.1 s (BUGS `B-hidden-window-starves-casement`). Casement works for agents while nobody looks at it, so its pages
//! are not lowered (operator, 2026-12-09, BUGS `B-minimized-window-makes-pages-hidden`).

/// Given to every builder of a webview but the sign-in popup's, which takes the engine of the page that opened it as it is
/// (`tabs.rs`, `sign_in_window`; `wry-0.57.3/src/webview2/mod.rs:140` reads no arguments then).
///
/// Two webviews that share a profile folder must have the same arguments, or the second is not made. The first three features and the
/// autoplay policy are what the library passes when it is given no arguments (the same file, line 334), and giving any replaces them.
/// The features are one list: of two `--disable-features` the engine would read only one.
pub(crate) const ENGINE_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion \
     --autoplay-policy=no-user-gesture-required \
     --disable-renderer-backgrounding --disable-background-timer-throttling --disable-backgrounding-occluded-windows";

#[cfg(test)]
mod tests {
    use super::ENGINE_ARGS;

    /// Every webview is made with these arguments: one made without them could not share a profile with the others.
    #[test]
    fn every_builder_of_a_webview_is_given_the_arguments() {
        let sources = [
            ("lib.rs", include_str!("lib.rs"), 2),
            ("tabs.rs", include_str!("tabs.rs"), 1),
            ("vault/mod.rs", include_str!("vault/mod.rs"), 1),
        ];
        for (name, text, expected) in sources {
            assert_eq!(text.matches(".additional_browser_args(crate::engine_args::ENGINE_ARGS)").count(), expected, "{name}");
        }
        let args: Vec<&str> = ENGINE_ARGS.split_whitespace().collect();
        assert_eq!(args.len(), 5, "{args:?}");
        assert!(args.iter().all(|a| a.starts_with("--")), "{args:?}");
        assert_eq!(args.iter().filter(|a| a.starts_with("--disable-features=")).count(), 1, "{args:?}");
    }
}
