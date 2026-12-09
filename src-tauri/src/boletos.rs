//! `/boletos [dias]`: a deterministic report of the boletos and charges addressed to the person's company, read from the person's own
//! Gmail through the shared `google` crate and grouped by emitter (operator brief, 2026-11-27).
//!
//! The parsing is pure text work (no network, no model): the subject and the body of a message give one observation of a charge
//! (Efí's format: "Boleto de X para pagamento de Y - Cobrança Nº N", "Pagamento confirmado para Cobrança Nº N - Y", "Você tem um boleto
//! vencido", "Você tem um boleto disponível para pagamento"); observations merge by cobrança number into one row per charge; an
//! emitter carries signals (`recorrente`, `anual repetido`, `nunca pago`, `sem relação`). A signal is a fact about the mail, never a
//! verdict: nothing here calls anything a scam.
//!
//! A value stays the text the message gave ("1.234,56"), never a float. No body and no value is logged; the report is a file on the
//! person's own disk.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{TimeZone, Utc};
use google::{GmailMeta, Google, GoogleError};

/// The days looked back when none is given.
pub(crate) const DEFAULT_DAYS: u32 = 60;
/// The most days accepted.
pub(crate) const MAX_DAYS: u32 = 730;
/// The most messages one report reads.
pub(crate) const CEILING: usize = 200;
/// Where the reports are written, one file per day: `apps\boletos` under the data root (`paths.rs`; `D:\casement` on the operator's
/// machine). [`save`] creates the folder.
pub(crate) fn report_dir() -> PathBuf {
    crate::paths::data(&["apps", "boletos"])
}
/// The suppliers the owner recognizes, in [`report_dir`]: one emitter name per line, `#` comments.
const KNOWN_FILE: &str = "proveedores.txt";
/// The weights of the review score, in [`report_dir`].
const WEIGHTS_FILE: &str = "pesos.toml";

/// A sender whose mail is a boleto relay: its bodies are always read.
const RELAYS: [&str; 3] = ["sejaefimail.com.br", "gerencianet", "efipay"];

/// What one message says about a charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum State {
    Issued,
    Available,
    Overdue,
    Paid,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Issued => "emitido",
            State::Available => "disponível",
            State::Overdue => "vencido",
            State::Paid => "pago",
        }
    }
}

/// One message's reading of one charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Observation {
    pub number: String,
    pub emitter: Option<String>,
    pub cnpj: Option<String>,
    pub concept: Option<String>,
    pub value: Option<String>,
    /// `dd/mm/yyyy`, as written.
    pub due: Option<String>,
    pub state: State,
    /// `yyyy-mm-dd` of the message.
    pub day: String,
    /// The text says "proposta" (subject, body or concept).
    pub proposta: bool,
    /// The risk words found in the subject and the body.
    pub risks: Vec<&'static str>,
}

/// One charge: every observation of one cobrança number merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Charge {
    pub number: String,
    pub emitter: String,
    pub cnpj: Option<String>,
    pub concept: Option<String>,
    pub value: Option<String>,
    pub due: Option<String>,
    /// The states seen with their days, oldest first.
    pub states: Vec<(State, String)>,
    /// A boleto of a proposal (the text says so), not a charge.
    pub proposta: bool,
    /// The risk words found, in the order of [`RISK_WORDS`].
    pub risks: Vec<&'static str>,
    /// Same emitter and concept as an earlier charge that was overdue, under a new number.
    pub reissued: bool,
}

/// The risk words: the label and its folded form (lower case, no accents).
const RISK_WORDS: [(&str, &str); 11] = [
    ("renovação obrigatória", "renovacao obrigatoria"),
    ("registro empresarial", "registro empresarial"),
    ("certificado digital", "certificado digital"),
    ("registro de marca", "registro de marca"),
    ("associação comercial", "associacao comercial"),
    ("manutenção cadastral", "manutencao cadastral"),
    ("cadastro nacional", "cadastro nacional"),
    ("protesto", "protesto"),
    ("negativação", "negativacao"),
    ("SPC", "spc"),
    ("Serasa", "serasa"),
];

/// The risk words that, in a proposal, are a threat.
const THREAT_WORDS: [&str; 4] = ["protesto", "negativação", "SPC", "Serasa"];

impl Charge {
    /// A threat of protest or of a credit-bureau entry in a proposal boleto.
    fn threat(&self) -> bool {
        self.proposta && self.risks.iter().any(|r| THREAT_WORDS.contains(r))
    }

    fn kind(&self) -> &'static str {
        if self.proposta {
            "proposta"
        } else {
            "cobrança"
        }
    }

    fn last(&self) -> Option<State> {
        self.states.iter().max_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0))).map(|s| s.0)
    }

    fn paid(&self) -> bool {
        self.states.iter().any(|s| s.0 == State::Paid)
    }

    /// `yyyy-mm`: the due month, or the month of the first message.
    fn month(&self) -> String {
        if let Some(d) = &self.due {
            let p: Vec<&str> = d.split('/').collect();
            if p.len() == 3 {
                return format!("{}-{}", p[2], p[1]);
            }
        }
        self.states.first().map_or_else(String::new, |s| s.1.chars().take(7).collect())
    }
}

/// An emitter and what the mail says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Emitter {
    pub name: String,
    pub cnpj: Option<String>,
    pub charges: usize,
    pub months: Vec<String>,
    pub paid: usize,
    pub unpaid: usize,
    pub signals: Vec<&'static str>,
    /// `proposta`, `cobrança` or `misto`.
    pub kind: &'static str,
    pub link: Link,
    /// The owner recognizes this emitter (`proveedores.txt`).
    pub known: bool,
    /// The review score, 0 to 100 (set by [`score_all`]).
    pub score: u32,
}

/// What Gmail says about a commercial link with an emitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    /// The evidence search was not made.
    Unchecked,
    /// This many messages or confirmed payments.
    With(usize),
    Without,
}

impl Link {
    fn text(self) -> String {
        match self {
            Link::Unchecked => "no verificado".to_owned(),
            Link::With(n) => format!("com vínculo ({n} evidências)"),
            Link::Without => "sem vínculo encontrado".to_owned(),
        }
    }
}

/// The weights of the review score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Weights {
    pub sem_vinculo: u32,
    pub recorrente: u32,
    pub ameaca: u32,
    pub nunca_pago: u32,
    pub anual_repetido: u32,
    pub proposta: u32,
    pub reemitido: u32,
}

impl Default for Weights {
    fn default() -> Self {
        Self { sem_vinculo: 20, recorrente: 15, ameaca: 15, nunca_pago: 5, anual_repetido: 15, proposta: 10, reemitido: 10 }
    }
}

