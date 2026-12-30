//! Lumi and the kept Instagram posts (the piece of the earlier application the adoption reading of 2026-11-26 found missing: "Lumi has no
//! tool over the kept posts").
//!
//! The read tool [`INSTAGRAM_POSTS`] searches the posts Casement keeps in `instagram\posts` under the media root (`paths.rs`; `B:\casement` on the operator's machine) by meaning
//! ([`crate::instagram_meaning`]) and by account, and says what the collection holds; the specialist [`specialist`] joins
//! a turn that speaks of Instagram or of saved posts. The posts were written by other people: the result is untrusted.

use std::collections::BTreeMap;
use std::path::Path;

use lumi::host::presence::{ReadItem, ReadingDeclaration, ReadingResult};
use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use lumi::turn::instruction::Specialist;
use serde_json::{json, Value};

use crate::instagram::{folder_of, posts_folder};
use crate::instagram_meaning::{kept_vectors, nearest};

/// The tool's name.
pub(crate) const INSTAGRAM_POSTS: &str = "instagram_posts";
const DEFAULT: usize = 10;
const MAX: usize = 30;
const LISTED: &str = "listed";
const EXCERPT: usize = 300;

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

/// The specialist's fragment.
pub(crate) const FRAGMENT: &str = "Instagram: Casement keeps the posts the person saved on Instagram on this computer (each post's caption, author, date, files and, for most, a knowledge entry with categories and key points); saving a post on Instagram hands it to Casement, which keeps it and takes it off the saved list. To answer anything about those posts (a topic, an account, what was saved about something, how many), call instagram_posts with the words of the topic, or with the account's name; it searches by meaning and returns each post's date, author, link, categories and an excerpt of its caption, and how many posts and accounts are kept. Quote authors and links as the result gives them. The commands /instagram accounts, /instagram similar and /instagram watch do the same in this panel without the model.";

/// The specialist that carries the fragment into a turn about Instagram.
pub(crate) fn specialist() -> Specialist {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    Specialist {
        id: "instagram".into(),
        competencies: words(&["the Instagram posts the person saved, kept on this computer", "the accounts of those posts"]),
        reads: words(&[INSTAGRAM_POSTS]),
        routes: Vec::new(),
        keywords: words(&[
            "instagram",
            "insta",
            "reel",
            "reels",
            "post",
            "posts",
            "publicación",
            "publicaciones",
            "publicação",
            "salvos",
            "guardados",
            "saved",
            "carrusel",
            "carousel",
        ]),
        fragment: FRAGMENT.to_owned(),
    }
}

