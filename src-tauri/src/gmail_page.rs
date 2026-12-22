//! `/mail page [p<N>] <Gmail query>`: a Gmail search read from the signed-in Gmail application's own page, with no API client
//! (B-app-search-results-are-not-read-back, B-lumi-opens-gmail-outside-the-signed-in-app; Planchet session, 2026-12-11).
//!
//! Proven in the live page on 2026-12-11 through `/tab run @gmail` (Gmail in English, account u/0): the results are the visible
//! `tr.zA` rows of `div[role=main]`, 100 to a page here (the size is the account's setting); each has the sender in `span[email]` (attributes `name` and `email`), the
//! subject in `span.bog`, the date in the `title` of `td.xW span[title]`, the thread in `data-legacy-thread-id`, and the class
//! `zE` when unread. The counter ("1–100 of many") is the visible `span.Dj`. Text is read with `textContent`: a Gmail tab that is not
//! on screen reports `visibilityState` hidden and gave an empty `innerText` for all 100 subjects (live, 2026-12-11). Page N is the route `#search/<query>/pN`; a search
//! with no result shows no row and no counter. Page 99 of a query with fewer results still showed rows: Gmail clamps nothing
//! there, so the counter is what tells the page's place.

use tauri::AppHandle;

/// Usage of the verb, shown on a wrong line.
pub(crate) const USAGE: &str =
    "Use /mail page [p<N>] <Gmail query>, for example /mail page in:anywhere newer_than:1d or /mail page p2 from:ana.";

/// How long the page may take to show the results of the address it was given.
const WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// How long the inbox may take to show before the search is opened from it.
const INBOX_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long one press of "Next results" may take to show the next page before it is pressed again.
const STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// Presses Gmail's button for the next results (mouse down, up and click, as proven in the live page): "pressed", "last" when it
/// is there but disabled (no further page), "none" when Gmail shows no such button. The button is found without its label, which
/// is in the interface's language ("Next results", "Resultados siguientes"): it is the last visible labelled button of the group
/// that holds the counter (live page, 2026-12-12: that group showed "Show more messages", "Previous results", "Next results", and
/// pressing its last button moved "1–98 of many" to "101–200 of many" and then "201–299 of many"; a Gmail in Spanish showed the
/// same two 20-pixel buttons beside "1–50 de muchas", docs/BUGS.md B-mail-page-next-does-not-move).
const NEXT_JS: &str = r#"(()=>{const m=document.querySelector("div[role=main]");const c=m&&[...m.querySelectorAll("span.Dj")].find(s=>s.offsetParent!==null);if(!c)return "none";let a=c.parentElement,bs=[];for(let h=0;a&&a!==m&&h<8;h++,a=a.parentElement){bs=[...a.querySelectorAll("[role=button][aria-label]")].filter(b=>b.offsetParent!==null);if(bs.length>=2)break}if(bs.length<2)return "none";const b=bs[bs.length-1];if(b.getAttribute("aria-disabled")==="true")return "last";["mousedown","mouseup","click"].forEach(t=>b.dispatchEvent(new MouseEvent(t,{bubbles:true})));return "pressed"})()"#;

/// How long rows equal to the ones shown before a move are taken as left over: two searches can start with the same thread
/// (one day and two days), and past this the rows are taken as the new search's. Pages of one search never share a thread, so from
/// page 2 on the guard has no limit: Gmail once showed the new counter over the old rows and kept them.
const STALE_FOR: std::time::Duration = std::time::Duration::from_secs(4);

/// Reads the visible results. Values leave the page only because listing them is what the person asked for.
const READ_JS: &str = r#"(()=>{const m=document.querySelector("div[role=main]");if(!m)return {hash:location.hash,main:false,grid:false,counter:"",rows:[]};const rows=[...m.querySelectorAll("tr.zA")].filter(r=>r.offsetParent!==null);const c=[...m.querySelectorAll("span.Dj")].find(s=>s.offsetParent!==null);return {hash:location.hash,main:true,grid:[...m.querySelectorAll("table[role=grid]")].some(g=>g.offsetParent!==null),counter:c?c.textContent.trim():"",rows:rows.map(r=>{const f=r.querySelector("span[email]");const d=r.querySelector("td.xW span[title]");const t=r.querySelector("[data-legacy-thread-id]");const s=r.querySelector("span.bog");return {name:f?(f.getAttribute("name")||""):"",email:f?(f.getAttribute("email")||""):"",subject:s?s.textContent.trim():"",date:d?d.getAttribute("title"):"",unread:r.classList.contains("zE"),thread:t?t.getAttribute("data-legacy-thread-id"):""}})}})()"#;