impl Weights {
    /// The weights of a `pesos.toml` (`key = number` lines); a key that is missing or not a non-negative integer keeps its default, and
    /// a text that is not TOML gives all the defaults.
    pub(crate) fn parse(text: &str) -> Self {
        let mut w = Self::default();
        let Ok(t) = text.parse::<toml::Table>() else {
            return w;
        };
        let get = |k: &str, d: u32| t.get(k).and_then(toml::Value::as_integer).and_then(|v| u32::try_from(v).ok()).unwrap_or(d);
        w.sem_vinculo = get("sem_vinculo", w.sem_vinculo);
        w.recorrente = get("recorrente", w.recorrente);
        w.ameaca = get("ameaca", w.ameaca);
        w.nunca_pago = get("nunca_pago", w.nunca_pago);
        w.anual_repetido = get("anual_repetido", w.anual_repetido);
        w.proposta = get("proposta", w.proposta);
        w.reemitido = get("reemitido", w.reemitido);
        w
    }
}

/// The band of a score: 0-24 Baixo, 25-49 Moderado, 50-74 Alto, 75-100 Crítico.
pub(crate) fn band(score: u32) -> &'static str {
    match score {
        0..=24 => "Baixo",
        25..=49 => "Moderado",
        50..=74 => "Alto",
        _ => "Crítico",
    }
}

/// The emitter names of a `proveedores.txt`: one per line, `#` starts a comment, blank lines are ignored; folded for comparison.
pub(crate) fn parse_known(text: &str) -> Vec<String> {
    text.lines().map(|l| l.split('#').next().unwrap_or("")).map(|l| fold(&one_line(l))).filter(|l| !l.is_empty()).collect()
}

/// The Gmail query that looks for evidence of a commercial link with `name`, other than the boleto relay's own mail.
pub(crate) fn evidence_query(name: &str) -> String {
    let name = one_line(&name.replace('"', " "));
    format!("newer_than:730d \"{name}\" -from:sejaefimail.com.br (nota fiscal OR contrato OR pedido OR proposta aceita OR \"seja bem-vindo\" OR assinatura)")
}

// ---- text helpers

/// Lower case without the accents of Portuguese and Spanish.
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            o => o,
        })
        .collect()
}