/// The tool's row and its operation's row in the host registry.
pub(crate) fn declare(registry: &mut Registry) {
    registry.tools.push(Tool {
        name: INSTAGRAM_POSTS.into(),
        kind: ToolKind::Read,
        effect: None,
        pin_required: false,
        kinds: vec!["instagram".into()],
        scope: "page".into(),
        labels: labels("Searching your saved Instagram posts", "Buscando nos seus posts salvos do Instagram"),
        card_title: None,
        self_check: false,
    });
    registry.operations.push(Operation {
        name: INSTAGRAM_POSTS.into(),
        mutates: false,
        outward: false,
        impact: Impact::Low,
        title: labels("Search your saved Instagram posts", "Buscar nos seus posts salvos do Instagram"),
        sets_only_profile_keys: false,
    });
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn record(posts: &Path, code: &str, score: Option<f32>) -> Option<Value> {
    let dir = posts.join(folder_of(code));
    let p = read_json(&dir.join("post.json"))?;
    let kb = read_json(&dir.join("kb.json"));
    let date = p["taken_at"].as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.format("%Y-%m-%d").to_string());
    let caption: String =
        p["caption"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(EXCERPT).collect();
    Some(json!({
        "date": date, "author": p["user"]["username"], "link": p["url"], "caption": caption,
        "categories": kb.as_ref().map(|k| k["categories"].clone()).unwrap_or(Value::Null),
        "kind": match p["media_type"].as_u64() { Some(2) => "video", Some(8) => "carousel", _ => "image" },
        "closeness": score.map(|s| (f64::from(s) * 1000.0).round() / 1000.0),
    }))
}

/// What one call answers, from the kept posts and the question's vector (`None` lists by account only).
pub(crate) fn answer(posts: &Path, args: &Value, meaning: Option<Vec<f32>>) -> Result<ReadOutput, ToolError> {
    let query = args["query"].as_str().map(str::trim).unwrap_or_default();
    let account = args["account"].as_str().map(|a| a.trim().trim_start_matches('@').to_lowercase()).unwrap_or_default();
    if query.is_empty() && account.is_empty() {
        return Err(ToolError::reason("instagram.no_query", "say the words or the account to look for"));
    }
    let limit = args["limit"].as_u64().map_or(DEFAULT, |n| usize::try_from(n).unwrap_or(MAX).clamp(1, MAX));
    let all = kept_vectors(posts);
    if all.is_empty() {
        return Err(ToolError::reason("instagram.not_ready", "no kept post has its meaning yet; /instagram meaning computes it"));
    }
    let pool: Vec<_> = all.into_iter().filter(|k| account.is_empty() || k.username.to_lowercase() == account).collect();
    let accounts = pool.iter().map(|k| k.username.as_str()).collect::<std::collections::BTreeSet<_>>().len();
    let picked: Vec<(Option<f32>, String)> = match (&meaning, query.is_empty()) {
        (Some(v), false) => nearest(v, &pool, None, limit).into_iter().map(|(s, k)| (Some(s), k.code.clone())).collect(),
        _ => pool.iter().take(limit).map(|k| (None, k.code.clone())).collect(),
    };
    let mut found: Vec<Value> = picked.iter().filter_map(|(s, c)| record(posts, c, *s)).collect();
    for post in &mut found {
        let said = |name: &str| post[name].as_str().unwrap_or_default().to_owned();
        let source = crate::sources::Source::kept("post", format!("@{} · {}", said("author"), said("date")), "Instagram");
        crate::sources::note(post, source);
    }
    let json = json!({
        "query": query, "account": if account.is_empty() { Value::Null } else { Value::from(account.clone()) },
        "searched": if meaning.is_some() && !query.is_empty() { "by meaning" } else { "by account" },
        "kept_posts_considered": pool.len(), "accounts": accounts,
        "returned": found.len(), "posts": found,
    });
    let reading = ReadingResult {
        search: BTreeMap::from([("query".to_owned(), if query.is_empty() { account } else { query.to_owned() })]),
        found: found.len() as u64,
        items: found
            .iter()
            .map(|p| ReadItem {
                fields: BTreeMap::from([
                    ("author".to_owned(), p["author"].as_str().unwrap_or_default().to_owned()),
                    ("link".to_owned(), p["link"].as_str().unwrap_or_default().to_owned()),
                ]),
                outcome: Some(LISTED.to_owned()),
            })
            .collect(),
        from_copy_at: None,
    };
    Ok(ReadOutput::new(json, &["instagram"]).reading(reading))
}

/// The catalogue entry.
pub(crate) fn entry() -> Entry {
    let declaration = ReadingDeclaration {
        reads_personal_data: true,
        item_fields: vec!["author".into(), "link".into()],
        outcomes: vec![LISTED.to_owned()],
        search_sentence: labels("Searched your saved Instagram posts for {query}", "Buscou nos seus posts salvos do Instagram por {query}"),
    };
    Entry::read(
        INSTAGRAM_POSTS,
        "Searches the Instagram posts the person saved, kept on this computer, by meaning (query) and/or by account. Returns each post's date, author, link, kind, categories, an excerpt of its caption and its closeness to the query, and how many posts and accounts were considered. Reads only.",
        json!({
            "query": { "type": "string", "required": false, "description": "What the posts are about: a topic, a technique, a product." },
            "account": { "type": "string", "required": false, "description": "An Instagram account's name, to keep only its posts." },
            "limit": { "type": "integer", "required": false, "description": format!("How many posts, from 1 to {MAX}; {DEFAULT} when absent.") }
        }),
        Box::new(|_scope, args| {
            let query = args["query"].as_str().unwrap_or_default();
            let meaning = if query.trim().is_empty() { None } else { crate::meaning::query_vector(query).ok() };
            answer(&posts_folder(), args, meaning)
        }),
    )
    .untrusted(true)
    .reads_personal_data(declaration)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(root: &Path, code: &str, user: &str, v: [f32; 2]) {
        let dir = root.join(folder_of(code));
        std::fs::create_dir_all(&dir).unwrap();
        let body = json!({"code": code, "url": format!("https://www.instagram.com/p/{code}/"), "user": {"username": user}, "caption": format!("about {code}"), "taken_at": 1_764_000_000, "media_type": 2});
        std::fs::write(dir.join("post.json"), serde_json::to_vec(&body).unwrap()).unwrap();
        std::fs::write(dir.join("meaning.json"), serde_json::to_vec(&json!({"model": crate::meaning::MODEL, "vector": v})).unwrap())
            .unwrap();
    }

    #[test]
    fn the_tool_finds_by_meaning_and_by_account() {
        let root = std::env::temp_dir().join(format!("casement-ig-lumi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        post(&root, "S3", "ana", [1.0, 0.0]);
        post(&root, "FOOD", "bia", [0.0, 1.0]);
        post(&root, "S3B", "bia", [0.9, 0.1]);
        let out = answer(&root, &json!({"query": "uploads"}), Some(vec![1.0, 0.0])).unwrap();
        assert_eq!(out.json["posts"][0]["author"], "ana");
        assert_eq!(out.json["posts"][1]["link"], "https://www.instagram.com/p/S3B/");
        assert_eq!(out.json["posts"][0]["kind"], "video");
        let by = answer(&root, &json!({"account": "@Bia"}), None).unwrap();
        assert_eq!((by.json["kept_posts_considered"].as_u64(), by.json["searched"].as_str()), (Some(2), Some("by account")));
        assert!(answer(&root, &json!({}), None).is_err(), "nothing to look for");
        assert_eq!(out.reading.unwrap().found, 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_specialist_is_complete_and_joins_a_turn_about_instagram() {
        let s = specialist();
        assert!(lumi::turn::instruction::check_specialists(std::slice::from_ref(&s), &[]).is_empty());
        assert!(lumi::turn::instruction::score(&s, "/", "¿Qué posts de Instagram guardé sobre system design?") >= 2);
        assert_eq!(lumi::turn::instruction::score(&s, "/", "abre LinkedIn"), 0);
    }
}
