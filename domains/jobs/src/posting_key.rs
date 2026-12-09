//! The canonical key of a job posting: one pure function of company, title and address, so the same posting seen twice
//! (two runs, two truncations, two sources) is stored once.
//!
//! Absorbed from ai-job-search `tools/job_key.py` at commit 98dbac6 (github.com/ai-job-search-dev/ai-job-search,
//! MIT License, Copyright (c) 2026 Mads Lorentzen); the tests below are that file's `tests/test_job_key.py` values.
//! The operator asked for the repository's logic to become part of Casement's flow (Codex session 01a231a0,
//! 2026-12-02 09:33): this is the key every later stage (seen postings, ranking, applications) is stored under.
//!
//! Deviations from the Python original, named here so the parity claim stays honest:
//! - "Is this letter Latin" is the Unicode script property (`unicode-script`), where the original reads the start of the
//!   character's Unicode name ("LATIN ..."). After NFKD the two agree on every letter the tests use; a letter whose
//!   name does not start with LATIN but whose script is Latin (none known among real company or job titles) would be
//!   judged not lossy here and lossy there.
//! - A letter is `char::is_alphabetic` (the Alphabetic property), where the original uses `str.isalpha` (categories
//!   L*). They differ on a few marks and letter-like numbers (Roman numeral characters), which NFKD mostly removes.
//! - The portal id is the first run of six or more ASCII digits; the original's `\d` also matches other scripts' decimal
//!   digits, which a posting address does not carry.

use sha1::{Digest, Sha1};
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script, UnicodeScript};

const COMPANY_MAX: usize = 40;
const TITLE_MAX: usize = 60;
const HASH_LEN: usize = 6;
const ID_DIGITS: usize = 6;

/// Latin letters with no NFKD decomposition, which the ASCII fold would otherwise drop ("Ørsted" keyed as "rsted").
/// The original's table (Unidecode 1.4.0 values); "å" is absent on purpose: it decomposes to "a" plus a ring.
const LATIN_FOLD: &[(char, &str)] = &[
    ('ø', "o"),
    ('Ø', "O"),
    ('æ', "ae"),
    ('Æ', "AE"),
    ('œ', "oe"),
    ('Œ', "OE"),
    ('ß', "ss"),
    ('ẞ', "SS"),
    ('þ', "th"),
    ('Þ', "TH"),
    ('ð', "d"),
    ('Ð', "D"),
    ('đ', "d"),
    ('Đ', "D"),
    ('ł', "l"),
    ('Ł', "L"),
    ('ı', "i"),
    ('ħ', "h"),
    ('Ħ', "H"),
    ('ĸ', "k"),
    ('ŋ', "ng"),
    ('Ŋ', "NG"),
    ('ŧ', "t"),
    ('Ŧ', "T"),
];

/// The first six hex digits of the SHA-1 of `text`.
fn digest(text: &str) -> String {
    Sha1::digest(text.as_bytes()).iter().take(HASH_LEN / 2).map(|b| format!("{b:02x}")).collect()
}

/// A lowercase ASCII slug: letters and digits, every other run one hyphen, none at either end. A name in a non-Latin
/// script reduces to the empty string, on purpose.
pub fn slugify(text: &str) -> String {
    let mut ascii = String::with_capacity(text.len());
    // The fold runs after NFKD, so a letter that decomposes into a table letter plus a mark ("ǿ") is folded too.
    for ch in text.nfkd() {
        if let Some((_, folded)) = LATIN_FOLD.iter().find(|(from, _)| *from == ch) {
            ascii.push_str(folded);
        } else if ch == '+' {
            // "C++", "C#" and "C" keep distinct keys.
            ascii.push_str("plus");
        } else if ch == '#' {
            ascii.push_str("sharp");
        } else if ch.is_ascii() {
            ascii.push(ch.to_ascii_lowercase());
        }
    }
    let mut slug = String::with_capacity(ascii.len());
    let mut gap = false;
    for ch in ascii.to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(ch);
        } else {
            gap = true;
        }
    }
    slug
}

/// True when the ASCII fold dropped letters of another script, so the slug under-identifies the name: "Сбер AI" and
/// "Яндекс AI" both fold to "ai".
fn lost_letters(text: &str) -> bool {
    text.nfkd().any(|ch| !ch.is_ascii() && ch.is_alphabetic() && ch.script() != Script::Latin)
}