/// Whether the folded `hay` holds the folded `needle` starting at a word; a needle of three letters or fewer also has to end at one.
fn has_word(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        let before = hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = needle.len() > 3 || hay[i + needle.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

/// The risk words in `text`, in the order of [`RISK_WORDS`].
pub(crate) fn risk_words(text: &str) -> Vec<&'static str> {
    let f = fold(&one_line(text));
    RISK_WORDS.iter().filter(|(_, folded)| has_word(&f, folded)).map(|(label, _)| *label).collect()
}

/// Whether `text` or `concept` says "proposta" (any case, any accents).
pub(crate) fn is_proposta(text: &str, concept: Option<&str>) -> bool {
    fold(text).contains("proposta") || concept.is_some_and(|c| fold(c).contains("proposta"))
}

// ---- text helpers (continued) -----------------------------------------------------------------------------------------------------------------

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn has(hay: &str, needle: &str) -> bool {
    find_ci(hay, needle).is_some()
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The digits that follow the word "cobrança" within a few characters ("Cobrança Nº 123456", "cobrança nº 123456"): at least three.
pub(crate) fn number_after(text: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = find_ci(&text[from..], "cobran") {
        let rest = &text[from + i + 6..];
        let mut digits = String::new();
        for c in rest.chars().take(14) {
            if c.is_ascii_digit() {
                digits.push(c);
            } else if !digits.is_empty() {
                break;
            }
        }
        if digits.len() >= 3 {
            return Some(digits);
        }
        from += i + 6;
    }
    None
}

/// The first `dd/mm/yyyy` of `s`.
fn first_date(s: &str) -> Option<String> {
    let b = s.as_bytes();
    (0..b.len().saturating_sub(9)).find_map(|i| {
        let w = &b[i..i + 10];
        let ok = w.iter().enumerate().all(|(k, c)| if k == 2 || k == 5 { *c == b'/' } else { c.is_ascii_digit() });
        let edge = (i == 0 || !b[i - 1].is_ascii_digit()) && b.get(i + 10).is_none_or(|c| !c.is_ascii_digit());
        (ok && edge).then(|| s[i..i + 10].to_owned())
    })
}

/// The first date after the word `key`.
fn date_after(text: &str, key: &str) -> Option<String> {
    let i = find_ci(text, key)?;
    let rest = &text[i + key.len()..];
    let cut = rest.char_indices().nth(40).map_or(rest.len(), |(k, _)| k);
    first_date(&rest[..cut])
}

/// The first `\d{2}.\d{3}.\d{3}/\d{4}-\d{2}` of `s`.
pub(crate) fn first_cnpj(s: &str) -> Option<String> {
    let b = s.as_bytes();
    const SHAPE: &[u8; 18] = b"dd.ddd.ddd/dddd-dd";
    (0..b.len().saturating_sub(17)).find_map(|i| {
        let w = &b[i..i + 18];
        let ok = w.iter().zip(SHAPE).all(|(c, s)| if *s == b'd' { c.is_ascii_digit() } else { c == s });
        let edge = (i == 0 || !b[i - 1].is_ascii_digit()) && b.get(i + 18).is_none_or(|c| !c.is_ascii_digit());
        (ok && edge).then(|| s[i..i + 18].to_owned())
    })
}

/// The first `R$ n.nnn,nn`, kept as the text it was written in.
pub(crate) fn first_value(s: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = s[from..].find("R$") {
        let rest = s[from + i + 2..].trim_start_matches(|c: char| c.is_whitespace() || c == '\u{a0}');
        let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
        let v = v.trim_end_matches(['.', ',']).to_owned();
        if v.chars().any(|c| c.is_ascii_digit()) {
            return Some(v);
        }
        from += i + 2;
    }
    None
}

/// The sender's display name (`"Acme Ltda" <a@x>` is `Acme Ltda`), or the address when there is none.
fn display_name(from: &str) -> Option<String> {
    let from = one_line(from);
    let name = from.split('<').next().unwrap_or("").trim().trim_matches('"').trim().to_owned();
    if !name.is_empty() {
        return Some(name);
    }
    let addr = from.trim_matches(|c| c == '<' || c == '>').trim().to_owned();
    (!addr.is_empty()).then_some(addr)
}

/// A company name cut out of running text: it ends at a line end, at " CNPJ", at ", " or at a full stop that closes a sentence
/// (the one in "LTDA." or "S.A." does not).
fn clean_emitter(raw: &str) -> Option<String> {
    let mut s = raw.lines().next().unwrap_or("").to_owned();
    for stop in [" cnpj", " está", " esta ", " foi ", " no valor", " referente"] {
        if let Some(i) = find_ci(&s, stop) {
            s.truncate(i);
        }
    }
    if let Some(i) = s.find(", ") {
        s.truncate(i);
    }
    let mut at = 0;
    while let Some(i) = s[at..].find(". ") {
        let word = s[..at + i].rsplit(' ').next().unwrap_or("").to_uppercase();
        if ["LTDA", "S.A", "ME", "EPP", "EIRELI", "S/A", "CIA"].contains(&word.as_str()) {
            at += i + 2;
        } else {
            s.truncate(at + i);
            break;
        }
    }
    let s = one_line(&s);
    let s = s.trim_matches(|c: char| c == '.' || c == ',' || c == ';' || c == ':' || c == '-' || c.is_whitespace());
    (!s.is_empty()).then(|| s.to_owned())
}

fn emitter_in_body(body: &str) -> Option<String> {
    let i = find_ci(body, "emitido por")?;
    clean_emitter(body[i + "emitido por".len()..].trim_start())
}

// ---- one message ------------------------------------------------------------------------------------------------------------------

/// Whether the metadata alone says the message holds a charge, so its body is worth reading: a cobrança number in the subject or the
/// snippet, a boleto relay as sender, or a subject of one of the patterns.
pub(crate) fn wants_body(subject: &str, snippet: &str, from: &str) -> bool {
    number_after(subject).is_some()
        || number_after(snippet).is_some()
        || RELAYS.iter().any(|r| has(from, r))
        || has(subject, "pagamento confirmado")
        || has(subject, "boleto vencido")
        || has(subject, "inadimplente")
        || has(subject, "boleto dispon")
        || (has(subject, "boleto de ") && has(subject, "cobran"))
}

/// One message read as one observation of a charge; `None` when its subject is none of the patterns or no cobrança number is found.
pub(crate) fn parse_message(subject: &str, from: &str, body: &str, day: &str) -> Option<Observation> {
    let subject = one_line(subject);
    let state = if has(&subject, "pagamento confirmado") {
        State::Paid
    } else if has(&subject, "boleto vencido") || has(&subject, "inadimplente") {
        State::Overdue
    } else if has(&subject, "boleto de ") && has(&subject, "cobran") {
        State::Issued
    } else if has(&subject, "boleto dispon") {
        State::Available
    } else {
        return None;
    };
    let number = number_after(&subject).or_else(|| number_after(body))?;
    let (mut emitter, mut concept) = (None, None);
    match state {
        State::Issued => {
            if let Some(i) = find_ci(&subject, "boleto de ") {
                let rest = &subject[i + "boleto de ".len()..];
                let (name, after) = match find_ci(rest, " para pagamento de ") {
                    Some(k) => (&rest[..k], &rest[k + " para pagamento de ".len()..]),
                    None => (rest, ""),
                };
                emitter = clean_emitter(name);
                let end = find_ci(after, " - cobran").unwrap_or(after.len());
                concept = Some(after[..end].trim().to_owned()).filter(|c| !c.is_empty());
            }
        }
        State::Paid => {
            if let Some(i) = find_ci(&subject, "cobran") {
                let after = &subject[i..];
                concept = after.find(" - ").map(|k| after[k + 3..].trim().to_owned()).filter(|c| !c.is_empty());
            }
            emitter = display_name(from);
        }
        State::Overdue | State::Available => emitter = emitter_in_body(body),
    }
    let emitter = emitter.or_else(|| emitter_in_body(body)).or_else(|| display_name(from));
    let text = format!("{subject} {body}");
    let proposta = is_proposta(&text, concept.as_deref());
    let risks = risk_words(&text);
    Some(Observation {
        proposta,
        risks,
        number,
        emitter,
        cnpj: first_cnpj(body),
        concept,
        value: first_value(body).or_else(|| first_value(&subject)),
        due: date_after(body, "vencimento"),
        state,
        day: day.to_owned(),
    })
}

// ---- merge and signals ------------------------------------------------------------------------------------------------------------

/// One row per cobrança number. The first emitter, concept, value, due date and CNPJ found are kept, except that an emitter read from a
/// subject or a body is preferred to a sender's name only through the order the observations come in (oldest first).
pub(crate) fn merge(observations: &[Observation]) -> Vec<Charge> {
    let mut by: BTreeMap<String, Charge> = BTreeMap::new();
    for o in observations {
        let c = by.entry(o.number.clone()).or_insert_with(|| Charge {
            number: o.number.clone(),
            emitter: String::new(),
            cnpj: None,
            concept: None,
            value: None,
            due: None,
            states: Vec::new(),
            proposta: false,
            risks: Vec::new(),
            reissued: false,
        });
        c.proposta |= o.proposta;
        for r in &o.risks {
            if !c.risks.contains(r) {
                c.risks.push(*r);
            }
        }
        if c.emitter.is_empty() {
            c.emitter = o.emitter.clone().unwrap_or_default();
        }
        c.cnpj = c.cnpj.take().or_else(|| o.cnpj.clone());
        c.concept = c.concept.take().or_else(|| o.concept.clone());
        c.value = c.value.take().or_else(|| o.value.clone());
        c.due = c.due.take().or_else(|| o.due.clone());
        if !c.states.contains(&(o.state, o.day.clone())) {
            c.states.push((o.state, o.day.clone()));
        }
    }
    let mut charges: Vec<Charge> = by.into_values().collect();
    for c in &mut charges {
        c.states.sort_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0)));
        if c.emitter.is_empty() {
            "(sem emissor)".clone_into(&mut c.emitter);
        }
        let order = |r: &&str| RISK_WORDS.iter().position(|(l, _)| l == r).unwrap_or(usize::MAX);
        c.risks.sort_by_key(order);
    }
    mark_reissues(&mut charges);
    charges
}

/// Marks a charge `reissued` when another charge of the same emitter and concept, under another number, became overdue on or before
/// the day this one was first seen.
fn mark_reissues(charges: &mut [Charge]) {
    let keys: Vec<(String, String)> =
        charges.iter().map(|c| (c.emitter.to_lowercase(), c.concept.as_deref().map(fold).unwrap_or_default())).collect();
    let firsts: Vec<Option<String>> = charges.iter().map(|c| c.states.first().map(|s| s.1.clone())).collect();
    let overdue: Vec<Option<String>> =
        charges.iter().map(|c| c.states.iter().filter(|s| s.0 == State::Overdue).map(|s| s.1.clone()).min()).collect();
    for i in 0..charges.len() {
        let Some(first) = &firsts[i] else { continue };
        if keys[i].1.is_empty() {
            continue;
        }
        charges[i].reissued = (0..charges.len()).any(|j| {
            j != i && keys[j] == keys[i] && charges[j].number != charges[i].number && overdue[j].as_ref().is_some_and(|od| od <= first)
        });
    }
}