/// The page asked for and the query: `p2 from:ana` is `(2, "from:ana")`; no `p<N>` is page 1.
pub(crate) fn parse(rest: &str) -> Result<(u32, String), String> {
    let rest = rest.trim();
    let (page, query) = match rest.split_once(char::is_whitespace) {
        Some((first, after)) if is_page(first) => (first, after.trim()),
        _ if is_page(rest) => (rest, ""),
        _ => ("p1", rest),
    };
    let page = page[1..].parse::<u32>().ok().filter(|n| (1..=500).contains(n)).ok_or_else(|| "The page is p1 to p500.".to_owned())?;
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if query.is_empty() {
        return Err(USAGE.to_owned());
    }
    Ok((page, query))
}

fn is_page(word: &str) -> bool {
    word.len() > 1 && (word.starts_with('p') || word.starts_with('P')) && word[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The route Gmail shows for `query` at `page`, as its own page writes it (spaces as `+`, `:` as `%3A`).
pub(crate) fn route(query: &str, page: u32) -> String {
    let words: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    if page > 1 {
        format!("#search/{words}/p{page}")
    } else {
        format!("#search/{words}")
    }
}

#[derive(serde::Deserialize, PartialEq, Eq, Debug, Clone, Default)]
struct Row {
    name: String,
    email: String,
    subject: String,
    date: String,
    unread: bool,
    thread: String,
}

#[derive(serde::Deserialize, PartialEq, Eq, Debug, Clone, Default)]
struct Shown {
    hash: String,
    main: bool,
    grid: bool,
    counter: String,
    rows: Vec<Row>,
}

/// Opens the search in the Gmail application's default account and lists what it shows.
pub(crate) async fn list(app: &AppHandle, rest: &str) -> String {
    let (page, query) = match parse(rest) {
        Ok(asked) => asked,
        Err(why) => return why,
    };
    match walk(app, &query, page, Box::new(|_, _| {})).await {
        Ok(shown) => answer(&query, page, &shown),
        Err(why) => why,
    }
}

/// Pages walked by `/mail page check` at most: 2000 conversations.
const CHECK_PAGES: u32 = 20;

/// `/mail page check <query>`: every page of the search read from the Gmail page, held against the Gmail API's conversation list for
/// the same query (user, 2026-12-11: a double check of the web app against the API).
pub(crate) async fn check(app: &AppHandle, rest: &str) -> String {
    let query = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    if query.is_empty() {
        return "Use /mail page check <Gmail query>.".to_owned();
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new((Vec::<String>::new(), 0u32)));
    let sink = std::sync::Arc::clone(&seen);
    let keep = Box::new(move |page: u32, shown: &Shown| {
        if let Ok(mut seen) = sink.lock() {
            seen.0.extend(shown.rows.iter().map(|r| r.thread.clone()));
            seen.1 = page;
        }
    });
    let last = match walk(app, &query, CHECK_PAGES, keep).await {
        Ok(last) => last,
        Err(why) => return format!("The Gmail page could not be read: {why}"),
    };
    let (page_ids, pages) = seen.lock().map(|s| s.clone()).unwrap_or_default();
    let page_complete = last.rows.is_empty() || is_last(&last.counter);
    let (app, asked) = (app.clone(), query.clone());
    let ceiling = usize::try_from(CHECK_PAGES).unwrap_or(20) * 100;
    // The API's `in:anywhere` takes in spam, which Gmail's page left out of the same search (three of the API-only conversations
    // opened in Gmail carried the Spam label, 2026-12-11): spam and trash are asked for apart, to name those differences.
    let api = tauri::async_runtime::spawn_blocking(move || {
        let all = crate::google_command::live_gmail_threads(&app, &asked, ceiling)?;
        let spam = crate::google_command::live_gmail_threads(&app, &format!("{asked} in:spam"), ceiling)?.0;
        let trash = crate::google_command::live_gmail_threads(&app, &format!("{asked} in:trash"), ceiling)?.0;
        Ok::<_, google::GoogleError>((all, spam, trash))
    })
    .await;
    match api {
        Ok(Ok(((api_ids, more), spam, trash))) => compare(&query, &page_ids, pages, page_complete, &api_ids, more, &spam, &trash),
        Ok(Err(why)) => format!("The Gmail page gave {} conversations; the Gmail API could not be asked: {why:?}", page_ids.len()),
        Err(why) => format!("The Gmail API read stopped: {why}"),
    }
}

/// The double check's answer: counts, what only one side has, repeated rows and whether the order agrees.
#[allow(clippy::too_many_arguments)]
fn compare(
    query: &str,
    page: &[String],
    pages: u32,
    page_complete: bool,
    api: &[String],
    api_more: bool,
    spam: &[String],
    trash: &[String],
) -> String {
    let (spam, trash): (std::collections::HashSet<&str>, std::collections::HashSet<&str>) =
        (spam.iter().map(String::as_str).collect(), trash.iter().map(String::as_str).collect());
    let on_page: std::collections::HashSet<&str> = page.iter().map(String::as_str).collect();
    let in_api: std::collections::HashSet<&str> = api.iter().map(String::as_str).collect();
    let only_page: Vec<&str> = page.iter().map(String::as_str).filter(|id| !in_api.contains(id)).collect();
    let only_api: Vec<&str> = api.iter().map(String::as_str).filter(|id| !on_page.contains(id)).collect();
    let repeated = page.len() - on_page.len();
    let both = on_page.intersection(&in_api).count();
    let shared_page: Vec<&str> = page.iter().map(String::as_str).filter(|id| in_api.contains(id)).collect();
    let shared_api: Vec<&str> = api.iter().map(String::as_str).filter(|id| on_page.contains(id)).collect();
    let moved = shared_page.iter().zip(&shared_api).filter(|(a, b)| a != b).count();
    let order = match shared_page.iter().zip(&shared_api).position(|(a, b)| a != b) {
        None => "the same".to_owned(),
        Some(i) => format!(
            "different from shared row {} (page {}, API {}); {moved} of {} shared rows sit elsewhere",
            i + 1,
            shared_page[i],
            shared_api[i],
            both
        ),
    };
    let sample = |ids: &[&str]| ids.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    let mut lines = vec![
        format!("Double check of “{query}”:"),
        format!(
            "- Gmail page: {} conversations over {pages} page(s), {}.",
            page.len(),
            if page_complete { "to the end of the search" } else { "stopped at the page limit" }
        ),
        format!("- Gmail API: {} conversations, {}.", api.len(), if api_more { "more beyond the limit" } else { "the whole search" }),
        format!("- In both: {both}. Order of those: {order}."),
    ];
    if !only_page.is_empty() {
        lines.push(format!("- Only on the page: {} ({}).", only_page.len(), sample(&only_page)));
    }
    let api_spam = only_api.iter().filter(|id| spam.contains(*id)).count();
    let api_trash = only_api.iter().filter(|id| trash.contains(*id) && !spam.contains(*id)).count();
    let unexplained: Vec<&str> = only_api.iter().copied().filter(|id| !spam.contains(id) && !trash.contains(id)).collect();
    if !only_api.is_empty() {
        lines.push(format!(
            "- Only in the API: {} ({api_spam} in spam, {api_trash} in trash, {} elsewhere{}).",
            only_api.len(),
            unexplained.len(),
            if unexplained.is_empty() { String::new() } else { format!(": {}", sample(&unexplained)) }
        ));
    }
    if repeated > 0 {
        lines.push(format!("- Rows the page showed twice: {repeated}."));
    }
    // The content and the order are judged apart: Gmail's page put a two-message conversation whose last message came at 1:59 PM
    // above one from 1:33 PM that the API listed first (live, 2026-12-11), so the two lists sort by different times.
    if !page_complete || api_more {
        lines.push(
            "Not judged: the search is larger than the limit on one side, so the two lists end at different places; narrow the search."
                .to_owned(),
        );
        return lines.join("\n");
    }
    let same = only_page.is_empty() && unexplained.is_empty() && repeated == 0 && page_complete && !api_more;
    let outside = only_api.len() - unexplained.len();
    let ordered = order == "the same";
    lines.push(match (same, outside, ordered) {
        (false, _, _) => "They do not agree.".to_owned(),
        (true, 0, true) => "They agree.".to_owned(),
        (true, 0, false) => "Same conversations, in a different order.".to_owned(),
        (true, n, o) => format!(
            "Same conversations{}, apart from {n} in spam or trash that Gmail's page leaves out of this search.",
            if o { "" } else { ", in a different order" }
        ),
    });
    lines.join("\n")
}

/// What `walk` hands each page it reaches to: the page's number and what it shows.
type Keep = Box<dyn FnMut(u32, &Shown) + Send>;

/// Opens `query` and walks its pages up to `page`, handing each page reached to `keep` (its number and what it shows). The answer
/// is page `page`, or an empty one with the last page's counter when the search ends before it.
async fn walk(app: &AppHandle, query: &str, page: u32, mut keep: Keep) -> Result<Shown, String> {
    // Gmail drops `/pN` from an address it opens before that search has loaded, and shows page 1 (live page, 2026-12-11); set
    // in the page once page 1 is on screen, the same route shows page N. So page 1 is opened first, then the page is moved.
    let first = route(query, 1);
    // When Gmail is the active tab its page is moved by its address in the page: opening the address again reloads Gmail, and a
    // route set while it reloads showed the new counter over the old rows (live page, 2026-12-11).
    // A page sent back to page 1 of the search it already showed kept that list and stopped redrawing it: later pages showed
    // their counter over page 1's rows. Going to the inbox first and then to the search gave each page its own rows, twice in a
    // row (live page, 2026-12-11). So the page goes to the inbox, waits for it, and then to the search; the inbox's rows are
    // remembered, since just after the move they can still show under the new address.
    // The read holds its Gmail tab while it walks (BACKLOG B-136): a tab another job is working in is never taken; a free tab is
    // moved as above, and a tab opened for this read starts at page 1 of the search.
    let address = format!("https://mail.google.com/mail/u/0/{first}");
    let address = tauri::Url::parse(&address).map_err(|e| format!("Gmail's address could not be made: {e}"))?;
    let (view, lease, fresh) = crate::tabs::take_page(app, "gmail", &format!("mail page {query}"), Some(address))
        .map_err(|why| format!("Gmail did not open: {why}"))?;
    let hash = serde_json::to_string(&first).unwrap_or_default();
    let mover = view.clone();
    let stale_first = if fresh {
        None
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            crate::tabs::run_in(&mover, r##"(location.hash="#inbox", true)"##).ok()?;
            let inbox = read_until_settled(&mover, "#inbox", None, None, INBOX_WAIT).ok();
            crate::tabs::run_in(&mover, &format!("(location.hash={hash}, true)")).ok().map(|_| inbox)
        })
        .await
        .ok()
        .flatten()
        .ok_or("Gmail's tab could not be moved to the search.")?
        .and_then(|shown| shown.rows.first().map(|r| r.thread.clone()))
    };
    let asked = query.to_owned();
    let seen = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        let mut shown = read_until_settled(&view, &first, None, stale_first.as_deref(), WAIT)?;
        // The page showed its mail list for this search: the application is signed in. Written once per read
        // (BUGS `B-control-cannot-tell-whether-an-application-is-signed-in`).
        crate::app_state::note_signed_in(&seen, "gmail");
        keep(1, &shown);
        // A route moved by its address right after a page loaded kept the new counter over the old rows for good (seen twice on
        // page 3); Gmail's own "Next results" button showed the right rows each time. So pages are walked one at a time, as a
        // person does, and only a Gmail with no such button (another language) is moved by its address.
        for step in 2..=page {
            // The page's place comes from Gmail, not from the number of rows: a full page showed 99 rows ("201–299 of many").
            if shown.rows.is_empty() || is_last(&shown.counter) {
                return Ok(Shown { rows: Vec::new(), ..shown });
            }
            let previous = shown.rows.first().map(|r| r.thread.clone());
            // The next page is told from this one by the counter: with no number in it the next page cannot be told from a later
            // one, so the walk stops here and says so (Codex, PR 53).
            let Some(from) = first_row(&shown.counter) else {
                return Err(format!("Gmail's counter on page {} could not be read, so page {step} cannot be told apart.", step - 1));
            };
            let mut moved = None;
            // A press Gmail took while busy left the page where it was (seen once on page 4); the page is pressed again, at most
            // three times, and only while its counter still shows the previous page, so a slow page is never pressed past.
            for _ in 0..3 {
                let still_here = read_once(&view).is_none_or(|now| first_row(&now.counter) == first_row(&shown.counter));
                if still_here {
                    let next = crate::tabs::run_in(&view, NEXT_JS)?;
                    match next.get("value").and_then(serde_json::Value::as_str).unwrap_or("none") {
                        "last" => return Ok(Shown { rows: Vec::new(), ..shown }),
                        "pressed" => {}
                        _ => {
                            let hash = serde_json::to_string(&route(&asked, step)).map_err(|e| e.to_string())?;
                            crate::tabs::run_in(&view, &format!("(location.hash={hash}, true)"))?;
                        }
                    }
                }
                if let Ok(next) = read_until_settled(&view, &route(&asked, step), Some(from), previous.as_deref(), STEP_WAIT) {
                    moved = Some(next);
                    break;
                }
            }
            shown = moved.ok_or_else(|| format!("Gmail did not move to page {step} after three presses of its Next button."))?;
            keep(step, &shown);
        }
        Ok(shown)
    })
    .await
    .unwrap_or_else(|why| Err(format!("The Gmail read stopped: {why}")))
}

