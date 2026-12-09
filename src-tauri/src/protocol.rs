//! The engine's developer protocol, read: the JSON the observer (`observer.rs`) receives, turned into the plain shapes the
//! site map's library takes (`lumi::sitemap::observe`, PROPOSED, `spec/26` sections 29.6 and 29.7).
//!
//! Pure: no webview, no Tauri type, no I/O. What is read here is the page's, so it is read in memory and the parts the
//! map never keeps are dropped at once: a header value other than the content type, a response body (the protocol events
//! used here carry none), the `value` attribute of a field, the text of a label.
//!
//! The JSON comes from a hostile page, so every reading is bounded and says when a bound cut it: an event larger than
//! [`MAX_EVENT_JSON`] or with an address over [`MAX_URL`] or with no method is ignored and counted; a document is walked
//! without recursion, to [`MAX_DEPTH`] levels, [`MAX_NODES`] nodes, [`MAX_FORMS`] forms and the library's `MAX_FIELDS` fields a form.
//!
//! The nesting limit of `serde_json`: its parser stops at 128 levels of JSON, and one level of the DOM costs two (a node object
//! and its `children` array), so a page nested about 60 elements deep, which is ordinary, did not parse and its forms were lost.
//! The document is therefore parsed with that limit lifted (the crate's feature `unbounded_depth`, in `Cargo.toml`), after
//! [`json_depth_within`] has counted the nesting of the text in one pass and refused what is deeper than [`MAX_JSON_DEPTH`].

use lumi::sitemap::observe::{Control, Form, FormField, Request, MAX_BODY_BYTES, MAX_FIELDS};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

/// The most controls one snapshot keeps.
pub const MAX_CONTROLS: usize = 500;
/// The most forms one snapshot keeps.
pub const MAX_FORMS: usize = 100;
/// A control name longer than this is cut.
const MAX_NAME: usize = 200;
/// An event whose JSON is larger than this is ignored without being parsed.
pub const MAX_EVENT_JSON: usize = MAX_BODY_BYTES + 64 * 1024;
/// A request address longer than this is ignored.
pub const MAX_URL: usize = 8 * 1024;
/// The most nodes of one document or accessibility tree that are visited.
pub const MAX_NODES: usize = 200_000;
/// The deepest DOM level that is walked.
pub const MAX_DEPTH: usize = 256;
/// The deepest JSON nesting that is parsed: two levels for each DOM level, and a few for the envelope.
pub const MAX_JSON_DEPTH: usize = 2 * MAX_DEPTH + 16;

/// One network event the observer queued: what a request or a response said, nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetEvent {
    /// `Network.requestWillBeSent`.
    Will { id: String, url: String, method: String, content_type: Option<String>, body: Option<String> },
    /// `Network.responseReceived`.
    Response { id: String, status: Option<u16>, content_type: Option<String> },
}

/// What reading one event gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Parse {
    /// An event to queue.
    Event(NetEvent),
    /// Nothing to keep and nothing wrong: an event this does not read, or a request that is not a web address (`data:`, `blob:`).
    Skipped,
    /// An event that could not be read or went past a bound: counted as ignored.
    Ignored,
}

/// What a snapshot's reading gave, and which bounds cut it (empty when none did).
#[derive(Debug)]
pub struct Read<T> {
    pub items: Vec<T>,
    pub cut: Vec<String>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self { items: Vec::new(), cut: Vec::new() }
    }
}

fn web_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// One event of the protocol by name.
pub fn parse_event(name: &str, json: &str) -> Parse {
    if name != "Network.requestWillBeSent" && name != "Network.responseReceived" {
        return Parse::Skipped;
    }
    if json.len() > MAX_EVENT_JSON {
        return Parse::Ignored;
    }
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Parse::Ignored };
    let Some(id) = v.get("requestId").and_then(Value::as_str) else { return Parse::Ignored };
    let id = id.to_owned();
    if name == "Network.responseReceived" {
        let Some(response) = v.get("response") else { return Parse::Ignored };
        let status = response.get("status").and_then(Value::as_f64).and_then(|s| u16::try_from(s as i64).ok());
        let content_type = response.get("mimeType").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_owned);
        return Parse::Event(NetEvent::Response { id, status, content_type });
    }
    let Some(request) = v.get("request") else { return Parse::Ignored };
    let Some(url) = request.get("url").and_then(Value::as_str) else { return Parse::Ignored };
    if url.len() > MAX_URL {
        return Parse::Ignored;
    }
    if !web_url(url) {
        return Parse::Skipped;
    }
    let Some(method) = request.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()) else { return Parse::Ignored };
    // Only the content type is read from the headers; every other header value is never looked at.
    let content_type = request
        .get("headers")
        .and_then(Value::as_object)
        .and_then(|h| h.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")))
        .and_then(|(_, v)| v.as_str())
        .map(str::to_owned);
    let body = request.get("postData").and_then(Value::as_str).filter(|b| b.len() <= MAX_BODY_BYTES).map(str::to_owned);
    Parse::Event(NetEvent::Will { id, url: url.to_owned(), method: method.to_owned(), content_type, body })
}