fn month_index(m: &str) -> Option<i32> {
    let (y, mo) = m.split_once('-')?;
    Some(y.parse::<i32>().ok()? * 12 + mo.parse::<i32>().ok()?)
}

/// The emitters of `charges`, most charges first, each with its signals. `known` are the folded names of the suppliers the owner
/// recognizes. The link and the score are set later ([`attach_links`], [`score_all`]).
pub(crate) fn emitters(charges: &[Charge], known: &[String]) -> Vec<Emitter> {
    let mut by: BTreeMap<String, Vec<&Charge>> = BTreeMap::new();
    for c in charges {
        by.entry(c.emitter.to_lowercase()).or_default().push(c);
    }
    let mut out: Vec<Emitter> = by
        .into_values()
        .map(|cs| {
            let mut months: Vec<String> = cs.iter().map(|c| c.month()).filter(|m| !m.is_empty()).collect();
            months.sort();
            months.dedup();
            let paid = cs.iter().filter(|c| c.paid()).count();
            let mut signals = Vec::new();
            if months.len() >= 3 {
                signals.push("recorrente");
            }
            let mut yearly: Vec<i32> = cs
                .iter()
                .filter(|c| c.concept.as_deref().is_some_and(|k| has(k, "renova") || has(k, "anual") || has(k, "certificado")))
                .filter_map(|c| month_index(&c.month()))
                .collect();
            yearly.sort_unstable();
            if yearly.windows(2).any(|w| w[1] - w[0] <= 12) {
                signals.push("anual repetido");
            }
            if paid == 0 {
                signals.push("nunca pago");
                signals.push("sem relação");
            }
            let proposals = cs.iter().filter(|c| c.proposta).count();
            if proposals > 0 {
                signals.push("proposta");
            }
            if cs.iter().any(|c| c.threat()) {
                signals.push("ameaça");
            }
            if cs.iter().any(|c| c.reissued) {
                signals.push("reemitido");
            }
            let name = cs[0].emitter.clone();
            let folded = fold(&name);
            let is_known = known.iter().any(|k| folded.contains(k.as_str()));
            if is_known {
                signals.push("reconhecido");
            }
            let kind = if proposals == 0 {
                "cobrança"
            } else if proposals == cs.len() {
                "proposta"
            } else {
                "misto"
            };
            Emitter {
                name,
                cnpj: cs.iter().find_map(|c| c.cnpj.clone()),
                charges: cs.len(),
                months,
                paid,
                unpaid: cs.len() - paid,
                signals,
                kind,
                link: Link::Unchecked,
                known: is_known,
                score: 0,
            }
        })
        .collect();
    out.sort_by(|a, b| b.charges.cmp(&a.charges).then_with(|| a.name.cmp(&b.name)));
    out
}

/// The name an emitter gets when no message names one: there is nothing to search for.
const NO_EMITTER: &str = "(sem emissor)";

/// Sets the link of each emitter: `search` runs the evidence query it is given and answers the number of messages found, `None` when
/// it could not be made (the searches stop at the first failure). The evidence is those messages plus the confirmed payments already
/// seen. A recognized emitter is not searched. Returns the number of searches made.
pub(crate) fn attach_links(emitters: &mut [Emitter], mut search: impl FnMut(&str) -> Option<usize>) -> usize {
    let (mut made, mut failed) = (0, false);
    for e in emitters.iter_mut().filter(|e| !e.known) {
        let mut found = 0;
        let mut checked = false;
        if !failed && e.name != NO_EMITTER {
            made += 1;
            match search(&evidence_query(&e.name)) {
                Some(n) => (found, checked) = (n, true),
                None => failed = true,
            }
        }
        let total = found + e.paid;
        e.link = if total > 0 {
            Link::With(total)
        } else if checked {
            Link::Without
        } else {
            Link::Unchecked
        };
    }
    made
}

/// Sets the review score of each emitter and orders them by it, highest first (then most charges, then name). A recognized emitter
/// scores 0; an emitter whose link was not checked gets no points for the missing link. The score is capped at 100.
pub(crate) fn score_all(emitters: &mut [Emitter], w: &Weights) {
    for e in emitters.iter_mut() {
        let has_signal = |s: &str| e.signals.contains(&s);
        let mut score: u32 = 0;
        if !e.known {
            for (on, weight) in [
                (e.link == Link::Without, w.sem_vinculo),
                (has_signal("recorrente"), w.recorrente),
                (has_signal("ameaça"), w.ameaca),
                (e.paid == 0, w.nunca_pago),
                (has_signal("anual repetido"), w.anual_repetido),
                (has_signal("proposta"), w.proposta),
                (has_signal("reemitido"), w.reemitido),
            ] {
                if on {
                    score = score.saturating_add(weight);
                }
            }
        }
        e.score = score.min(100);
    }
    emitters.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.charges.cmp(&a.charges)).then_with(|| a.name.cmp(&b.name)));
}

// ---- the report -------------------------------------------------------------------------------------------------------------------

fn cell(s: &str) -> String {
    one_line(s).replace('|', "/")
}

fn dash(s: Option<&str>) -> String {
    s.map_or_else(|| "-".to_owned(), cell)
}

/// What a run read: the counts the header and the answer carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Counts {
    pub messages: usize,
    pub bodies: usize,
    pub left: usize,
    /// The evidence searches made (one per emitter not recognized).
    pub searches: usize,
}

/// The most messages one evidence search lists.
const EVIDENCE_CEILING: usize = 10;

