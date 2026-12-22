//! `/instagram watch <account> [list]`: the agent of B-72 for one account (operator, 2026-11-25: "entrar en la cuenta, ver
//! el último post, ver la frecuencia de postaje … ver si el contenido es parecido … baja el post sin decirme nada y lo
//! coloca en … verificación").
//!
//! One read-only request through the signed-in Instagram tab: the account's newest posts (`/api/v1/feed/user/<pk>/`,
//! GET, the app's own header, as the saved feed is read). Each post not kept yet is measured by meaning against the
//! collection ([`crate::instagram_meaning::lift`]); one at least as close as most kept posts are ([`threshold`]) is
//! downloaded whole into [`verify_folder`] for the operator to look at. Nothing is written to Instagram: no follow, like or save.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::instagram::{download, folder_of, media_plan, post_of, posts_folder, with_files};
use crate::instagram_meaning::{kept_vectors, lift, text_of, Kept};

/// Where the posts the agent brought wait for the operator's look: `instagram\verification` under the media root
/// (`paths::media_root`; `B:\casement` on the operator's machine). [`bring`] creates it with the post's own folder.
pub(crate) fn verify_folder() -> PathBuf {
    crate::paths::under(&crate::paths::media_root(), &["instagram", "verification"])
}
const SLOT: &str = "__casementWatch";
/// Kept posts the threshold is measured on.
const CALIBRATION: usize = 400;
/// The share of kept posts whose lift the threshold leaves below it.
const QUANTILE: f64 = 0.25;

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// The account's numeric id, from a kept post of it.
pub(crate) fn pk_of(posts: &Path, username: &str) -> Option<String> {
    std::fs::read_dir(posts).into_iter().flatten().filter_map(Result::ok).find_map(|e| {
        let p = read_json(&e.path().join("post.json"))?;
        if !p["user"]["username"].as_str()?.eq_ignore_ascii_case(username) {
            return None;
        }
        let pk = &p["user"]["pk"];
        pk.as_str().map(str::to_owned).or_else(|| pk.as_u64().map(|n| n.to_string()))
    })
}

/// The script that reads the account's newest posts. The id is digits only: data, never code.
pub(crate) fn feed_script(pk: &str) -> Option<String> {
    if pk.is_empty() || !pk.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(crate::adjust::pending(
        SLOT,
        &format!(
            r#"return fetch("/api/v1/feed/user/{pk}/?count=12", {{ method: "GET", credentials: "include", headers: {{ "X-IG-App-ID": "936619743392459" }} }}).then(function (r) {{
  return r.text().then(function (t) {{
    var o = {{ status: r.status }};
    try {{ var j = JSON.parse(t); o.items = j.items || []; o.user = j.user || null; }}
    catch (e) {{ o.parse = "not json"; }}
    return o;
  }});
}});"#
        ),
    ))
}

/// Days between the account's posts (median of the gaps of the posts read); `None` with fewer than two.
pub(crate) fn posting_gap_days(items: &[Value]) -> Option<f64> {
    let mut t: Vec<i64> = items.iter().filter_map(|i| i["taken_at"].as_i64()).collect();
    t.sort_unstable();
    let mut gaps: Vec<i64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_unstable();
    Some(gaps[gaps.len() / 2] as f64 / 86_400.0)
}

/// The lift a new post needs: the [`QUANTILE`] of the kept posts' own lifts, each measured against the others.
pub(crate) fn threshold(all: &[Kept]) -> f32 {
    let step = (all.len() / CALIBRATION).max(1);
    let mut lifts: Vec<f32> = all.iter().step_by(step).map(|k| lift(&k.vector, all, Some(&k.code))).collect();
    if lifts.is_empty() {
        return f32::MAX;
    }
    lifts.sort_by(f32::total_cmp);
    lifts[((lifts.len() - 1) as f64 * QUANTILE) as usize]
}

/// The posts read that are neither kept nor waiting in verification.
pub(crate) fn new_items<'a>(items: &'a [Value], posts: &Path, verify: &Path) -> Vec<&'a Value> {
    items
        .iter()
        .filter(|i| {
            i["code"].as_str().is_some_and(|c| {
                let f = folder_of(c);
                !posts.join(&f).join("post.json").is_file() && !verify.join(&f).join("post.json").is_file()
            })
        })
        .collect()
}