/// Whether a counter's first row is where the page asked for starts: row 1 for the first page (`after` none), and for a later page
/// a row past `after`, the first row of the page before. No counter is no place.
fn in_place(first: Option<u64>, after: Option<u64>) -> bool {
    match (first, after) {
        (Some(first), None) => first == 1,
        (Some(first), Some(after)) => first > after,
        (None, _) => false,
    }
}

/// The first number of Gmail's counter, its digit-group separators dropped: "9,801–9,900 of many" is 9801.
fn first_row(counter: &str) -> Option<u64> {
    let digits: String = counter
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '\u{a0}' | '\u{202f}'))
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Whether Gmail's counter says this is the last page: its range ends at its total ("1–82 of 82"). "of many" is not.
fn is_last(counter: &str) -> bool {
    let numbers: Vec<u64> = counter
        .split(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | '\u{a0}' | '\u{202f}')))
        .map(|part| part.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter_map(|digits| digits.parse().ok())
        .collect();
    matches!(numbers.as_slice(), [_, end, total] if end == total)
}

/// What the Gmail page shows now; `None` when the line did not run or its answer is not the expected shape.
fn read_once(view: &tauri::Webview) -> Option<Shown> {
    let answer = crate::tabs::run_in(view, READ_JS).ok()?;
    answer.get("value").and_then(|v| serde_json::from_value::<Shown>(v.clone()).ok())
}