/// The Markdown report, in Spanish.
pub(crate) fn render(query: &str, days: u32, today: &str, counts: Counts, charges: &[Charge], emitters: &[Emitter]) -> String {
    let mut md = String::new();
    md.push_str(&format!("# Boletos y cobros de la empresa - {today}\n\n"));
    md.push_str(&format!("- Consulta: `{query}`\n- Días hacia atrás: {days}\n"));
    md.push_str(&format!(
        "- Mensajes leídos: {} (cuerpo leído en {}); cobros distintos: {}; emisores: {}\n",
        counts.messages,
        counts.bodies,
        charges.len(),
        emitters.len()
    ));
    if counts.left > 0 {
        md.push_str(&format!("- La búsqueda tenía {} mensajes más allá del tope de {CEILING}; no se leyeron.\n", counts.left));
    }
    md.push_str("\n## Fuentes\n\n");
    md.push_str(&format!(
        "- Gmail: consultado (últimos {days} días; {} mensajes leídos; {} búsquedas de evidencia de vínculo, hasta {EVIDENCE_CEILING} mensajes cada una, solo metadatos).\n",
        counts.messages, counts.searches
    ));
    md.push_str(
        "- DDA: no consultado.\n- Extracto bancario: no consultado.\n- Receita Federal: no consultada.\n- Reclame Aqui: no consultado.\n",
    );
    md.push_str("\n## Por emisor\n\nOrdenados por necesidad de revisión, de mayor a menor. La puntuación es una necesidad de revisión, no un veredicto sobre el emisor.\n\n| Emisor | CNPJ | Tipo | Vínculo | Cobros | Meses con cobro | Pagados | Sin pagar | Señales | Necesidad de revisión |\n|---|---|---|---|---|---|---|---|---|---|\n");
    for e in emitters {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} ({}) |\n",
            cell(&e.name),
            dash(e.cnpj.as_deref()),
            e.kind,
            if e.known { "reconhecido".to_owned() } else { e.link.text() },
            e.charges,
            e.months.len(),
            e.paid,
            e.unpaid,
            if e.signals.is_empty() { "-".to_owned() } else { e.signals.join(", ") },
            e.score,
            band(e.score)
        ));
    }
    md.push_str("\n## Cobros\n\n| Cobro Nº | Emisor | Concepto | Valor (R$) | Vence | Estados vistos | Último | Tipo | Palabras de riesgo |\n|---|---|---|---|---|---|---|---|---|\n");
    let mut sorted: Vec<&Charge> = charges.iter().collect();
    sorted.sort_by(|a, b| {
        a.emitter
            .to_lowercase()
            .cmp(&b.emitter.to_lowercase())
            .then_with(|| a.month().cmp(&b.month()))
            .then_with(|| a.number.cmp(&b.number))
    });
    for c in sorted {
        let seen = c.states.iter().map(|(s, d)| format!("{} {d}", s.word())).collect::<Vec<_>>().join("; ");
        let mut risks: Vec<&str> = c.risks.clone();
        if c.threat() {
            risks.push("ameaça");
        }
        if c.reissued {
            risks.push("reemitido");
        }
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            c.number,
            cell(&c.emitter),
            dash(c.concept.as_deref()),
            dash(c.value.as_deref()),
            dash(c.due.as_deref()),
            seen,
            c.last().map_or("-", State::word),
            c.kind(),
            if risks.is_empty() { "-".to_owned() } else { risks.join(", ") }
        ));
    }
    md.push_str("\n## Sinais\n\nSon hechos sobre el correo, no un veredicto: ninguna fila afirma qué es el emisor.\n\n");
    let flagged: Vec<&Emitter> = emitters.iter().filter(|e| !e.signals.is_empty()).collect();
    if flagged.is_empty() {
        md.push_str("Ningún emisor tiene señales.\n");
    }
    for e in flagged {
        md.push_str(&format!("- **{}**: {}\n", cell(&e.name), e.signals.join(", ")));
    }
    md.push_str("\nDefiniciones: `recorrente` = cobros en 3 o más meses distintos; `anual repetido` = concepto con RENOVA, ANUAL o CERTIFICADO y 2 o más cobros en 12 meses; `nunca pago` = ningún cobro con pago confirmado; `sem relação` = por ahora igual a `nunca pago`; `proposta` = el texto del cobro dice \"proposta\"; `ameaça` = protesto, negativação, SPC o Serasa en un cobro de proposta; `reemitido` = mismo emisor y concepto con número nuevo después de que uno anterior venciera; `reconhecido` = emisor de `proveedores.txt` (puntuación 0).\n\nBandas de la necesidad de revisión: 0-24 Baixo, 25-49 Moderado, 50-74 Alto, 75-100 Crítico. Los pesos están en `pesos.toml` (por defecto: sem_vinculo 20, recorrente 15, ameaca 15, nunca_pago 5, anual_repetido 15, proposta 10, reemitido 10; tope 100). `no verificado` = la búsqueda de evidencia no se hizo.\n");
    md
}

fn day_of(m: &GmailMeta) -> String {
    Utc.timestamp_millis_opt(m.received_ms).single().map_or_else(|| "?".to_owned(), |t| t.format("%Y-%m-%d").to_string())
}

/// The Gmail query of `days` days.
pub(crate) fn query(days: u32) -> String {
    format!("newer_than:{days}d (boleto OR cobrança OR cobranca OR \"linha digitável\" OR \"boleto vencido\" OR \"pagamento confirmado\")")
}

/// What `/boletos` found.
pub(crate) struct Report {
    pub markdown: String,
    pub counts: Counts,
    pub charges: usize,
    pub emitters: usize,
}

/// Reads the mailbox and builds the report; the network is Google's, through the crate.
///
/// # Errors
/// [`GoogleError`] as the crate's Gmail read.
pub(crate) fn build(google: &Google, days: u32, today: &str) -> Result<Report, GoogleError> {
    let q = query(days);
    let want = |m: &GmailMeta| wants_body(m.header("Subject").unwrap_or(""), &m.snippet, m.header("From").unwrap_or(""));
    let (found, left) = google.gmail_scan(&q, CEILING, &want)?;
    let bodies = found.iter().filter(|(_, b)| b.is_some()).count();
    let mut observations: Vec<Observation> = found
        .iter()
        .filter_map(|(m, body)| {
            parse_message(
                m.header("Subject").unwrap_or(""),
                m.header("From").unwrap_or(""),
                body.as_deref().unwrap_or(&m.snippet),
                &day_of(m),
            )
        })
        .collect();
    observations.sort_by(|a, b| a.day.cmp(&b.day));
    let charges = merge(&observations);
    let dir = report_dir();
    let known = parse_known(&std::fs::read_to_string(dir.join(KNOWN_FILE)).unwrap_or_default());
    let weights = Weights::parse(&std::fs::read_to_string(dir.join(WEIGHTS_FILE)).unwrap_or_default());
    let mut emitters = emitters(&charges, &known);
    let searches = attach_links(&mut emitters, |q| google.gmail_scan(q, EVIDENCE_CEILING, &|_| false).ok().map(|(f, left)| f.len() + left));
    score_all(&mut emitters, &weights);
    let counts = Counts { messages: found.len(), bodies, left, searches };
    Ok(Report { markdown: render(&q, days, today, counts, &charges, &emitters), counts, charges: charges.len(), emitters: emitters.len() })
}