/// Writes the post whole into `dir`: its record, its reading and its files. The count is of the files kept.
fn bring(agent: &ureq::Agent, dir: &Path, item: &Value, extra: Value) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("raw.json"), serde_json::to_vec(item).unwrap_or_default()).map_err(|e| e.to_string())?;
    let mut post = post_of(item);
    if let (Some(o), Some(x)) = (post.as_object_mut(), extra.as_object()) {
        o.extend(x.clone());
    }
    let mut kept = Vec::new();
    for (url, file, i) in media_plan(&post, item) {
        match download(agent, &url).and_then(|b| std::fs::write(dir.join(&file), b).map_err(|e| e.to_string())) {
            Ok(()) => kept.push((file, i)),
            Err(e) if i.is_none() => eprintln!("casement: instagram watch profile picture: {e}"),
            Err(e) => return Err(format!("{file}: {e}")),
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let post = with_files(post, &kept);
    std::fs::write(dir.join("post.json"), serde_json::to_vec_pretty(&post).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(kept.len())
}

fn day(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// `/instagram watch <account> [list]`.
pub(crate) fn watch_run(app: &AppHandle, username: &str, keep: bool) -> String {
    let posts = posts_folder();
    let verify = verify_folder();
    let shown = verify.display().to_string();
    let Some(pk) = pk_of(&posts, username) else {
        return format!("No kept post is by {username}; the agent watches the accounts of the kept posts (/instagram accounts).");
    };
    let all = kept_vectors(&posts);
    if all.is_empty() {
        return "The kept posts have no meaning yet: /instagram meaning first.".to_owned();
    }
    let Some(script) = feed_script(&pk) else { return format!("{username}'s id is not a number ({pk}).") };
    let (page, _held) = match crate::instagram::instagram_page(app) {
        Ok(p) => p,
        Err(e) => return format!("Instagram could not be opened: {e}."),
    };
    crate::progress::step(app, "instagram", format!("Reading {username}'s newest posts"));
    let Some(answer) = crate::web::run_extra_for(&page, &script, Duration::from_secs(40)) else {
        return "The Instagram tab did not answer.".to_owned();
    };
    let answer = match crate::instagram::page_or_refusal(&answer) {
        Ok(a) => a.clone(),
        Err(why) => return format!("{username}'s posts could not be read: {why}."),
    };
    let items: Vec<Value> = answer["items"].as_array().cloned().unwrap_or_default();
    let newest = items.iter().filter_map(|i| i["taken_at"].as_i64()).max();
    let following = answer["user"]["friendship_status"]["following"]
        .as_bool()
        .or_else(|| items.first().and_then(|i| i["user"]["friendship_status"]["following"].as_bool()));
    let fresh = new_items(&items, &posts, &verify);
    crate::progress::step(app, "instagram", format!("Measuring {} new posts of {username}", fresh.len()));
    let texts: Vec<String> = fresh.iter().map(|i| text_of(&post_of(i), None)).collect();
    let vectors = if texts.is_empty() {
        Vec::new()
    } else {
        match crate::meaning::passage_vectors(texts) {
            Ok(v) => v,
            Err(why) => return format!("The new posts could not be measured: {why}."),
        }
    };
    let min = threshold(&all);
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).max_redirects(3).build().into();
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut lines = Vec::new();
    let mut brought = 0usize;
    for (item, v) in fresh.iter().zip(&vectors) {
        let code = item["code"].as_str().unwrap_or_default();
        let l = lift(v, &all, None);
        let caption: String = item["caption"]["text"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(70)
            .collect();
        let mut verdict = if l >= min { "close" } else { "left for you" }.to_owned();
        if keep && l >= min {
            let extra = json!({"lift": l, "threshold": min, "watched_at": at, "watched_account": username});
            match bring(&agent, &verify.join(folder_of(code)), item, extra) {
                Ok(n) => {
                    brought += 1;
                    verdict = format!("brought to verification ({n} files)");
                }
                Err(e) => verdict = format!("close, not brought ({e})"),
            }
        }
        lines.push(format!("{l:.3} {code} {}: {verdict}; {caption}", item["taken_at"].as_i64().map(day).unwrap_or_default()));
    }
    let mut out = format!(
        "{username} ({}): {} posts read, newest {}, one post every {} (median); {} not kept yet. Lift needed {min:.3} (the {}th percentile of the kept posts' own); brought to {shown}: {brought}.",
        match following { Some(true) => "followed", Some(false) => "not followed", None => "followed or not: not said" },
        items.len(),
        newest.map(day).unwrap_or_else(|| "none".to_owned()),
        posting_gap_days(&items).map_or("? days".to_owned(), |d| format!("{d:.1} days")),
        fresh.len(),
        (QUANTILE * 100.0) as u32,
    );
    for l in lines {
        out.push('\n');
        out.push_str(&l);
    }
    if !keep {
        out.push_str("\n(listed only: /instagram watch <account> brings the close ones)");
    }
    out
}

/// `/instagram verification`: what the agent brought and waits for the operator.
pub(crate) fn verification_run() -> String {
    let verify = verify_folder();
    let mut rows: Vec<(f64, String)> = std::fs::read_dir(&verify)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| read_json(&e.path().join("post.json")))
        .map(|p| {
            (
                p["lift"].as_f64().unwrap_or_default(),
                format!(
                    "{:.3} {} by {}: {}",
                    p["lift"].as_f64().unwrap_or_default(),
                    p["code"].as_str().unwrap_or("?"),
                    p["user"]["username"].as_str().unwrap_or("?"),
                    p["caption"].as_str().unwrap_or_default().chars().take(70).collect::<String>()
                ),
            )
        })
        .collect();
    if rows.is_empty() {
        return format!("Nothing waits in {}.", verify.display());
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    format!(
        "Waiting in {}: {} posts, closest first:\n{}",
        verify.display(),
        rows.len(),
        rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>().join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_feed_is_read_with_get_for_a_numeric_id_only() {
        let s = feed_script("123456").unwrap();
        assert!(s.contains("/api/v1/feed/user/123456/") && s.contains(r#"method: "GET""#));
        assert!(!s.contains("POST"));
        assert!(feed_script("12; alert(1)").is_none());
        assert!(feed_script("").is_none());
    }

    #[test]
    fn the_gap_new_posts_and_the_threshold() {
        let items = vec![
            json!({"taken_at": 0, "code": "N1"}),
            json!({"taken_at": 172_800, "code": "N2"}),
            json!({"taken_at": 86_400, "code": "K1"}),
        ];
        assert_eq!(posting_gap_days(&items), Some(1.0));
        assert_eq!(posting_gap_days(&items[..1]), None);
        let root = std::env::temp_dir().join(format!("casement-ig-watch-{}", std::process::id()));
        let (posts, verify) = (root.join("posts"), root.join("verify"));
        for (base, code) in [(&posts, "K1"), (&verify, "N2")] {
            std::fs::create_dir_all(base.join(folder_of(code))).unwrap();
            std::fs::write(base.join(folder_of(code)).join("post.json"), br#"{"user": {"username": "Ana", "pk": 42}}"#).unwrap();
        }
        let fresh: Vec<&str> = new_items(&items, &posts, &verify).iter().filter_map(|i| i["code"].as_str()).collect();
        assert_eq!(fresh, ["N1"], "kept and waiting posts are left out");
        assert_eq!(pk_of(&posts, "ana").as_deref(), Some("42"));
        assert_eq!(pk_of(&posts, "bia"), None);
        let _ = std::fs::remove_dir_all(&root);
        let k = |c: &str, v: Vec<f32>| Kept { code: c.into(), username: "u".into(), caption: String::new(), vector: v };
        let all: Vec<Kept> = (0..12).map(|i| k(&format!("p{i}"), vec![1.0, i as f32 / 10.0])).collect();
        assert!(threshold(&all).is_finite());
        assert_eq!(threshold(&[]), f32::MAX, "no collection, nothing is close");
    }
}