/// Reads the page until it shows `wanted` and the same rows twice in a row (an empty list four times, two seconds), so rows a
/// previous search left on screen are not taken for this one's.
fn read_until_settled(
    view: &tauri::Webview,
    wanted: &str,
    after: Option<u64>,
    stale: Option<&str>,
    wait: std::time::Duration,
) -> Result<Shown, String> {
    let start = std::time::Instant::now();
    let until = start + wait;
    let mut last: Option<Shown> = None;
    let mut same = 0;
    loop {
        if std::time::Instant::now() > until {
            return Err(match last {
                Some(s) if !s.main => "Gmail's page shows no mail list: its app may not be signed in. /app gmail opens it.".to_owned(),
                _ => format!("Gmail did not show the results in {} s.", wait.as_secs()),
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        let Some(shown) = read_once(view) else { continue };
        if !shown.main || shown.hash.replace("%20", "+") != wanted {
            same = 0;
            last = Some(shown);
            continue;
        }
        same = if last.as_ref() == Some(&shown) { same + 1 } else { 0 };
        // While Gmail loads a search its list is not on screen yet (no row, no visible `table[role=grid]`, no counter); a search with
        // no result shows the list with no row (sampled every 200 ms in the live page, 2026-12-11). An empty answer needs the list.
        // The previous page's rows can still be on screen just after the address changed (seen: the new counter over the old rows).
        // Gmail's counter starts at the page's first row: 1 on the first page, and on a later page a row past the first row of
        // the page before (`after`). The size of a page is the account's setting (100 here, 50 on another), and a page can show
        // fewer rows than its size ("1–98 of many", then "101–200"), so the place is never computed from a size.
        // Rows with no counter are not taken either: every list with rows showed its counter, so such rows are not settled (Codex, PR 44).
        if (!shown.counter.is_empty() || !shown.rows.is_empty()) && !in_place(first_row(&shown.counter), after) {
            same = 0;
            last = Some(shown);
            continue;
        }
        if stale.is_some() && (after.is_some() || start.elapsed() < STALE_FOR) && shown.rows.first().map(|r| r.thread.as_str()) == stale {
            same = 0;
            last = Some(shown);
            continue;
        }
        if shown.rows.is_empty() && !shown.grid {
            same = 0;
            last = Some(shown);
            continue;
        }
        let needed = if shown.rows.is_empty() { 3 } else { 1 };
        if same >= needed {
            return Ok(shown);
        }
        last = Some(shown);
    }
}

fn answer(query: &str, page: u32, shown: &Shown) -> String {
    if shown.rows.is_empty() {
        return if page == 1 {
            format!("Gmail found no mail for “{query}”.")
        } else {
            format!("Gmail shows no mail on page {page} of “{query}”.")
        };
    }
    let counter = if shown.counter.is_empty() { String::new() } else { format!(" ({})", shown.counter) };
    let mut lines = vec![format!("Gmail search “{query}”, page {page}{counter}:")];
    for (i, row) in shown.rows.iter().enumerate() {
        let who = match (row.name.is_empty(), row.email.is_empty()) {
            (false, false) => format!("{} <{}>", row.name, row.email),
            (true, false) => row.email.clone(),
            _ => row.name.clone(),
        };
        let unread = if row.unread { " (unread)" } else { "" };
        lines.push(format!("{}. {} — {} — {}{unread}", i + 1, who, row.subject.trim(), row.date));
    }
    if !is_last(&shown.counter) {
        lines.push(format!("Next: /mail page p{} {query}", page + 1));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_word_is_read_only_when_it_is_p_and_digits() {
        assert_eq!(parse("in:anywhere newer_than:1d"), Ok((1, "in:anywhere newer_than:1d".to_owned())));
        assert_eq!(parse("p2  from:ana   subject:x"), Ok((2, "from:ana subject:x".to_owned())));
        assert_eq!(parse("P500 a"), Ok((500, "a".to_owned())));
        assert_eq!(parse("p501 a"), Err("The page is p1 to p500.".to_owned()));
        assert_eq!(parse("p0 a"), Err("The page is p1 to p500.".to_owned()));
        assert_eq!(parse("pizza"), Ok((1, "pizza".to_owned())));
        assert_eq!(parse("p"), Ok((1, "p".to_owned())));
        assert_eq!(parse("p3"), Err(USAGE.to_owned()));
        assert_eq!(parse("   "), Err(USAGE.to_owned()));
        assert_eq!(parse("p99999999999 a"), Err("The page is p1 to p500.".to_owned()));
    }

    #[test]
    fn the_double_check_names_what_only_one_side_has_and_where_the_order_parts() {
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let same = compare("q", &ids(&["a", "b"]), 1, true, &ids(&["a", "b"]), false, &[], &[]);
        assert!(same.contains("In both: 2. Order of those: the same.") && same.ends_with("They agree."), "{same}");
        let apart = compare("q", &ids(&["a", "c", "b", "b"]), 2, true, &ids(&["b", "a", "d"]), false, &[], &[]);
        assert!(apart.contains("Only on the page: 1 (c)."), "{apart}");
        assert!(apart.contains("Only in the API: 1 (0 in spam, 0 in trash, 1 elsewhere: d)."), "{apart}");
        assert!(apart.contains("Rows the page showed twice: 1."), "{apart}");
        assert!(
            apart.contains("Order of those: different from shared row 1 (page a, API b); 2 of 2 shared rows sit elsewhere."),
            "{apart}"
        );
        let spam = compare("q", &ids(&["a"]), 1, true, &ids(&["s", "a", "t"]), false, &ids(&["s"]), &ids(&["t"]));
        assert!(spam.contains("Only in the API: 2 (1 in spam, 1 in trash, 0 elsewhere)."), "{spam}");
        assert!(spam.ends_with("Same conversations, apart from 2 in spam or trash that Gmail's page leaves out of this search."), "{spam}");
        assert!(apart.ends_with("They do not agree."));
        let reordered = compare("q", &ids(&["a", "b"]), 1, true, &ids(&["b", "a", "s"]), false, &ids(&["s"]), &[]);
        assert!(
            reordered.ends_with(
                "Same conversations, in a different order, apart from 1 in spam or trash that Gmail's page leaves out of this search."
            ),
            "{reordered}"
        );
        let only_order = compare("q", &ids(&["a", "b"]), 1, true, &ids(&["b", "a"]), false, &[], &[]);
        assert!(only_order.ends_with("Same conversations, in a different order."), "{only_order}");
        let cut = compare("q", &ids(&["a"]), 20, false, &ids(&["a"]), true, &[], &[]);
        assert!(cut.contains("stopped at the page limit") && cut.contains("more beyond the limit") && cut.ends_with("narrow the search."));
        let api_cut = compare("q", &ids(&["a"]), 1, true, &ids(&["a"]), true, &[], &[]);
        assert!(api_cut.starts_with("Double check") && api_cut.ends_with("narrow the search."), "{api_cut}");
        let empty = compare("q", &[], 1, true, &[], false, &[], &[]);
        assert!(empty.contains("Gmail page: 0 conversations") && empty.ends_with("They agree."));
    }

    #[test]
    fn a_page_is_in_place_by_its_counter_whatever_the_page_size_or_language() {
        // The first page starts at row 1, in any language.
        assert!(in_place(first_row("1–50 de muchas"), None));
        assert!(in_place(first_row("1–98 of many"), None));
        assert!(!in_place(first_row("51–100 de muchas"), None), "page 2's counter is not page 1");
        // A later page starts past the first row of the page before: 50 rows a page, and 100 with a short first page.
        assert!(in_place(first_row("51–100 de muchas"), Some(1)));
        assert!(in_place(first_row("101–200 of many"), Some(1)));
        assert!(!in_place(first_row("1–50 de muchas"), Some(1)), "the page before, still shown");
        assert!(!in_place(first_row("51–100 de muchas"), Some(51)), "the edge: the same first row is the same page");
        assert!(in_place(first_row("52–100 de muchas"), Some(51)), "one past the edge");
        assert!(!in_place(first_row(""), None), "no counter");
        assert!(!in_place(first_row(""), Some(1)));
        // The last page is told by numbers alone.
        assert!(is_last("1–49 de 49"));
        assert!(!is_last("1–50 de muchas"));
    }

    #[test]
    fn the_counter_gives_its_first_row() {
        assert_eq!(first_row("1–100 of many"), Some(1));
        assert_eq!(first_row("201–299 of many"), Some(201));
        assert_eq!(first_row("9,801–9,900 of many"), Some(9801));
        assert_eq!(first_row("9.801–9.900 de muitas"), Some(9801));
        assert_eq!(first_row("of many"), None);
        assert_eq!(first_row(""), None);
    }

    #[test]
    fn only_a_range_that_ends_at_its_total_is_the_last_page() {
        assert!(is_last("1–82 of 82"));
        assert!(is_last("9,801–9,850 of 9,850"));
        assert!(!is_last("201–299 of many"));
        assert!(!is_last("1–100 of 250"));
        assert!(!is_last(""));
    }

    #[test]
    fn the_route_is_written_as_gmail_writes_it() {
        assert_eq!(route("in:anywhere newer_than:1d", 1), "#search/in%3Aanywhere+newer_than%3A1d");
        assert_eq!(route("in:anywhere newer_than:60d", 2), "#search/in%3Aanywhere+newer_than%3A60d/p2");
    }

    #[test]
    fn the_answer_lists_each_row_and_offers_the_next_page_unless_gmail_says_it_is_the_last() {
        let row = Row {
            name: "Ana".into(),
            email: "ana@example.test".into(),
            subject: " Hola ".into(),
            date: "Thu, Dec 11, 2026, 1:05 PM".into(),
            unread: true,
            thread: "x".into(),
        };
        let one = Shown { hash: String::new(), main: true, grid: true, counter: "1–1 of 1".into(), rows: vec![row.clone()] };
        assert_eq!(
            answer("q", 1, &one),
            "Gmail search “q”, page 1 (1–1 of 1):\n1. Ana <ana@example.test> — Hola — Thu, Dec 11, 2026, 1:05 PM (unread)"
        );
        let full = Shown { rows: vec![row; 99], counter: "201–299 of many".into(), ..one.clone() };
        assert!(answer("q", 1, &full).ends_with("Next: /mail page p2 q"));
        let none = Shown { rows: vec![], ..one };
        assert_eq!(answer("q", 1, &none), "Gmail found no mail for “q”.");
        assert_eq!(answer("q", 3, &none), "Gmail shows no mail on page 3 of “q”.");
    }
}