/// Writes the report to `<dir>/<today>.md`, creating the folder.
///
/// # Errors
/// The I/O error text, without any content of the report.
pub(crate) fn save(dir: &Path, today: &str, markdown: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|_| "No pude crear la carpeta del informe.".to_owned())?;
    let path = dir.join(format!("{today}.md"));
    std::fs::write(&path, markdown).map_err(|_| "No pude escribir el informe.".to_owned())?;
    Ok(path)
}

/// `/boletos [dias]`: the days, or the default.
pub(crate) fn parse_days(args: &str) -> Option<u32> {
    let a = args.trim();
    if a.is_empty() {
        return Some(DEFAULT_DAYS);
    }
    a.parse::<u32>().ok().filter(|d| (1..=MAX_DAYS).contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EFI_BODY_AVAILABLE: &str = "Olá,\nUm boleto emitido por Acme Soluções LTDA. CNPJ 12.345.678/0001-90 está disponível.\nCobrança nº 998877\nVencimento 15/12/2026\nValor R$ 1.234,56\n";

    #[test]
    fn a_boleto_issued_names_emitter_concept_and_number_in_the_subject() {
        let o = parse_message(
            "Boleto de Certifica Digital LTDA para pagamento de RENOVA CERTIFICADO A1 - Cobrança Nº 123456",
            "Efí <no-reply@sejaefimail.com.br>",
            "Valor R$ 250,00\nVencimento 10/01/2026",
            "2026-01-05",
        )
        .unwrap();
        assert_eq!(o.state, State::Issued);
        assert_eq!(o.number, "123456");
        assert_eq!(o.emitter.as_deref(), Some("Certifica Digital LTDA"));
        assert_eq!(o.concept.as_deref(), Some("RENOVA CERTIFICADO A1"));
        assert_eq!(o.value.as_deref(), Some("250,00"));
        assert_eq!(o.due.as_deref(), Some("10/01/2026"));
    }

    #[test]
    fn a_payment_confirmed_takes_the_emitter_from_the_sender_name() {
        let o = parse_message(
            "Pagamento confirmado para Cobrança Nº 123456 - RENOVA CERTIFICADO A1",
            "\"Certifica Digital LTDA\" <x@sejaefimail.com.br>",
            "",
            "2026-01-12",
        )
        .unwrap();
        assert_eq!((o.state, o.number.as_str()), (State::Paid, "123456"));
        assert_eq!(o.emitter.as_deref(), Some("Certifica Digital LTDA"));
        assert_eq!(o.concept.as_deref(), Some("RENOVA CERTIFICADO A1"));
    }

    #[test]
    fn an_overdue_boleto_takes_its_number_from_the_body() {
        let o = parse_message(
            "Você tem um boleto vencido",
            "Efí <x@sejaefimail.com.br>",
            "Um boleto emitido por Acme LTDA está vencido. Cobrança nº 555444, vencimento 01/02/2026.",
            "2026-02-10",
        )
        .unwrap();
        assert_eq!((o.state, o.number.as_str()), (State::Overdue, "555444"));
        assert_eq!(o.emitter.as_deref(), Some("Acme LTDA"));
        let i = parse_message("Aviso: boleto inadimplente - cobrança nº 777666", "x <a@b.test>", "", "2026-02-10").unwrap();
        assert_eq!((i.state, i.number.as_str()), (State::Overdue, "777666"));
    }

    #[test]
    fn an_available_boleto_reads_emitter_cnpj_number_due_and_value_from_the_body() {
        let o =
            parse_message("Você tem um boleto disponível para pagamento", "Efí <x@sejaefimail.com.br>", EFI_BODY_AVAILABLE, "2026-12-01")
                .unwrap();
        assert_eq!((o.state, o.number.as_str()), (State::Available, "998877"));
        assert_eq!(o.emitter.as_deref(), Some("Acme Soluções LTDA"));
        assert_eq!(o.cnpj.as_deref(), Some("12.345.678/0001-90"));
        assert_eq!(o.due.as_deref(), Some("15/12/2026"));
        assert_eq!(o.value.as_deref(), Some("1.234,56"));
    }

    #[test]
    fn a_message_that_is_no_pattern_or_has_no_number_is_not_a_charge() {
        assert_eq!(parse_message("Promoção de boletos de ingresso", "x <a@b.test>", "", "2026-01-01"), None);
        assert_eq!(parse_message("Você tem um boleto vencido", "x <a@b.test>", "sem número", "2026-01-01"), None);
    }

    #[test]
    fn a_body_is_read_only_for_a_charge_or_a_relay() {
        assert!(wants_body("Boleto de X para pagamento de Y - Cobrança Nº 123456", "", "a@b.test"));
        assert!(wants_body("Olá", "", "Efí <x@sejaefimail.com.br>"));
        assert!(wants_body("Você tem um boleto vencido", "", "a@b.test"));
        assert!(!wants_body("Newsletter", "ofertas", "a@b.test"));
    }

    fn obs(number: &str, emitter: &str, concept: Option<&str>, due: Option<&str>, state: State, day: &str) -> Observation {
        Observation {
            number: number.into(),
            emitter: Some(emitter.into()),
            cnpj: None,
            concept: concept.map(str::to_owned),
            value: Some("10,00".into()),
            due: due.map(str::to_owned),
            state,
            day: day.into(),
            proposta: false,
            risks: Vec::new(),
        }
    }

    fn with_text(mut o: Observation, proposta: bool, risks: &[&'static str]) -> Observation {
        o.proposta = proposta;
        o.risks = risks.to_vec();
        o
    }

    #[test]
    fn observations_merge_into_one_row_per_cobranca_number() {
        let rows = merge(&[
            obs("1", "Acme", Some("RENOVA"), Some("10/01/2026"), State::Issued, "2026-01-02"),
            obs("1", "Acme", None, None, State::Overdue, "2026-01-20"),
            obs("1", "Acme", None, None, State::Paid, "2026-01-25"),
            obs("2", "Beta", None, None, State::Issued, "2026-01-03"),
        ]);
        assert_eq!(rows.len(), 2);
        let one = &rows[0];
        assert_eq!((one.concept.as_deref(), one.due.as_deref()), (Some("RENOVA"), Some("10/01/2026")));
        assert_eq!(one.states.iter().map(|s| s.0).collect::<Vec<_>>(), [State::Issued, State::Overdue, State::Paid]);
        assert_eq!(one.last(), Some(State::Paid));
        assert!(one.paid() && !rows[1].paid());
    }

    #[test]
    fn signals_are_recurrence_a_repeated_annual_charge_and_never_paid() {
        let mut all = Vec::new();
        for (i, m) in ["10/01/2026", "10/02/2026", "10/03/2026"].iter().enumerate() {
            all.push(obs(&format!("10{i}"), "Mensal", None, Some(m), State::Issued, "2026-01-01"));
        }
        all.push(obs("200", "Anual", Some("RENOVA CERTIFICADO"), Some("10/01/2025"), State::Issued, "2025-01-01"));
        all.push(obs("200", "Anual", None, None, State::Paid, "2025-01-05"));
        all.push(obs("201", "Anual", Some("RENOVA CERTIFICADO"), Some("10/11/2025"), State::Issued, "2025-11-01"));
        all.push(obs("300", "Unico", None, Some("10/01/2026"), State::Paid, "2026-01-11"));
        let em = emitters(&merge(&all), &[]);
        let by = |n: &str| em.iter().find(|e| e.name == n).unwrap();
        assert_eq!(by("Mensal").signals, ["recorrente", "nunca pago", "sem relação"]);
        assert_eq!((by("Mensal").charges, by("Mensal").months.len(), by("Mensal").unpaid), (3, 3, 3));
        assert_eq!(by("Anual").signals, ["anual repetido"]);
        assert_eq!((by("Anual").paid, by("Anual").unpaid), (1, 1));
        assert!(by("Unico").signals.is_empty());
        assert_eq!(em[0].charges, 3, "most charges first");
    }

    #[test]
    fn the_report_is_markdown_with_the_value_as_text_and_no_verdict() {
        let rows = merge(&[obs("1", "Acme | Co", None, Some("10/01/2026"), State::Issued, "2026-01-02")]);
        let mut em = emitters(&rows, &[]);
        score_all(&mut em, &Weights::default());
        let md = render(&query(60), 60, "2026-11-27", Counts { messages: 4, bodies: 2, left: 7, searches: 1 }, &rows, &em);
        assert!(md.starts_with("# Boletos y cobros de la empresa - 2026-11-27"));
        assert!(md.contains("## Por emisor") && md.contains("## Cobros") && md.contains("## Sinais") && md.contains("## Fuentes"));
        assert!(md.contains("| 1 | Acme / Co | - | 10,00 | 10/01/2026 | emitido 2026-01-02 | emitido | cobrança | - |"), "{md}");
        assert!(md.contains("7 mensajes más allá"));
        let lower = md.to_lowercase();
        assert!(!lower.contains("estafa") && !lower.contains("scam") && !lower.contains("fraude"));
        assert!(md.contains("Necesidad de revisión") && md.contains("| no verificado |"), "{md}");
    }

    #[test]
    fn the_sources_say_what_was_and_was_not_consulted() {
        let md = render("q", 90, "2026-11-27", Counts { messages: 12, bodies: 3, left: 0, searches: 2 }, &[], &[]);
        assert!(md.contains("- Gmail: consultado (últimos 90 días; 12 mensajes leídos;"), "{md}");
        for s in [
            "- DDA: no consultado.",
            "- Extracto bancario: no consultado.",
            "- Receita Federal: no consultada.",
            "- Reclame Aqui: no consultado.",
        ] {
            assert!(md.contains(s), "{s}");
        }
    }

    #[test]
    fn proposta_is_read_with_any_case_and_accents() {
        assert!(is_proposta("Boleto de X para pagamento de PROPOSTA de registro - Cobrança Nº 123", None));
        assert!(is_proposta("Sua Própósta", None) || is_proposta("sua PROPOSTA", None));
        assert!(is_proposta("nada", Some("Proposta de renovação")));
        assert!(!is_proposta("Cobrança de certificado", Some("RENOVA")));
        let o = parse_message(
            "Boleto de Acme LTDA para pagamento de PROPOSTA DE REGISTRO - Cobrança Nº 123456",
            "x <a@sejaefimail.com.br>",
            "",
            "2026-01-05",
        )
        .unwrap();
        assert!(o.proposta);
        let o = parse_message(
            "Boleto de Acme LTDA para pagamento de ALUGUEL - Cobrança Nº 123457",
            "x <a@sejaefimail.com.br>",
            "",
            "2026-01-05",
        )
        .unwrap();
        assert!(!o.proposta);
    }

    #[test]
    fn risk_words_are_found_and_a_threat_needs_a_proposta() {
        assert_eq!(risk_words("RENOVAÇÃO OBRIGATÓRIA do Registro de Marca"), ["renovação obrigatória", "registro de marca"]);
        assert_eq!(risk_words("sujeito a protesto e inclusão no SPC / Serasa"), ["protesto", "SPC", "Serasa"]);
        assert!(risk_words("o espaço é grande, spcx").is_empty(), "SPC is a whole word");
        assert!(risk_words("fatura de aluguel").is_empty());
        let threat = with_text(obs("1", "Acme", Some("PROPOSTA"), None, State::Issued, "2026-01-02"), true, &["protesto"]);
        let plain = with_text(obs("2", "Beta", Some("TAXA"), None, State::Issued, "2026-01-02"), false, &["protesto"]);
        let em = emitters(&merge(&[threat, plain]), &[]);
        let by = |n: &str| em.iter().find(|e| e.name == n).unwrap();
        assert!(by("Acme").signals.contains(&"ameaça") && by("Acme").signals.contains(&"proposta"));
        assert!(!by("Beta").signals.contains(&"ameaça"));
        assert_eq!((by("Acme").kind, by("Beta").kind), ("proposta", "cobrança"));
        let md = render(
            "q",
            60,
            "2026-11-27",
            Counts::default(),
            &merge(&[with_text(obs("1", "Acme", Some("PROPOSTA"), None, State::Issued, "2026-01-02"), true, &["protesto"])]),
            &em,
        );
        assert!(md.contains("| proposta | protesto, ameaça |"), "{md}");
    }

    #[test]
    fn a_new_number_after_an_overdue_one_is_a_reissue() {
        let rows = merge(&[
            obs("1", "Acme", Some("Anuidade"), Some("10/01/2026"), State::Issued, "2026-01-02"),
            obs("1", "Acme", None, None, State::Overdue, "2026-01-20"),
            obs("2", "Acme", Some("ANUIDADE"), Some("10/02/2026"), State::Issued, "2026-01-25"),
            obs("3", "Beta", Some("Anuidade"), None, State::Issued, "2026-01-02"),
            obs("4", "Beta", Some("Anuidade"), None, State::Issued, "2026-01-25"),
        ]);
        let by = |n: &str| rows.iter().find(|c| c.number == n).unwrap();
        assert!(!by("1").reissued && by("2").reissued);
        assert!(!by("3").reissued && !by("4").reissued, "nothing overdue, so no reissue");
        let em = emitters(&rows, &[]);
        assert!(em.iter().find(|e| e.name == "Acme").unwrap().signals.contains(&"reemitido"));
    }

    #[test]
    fn known_suppliers_are_read_from_lines_with_comments() {
        let k = parse_known("# meus fornecedores\n\nAcme Soluções LTDA  # contador\n  CERTIFICA digital\n");
        assert_eq!(k, ["acme solucoes ltda", "certifica digital"]);
        assert!(parse_known("").is_empty());
        let rows = merge(&[
            obs("1", "Acme Soluções LTDA", None, Some("10/01/2026"), State::Issued, "2026-01-02"),
            obs("2", "Outra", None, None, State::Issued, "2026-01-02"),
        ]);
        let mut em = emitters(&rows, &k);
        score_all(&mut em, &Weights::default());
        let acme = em.iter().find(|e| e.known).unwrap();
        assert_eq!((acme.name.as_str(), acme.score), ("Acme Soluções LTDA", 0));
        assert!(acme.signals.contains(&"reconhecido"));
        assert_eq!(em.len(), 2);
        assert!(!em.iter().find(|e| e.name == "Outra").unwrap().known);
    }

    #[test]
    fn the_evidence_query_is_the_fixed_shape_with_the_name_quoted() {
        assert_eq!(
            evidence_query("Acme \"Ltda\""),
            "newer_than:730d \"Acme Ltda\" -from:sejaefimail.com.br (nota fiscal OR contrato OR pedido OR proposta aceita OR \"seja bem-vindo\" OR assinatura)"
        );
    }

    #[test]
    fn links_come_from_the_search_and_the_confirmed_payments() {
        let rows = merge(&[
            obs("1", "Acme", None, None, State::Issued, "2026-01-02"),
            obs("2", "Paga", None, None, State::Paid, "2026-01-02"),
            obs("3", "Conhecida", None, None, State::Issued, "2026-01-02"),
            obs("4", "Beta", None, None, State::Issued, "2026-01-02"),
        ]);
        let mut em = emitters(&rows, &["conhecida".to_owned()]);
        let mut asked = Vec::new();
        let made = attach_links(&mut em, |q| {
            asked.push(q.to_owned());
            Some(usize::from(q.contains("\"Acme\"")) * 3)
        });
        let link = |n: &str| em.iter().find(|e| e.name == n).unwrap().link;
        assert_eq!(made, 3, "the recognized emitter is not searched");
        assert_eq!(asked.len(), 3);
        assert_eq!(link("Acme"), Link::With(3));
        assert_eq!(link("Paga"), Link::With(1), "a confirmed payment is evidence");
        assert_eq!(link("Beta"), Link::Without);
        assert_eq!(link("Conhecida"), Link::Unchecked);
        assert_eq!(Link::With(3).text(), "com vínculo (3 evidências)");
        assert_eq!(Link::Without.text(), "sem vínculo encontrado");
    }

    #[test]
    fn a_failed_search_stops_the_searches_and_leaves_the_link_unchecked() {
        let rows = merge(&[obs("1", "A", None, None, State::Issued, "2026-01-02"), obs("2", "B", None, None, State::Issued, "2026-01-02")]);
        let mut em = emitters(&rows, &[]);
        let made = attach_links(&mut em, |_| None);
        assert_eq!(made, 1);
        assert!(em.iter().all(|e| e.link == Link::Unchecked));
    }

    #[test]
    fn the_score_sums_the_weights_caps_at_100_and_bands_it() {
        let d = Weights::default();
        assert_eq!(
            (d.sem_vinculo, d.recorrente, d.ameaca, d.nunca_pago, d.anual_repetido, d.proposta, d.reemitido),
            (20, 15, 15, 5, 15, 10, 10)
        );
        let (b0, b24, b25, b49, b50, b74, b75, b100) = (band(0), band(24), band(25), band(49), band(50), band(74), band(75), band(100));
        assert_eq!((b0, b24, b25, b49), ("Baixo", "Baixo", "Moderado", "Moderado"));
        assert_eq!((b50, b74, b75, b100), ("Alto", "Alto", "Crítico", "Crítico"));
        let mut rows = Vec::new();
        for (i, m) in ["10/01/2026", "10/02/2026", "10/03/2026"].iter().enumerate() {
            rows.push(with_text(
                obs(&format!("10{i}"), "Cobra", Some("PROPOSTA"), Some(m), State::Issued, "2026-01-01"),
                true,
                &["protesto"],
            ));
        }
        rows.push(obs("200", "Quieta", None, Some("10/01/2026"), State::Issued, "2026-01-01"));
        rows.push(obs("300", "Paga", None, Some("10/01/2026"), State::Paid, "2026-01-01"));
        let mut em = emitters(&merge(&rows), &[]);
        attach_links(&mut em, |_| Some(0));
        score_all(&mut em, &d);
        let by = |n: &str| em.iter().find(|e| e.name == n).unwrap().score;
        // sem vínculo 20 + recorrente 15 + ameaça 15 + nunca pago 5 + proposta 10 = 65
        assert_eq!(by("Cobra"), 65);
        assert_eq!(by("Quieta"), 25, "sem vínculo + nunca pago");
        assert_eq!(by("Paga"), 0, "a confirmed payment is a link and ends 'nunca pago'");
        assert_eq!(em[0].name, "Cobra", "highest score first");
        let big = Weights { sem_vinculo: 90, recorrente: 90, ..d };
        score_all(&mut em, &big);
        assert_eq!(em[0].score, 100, "capped");
    }

    #[test]
    fn the_weights_file_overrides_defaults_and_bad_text_gives_defaults() {
        let w = Weights::parse("sem_vinculo = 40\nproposta = 0\n# comment\nameaca = -3\nreemitido = \"x\"\n");
        assert_eq!((w.sem_vinculo, w.proposta, w.ameaca, w.reemitido, w.recorrente), (40, 0, 15, 10, 15));
        assert_eq!(Weights::parse(""), Weights::default());
        assert_eq!(Weights::parse("this is not = = toml"), Weights::default());
    }

    #[test]
    fn days_default_to_sixty_and_are_bounded() {
        assert_eq!(parse_days(""), Some(60));
        assert_eq!(parse_days(" 90 "), Some(90));
        assert_eq!(parse_days("0"), None);
        assert_eq!(parse_days("9999"), None);
        assert_eq!(parse_days("abc"), None);
        assert!(query(30).starts_with("newer_than:30d (boleto OR cobrança OR cobranca"));
    }

    #[test]
    fn the_report_is_written_as_the_day_file() {
        let dir = std::env::temp_dir().join(format!("casement-boletos-{}", std::process::id()));
        let path = save(&dir.join("sub"), "2026-11-27", "# x").unwrap();
        assert!(path.ends_with("2026-11-27.md"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# x");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