/// The slug cut to `limit`, with a hash of the whole slug appended when it is cut: two runs never cut one title at two
/// points, and two long titles never share a key.
fn cap(slug: String, limit: usize) -> String {
    if slug.len() <= limit {
        return slug;
    }
    // The slug is ASCII, so a byte index is a character index.
    format!("{}-{}", slug[..limit].trim_end_matches('-'), digest(&slug))
}

/// The first run of six or more ASCII digits in `url`: the portal's own numeric id of the posting.
fn portal_id(url: &str) -> Option<&str> {
    let bytes = url.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if bytes[start].is_ascii_digit() {
            let end = bytes[start..].iter().position(|b| !b.is_ascii_digit()).map_or(bytes.len(), |n| start + n);
            if end - start >= ID_DIGITS {
                return Some(&url[start..end]);
            }
            start = end;
        } else {
            start += 1;
        }
    }
    None
}

/// The canonical key of one posting: `<company-slug>_<title-slug>`.
pub fn make_key(company: &str, title: &str, url: &str) -> String {
    let mut company_slug = cap(slugify(company), COMPANY_MAX);
    if company_slug.is_empty() || lost_letters(company) {
        let name: String = caseless::default_case_fold_str(company.trim()).nfc().collect();
        // An absent name stays unknown; a non-Latin name still has an identity, and a mixed-script name keeps its Latin
        // fragment as a readable prefix while the hash carries the identity.
        company_slug = if name.is_empty() {
            "unknown-company".to_owned()
        } else if company_slug.is_empty() {
            format!("company-{}", digest(&name))
        } else {
            format!("{company_slug}-{}", digest(&name))
        };
    }
    let mut title_slug = cap(slugify(title), TITLE_MAX);
    if title_slug.is_empty() || lost_letters(title) {
        let fragment = title_slug;
        title_slug = if let Some(id) = portal_id(url) {
            if fragment.is_empty() {
                id.to_owned()
            } else {
                format!("{fragment}-{id}")
            }
        } else {
            // The address is the posting's identity when there is one; a title alone moves when a portal re-lists the
            // posting with its title changed.
            let hashed = digest(if url.is_empty() { title } else { url });
            if !fragment.is_empty() {
                format!("{fragment}-{hashed}")
            } else {
                let basis = slugify(if title.is_empty() { url } else { title });
                if basis.is_empty() {
                    format!("untitled-{hashed}")
                } else {
                    basis
                }
            }
        };
    }
    format!("{company_slug}_{title_slug}")
}

