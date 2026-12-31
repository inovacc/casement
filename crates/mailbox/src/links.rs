//! What an inventory of the mail reads of a message: who sent it, its date, and the addresses its bodies link to. The text is
//! only searched for addresses; nothing else of it is given back.

use mail_parser::MessageParser;

/// The sender, the date and the links of one message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Linked {
    /// The sender's address in lower case; empty when it has none.
    pub from_address: String,
    /// Its `Date`, UNIX seconds.
    pub at: Option<i64>,
    /// The links of its HTML and the web addresses written in its text, repeated ones too.
    pub links: Vec<String>,
}

/// Reads one message's RFC 822 source. `None` when it cannot be parsed.
pub fn linked(source: &[u8]) -> Option<Linked> {
    let message = MessageParser::new().parse(source)?;
    let mut links = Vec::new();
    for html in message.html_bodies() {
        hrefs(&html, &mut links);
    }
    for text in message.text_bodies() {
        links.extend(links_in(&text));
    }
    let from_address = message.from().and_then(|f| f.first()).and_then(|m| m.address().map(str::to_ascii_lowercase));
    Some(Linked { from_address: from_address.unwrap_or_default(), at: message.date().map(|d| d.to_timestamp()), links })
}

/// The `http` and `https` addresses written in `text`, each up to the first space, quote, bracket, comma or semicolon.
pub fn links_in(text: &str) -> Vec<String> {
    let ends = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | '|' | ',' | ';');
    text.split(ends)
        .filter_map(|word| {
            let colon = word.find("://")?;
            let is = |scheme: &&str| {
                colon.checked_sub(scheme.len()).and_then(|start| word.get(start..colon)).is_some_and(|w| w.eq_ignore_ascii_case(scheme))
            };
            let scheme = ["https", "http"].into_iter().find(is)?;
            Some(word[colon - scheme.len()..].trim_end_matches(['.', ':', '!', '?']).to_owned())
        })
        .collect()
}

/// Adds the `href` of every `<a>` and `<area>` of `html`, as written but for `&amp;`.
fn hrefs(html: &str, out: &mut Vec<String>) {
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let end = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let (name, after) = rest.split_at(end);
        if name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("area") {
            rest = attributes(after, out);
        }
    }
}

/// Reads one tag's attributes, adds its `href`, and gives what follows its `>`.
fn attributes<'a>(mut rest: &'a str, out: &mut Vec<String>) -> &'a str {
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let Some(first) = rest.chars().next() else { return rest };
        if first == '>' {
            return &rest[1..];
        }
        // The first character is of the name whatever it is, so every turn moves on.
        let ends = |c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/');
        let end = rest[first.len_utf8()..].find(ends).map_or(rest.len(), |at| at + first.len_utf8());
        let (name, after) = rest.split_at(end);
        let after = after.trim_start();
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            rest = after;
            continue;
        };
        let (value, next) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            _ => value.split_at(value.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(value.len())),
        };
        if name.eq_ignore_ascii_case("href") {
            out.push(value.trim().replace("&amp;", "&"));
        }
        rest = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hrefs_of(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        hrefs(html, &mut out);
        out
    }

    #[test]
    fn the_links_of_a_page_are_its_hrefs_however_they_are_written() {
        let html = "<p><A class=x HREF = \"https://one.example/a?b=1&amp;c=2\">one</A> <a href='http://two.example'>two</a>\
            <a\n href=https://three.example/x>three</a><area shape=rect href=\"mailto:x@four.example\"/>\
            <abbr href=\"https://no.example\">no</abbr><img src=\"https://pixel.example/i.gif\"><a name=here>no link</a></p>";
        assert_eq!(
            hrefs_of(html),
            ["https://one.example/a?b=1&c=2", "http://two.example", "https://three.example/x", "mailto:x@four.example"]
        );
    }

    #[test]
    fn a_broken_page_ends_and_gives_what_it_had() {
        for (html, links) in [
            ("", vec![]),
            ("<", vec![]),
            ("<a", vec![]),
            ("<a =", vec![]),
            ("<a = = href", vec![]),
            ("<a href", vec![]),
            ("<a href=", vec![""]),
            ("<a href=\"https://one.example", vec!["https://one.example"]),
            ("<a é=1 href=https://one.example>", vec!["https://one.example"]),
        ] {
            assert_eq!(hrefs_of(html), links, "{html}");
        }
    }

    #[test]
    fn the_addresses_of_a_text_are_found_inside_its_words() {
        let text =
            "See https://one.example/a. (HTTP://Two.example) link:https://three.example, x://no, ://no, ahttp or <https://four.example>;";
        assert_eq!(links_in(text), ["https://one.example/a", "HTTP://Two.example", "https://three.example", "https://four.example"]);
        assert!(links_in("").is_empty());
    }

    #[test]
    fn a_message_gives_its_sender_its_date_and_the_links_of_both_bodies() {
        let source = b"From: Shop <News@Mail.Shop.example>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/alternative; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/plain\r\n\r\nGo to https://text.example\r\n\
--B\r\nContent-Type: text/html\r\n\r\n<a href=\"https://html.example/x\">Go</a>\r\n--B--\r\n";
        let read = linked(source).unwrap();
        assert_eq!((read.from_address.as_str(), read.at), ("news@mail.shop.example", Some(1_795_168_800)));
        assert_eq!(read.links, ["https://html.example/x", "https://text.example"]);
    }
}
