//! The map of an application's site, kept in its folder (`apps\<id>\sitemap\`). The crawl and the domain rules are the earlier browser's.

pub(crate) mod crawl;
pub(crate) mod domain;
pub(crate) mod history;
pub(crate) mod lumi;
pub(crate) mod run;