/// The requests of a look, each with its response's status and content type when that response was seen. A response with
/// no request seen (the page asked before the observer was attached) is not a request here. A redirect repeats the id: the
/// later request is its own.
pub fn join(events: &[NetEvent]) -> Vec<Request> {
    let mut out: Vec<Request> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for e in events {
        match e {
            NetEvent::Will { id, url, method, content_type, body } => {
                index.insert(id, out.len());
                out.push(Request {
                    url: url.clone(),
                    method: method.clone(),
                    status: None,
                    content_type: None,
                    request_content_type: content_type.clone(),
                    body: body.clone(),
                    after_vault_fill: false,
                    sent_by_lumi: false,
                });
            }
            NetEvent::Response { id, status, content_type } => {
                if let Some(&i) = index.get(id.as_str()) {
                    out[i].status = *status;
                    out[i].content_type.clone_from(content_type);
                }
            }
        }
    }
    out
}

/// Whether the nesting of the JSON text, counted over its brackets outside strings, stays within `limit`. One pass, no recursion.
pub fn json_depth_within(json: &str, limit: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for b in json.bytes() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > limit {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// Parses a document's JSON with the recursion limit lifted, once its nesting is known to be within [`MAX_JSON_DEPTH`].
fn parse_deep(json: &str) -> Result<Value, String> {
    if !json_depth_within(json, MAX_JSON_DEPTH) {
        return Err(format!("the JSON is nested deeper than {MAX_JSON_DEPTH} levels and was not read"));
    }
    let mut de = serde_json::Deserializer::from_str(json);
    de.disable_recursion_limit();
    let value = Value::deserialize(&mut de).map_err(|e| format!("the JSON did not parse ({e})"))?;
    de.end().map_err(|e| format!("the JSON did not parse ({e})"))?;
    Ok(value)
}

fn attrs(node: &Value) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(list) = node.get("attributes").and_then(Value::as_array) {
        for pair in list.chunks(2) {
            if let [Value::String(k), Value::String(v)] = pair {
                m.insert(k.to_ascii_lowercase(), v.clone());
            }
        }
    }
    m
}

fn children(node: &Value) -> impl Iterator<Item = &Value> {
    ["children", "shadowRoots"]
        .into_iter()
        .filter_map(|k| node.get(k).and_then(Value::as_array))
        .flatten()
        .chain(node.get("contentDocument"))
}

/// The forms of `DOM.getDocument` (depth -1): action, method, encoding and the named fields; never a value. Walked without
/// recursion, in document order; `cut` says which bound stopped the reading.
pub fn parse_forms(json: &str) -> Read<Form> {
    let mut out: Read<Form> = Read::default();
    let doc = match parse_deep(json) {
        Ok(v) => v,
        Err(why) => {
            out.cut.push(format!("document: {why}"));
            return out;
        }
    };
    let Some(root) = doc.get("root") else {
        out.cut.push("document: no root".to_owned());
        return out;
    };
    let (mut visited, mut nodes_cut, mut depth_cut, mut forms_cut, mut fields_cut) = (0usize, false, false, false, false);
    // (node, depth, the form it is inside)
    let mut stack: Vec<(&Value, usize, Option<usize>)> = vec![(root, 0, None)];
    while let Some((node, depth, owner)) = stack.pop() {
        if visited >= MAX_NODES {
            nodes_cut = true;
            break;
        }
        visited += 1;
        let tag = node.get("nodeName").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
        let mut inside = owner;
        if tag == "FORM" {
            if out.items.len() >= MAX_FORMS {
                forms_cut = true;
                continue;
            }
            let a = attrs(node);
            out.items.push(Form {
                action: a.get("action").cloned().unwrap_or_default(),
                method: a.get("method").cloned().unwrap_or_default().to_ascii_uppercase(),
                encoding: a.get("enctype").cloned().unwrap_or_default(),
                fields: Vec::new(),
                has_password: false,
            });
            inside = Some(out.items.len() - 1);
        } else if let Some(f) = owner {
            let a = attrs(node);
            let type_ = match tag.as_str() {
                "INPUT" => Some(a.get("type").map_or("text", String::as_str).to_ascii_lowercase()),
                "SELECT" => Some("select".to_owned()),
                "TEXTAREA" => Some("textarea".to_owned()),
                _ => None,
            };
            if let Some(type_) = type_ {
                let form = &mut out.items[f];
                if type_ == "password" {
                    form.has_password = true;
                }
                // A button is an act, not a field; the `value` attribute is never read.
                let named = a.get("name").filter(|n| !n.is_empty() && !matches!(type_.as_str(), "submit" | "button" | "reset" | "image"));
                if let Some(name) = named {
                    if form.fields.len() >= MAX_FIELDS {
                        fields_cut = true;
                    } else {
                        form.fields.push(FormField { name: name.clone(), type_, required: a.contains_key("required") });
                    }
                }
            }
        }
        let kids: Vec<&Value> = children(node).collect();
        if depth >= MAX_DEPTH {
            depth_cut |= !kids.is_empty();
            continue;
        }
        stack.extend(kids.into_iter().rev().map(|k| (k, depth + 1, inside)));
    }
    for (cut, why) in [
        (nodes_cut, format!("more than {MAX_NODES} nodes: the rest of the document was not read")),
        (depth_cut, format!("nested deeper than {MAX_DEPTH} levels: what is below was not read")),
        (forms_cut, format!("more than {MAX_FORMS} forms: the rest were not kept")),
        (fields_cut, format!("a form with more than {MAX_FIELDS} fields: the rest were not kept")),
    ] {
        if cut {
            out.cut.push(format!("document: {why}"));
        }
    }
    out
}

/// The roles of the controls the map keeps.
const CONTROL_ROLES: [&str; 16] = [
    "button",
    "link",
    "checkbox",
    "radio",
    "combobox",
    "textbox",
    "searchbox",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "switch",
    "slider",
    "spinbutton",
    "listbox",
    "treeitem",
];

/// The controls of `Accessibility.getFullAXTree`: role and own name, in document order, ignored nodes and nameless ones left
/// out. The expanded state the tree carries is not kept: the library's `Control` has no member for it.
pub fn parse_controls(json: &str) -> Read<Control> {
    let mut out: Read<Control> = Read::default();
    let v = match parse_deep(json) {
        Ok(v) => v,
        Err(why) => {
            out.cut.push(format!("accessibility tree: {why}"));
            return out;
        }
    };
    let nodes = v.get("nodes").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if nodes.len() > MAX_NODES {
        out.cut.push(format!("accessibility tree: more than {MAX_NODES} nodes: the rest were not read"));
    }
    for node in nodes.iter().take(MAX_NODES) {
        if node.get("ignored").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let role = node.pointer("/role/value").and_then(Value::as_str).unwrap_or("");
        let name = node.pointer("/name/value").and_then(Value::as_str).unwrap_or("").trim();
        if !CONTROL_ROLES.contains(&role) || name.is_empty() {
            continue;
        }
        if out.items.len() >= MAX_CONTROLS {
            out.cut.push(format!("accessibility tree: more than {MAX_CONTROLS} controls: the rest were not kept"));
            break;
        }
        let name: String = name.chars().take(MAX_NAME).collect();
        out.items.push(Control { role: role.to_owned(), name, opened: None });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(name: &str, json: &str) -> Option<NetEvent> {
        match parse_event(name, json) {
            Parse::Event(e) => Some(e),
            _ => None,
        }
    }

    /// A DOM `levels` deep, each level a DIV, with one form with one named field at the bottom.
    fn nested(levels: usize) -> String {
        let mut s = String::from(r#"{"root":{"nodeName":"DOCUMENT","children":["#);
        for _ in 0..levels {
            s.push_str(r#"{"nodeName":"DIV","children":["#);
        }
        s.push_str(r#"{"nodeName":"FORM","attributes":["action","/deep"],"children":[{"nodeName":"INPUT","attributes":["name","f","type","text"]}]}"#);
        for _ in 0..levels {
            s.push_str("]}");
        }
        s.push_str("]}}");
        s
    }

    #[test]
    fn a_request_event_keeps_url_method_content_type_and_body_and_no_other_header() {
        let secret_header = format!("tok{}", "x".repeat(12));
        let json = format!(
            r#"{{"requestId":"1.1","request":{{"url":"https://shop.example/api/orders/8841","method":"PUT",
            "headers":{{"Authorization":"{secret_header}","content-type":"application/json"}},"postData":"{{\"note\":\"x\"}}"}}}}"#
        );
        let e = ev("Network.requestWillBeSent", &json).unwrap();
        assert_eq!(
            e,
            NetEvent::Will {
                id: "1.1".into(),
                url: "https://shop.example/api/orders/8841".into(),
                method: "PUT".into(),
                content_type: Some("application/json".into()),
                body: Some("{\"note\":\"x\"}".into()),
            }
        );
        assert!(!format!("{e:?}").contains(&secret_header));
    }

    #[test]
    fn a_data_address_and_an_unknown_event_are_skipped_and_a_malformed_one_is_ignored() {
        let json = r#"{"requestId":"2","request":{"url":"data:text/plain,hi","method":"GET"}}"#;
        assert_eq!(parse_event("Network.requestWillBeSent", json), Parse::Skipped);
        assert_eq!(parse_event("Network.loadingFinished", r#"{"requestId":"2"}"#), Parse::Skipped);
        assert_eq!(parse_event("Network.requestWillBeSent", "not json"), Parse::Ignored);
        assert_eq!(parse_event("Network.responseReceived", r#"{"requestId":"2"}"#), Parse::Ignored);
    }

    #[test]
    fn an_event_with_no_method_is_ignored_and_not_taken_as_get() {
        for json in [
            r#"{"requestId":"3","request":{"url":"https://s.example/x"}}"#,
            r#"{"requestId":"3","request":{"url":"https://s.example/x","method":""}}"#,
            r#"{"requestId":"3","request":{"url":"https://s.example/x","method":7}}"#,
        ] {
            assert_eq!(parse_event("Network.requestWillBeSent", json), Parse::Ignored, "{json}");
        }
    }

    #[test]
    fn a_long_address_and_an_oversized_event_are_ignored() {
        let long = format!(r#"{{"requestId":"4","request":{{"url":"https://s.example/{}","method":"GET"}}}}"#, "a".repeat(MAX_URL));
        assert_eq!(parse_event("Network.requestWillBeSent", &long), Parse::Ignored);
        let big = format!(r#"{{"requestId":"5","pad":"{}"}}"#, "p".repeat(MAX_EVENT_JSON));
        assert_eq!(parse_event("Network.responseReceived", &big), Parse::Ignored);
    }

    #[test]
    fn a_response_joins_its_request_by_id_and_an_orphan_response_is_left_out() {
        let events = vec![
            ev("Network.requestWillBeSent", r#"{"requestId":"a","request":{"url":"https://s.example/x","method":"GET"}}"#).unwrap(),
            ev("Network.responseReceived", r#"{"requestId":"a","response":{"status":200,"mimeType":"text/html"}}"#).unwrap(),
            ev("Network.responseReceived", r#"{"requestId":"zz","response":{"status":404,"mimeType":"text/html"}}"#).unwrap(),
        ];
        let joined = join(&events);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].status, Some(200));
        assert_eq!(joined[0].content_type.as_deref(), Some("text/html"));
    }

    #[test]
    fn a_form_is_read_with_its_named_fields_and_no_value() {
        let typed = format!("typed{}", "9".repeat(8));
        let json = format!(
            r#"{{"root":{{"nodeName":"DOCUMENT","children":[{{"nodeName":"HTML","children":[{{"nodeName":"BODY","children":[
            {{"nodeName":"FORM","attributes":["action","/orders/8841","method","post","enctype","application/x-www-form-urlencoded"],"children":[
              {{"nodeName":"INPUT","attributes":["name","note","type","text","value","{typed}"]}},
              {{"nodeName":"INPUT","attributes":["name","csrf","type","hidden","required",""]}},
              {{"nodeName":"INPUT","attributes":["type","submit","value","Save"]}},
              {{"nodeName":"SELECT","attributes":["name","kind"]}}]}}]}}]}}]}}}}"#
        );
        let read = parse_forms(&json);
        assert!(read.cut.is_empty(), "{:?}", read.cut);
        assert_eq!(read.items.len(), 1);
        let f = &read.items[0];
        assert_eq!(
            (f.action.as_str(), f.method.as_str(), f.encoding.as_str()),
            ("/orders/8841", "POST", "application/x-www-form-urlencoded")
        );
        let names: Vec<(&str, &str, bool)> = f.fields.iter().map(|x| (x.name.as_str(), x.type_.as_str(), x.required)).collect();
        assert_eq!(names, [("note", "text", false), ("csrf", "hidden", true), ("kind", "select", false)]);
        assert!(!f.has_password);
        assert!(!format!("{f:?}").contains(&typed));
    }

    #[test]
    fn a_password_field_marks_the_form_a_sign_in() {
        let json = r#"{"root":{"nodeName":"DOCUMENT","children":[{"nodeName":"FORM","attributes":["action","/in"],"children":[
            {"nodeName":"INPUT","attributes":["name","u","type","text"]},{"nodeName":"INPUT","attributes":["name","p","type","password"]}]}]}}"#;
        assert!(parse_forms(json).items[0].has_password);
    }

    #[test]
    fn a_document_nested_five_thousand_deep_does_not_overflow_the_stack_and_reports_the_cut() {
        let read = parse_forms(&nested(5_000));
        assert!(read.items.is_empty());
        assert!(read.cut.iter().any(|c| c.contains("nested deeper")), "{:?}", read.cut);
    }

    #[test]
    fn a_page_nested_a_hundred_deep_parses_though_serde_json_alone_would_refuse_it() {
        let json = nested(100);
        assert!(serde_json::from_str::<Value>(&json).is_err(), "the default recursion limit of 128 is expected to refuse 100 DOM levels");
        let read = parse_forms(&json);
        assert!(read.cut.is_empty(), "{:?}", read.cut);
        assert_eq!(read.items.len(), 1);
        assert_eq!(read.items[0].action, "/deep");
    }

    #[test]
    fn a_document_deeper_than_the_walk_reaches_is_cut_and_says_so() {
        let read = parse_forms(&nested(MAX_DEPTH + 3));
        assert!(read.items.is_empty());
        assert!(read.cut.iter().any(|c| c.contains("not read")), "{:?}", read.cut);
    }

    #[test]
    fn a_form_with_ten_thousand_fields_keeps_at_most_the_cap() {
        let mut json = String::from(r#"{"root":{"nodeName":"FORM","attributes":["action","/big"],"children":["#);
        for i in 0..10_000 {
            if i > 0 {
                json.push(',');
            }
            json.push_str(&format!(r#"{{"nodeName":"INPUT","attributes":["name","f{i}","type","text"]}}"#));
        }
        json.push_str("]}}");
        let read = parse_forms(&json);
        assert_eq!(read.items.len(), 1);
        assert_eq!(read.items[0].fields.len(), MAX_FIELDS);
        assert!(read.cut.iter().any(|c| c.contains("fields")), "{:?}", read.cut);
    }

    #[test]
    fn the_accessibility_tree_gives_role_and_name_of_controls_only() {
        let json = r#"{"nodes":[
            {"role":{"value":"RootWebArea"},"name":{"value":"A page"}},
            {"role":{"value":"button"},"name":{"value":"Save"},"properties":[{"name":"expanded","value":{"value":true}}]},
            {"role":{"value":"link"},"name":{"value":"Invoices"}},
            {"role":{"value":"link"},"name":{"value":""}},
            {"role":{"value":"button"},"name":{"value":"Hidden"},"ignored":true},
            {"role":{"value":"paragraph"},"name":{"value":"Some text"}}]}"#;
        let read = parse_controls(json);
        let got: Vec<(&str, &str)> = read.items.iter().map(|x| (x.role.as_str(), x.name.as_str())).collect();
        assert_eq!(got, [("button", "Save"), ("link", "Invoices")]);
        assert!(read.items.iter().all(|x| x.opened.is_none()) && read.cut.is_empty());
    }

    #[test]
    fn the_depth_count_ignores_brackets_inside_strings() {
        assert!(json_depth_within(r#"{"a":"[[[[[[[[[[","b":"\"[[[["}"#, 2));
        assert!(!json_depth_within("[[[[", 3));
    }
}
