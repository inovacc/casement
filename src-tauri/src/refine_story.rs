//! `/refine story <KEY>` (operator, 2026-12-11): one Jira story seen from every source Casement holds, handed to a refine run.
//!
//! The story and its sub-tasks are read from the signed-in Jira tab through the site's own issue API (as `/jira record`
//! does); what `/kb about` finds for the story's summary (meetings, minutes, videos, mail, calendar, synced Jira) is added;
//! the sources Casement cannot consult yet are named. The whole goes to ChatGPT's project as one `/refine` seed asking
//! for the story refined in the Confluence standard the meetings describe, its sub-tasks with acceptance criteria and
//! estimates, and the open questions; `/refine deliver` brings the file back. The gathering runs on its own thread and
//! reports in Lumi's panel: Lumi starts it and follows it, it does not do the work in its turn.

use crate::jira_record::{is_key, issue_text, related_keys, FIELDS};
use serde_json::Value;
use tauri::AppHandle;

/// The most sub-tasks and linked issues read for one story.
const RELATED_MAX: usize = 12;
/// The most characters of each related issue's text in the seed.
const RELATED_CHARS: usize = 2_500;
/// The most characters of the story's own text (its description and comments have no limit in Jira).
const STORY_CHARS: usize = 20_000;
/// The characters kept for the knowledge part; the seed as a whole stays under `/refine`'s limit.
const SEED_BUDGET: usize = 58_000;

/// Sources the refinement should read but Casement cannot consult yet, each with the reason (2026-12-11).
pub(crate) const NOT_CONSULTED: &[&str] = &[
    "Rovo: Lumi does not ask Rovo yet (the extension is installed in the Jira profile; no command reaches it).",
    "Confluence: the Atlassian site open in Casement has no Confluence.",
    "Google Chat: Casement holds no Google consent with the Chat scopes.",
];

/// `story <KEY>` or `historia <KEY>`: the key, upper-cased. None when the words are not a story request.
pub(crate) fn parse(words: &str) -> Option<Result<String, String>> {
    let mut it = words.split_whitespace();
    let first = it.next()?;
    if !(first.eq_ignore_ascii_case("story") || first.eq_ignore_ascii_case("historia")) {
        return None;
    }
    let key = it.next().map(str::to_ascii_uppercase);
    Some(match (key, it.next()) {
        (Some(key), None) if is_key(&key) => Ok(key),
        _ => Err("Use /refine story <KEY>, as /refine story ABC-123; nothing was sent.".into()),
    })
}

/// The words `/kb about` is asked with: the summary without `#tag` or `@source` words, which would filter the search.
pub(crate) fn about_words(summary: &str) -> String {
    summary.split_whitespace().filter(|w| !w.starts_with('#') && !w.starts_with('@')).collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept}\n[… cut at {max} characters]")
}

/// The seed: the request, the story, its related issues, what the knowledge base found, and the sources not consulted.
pub(crate) fn seed(key: &str, story: &str, related: &[String], knowledge: &str) -> String {
    let mut out = format!(
        "Refine the Jira story {key} with the whole context below.\n\
         Deliver one document with:\n\
         1. The story rewritten in the Confluence standard the meetings below describe (when they describe none, say so and use: context, objective, scope, out of scope, business rules, acceptance criteria, dependencies, risks).\n\
         2. The sub-tasks or sub-demands it needs: for each, what it delivers, its acceptance criteria and an estimate in hours with the reason; mark which existing sub-tasks are enough, which must be rewritten and which are missing.\n\
         3. Open questions and who in the context could answer them.\n\
         4. The sources each statement comes from, and what the sources not consulted could change.\n\
         Use only this context; anything not in it is marked as an assumption.\n\n\
         ## Story {key}\n{story}\n",
        story = cut(story, STORY_CHARS)
    );
    if !related.is_empty() {
        out.push_str("\n## Sub-tasks and linked issues\n");
        for text in related {
            out.push_str(&cut(text, RELATED_CHARS));
            out.push_str("\n\n");
        }
    }
    out.push_str("\n## Sources not consulted\n");
    for line in NOT_CONSULTED {
        out.push_str("- ");
        out.push_str(line);
        out.push('\n');
    }
    let room = SEED_BUDGET.saturating_sub(out.chars().count()).saturating_sub(200);
    out.push_str("\n## What Casement's knowledge base holds about it (meetings, minutes, videos, mail, calendar, Jira)\n");
    out.push_str(&cut(knowledge, room));
    // The parts are capped one by one; this keeps the whole under the budget whatever their sum (Codex review, PR 30).
    cut(&out, SEED_BUDGET - 64)
}

fn fetch(page: &tauri::Webview, key: &str) -> Result<Value, String> {
    let line = format!("fetch(\"/rest/api/2/issue/{key}?fields={FIELDS}\").then(r => r.ok ? r.json() : {{ refused: r.status }})");
    let answer = crate::tabs::run_in(page, &line)?;
    if answer["value"]["key"].is_string() {
        Ok(answer["value"].clone())
    } else {
        Err(format!("Jira did not give {key}: {}", answer["value"]))
    }
}

/// The Jira site (`https://<name>.atlassian.net`) a link belongs to; None for any other host.
pub(crate) fn site_of(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    (url.scheme() == "https" && url.host_str()?.ends_with(".atlassian.net")).then(|| url.origin().ascii_serialization())
}

fn on_site(page: &tauri::Webview) -> bool {
    page.url().ok().is_some_and(|u| site_of(u.as_str()).is_some())
}

