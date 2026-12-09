//! The meaning of the kept Instagram posts: the first part of the agent that brings the operator's kind of post (B-72;
//! operator, 2026-11-25: "ver si el contenido es parecido al contenido que yo ya adicioné, lógica, semántica").
//!
//! Each kept post gets a vector of its author, caption and the earlier application's knowledge entry (`kb.json`: categories, hook, key
//! points), computed on this computer by the mail's model ([`crate::meaning`], multilingual-e5-small), and kept in the
//! post's folder as [`VEC_FILE`]. [`interest`] says how close a post is to the collection: the mean of its [`TOP_K`]
//! nearest kept posts. A watched account's new post will be measured with it before it is brought to verification.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::meaning::MODEL;

/// The file of a post's vector, beside its `post.json`.
pub(crate) const VEC_FILE: &str = "meaning.json";
/// The characters of a post's text that go into its vector.
const CHARS: usize = 1_200;
/// Posts embedded per write.
const BATCH: usize = 64;
/// The nearest kept posts whose mean is a post's interest.
pub(crate) const TOP_K: usize = 10;

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// The text a post's vector is made of.
pub(crate) fn text_of(post: &Value, kb: Option<&Value>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(u) = post["user"]["username"].as_str() {
        parts.push(format!("@{u} {}", post["user"]["full_name"].as_str().unwrap_or_default()));
    }
    if let Some(kb) = kb {
        let cats: Vec<&str> = kb["categories"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !cats.is_empty() {
            parts.push(cats.join(", "));
        }
        for key in ["title", "summary", "hook"] {
            if let Some(s) = kb[key].as_str() {
                parts.push(s.to_owned());
            }
        }
        for p in kb["key_points"].as_array().into_iter().flatten().filter_map(Value::as_str).take(4) {
            parts.push(p.to_owned());
        }
    }
    if let Some(c) = post["caption"].as_str() {
        parts.push(c.to_owned());
    }
    parts.join("\n").chars().take(CHARS).collect()
}

/// Cosine of two vectors; 0 when their lengths differ or one is zero.
pub(crate) fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// One kept post with its vector.
pub(crate) struct Kept {
    pub code: String,
    pub username: String,
    pub caption: String,
    pub vector: Vec<f32>,
}

/// Every kept post that has a vector of [`MODEL`].
pub(crate) fn kept_vectors(posts: &Path) -> Vec<Kept> {
    std::fs::read_dir(posts)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let m = read_json(&e.path().join(VEC_FILE)).filter(|m| m["model"] == MODEL)?;
            let p = read_json(&e.path().join("post.json"))?;
            let vector: Vec<f32> = m["vector"].as_array()?.iter().filter_map(Value::as_f64).map(|x| x as f32).collect();
            Some(Kept {
                code: p["code"].as_str()?.to_owned(),
                username: p["user"]["username"].as_str().unwrap_or_default().to_owned(),
                caption: p["caption"].as_str().unwrap_or_default().to_owned(),
                vector,
            })
        })
        .collect()
}

/// The kept posts nearest to `v`, best first, leaving out the post `except`.
pub(crate) fn nearest<'a>(v: &[f32], all: &'a [Kept], except: Option<&str>, n: usize) -> Vec<(f32, &'a Kept)> {
    let mut scored: Vec<(f32, &Kept)> = all.iter().filter(|k| Some(k.code.as_str()) != except).map(|k| (cosine(v, &k.vector), k)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(n);
    scored
}

/// How close `v` is to the collection: the mean cosine of its [`TOP_K`] nearest kept posts.
pub(crate) fn interest(v: &[f32], all: &[Kept], except: Option<&str>) -> f32 {
    let near = nearest(v, all, except, TOP_K);
    if near.is_empty() {
        0.0
    } else {
        near.iter().map(|(s, _)| s).sum::<f32>() / near.len() as f32
    }
}

/// The interest above the collection's own background: [`interest`] minus the mean cosine of `v` to every kept post.
/// e5's cosines sit in a narrow band (2026-11-26: 0.86–0.88 for words the collection barely holds, 0.88 for a post with
/// close siblings), so the raw mean does not separate; the lift over the background does.
pub(crate) fn lift(v: &[f32], all: &[Kept], except: Option<&str>) -> f32 {
    let others: Vec<f32> = all.iter().filter(|k| Some(k.code.as_str()) != except).map(|k| cosine(v, &k.vector)).collect();
    if others.is_empty() {
        return 0.0;
    }
    interest(v, all, except) - others.iter().sum::<f32>() / others.len() as f32
}

/// The folders of kept posts without a vector of [`MODEL`], with their texts.
fn todo(posts: &Path) -> Vec<(PathBuf, String)> {
    std::fs::read_dir(posts)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|d| read_json(&d.join(VEC_FILE)).is_none_or(|m| m["model"] != MODEL))
        .filter_map(|d| {
            let p = read_json(&d.join("post.json"))?;
            let kb = read_json(&d.join("kb.json"));
            Some((d, text_of(&p, kb.as_ref())))
        })
        .collect()
}