fn is_slug_part(part: &str) -> bool {
    let mut chars = part.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Safe as a key and as a folder name: slug characters on either side of exactly one underscore.
pub fn is_canonical(key: &str) -> bool {
    key.split_once('_').is_some_and(|(company, title)| is_slug_part(company) && is_slug_part(title))
}

/// An old three-part `company_title_location` key: harmless, but not what `make_key` produces, so a later run would
/// store the same posting a second time.
pub fn is_legacy_shape(key: &str) -> bool {
    key.matches('_').count() > 1 && key.split('_').filter(|p| !p.is_empty()).all(is_slug_part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_strips_what_breaks_a_path() {
        assert_eq!(slugify("Acme Corp"), "acme-corp");
        assert_eq!(slugify("Ops Consulting, LLC"), "ops-consulting-llc");
        assert_eq!(slugify("Penetration Tester / Red Teamer"), "penetration-tester-red-teamer");
        assert_eq!(slugify("Junior Cybersecurity Analyst (OT/IoT)"), "junior-cybersecurity-analyst-ot-iot");
        assert_eq!(slugify("시큐리온"), "");
        assert_eq!(slugify("Код Безопасности"), "");
        assert_eq!(slugify(""), "");
        assert_eq!(slugify("-"), "");
        assert_eq!(slugify("C++ / C# / C"), "cplusplus-csharp-c");
    }

    #[test]
    fn key_shape_and_determinism() {
        let key = make_key("Acme Corp", "SOC Analyst (L2)", "");
        assert_eq!(key, "acme-corp_soc-analyst-l2"); // gitleaks:allow (a posting key, not a credential)
        assert!(is_canonical(&key));
        let title = "Cyber Intelligence Center Security Analyst with an unusually long title";
        assert_eq!(make_key("Deloitte", title, ""), make_key("Deloitte", title, ""));
    }

    #[test]
    fn long_titles_never_collide_after_truncation() {
        let a = make_key("Deloitte", "Cyber Intelligence Center Security Analyst with trailing text A", "");
        let b = make_key("Deloitte", "Cyber Intelligence Center Security Analyst with trailing text B", "");
        assert_ne!(a, b);
    }

    #[test]
    fn cap_at_the_limit_and_one_past_it() {
        let at = "a".repeat(TITLE_MAX);
        assert_eq!(cap(at.clone(), TITLE_MAX), at);
        let past = "a".repeat(TITLE_MAX + 1);
        let capped = cap(past.clone(), TITLE_MAX);
        assert_eq!(capped, format!("{at}-{}", digest(&past)));
        assert_eq!(capped.len(), TITLE_MAX + 1 + HASH_LEN);
    }

    #[test]
    fn non_latin_title_falls_back_to_the_portal_id() {
        let key = make_key("SecuriON", "안드로이드 앱(악성코드) 분석가 채용", "https://kr.linkedin.com/jobs/view/x-4461771225");
        assert_eq!(key, "securion_4461771225"); // gitleaks:allow (a posting key, not a credential)
        let key = make_key("SecuriON", "안드로이드 앱 분석가", "");
        assert!(is_canonical(&key));
        assert_ne!(key, "securion_");
        let key = make_key("Код Безопасности", "Malware Analytic", "");
        assert!(is_canonical(&key));
        assert!(!key.starts_with('_'));
    }

    #[test]
    fn one_address_keeps_one_key_when_a_non_latin_title_is_relisted() {
        let url = "https://freehire.me/jobs/inzhener-ooo-chen-hlk3qjfg";
        let first = make_key("ООО Чен", "Инженер", url);
        assert!(is_canonical(&first));
        assert_eq!(first, make_key("ООО Чен", "инженер", url));
        assert_eq!(first, make_key("ООО Чен", "Инженер-механик", url));
        let other = make_key("ООО Чен", "Инженер", "https://freehire.me/jobs/inzhener-mup-g-khabarovska-tep");
        assert_ne!(first, other);
    }

    #[test]
    fn mixed_script_names_keep_their_identity() {
        let a = make_key("Яндекс", "Программист 1С", "https://freehire.me/jobs/programmist-1s-aaa");
        let b = make_key("Яндекс", "Аналитик 1С", "https://freehire.me/jobs/analitik-1s-bbb");
        assert_ne!(a, b);
        assert!(is_canonical(&a) && is_canonical(&b));
        let a = make_key("ООО Чен", "Python-разработчик", "https://freehire.me/jobs/python-razrabotchik-x1");
        let b = make_key("ООО Чен", "Python-аналитик", "https://freehire.me/jobs/python-analitik-x2");
        assert_ne!(a, b);
        assert!(a.split_once('_').unwrap().1.starts_with("python-"));
        assert_eq!(make_key("Acme", "Инженер 1 категории", "https://kr.linkedin.com/jobs/view/x-4461771225"), "acme_1-4461771225");
        let a = make_key("Сбер AI", "ML Engineer", "https://example.com/1");
        let b = make_key("Яндекс AI", "ML Engineer", "https://example.com/2");
        assert_ne!(a, b);
        assert!(a.starts_with("ai-") && b.starts_with("ai-"));
        let c = make_key("сбер ai", "ML Engineer", "https://example.com/2");
        assert_eq!(a.split_once('_').unwrap().0, c.split_once('_').unwrap().0);
    }

    #[test]
    fn empty_title_keeps_its_address_key() {
        assert_eq!(make_key("Acme", "", "https://example.com/jobs/abc-xyz"), "acme_https-example-com-jobs-abc-xyz");
        assert!(make_key("Acme", "", "").starts_with("acme_untitled-"));
    }

    #[test]
    fn latin_letters_fold_without_loss() {
        assert_eq!(make_key("Zürich Versicherung", "Ingénieur ﬁnance", ""), "zurich-versicherung_ingenieur-finance");
        assert_eq!(make_key("Ørsted A/S", "Senior Engineer", ""), "orsted-a-s_senior-engineer");
        assert_eq!(make_key("Mærsk", "Søfarende", ""), "maersk_sofarende");
        assert_ne!(make_key("Ærø", "Pilot", ""), make_key("Rø", "Pilot", ""));
        assert_eq!(slugify("Ærø"), "aero");
        assert_eq!(slugify("Århus"), "arhus");
        assert_eq!(slugify("A\u{30a}rhus"), "arhus");
        assert_eq!(slugify("é"), "e");
        assert_eq!(slugify("Kılıç"), "kilic");
        assert_eq!(slugify("ǿ"), "o");
        assert_eq!(slugify("Ǿ"), "o");
        for (ch, folded) in LATIN_FOLD {
            assert_eq!(slugify(&format!("x{ch}y")), format!("x{}y", folded.to_lowercase()), "{ch}");
        }
    }

    #[test]
    fn company_fallback() {
        let keys: Vec<String> =
            ["腾讯", "阿里巴巴", ""].iter().map(|c| make_key(c, "Software Engineer", "https://example.com/jobs/123456")).collect();
        assert_ne!(keys[0], keys[1]);
        assert_ne!(keys[1], keys[2]);
        assert_ne!(keys[0], keys[2]);
        assert!(keys.iter().all(|k| is_canonical(k)));
        for (first, second) in [("КОМПАНИЯ", "компания"), ("ガンホー", "カ\u{3099}ンホー")] {
            assert_eq!(
                make_key(first, "Software Engineer", "https://example.com/jobs/123456"),
                make_key(second, "Software Engineer", "https://example.com/jobs/654321"),
                "{first} / {second}"
            );
        }
        assert_eq!(make_key("", "Software Engineer", "https://example.com/jobs/123456"), "unknown-company_software-engineer");
        assert_eq!(make_key("  ", "Software Engineer", "https://example.com/jobs/123456"), "unknown-company_software-engineer");
        assert_eq!(make_key("Acme Corp", "Software Engineer", "https://example.com/jobs/123456"), "acme-corp_software-engineer");
    }

    #[test]
    fn canonical_and_legacy_shapes() {
        assert!(is_canonical("acme-corp_soc-analyst"));
        for bad in [
            "deloitte_junior-cybersecurity-analyst-(ot/iot)",
            "neverhack-estonia_penetration-tester-/-red-teamer",
            "ops-consulting,-llc_malware-analyst",
            "",
            "securion_",
            "_",
            "a_b_c",
        ] {
            assert!(!is_canonical(bad), "{bad:?}");
        }
        assert!(is_legacy_shape("nviso-security_soc-analyst_athens"));
        assert!(!is_legacy_shape("deloitte_junior-cybersecurity-analyst-(ot/iot)"));
        assert!(!is_legacy_shape("acme_soc"));
    }

    /// Exact keys printed by the original (`python -I tools/job_key.py --company … --title … [--url …]` at 98dbac6,
    /// 2026-12-02): the hashes, the case fold and the truncation agree byte for byte, not only in shape.
    #[test]
    fn same_keys_as_the_original() {
        assert_eq!(make_key("Сбер AI", "ML Engineer", "https://example.com/1"), "ai-d35210_ml-engineer");
        assert_eq!(make_key("ООО Чен", "Инженер", "https://freehire.me/jobs/inzhener-ooo-chen-hlk3qjfg"), "company-3dc110_untitled-e9df22");
        assert_eq!(
            make_key("Deloitte", "Cyber Intelligence Center Security Analyst with trailing text A", ""),
            "deloitte_cyber-intelligence-center-security-analyst-with-trailing-tex-5c2f84"
        );
        assert_eq!(make_key("ガンホー", "Software Engineer", ""), "company-2535d9_software-engineer");
        assert_eq!(make_key("Straße AG", "Ingeniør (m/w/d) für Grüne Energie", ""), "strasse-ag_ingenior-m-w-d-fur-grune-energie");
    }

    #[test]
    fn portal_id_edges() {
        assert_eq!(portal_id("https://x/12345"), None);
        assert_eq!(portal_id("https://x/123456"), Some("123456"));
        assert_eq!(portal_id("https://x/12-1234567-9"), Some("1234567"));
        assert_eq!(portal_id(""), None);
    }
}