/// The Jira tab, on its site. Jira opens on `home.atlassian.com` (seen 2026-12-11), where the issue API does not answer: the tab
/// is sent to the story on the site of the newest synced Jira item, and waited for.
fn jira_page(app: &AppHandle, key: &str) -> Result<tauri::Webview, String> {
    let page = crate::tabs::page_of(app, &["jira"]).ok_or_else(|| crate::knowledge::JIRA_NOT_OPEN.to_owned())?;
    if on_site(&page) {
        return Ok(page);
    }
    let site = crate::knowledge::newest_jira_link(app).as_deref().and_then(site_of).ok_or_else(|| {
        "The Jira tab is not on an Atlassian site and no synced Jira item names one: open the site in the Jira tab, or run /kb sync jira there once."
            .to_owned()
    })?;
    let to = url::Url::parse(&format!("{site}/browse/{key}")).map_err(|e| e.to_string())?;
    page.navigate(to).map_err(|e| e.to_string())?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let ready = crate::tabs::run_in(&page, "document.readyState").ok().and_then(|a| a["value"].as_str().map(str::to_owned));
        if on_site(&page) && ready.as_deref() == Some("complete") {
            return Ok(page);
        }
    }
    Err(format!("The Jira tab did not load {site}/browse/{key} in 30 s."))
}

/// Reads the story, its related issues and the knowledge, and composes the seed.
fn gather(app: &AppHandle, key: &str) -> Result<String, String> {
    let page = jira_page(app, key)?;
    let issue = fetch(&page, key)?;
    let related: Vec<String> = related_keys(&issue)
        .iter()
        .take(RELATED_MAX)
        .map(|k| fetch(&page, k).map(|i| issue_text(&i)).unwrap_or_else(|e| format!("Key: {k}\n({e})")))
        .collect();
    let words = about_words(issue["fields"]["summary"].as_str().unwrap_or(key));
    let knowledge = match crate::knowledge::about_for(app, &words) {
        Ok(text) => text,
        Err(e) => format!("(the knowledge base could not be searched: {e})"),
    };
    Ok(seed(key, &issue_text(&issue), &related, &knowledge))
}

/// `/refine story <KEY>`: answers at once; the gathering and the run go on in their own thread and report in Lumi's panel.
pub(crate) fn start(app: &AppHandle, project: &str, key: &str) -> String {
    let (app, project, key_owned) = (app.clone(), project.to_owned(), key.to_owned());
    std::thread::spawn(move || {
        let text = match gather(&app, &key_owned) {
            Ok(seed) => crate::refine::start_run(&app, &project, crate::refine::Seed::Text(seed), Vec::new(), None)
                .map(|sentence| format!("{key_owned}: the story, its related issues and the knowledge were gathered. {sentence}"))
                .unwrap_or_else(|e| format!("{key_owned}: {e}")),
            Err(e) => format!("{key_owned}: nothing was sent. {e}"),
        };
        crate::refine::say(&app, &text);
    });
    format!("Gathering {key} from Jira and the knowledge base; the refine run starts when it is ready.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_story_and_historia_with_one_key() {
        assert_eq!(parse("story ABC-12"), Some(Ok("ABC-12".into())));
        assert_eq!(parse("historia abc-12"), Some(Ok("ABC-12".into())));
        assert!(matches!(parse("story"), Some(Err(_))));
        assert!(matches!(parse("story ABC"), Some(Err(_))));
        assert!(matches!(parse("story ABC-12 more"), Some(Err(_))));
        assert_eq!(parse("an idea about a story"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn site_of_takes_only_an_atlassian_net_https_link() {
        assert_eq!(site_of("https://acme.atlassian.net/browse/INV-1").as_deref(), Some("https://acme.atlassian.net"));
        assert_eq!(site_of("https://home.atlassian.com/o/x/"), None);
        assert_eq!(site_of("http://acme.atlassian.net/browse/INV-1"), None);
        assert_eq!(site_of("https://atlassian.net.evil.example/browse/INV-1"), None);
        assert_eq!(site_of(""), None);
    }

    #[test]
    fn about_words_drop_filter_words() {
        assert_eq!(about_words("Pix #urgent export @jira report"), "Pix export report");
        assert_eq!(about_words("#a @b"), "");
    }

    #[test]
    fn seed_names_every_part_and_stays_under_the_refine_limit() {
        let big = "x".repeat(200_000);
        let s = seed("ABC-1", "Key: ABC-1", &["Key: ABC-2".into()], &big);
        assert!(s.contains("## Story ABC-1") && s.contains("Key: ABC-2") && s.contains("Rovo") && s.contains("Confluence"));
        assert!(s.chars().count() <= SEED_BUDGET, "{}", s.chars().count());
        assert!(s.contains("[… cut at"));
        let small = seed("ABC-1", "Key: ABC-1", &[], "nothing");
        assert!(!small.contains("## Sub-tasks") && small.ends_with("nothing"));
    }

    #[test]
    fn a_huge_story_and_related_issues_stay_under_the_refine_limit() {
        let huge = "y".repeat(300_000);
        let related: Vec<String> = (0..RELATED_MAX).map(|_| huge.clone()).collect();
        let s = seed("ABC-1", &huge, &related, &huge);
        assert!(s.chars().count() <= SEED_BUDGET, "{}", s.chars().count());
        assert!(s.contains("## Story ABC-1"));
    }
}