/// `/instagram meaning`: gives every kept post without one its vector.
pub(crate) fn meaning_run(app: &AppHandle, posts: &Path) -> String {
    let work = todo(posts);
    let total = work.len();
    let mut written = 0usize;
    for batch in work.chunks(BATCH) {
        crate::progress::step(app, "instagram", format!("Reading the meaning of the kept posts: {written} of {total}"));
        let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
        let vectors = match crate::meaning::passage_vectors(texts) {
            Ok(v) => v,
            Err(why) => return format!("The meaning of the kept posts stopped after {written} of {total}: {why}."),
        };
        for ((dir, _), v) in batch.iter().zip(vectors) {
            let body = json!({"model": MODEL, "vector": v, "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)});
            if std::fs::write(dir.join(VEC_FILE), serde_json::to_vec(&body).unwrap_or_default()).is_ok() {
                written += 1;
            }
        }
    }
    let all = kept_vectors(posts);
    format!("Meaning of the kept Instagram posts: {written} given a vector now; {} have one ({MODEL}). /instagram similar <code | words> finds the nearest.", all.len())
}

/// `/instagram similar <code | words>`: the kept posts nearest to a kept post, or to words.
pub(crate) fn similar_run(posts: &Path, arg: &str) -> String {
    let all = kept_vectors(posts);
    if all.is_empty() {
        return "No kept post has its meaning yet: /instagram meaning computes it.".to_owned();
    }
    let (v, except, what) = match all.iter().find(|k| k.code == arg) {
        Some(k) => (k.vector.clone(), Some(arg), format!("post {arg} by {}", k.username)),
        None => match crate::meaning::query_vector(arg) {
            Ok(v) => (v, None, format!("\"{arg}\"")),
            Err(why) => return format!("The words could not be read: {why}."),
        },
    };
    let mut out = format!(
        "Kept posts nearest to {what} (cosine; interest {:.3}, the mean of its {TOP_K} nearest; lift {:.3} over the mean of all {} kept posts):",
        interest(&v, &all, except),
        lift(&v, &all, except),
        all.len()
    );
    for (s, k) in nearest(&v, &all, except, 8) {
        let line: String = k.caption.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(90).collect();
        out.push_str(&format!("\n{s:.3} {} by {}: {line}", k.code, k.username));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_carries_author_entry_and_caption() {
        let post = json!({"user": {"username": "ana", "full_name": "Ana"}, "caption": "S3 multipart upload"});
        let kb = json!({"categories": ["tech", "education"], "hook": "system design", "key_points": ["chunks", "presigned"]});
        let t = text_of(&post, Some(&kb));
        for w in ["@ana", "tech, education", "system design", "presigned", "S3 multipart"] {
            assert!(t.contains(w), "{w} in {t}");
        }
        assert!(text_of(&json!({"caption": "x".repeat(5000)}), None).chars().count() <= CHARS);
    }

    #[test]
    fn nearest_and_interest_rank_by_cosine() {
        let k = |code: &str, v: Vec<f32>| Kept { code: code.into(), username: "u".into(), caption: String::new(), vector: v };
        let all = vec![k("a", vec![1.0, 0.0]), k("b", vec![0.9, 0.1]), k("c", vec![0.0, 1.0])];
        let near = nearest(&[1.0, 0.0], &all, Some("a"), 2);
        assert_eq!(near.iter().map(|(_, k)| k.code.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
        assert!(interest(&[1.0, 0.0], &all, None) > interest(&[0.0, 1.0], &all[..2], None));
        let mut many = vec![k("n1", vec![1.0, 0.0]), k("n2", vec![0.95, 0.05])];
        many.extend((0..10).map(|i| k(&format!("f{i}"), vec![0.0, 1.0])));
        assert!(lift(&[1.0, 0.0], &many, None) > 0.0, "nearer than the background");
        assert!(lift(&[0.0, 1.0], &many, None).abs() < 0.2, "a post like most of the collection lifts little");
    }
}
