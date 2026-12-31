//! Lumi's agents: who they are, whether each one works, rests or is archived, and the brake on an archived one (operator:
//! "Eso debería ser fácil de hacer, inclusive archivar agentes. Y archivado el agente no hace absolutamente nada"; the
//! specification's R-14.82).
//!
//! An agent is one of Casement's specialists: an instruction, the tools only it uses, and the jobs the scheduler runs for its
//! application. Lumi, who calls them, is not one of them (L32) and is never listed.
//!
//! The person makes agents too, and deletes them (R-14.80, R-14.81). A made agent is an instruction and the words that send a
//! question to it; it may name built-in agents whose reading tools it works from, and has no tool of its own and no job. It is a
//! row of `made_agent`; a deleted one keeps its row, marked with when and by whom, so its name is never taken again.
//!
//! Archived, an agent does nothing: its instruction and its tools do not reach the model ([`in_turn`]), a call of one
//! of its tools is refused even in the middle of a turn ([`guarded`]), and its jobs are not run (`schedule.rs`). Brought back, it
//! makes up for nothing: a job that came due meanwhile waits a whole interval from the moment it came back.
//!
//! Each change is a row of `agent_change` (who, when, why); the latest row of an agent is its state, and an agent with no row
//! was never archived. When the tables cannot be read, every built-in agent counts as archived and no made agent is in a turn:
//! the brake never fails open.

use std::sync::{Arc, Mutex, PoisonError};

use broker::Broker;
use chrono::{DateTime, Utc};
use lumi::tools::{Behavior, Entry, ToolError};
use lumi::turn::instruction::{check_specialists, Specialist};
use rusqlite::{params, Connection};
use tauri::{AppHandle, Manager};

use crate::app_state::DOMAIN;
use crate::schedule::Job;

/// One of Casement's own agents.
pub(crate) struct Agent {
    /// Its specialist's id, and the name the person types.
    pub(crate) id: &'static str,
    /// What it does for the person.
    does: &'static str,
    /// The application whose scheduled jobs are its own.
    application: Option<&'static str>,
    /// The tools only it uses.
    tools: &'static [&'static str],
}

/// Casement's own agents, in the order they are listed.
pub(crate) const AGENTS: &[Agent] = &[
    Agent {
        id: "mail",
        does: "Searches and reads your Gmail and the mail kept on this computer.",
        application: Some("gmail"),
        tools: &[crate::mail_lumi::MAIL_SEARCH, crate::mail_lumi::MAIL_READ],
    },
    Agent {
        id: "instagram",
        does: "Looks through the Instagram posts you saved.",
        application: Some("instagram"),
        tools: &[crate::instagram_lumi::INSTAGRAM_POSTS],
    },
    Agent {
        id: "hunter",
        does: "Says who evaluated you in each hiring process and how it went.",
        application: None,
        tools: &[crate::hunter::HUNTER_PEOPLE, crate::hunter::HUNTER_PERSON],
    },
    Agent {
        id: "peers",
        does: "Asks the other Lumis on this computer for what they keep.",
        application: None,
        tools: &[crate::peers_lumi::ASK_PEER, crate::peers_lumi::PEER_RECEIVED],
    },
    Agent {
        id: crate::web_pages_lumi::ID,
        does: "Works on the pages of the applications: searches in one, reads its scripts, opens an address.",
        application: None,
        // `page_learn` and `page_search` of `hand_lumi.rs`, by name: that module is Windows only.
        tools: &[crate::web_pages_lumi::APP_SCRIPTS, crate::web_pages_lumi::PAGE_OPEN_URL, "page_learn", "page_search"],
    },
];

const ARCHIVED: &str = "archived";
const ENABLED: &str = "enabled";
const CHANGED: &str = "agent.changed";
const CREATED: &str = "agent.created";
const DELETED: &str = "agent.deleted";
/// The code of a refused call; its words are in `src/code-words.ts`.
const REFUSED: &str = "agent.archived";

/// The most made agents that are not deleted, the most words and characters of one, and of its name.
const MAX_MADE: usize = 20;
const MAX_WORDS: usize = 12;
const MAX_INSTRUCTION: usize = 2_000;
const MAX_NAME: usize = 30;
/// How much of a made agent's instruction `/team` shows.
const SHOWN_INSTRUCTION: usize = 120;

/// What `/team` answers to words it does not understand.
const USAGE: &str = "Usage: /team [list] | /team create <name> for <word>[, <word>...] [with <agent>[, <agent>...]]: <instruction> | /team archive <agent> [why] | /team enable <agent> [why] | /team delete <name>";

/// The latest change of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) agent: String,
    pub(crate) archived: bool,
    pub(crate) at: String,
    pub(crate) why: String,
}

/// An agent the person made, a deleted one too.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Made {
    name: String,
    /// The words that send a question to it.
    words: Vec<String>,
    /// The built-in agents whose reading tools it works from.
    with: Vec<String>,
    instruction: String,
    created_at: String,
    deleted_at: Option<String>,
}

fn named(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id.eq_ignore_ascii_case(id))
}

fn of_application(application: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.application == Some(application))
}

fn of_tool(tool: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.tools.contains(&tool))
}

/// The latest change of every agent that ever changed.
pub(crate) fn changes_in(conn: &Connection) -> Result<Vec<Change>, String> {
    let mut read = conn
        .prepare("SELECT agent, to_state, at, reason FROM agent_change WHERE seq IN (SELECT MAX(seq) FROM agent_change GROUP BY agent)")
        .map_err(|e| e.to_string())?;
    let rows = read
        .query_map([], |r| Ok(Change { agent: r.get(0)?, archived: r.get::<_, String>(1)? != ENABLED, at: r.get(2)?, why: r.get(3)? }))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn changes(broker: &Broker) -> Result<Vec<Change>, String> {
    broker.shell_read(DOMAIN, changes_in)
}

fn split(list: &str) -> Vec<String> {
    list.split(',').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Every made agent, the deleted ones too, oldest first.
fn made_in(conn: &Connection) -> Result<Vec<Made>, String> {
    let mut read = conn
        .prepare("SELECT name, words, works_with, instruction, created_at, deleted_at FROM made_agent ORDER BY created_at, rowid")
        .map_err(|e| e.to_string())?;
    let rows = read
        .query_map([], |r| {
            Ok(Made {
                name: r.get(0)?,
                words: split(&r.get::<_, String>(1)?),
                with: split(&r.get::<_, String>(2)?),
                instruction: r.get(3)?,
                created_at: r.get(4)?,
                deleted_at: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// An agent as the panel lists it: a built-in one, or one the person made and did not delete.
pub(crate) struct Member {
    pub(crate) id: String,
    pub(crate) made: bool,
    pub(crate) does: String,
    pub(crate) application: Option<&'static str>,
    /// The change that archived it, while it is archived.
    pub(crate) archived: Option<Change>,
}

/// Every agent, in the order `/team` lists them.
pub(crate) fn members_in(conn: &Connection) -> Result<Vec<Member>, String> {
    let changes = changes_in(conn)?;
    let archived = |id: &str| changes.iter().find(|c| c.agent == id && c.archived).cloned();
    let own = AGENTS.iter().map(|a| Member {
        id: a.id.to_owned(),
        made: false,
        does: a.does.to_owned(),
        application: a.application,
        archived: archived(a.id),
    });
    let made = made_in(conn)?.into_iter().filter(|m| m.deleted_at.is_none()).map(|m| Member {
        archived: archived(&m.name),
        does: first_line(&m.instruction),
        id: m.name,
        made: true,
        application: None,
    });
    Ok(own.chain(made).collect())
}

/// The states and the made agents, read together.
fn state(broker: &Broker) -> Result<(Vec<Change>, Vec<Made>), String> {
    broker.shell_read(DOMAIN, |conn| Ok((changes_in(conn)?, made_in(conn)?)))
}

/// The latest change of the agent that owns the jobs of `application`.
pub(crate) fn change_of_application<'a>(changes: &'a [Change], application: &str) -> Option<&'a Change> {
    let agent = of_application(application)?;
    changes.iter().find(|c| c.agent == agent.id)
}

/// The ids of the archived built-in agents; every one when the table could not be read.
fn archived_ids(changes: &Result<Vec<Change>, String>) -> Vec<&'static str> {
    let is = |id: &str| changes.as_ref().map_or(true, |all| all.iter().any(|c| c.agent == id && c.archived));
    AGENTS.iter().map(|a| a.id).filter(|id| is(id)).collect()
}

/// The ids of the built-in agents that are archived now.
pub(crate) fn archived(app: &AppHandle) -> Vec<&'static str> {
    let read = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned()).and_then(|b| changes(&b));
    if let Err(e) = &read {
        eprintln!("team: the agents' states could not be read, so all count as archived: {e}");
    }
    archived_ids(&read)
}

/// Whether the jobs of `application` belong to an archived agent.
pub(crate) fn application_rests(app: &AppHandle, application: &str) -> bool {
    of_application(application).is_some_and(|a| archived(app).contains(&a.id))
}

/// What a job says when it ends because its agent was archived.
pub(crate) const HALTED: &str = "its agent was archived";

/// Whether this is a scheduled job of `application` whose agent was archived since it began: it asks between two of its steps and
/// ends there. What the person asks for by hand is not the agent's job and goes on.
pub(crate) fn halted(app: &AppHandle, application: &str) -> bool {
    crate::schedule::in_job() && application_rests(app, application)
}

/// The specialists of `all` but the archived agents'.
pub(crate) fn awake(all: &[Specialist], archived: &[&str]) -> Vec<Specialist> {
    all.iter().filter(|s| !archived.contains(&s.id.as_str())).cloned().collect()
}

/// The tools of the archived agents, which no turn declares.
pub(crate) fn withheld(archived: &[&str]) -> Vec<&'static str> {
    AGENTS.iter().filter(|a| archived.contains(&a.id)).flat_map(|a| a.tools.iter().copied()).collect()
}

/// The built-in specialists a made agent may work from. Not web-pages: its tools are declared only to a turn routed to it.
fn helpers() -> [Specialist; 4] {
    [crate::mail_lumi::specialist(), crate::instagram_lumi::specialist(), crate::hunter::specialist(), crate::peers_lumi::specialist()]
}

/// A made agent as the turn takes it. It declares no tool: it only says which of the turn's reading tools to work from, so it
/// widens nothing, and a withheld tool stays withheld.
fn specialist_of(made: &Made) -> Specialist {
    let mut reads: Vec<String> = helpers().into_iter().filter(|s| made.with.contains(&s.id)).flat_map(|s| s.reads).collect();
    if reads.is_empty() {
        reads.push(crate::engine::PAGE_READ.to_owned());
    }
    // One line for each tool: the library drops a sentence that names a tool the turn does not declare.
    let from: Vec<String> = reads.iter().map(|tool| format!("Work from the reading tool {tool}.")).collect();
    Specialist {
        id: made.name.clone(),
        competencies: made.words.clone(),
        reads,
        routes: Vec::new(),
        keywords: made.words.clone(),
        fragment: format!("{}, an agent the person made. Their instruction:\n{}\n{}", made.name, made.instruction, from.join("\n")),
    }
}

/// The specialists a turn may route to and the tools it may not declare: the made ones that are neither archived nor
/// deleted, then the built-in ones that are not archived: on a tie the first wins, and the person chose the made one's words. No
/// made one when the tables could not be read.
fn turn_of(read: &Result<(Vec<Change>, Vec<Made>), String>, built_in: &[Specialist]) -> (Vec<Specialist>, Vec<&'static str>) {
    let changes = read.as_ref().map(|(changes, _)| changes.clone()).map_err(Clone::clone);
    let resting = archived_ids(&changes);
    let mut specialists = Vec::new();
    if let Ok((changes, made)) = read {
        let rests = |name: &str| changes.iter().any(|c| c.agent == name && c.archived);
        specialists.extend(made.iter().filter(|m| m.deleted_at.is_none() && !rests(&m.name)).map(specialist_of));
    }
    specialists.extend(awake(built_in, &resting));
    (specialists, withheld(&resting))
}

/// [`turn_of`] with what the database says now.
pub(crate) fn in_turn(app: &AppHandle, built_in: &[Specialist]) -> (Vec<Specialist>, Vec<&'static str>) {
    let read = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned()).and_then(|b| state(&b));
    if let Err(e) = &read {
        eprintln!("team: the agents could not be read, so all count as archived: {e}");
    }
    turn_of(&read, built_in)
}

/// The step of an answer an agent was given a question for.
const ANSWER: &str = "agent_answer";

/// One thing an agent does now: one of its tools, or the answer of a question routed to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) agent: String,
    pub(crate) tool: String,
    pub(crate) since: DateTime<Utc>,
}

/// What the agents do now.
static WORKING: Mutex<Vec<Work>> = Mutex::new(Vec::new());

/// What the agents do now.
pub(crate) fn working() -> Vec<Work> {
    WORKING.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// An agent's mark of working; dropping it takes the mark away.
struct Working(Work);

impl Working {
    fn begin(agent: &str, tool: &str) -> Self {
        let work = Work { agent: agent.to_owned(), tool: tool.to_owned(), since: Utc::now() };
        WORKING.lock().unwrap_or_else(PoisonError::into_inner).push(work.clone());
        crate::team_live::changed();
        Self(work)
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut all = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = all.iter().position(|work| *work == self.0) {
            all.remove(i);
        }
        drop(all);
        crate::team_live::changed();
    }
}

/// The agents a question was given to, marked as working until it is answered.
pub(crate) struct Answering(Vec<Working>);

impl Answering {
    pub(crate) fn begin(agents: &[String]) -> Self {
        Self(agents.iter().map(|id| Working::begin(id, ANSWER)).collect())
    }

    /// Keeps how the answer ended, `error` the code of a failure, and takes the marks away.
    pub(crate) fn end(self, app: &AppHandle, error: Option<&str>) {
        for mark in &self.0 {
            crate::team_live::keep(app, &mark.0, error);
        }
    }
}

/// `entry` with its agent's brake: a call is refused while the agent is archived, one archived in the middle of a turn too, and
/// the agent shows as working while the call runs. A tool that is no agent's is left as it is.
pub(crate) fn guarded(app: &AppHandle, entry: Entry) -> Entry {
    let (app, kept) = (app.clone(), app.clone());
    guarded_by(entry, move |id| archived(&app).contains(&id), move |work, error| crate::team_live::keep(&kept, work, error))
}

fn guarded_by(mut entry: Entry, rests: impl Fn(&str) -> bool + 'static, keep: impl Fn(&Work, Option<&str>) + 'static) -> Entry {
    let Some(agent) = of_tool(&entry.declaration.name) else { return entry };
    let tool = entry.declaration.name.clone();
    entry.behavior = match entry.behavior {
        Behavior::Read(read) => {
            Behavior::Read(Box::new(move |scope, args| run_as(agent, &tool, rests(agent.id), || read(scope, args), &keep)))
        }
        other => other,
    };
    entry
}

/// Does `work` with `tool` as `agent`, which shows as working meanwhile, and lets `keep` write how it ended; refused, with nothing
/// done, while it `rests`.
fn run_as<T>(
    agent: &Agent,
    tool: &str,
    rests: bool,
    work: impl FnOnce() -> Result<T, ToolError>,
    keep: &impl Fn(&Work, Option<&str>),
) -> Result<T, ToolError> {
    if rests {
        return Err(ToolError::reason(REFUSED, "this agent is archived and does nothing until the person brings it back"));
    }
    let mark = Working::begin(agent.id, tool);
    let done = work();
    keep(&mark.0, done.as_ref().err().map(|e| e.code.as_str()));
    done
}

/// Archives the agent `id` or brings it back; `false` when it already was so, and then nothing is written.
fn set_archived(broker: &Broker, id: &str, archive: bool, why: &str, at: &str) -> Result<bool, String> {
    broker.shell_write(DOMAIN, &format!("team-{at}"), CHANGED, |conn| {
        let was = changes_in(conn)?.iter().any(|c| c.agent == id && c.archived);
        if was == archive {
            return Ok((false, 0));
        }
        let word = |archived: bool| if archived { ARCHIVED } else { ENABLED };
        conn.execute(
            "INSERT INTO agent_change(agent, from_state, to_state, who, at, reason) VALUES (?1, ?2, ?3, 'person', ?4, ?5)",
            params![id, word(was), word(archive), at, why],
        )
        .map_err(|e| e.to_string())?;
        Ok((true, 1))
    })
}

/// [`set_archived`] for an agent named exactly, from the panel; an error when there is none.
pub(crate) fn put_away(broker: &Broker, id: &str, archive: bool, at: &str) -> Result<(), String> {
    if !broker.shell_read(DOMAIN, members_in)?.iter().any(|m| m.id == id) {
        return Err(format!("no agent is named {id}"));
    }
    set_archived(broker, id, archive, "", at).map(|_| ())
}

/// The agent that `<name> for <words> [with <agents>]: <instruction>` asks for, or the sentence that says what is wrong with it.
/// Whether the name is free is asked of the database, in [`create`].
fn parse(text: &str) -> Result<Made, String> {
    let wrong = || USAGE.to_owned();
    let (head, instruction) = text.split_once(':').ok_or_else(wrong)?;
    let parts: Vec<&str> = head.split_whitespace().collect();
    let [name, keyword, rest @ ..] = parts.as_slice() else { return Err(wrong()) };
    if !keyword.eq_ignore_ascii_case("for") {
        return Err(wrong());
    }
    let name = name.to_lowercase();
    let letters = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !letters || name.len() > MAX_NAME || !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Err(format!("A name is 1 to {MAX_NAME} of a-z, 0-9 and -, beginning with a letter; {name} is not."));
    }
    let at = rest.iter().rposition(|w| w.eq_ignore_ascii_case("with")).filter(|at| *at > 0);
    let (words, with) = match at {
        Some(at) => (rest[..at].join(" "), Some(rest[at + 1..].join(" "))),
        None => (rest.join(" "), None),
    };
    let mut kept: Vec<String> = Vec::new();
    for word in words.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()) {
        if word.contains(char::is_whitespace) {
            return Err(format!("Put a comma between the words: \"{word}\" is more than one."));
        }
        if !kept.contains(&word) {
            kept.push(word);
        }
    }
    if kept.is_empty() || kept.len() > MAX_WORDS {
        return Err(format!("An agent has 1 to {MAX_WORDS} words that send a question to it; this has {}.", kept.len()));
    }
    let mut agents: Vec<String> = Vec::new();
    if let Some(with) = with {
        let helpers: Vec<String> = helpers().into_iter().map(|s| s.id).collect();
        for agent in with.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()) {
            if agent == crate::web_pages_lumi::ID {
                return Err(format!("{agent} cannot be named: its tools are only for a question that is routed to it."));
            }
            if !helpers.contains(&agent) {
                return Err(format!("No agent to work from is named {agent}. Name any of {}.", helpers.join(", ")));
            }
            if !agents.contains(&agent) {
                agents.push(agent);
            }
        }
        if agents.is_empty() {
            return Err(wrong());
        }
    }
    let instruction = instruction.trim();
    let length = instruction.chars().count();
    if length == 0 || length > MAX_INSTRUCTION {
        return Err(format!("The instruction after the colon is 1 to {MAX_INSTRUCTION} characters; this has {length}."));
    }
    Ok(Made { name, words: kept, with: agents, instruction: instruction.to_owned(), created_at: String::new(), deleted_at: None })
}

/// Makes the agent `text` asks for and records it; answers what to tell the person.
fn create(broker: &Broker, text: &str, at: &str, offset: chrono::FixedOffset) -> Result<String, String> {
    let made = match parse(text) {
        Ok(made) => made,
        Err(why) => return Ok(why),
    };
    if !check_specialists(&[specialist_of(&made)], &[]).is_empty() {
        return Ok("That agent has no words, nothing to work from or no instruction. /team lists the agents.".to_owned());
    }
    let name = made.name.clone();
    if name == "lumi" {
        return Ok("Lumi calls the agents and is not one of them: give this one another name.".to_owned());
    }
    if named(&name).is_some() {
        return Ok(format!("{name} is one of Casement's own agents: give yours another name."));
    }
    broker.shell_write(DOMAIN, &format!("team-{at}"), CREATED, |conn| {
        let all = made_in(conn)?;
        if let Some(taken) = all.iter().find(|m| m.name == name) {
            let why = match taken.deleted_at {
                Some(_) => "was the name of an agent you deleted, and no later agent takes it",
                None => "is already an agent. /team delete removes it",
            };
            return Ok((format!("{name} {why}."), 0));
        }
        if all.iter().filter(|m| m.deleted_at.is_none()).count() >= MAX_MADE {
            return Ok((format!("You have {MAX_MADE} agents, which is the most. /team delete <name> makes room."), 0));
        }
        conn.execute(
            "INSERT INTO made_agent(name, words, works_with, instruction, created_at, created_by) VALUES (?1, ?2, ?3, ?4, ?5, 'person')",
            params![made.name, made.words.join(","), made.with.join(","), made.instruction, at],
        )
        .map_err(|e| e.to_string())?;
        let said = format!(
            "{name} is made ({}, by you). A question with one of these words goes to it: {}. /team lists it; /team delete {name} removes it.",
            crate::app_state::shown(at, offset),
            made.words.join(", ")
        );
        Ok((said, 1))
    })
}

/// Deletes the made agent `name` and records it; answers what to tell the person.
fn delete(broker: &Broker, name: &str, at: &str, offset: chrono::FixedOffset) -> Result<String, String> {
    let name = name.to_lowercase();
    if let Some(agent) = named(&name) {
        return Ok(format!("{} is part of Casement and cannot be deleted. /team archive {} stops it.", agent.id, agent.id));
    }
    broker.shell_write(DOMAIN, &format!("team-{at}"), DELETED, |conn| {
        let Some(made) = made_in(conn)?.into_iter().find(|m| m.name == name) else {
            return Ok((format!("No agent is named {name}; nothing changed. /team lists the agents."), 0));
        };
        if let Some(when) = made.deleted_at {
            return Ok((format!("{name} was already deleted on {}; nothing changed.", crate::app_state::shown(&when, offset)), 0));
        }
        conn.execute("UPDATE made_agent SET deleted_at = ?1, deleted_by = 'person' WHERE name = ?2", params![at, name])
            .map_err(|e| e.to_string())?;
        let said = format!(
            "{name} is deleted ({}, by you): Lumi does not call it again. What it did stays in the records under its name, which no new agent takes.",
            crate::app_state::shown(at, offset)
        );
        Ok((said, 1))
    })
}

/// The first line of an instruction, cut to [`SHOWN_INSTRUCTION`] characters.
fn first_line(instruction: &str) -> String {
    let line = instruction.lines().next().unwrap_or("");
    if line.chars().count() > SHOWN_INSTRUCTION {
        format!("{}...", line.chars().take(SHOWN_INSTRUCTION).collect::<String>())
    } else {
        line.to_owned()
    }
}

/// What `/team` lists: each agent, whether it works, rests or is archived, what it does, and its jobs with their last run; the
/// made ones after Casement's own, each with its words.
fn list_text(changes: &[Change], made: &[Made], jobs: &[Job], working: &[&str], now: DateTime<Utc>, offset: chrono::FixedOffset) -> String {
    let made: Vec<&Made> = made.iter().filter(|m| m.deleted_at.is_none()).collect();
    let archived_at = |id: &str| changes.iter().find(|c| c.agent == id && c.archived).map(|c| crate::app_state::shown(&c.at, offset));
    let total = AGENTS.len() + made.len();
    let mut lines = vec![format!("Lumi's agents: {total} ({} of Casement, {} made by you).", AGENTS.len(), made.len())];
    for agent in AGENTS {
        let own: Vec<&Job> = jobs.iter().filter(|j| agent.application == Some(j.application.as_str())).collect();
        let running = own.iter().any(|j| crate::schedule::is_running(&j.application, &j.command));
        let state = match archived_at(agent.id) {
            Some(at) if running => format!("archived since {at}; its job ends at its next step"),
            Some(at) => format!("archived since {at}"),
            None if running || working.contains(&agent.id) => "working now".to_owned(),
            None => "idle".to_owned(),
        };
        lines.push(format!("  {}: {state}. {}", agent.id, agent.does));
        if own.is_empty() {
            lines.push("    runs no job by itself".to_owned());
        }
        lines.extend(own.iter().map(|j| format!("    {}", crate::schedule::job_line(j, now, offset))));
    }
    for m in made {
        let state = archived_at(&m.name).map_or_else(|| "idle".to_owned(), |at| format!("archived since {at}"));
        let when = crate::app_state::shown(&m.created_at, offset);
        lines.push(format!("  {}: {state}. {}", m.name, first_line(&m.instruction)));
        lines.push(format!("    made by you on {when}; words: {}", m.words.join(", ")));
    }
    lines.push(
        "/team create makes one; /team archive <agent> stops one; /team enable <agent> brings it back; /team delete <name> removes one you made."
            .to_owned(),
    );
    lines.join("\n")
}

/// Does what `/team <words>` asks and answers what to tell the person.
fn answer(broker: &Broker, words: &str, working: &[&str], now: DateTime<Utc>, offset: chrono::FixedOffset) -> Result<String, String> {
    let words = words.trim();
    let (verb, rest) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
    let rest = rest.trim();
    let (name, why) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let why = why.trim();
    let archive = match verb.to_lowercase().as_str() {
        "" | "list" => {
            let (changes, made) = state(broker)?;
            return Ok(list_text(&changes, &made, &crate::schedule::jobs(broker)?, working, now, offset));
        }
        "create" => return create(broker, rest, &crate::history::stamp(now), offset),
        // Nothing after the name: a deletion is not guessed from a longer line.
        "delete" if !name.is_empty() && why.is_empty() => return delete(broker, name, &crate::history::stamp(now), offset),
        "archive" => true,
        "enable" => false,
        _ => return Ok(USAGE.to_owned()),
    };
    if name.is_empty() {
        return Ok(USAGE.to_owned());
    }
    let made: Vec<String> = state(broker)?.1.into_iter().filter(|m| m.deleted_at.is_none()).map(|m| m.name).collect();
    let built_in = named(name).map(|a| a.id);
    let Some(id) = built_in.map(str::to_owned).or_else(|| made.iter().find(|m| m.eq_ignore_ascii_case(name)).cloned()) else {
        let mut all: Vec<&str> = AGENTS.iter().map(|a| a.id).collect();
        all.extend(made.iter().map(String::as_str));
        return Ok(format!("No agent is named {name}. The agents are {}.", all.join(", ")));
    };
    let changed = set_archived(broker, &id, archive, why, &crate::history::stamp(now))?;
    Ok(match (changed, archive) {
        (true, true) => {
            let jobs = if built_in.is_some() { " and its jobs do not run" } else { "" };
            format!("{id} is archived: Lumi does not call it{jobs}. /team enable {id} brings it back.")
        }
        (true, false) if built_in.is_some() => format!("{id} is back. Nothing it missed is made up for: each job waits for its next time."),
        (true, false) => format!("{id} is back. Nothing it missed is made up for."),
        (false, true) => format!("{id} was already archived; nothing changed."),
        (false, false) => format!("{id} is not archived; nothing changed."),
    })
}

/// `/team [list | create ... | archive <agent> [why] | enable <agent> [why] | delete <name>]`.
#[tauri::command]
pub(crate) async fn team_run(app: AppHandle, args: String) -> String {
    let offset = *chrono::Local::now().offset();
    let working: Vec<String> = working().into_iter().map(|w| w.agent).collect();
    let done = crate::app_state::blocking(app, move |broker| {
        let working: Vec<&str> = working.iter().map(String::as_str).collect();
        answer(broker, &args, &working, Utc::now(), offset)
    })
    .await;
    crate::team_live::changed();
    done.unwrap_or_else(|e| format!("The agents could not be read or changed: {e}"))
}

#[cfg(test)]
mod tests {
    use lumi::turn::instruction::{route_specialists, CatalogueOrder};

    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn t(hour: u32, minute: u32) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("2026-12-30T{hour:02}:{minute:02}:00Z")).unwrap().with_timezone(&Utc)
    }

    fn ask(broker: &Broker, words: &str, at: DateTime<Utc>) -> String {
        answer(broker, words, &[], at, chrono::FixedOffset::east_opt(0).unwrap()).unwrap()
    }

    /// The ids a turn would route `message` to, with what the database says now.
    fn routed(broker: &Broker, message: &str) -> Vec<String> {
        let (all, _) = turn_of(&state(broker), &[crate::mail_lumi::specialist(), crate::hunter::specialist()]);
        route_specialists(&all, "/", message, lumi::tools::limits::SPECIALISTS_PER_TURN, &mut CatalogueOrder)
            .into_iter()
            .map(|i| all[i].id.clone())
            .collect()
    }

    #[test]
    fn a_made_agent_is_routed_by_its_word_until_archived_and_its_name_is_not_taken_again_once_deleted() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        let said = ask(&broker, "create Garden for Tomato, basil: Say when to water each plant.", t(9, 0));
        assert!(said.starts_with("garden is made (2026-12-30 09:00, by you)."), "{said}");
        assert_eq!(routed(&broker, "is the tomato dry?"), ["garden"]);
        ask(&broker, "create post for mail: Sort it.", t(9, 0));
        let (all, _) = turn_of(&state(&broker), &[crate::mail_lumi::specialist()]);
        let first = route_specialists(&all, "/", "mail", 1, &mut CatalogueOrder);
        assert_eq!(first.into_iter().map(|i| all[i].id.as_str()).collect::<Vec<_>>(), ["post"], "on a tie the made one takes it");
        ask(&broker, "delete post", t(9, 0));
        assert!(!routed(&broker, "what is on this page?").contains(&"garden".to_owned()));

        assert!(ask(&broker, "archive garden", t(9, 1)).starts_with("garden is archived"));
        assert!(routed(&broker, "is the tomato dry?").is_empty());
        assert!(ask(&broker, "list", t(9, 2)).contains("  garden: archived since 2026-12-30 09:01. "));
        assert!(ask(&broker, "enable garden", t(9, 3)).starts_with("garden is back"));
        assert_eq!(routed(&broker, "basil"), ["garden"]);

        assert!(ask(&broker, "delete garden", t(9, 4)).starts_with("garden is deleted (2026-12-30 09:04, by you)"));
        assert!(routed(&broker, "is the tomato dry?").is_empty());
        let said = ask(&broker, "list", t(9, 5));
        assert!(!said.contains("garden") && said.starts_with("Lumi's agents: 5 (5 of Casement, 0 made by you)."), "{said}");
        assert!(ask(&broker, "create garden for leek: Again.", t(9, 6)).contains("an agent you deleted"));
        assert!(ask(&broker, "delete garden", t(9, 7)).contains("already deleted on 2026-12-30 09:04; nothing changed."));
        assert!(ask(&broker, "enable garden", t(9, 8)).starts_with("No agent is named garden."));
        let kept: (String, String, String, String) = broker
            .shell_read(DOMAIN, |conn| {
                conn.query_row("SELECT created_at, created_by, deleted_at, deleted_by FROM made_agent WHERE name = 'garden'", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(|e| e.to_string())
            })
            .unwrap();
        assert!(kept.0.starts_with("2026-12-30T09:00") && kept.2.starts_with("2026-12-30T09:04"), "{kept:?}");
        assert_eq!((kept.1.as_str(), kept.3.as_str()), ("person", "person"));
    }

    #[test]
    fn a_made_agent_works_from_the_reading_tools_it_names_and_an_archived_ones_stay_withheld() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        ask(&broker, "create bills for invoice with mail, hunter, mail: Add up the invoices.", t(9, 0));
        ask(&broker, "create reader for recipe: Shorten it.", t(9, 1));
        ask(&broker, "archive mail", t(9, 2));
        let (all, withheld) = turn_of(&state(&broker), &[crate::mail_lumi::specialist()]);
        assert_eq!(all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["bills", "reader"]);
        assert_eq!(all[0].reads, ["mail_search", "mail_read", "hunter_people", "hunter_person"]);
        assert_eq!(all[1].reads, ["page_read"]);
        assert!(check_specialists(&all, &[]).is_empty());
        assert_eq!(withheld, ["mail_search", "mail_read"]);

        let (all, withheld) = turn_of(&Err("no database".to_owned()), &[crate::mail_lumi::specialist()]);
        assert!(all.is_empty(), "the brake does not fail open");
        assert!(withheld.contains(&"mail_search"));
    }

    #[test]
    fn what_cannot_be_an_agent_is_refused_with_a_sentence_and_writes_nothing() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        let long = "x".repeat(MAX_INSTRUCTION + 1);
        let many = (0..=MAX_WORDS).map(|n| format!("w{n}")).collect::<Vec<_>>().join(", ");
        let too_many = format!("create ok for {many}: b");
        let too_long = format!("create ok for a: {long}");
        for (words, says) in [
            ("create lumi for a: b", "is not one of them"),
            ("create mail for a: b", "one of Casement's own"),
            ("create 9lives for a: b", "beginning with a letter"),
            ("create under_score for a: b", "beginning with a letter"),
            ("create abcdefghijklmnopqrstuvwxyzabcde for a: b", "beginning with a letter"),
            ("create ok for : b", "has 0"),
            ("create ok for two words: b", "comma"),
            (too_many.as_str(), "has 13"),
            ("create ok for a:   ", "has 0"),
            (too_long.as_str(), "has 2001"),
            ("create ok for a with web-pages: b", "cannot be named"),
            ("create ok for a with nobody: b", "No agent to work from"),
            ("create ok for a", "Usage:"),
            ("create ok about a: b", "Usage:"),
            ("delete mail", "cannot be deleted"),
            ("delete nobody", "nothing changed"),
            ("delete", "Usage:"),
            ("delete ok now", "Usage:"),
        ] {
            let said = ask(&broker, words, t(9, 0));
            assert!(said.contains(says), "{words}: {said}");
        }
        assert!(state(&broker).unwrap().1.is_empty());

        for n in 0..MAX_MADE {
            assert!(ask(&broker, &format!("create a{n} for w: b"), t(10, 0)).contains("is made"), "{n}");
        }
        assert!(ask(&broker, "create more for w: b", t(10, 1)).contains("the most"));
        assert!(ask(&broker, "create a0 for w: b", t(10, 1)).contains("already an agent"));
        ask(&broker, "delete a0", t(10, 2));
        assert!(ask(&broker, "create more for w: b", t(10, 3)).contains("is made"), "a deleted one does not count");
    }

    #[test]
    fn the_list_cuts_a_long_instruction_and_says_the_words() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        let line = "y".repeat(SHOWN_INSTRUCTION + 1);
        ask(&broker, &format!("create long for a, b: {line}\nsecond line"), t(9, 0));
        let said = ask(&broker, "", t(9, 1));
        assert!(said.starts_with("Lumi's agents: 6 (5 of Casement, 1 made by you)."), "{said}");
        assert!(said.contains(&format!("  long: idle. {}...\n    made by you on 2026-12-30 09:00; words: a, b", &line[1..])), "{said}");
        assert!(!said.contains("second line"), "{said}");
    }

    #[test]
    fn every_specialist_is_an_agent_and_every_tool_it_reads_with_is_its_own() {
        let all = [
            crate::mail_lumi::specialist(),
            crate::hunter::specialist(),
            crate::instagram_lumi::specialist(),
            crate::peers_lumi::specialist(),
            crate::web_pages_lumi::specialist(),
        ];
        assert_eq!(all.len(), AGENTS.len());
        for s in &all {
            let agent = named(&s.id).unwrap_or_else(|| panic!("{} is no agent", s.id));
            for tool in &s.reads {
                assert!(agent.tools.contains(&tool.as_str()), "{} reads with {tool}, which archiving it would leave on", s.id);
            }
        }
        #[cfg(windows)]
        for tool in [crate::hand_lumi::PAGE_LEARN, crate::hand_lumi::PAGE_SEARCH] {
            assert_eq!(of_tool(tool).map(|a| a.id), Some("web-pages"), "{tool}");
        }
        assert!(named("lumi").is_none(), "Lumi is not one of its agents");
    }

    #[test]
    fn an_archived_agent_leaves_the_turn_with_its_tools_and_comes_back_whole() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        let all = [crate::mail_lumi::specialist(), crate::hunter::specialist()];
        assert!(archived_ids(&changes(&broker)).is_empty());

        assert!(ask(&broker, "archive MAIL too much noise", t(10, 0)).starts_with("mail is archived"));
        let resting = archived_ids(&changes(&broker));
        assert_eq!(resting, ["mail"]);
        assert_eq!(awake(&all, &resting).iter().map(|s| s.id.clone()).collect::<Vec<_>>(), ["hunter"]);
        assert_eq!(withheld(&resting), ["mail_search", "mail_read"]);
        assert_eq!(ask(&broker, "archive mail", t(10, 1)), "mail was already archived; nothing changed.");

        assert!(ask(&broker, "enable mail", t(11, 0)).starts_with("mail is back"));
        assert!(archived_ids(&changes(&broker)).is_empty());
        assert_eq!(awake(&all, &[]).len(), 2);
        let kept: Vec<(String, String, String)> = broker
            .shell_read(DOMAIN, |conn| {
                let mut read = conn.prepare("SELECT to_state, who, reason FROM agent_change ORDER BY seq").unwrap();
                let rows = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
                Ok(rows.collect::<Result<Vec<_>, _>>().unwrap())
            })
            .unwrap();
        let row = |to: &str, why: &str| (to.to_owned(), "person".to_owned(), why.to_owned());
        assert_eq!(kept, [row("archived", "too much noise"), row("enabled", "")], "a change that changed nothing writes nothing");
    }

    #[test]
    fn states_that_cannot_be_read_archive_everyone() {
        assert_eq!(archived_ids(&Err("no database".to_owned())).len(), AGENTS.len());
    }

    #[test]
    fn a_call_of_an_archived_agent_does_nothing_and_one_awake_shows_as_working_while_it_runs() {
        let agent = of_tool(crate::instagram_lumi::INSTAGRAM_POSTS).unwrap();
        let ran = std::cell::Cell::new(false);
        let call = || {
            ran.set(true);
            Ok(working().iter().any(|w| w.agent == "instagram" && w.tool == "a_test_tool"))
        };
        let kept = std::cell::RefCell::new(Vec::new());
        let keep = |work: &Work, error: Option<&str>| kept.borrow_mut().push((work.tool.clone(), error.map(str::to_owned)));
        assert!(run_as(agent, "a_test_tool", true, call, &keep).is_err());
        assert!(!ran.get(), "refused before anything is read");
        assert!(run_as(agent, "a_test_tool", false, call, &keep).unwrap(), "marked while it runs");
        assert!(ran.get());
        assert!(!working().iter().any(|w| w.tool == "a_test_tool"), "the mark goes when the call ends");
        let failed = || -> Result<(), ToolError> { Err(ToolError::reason("mail.none", "no mail")) };
        assert!(run_as(agent, "a_test_tool", false, failed, &keep).is_err());
        assert_eq!(
            *kept.borrow(),
            [("a_test_tool".to_owned(), None), ("a_test_tool".to_owned(), Some("mail.none".to_owned()))],
            "a refused call did nothing and is not kept"
        );
        assert!(of_tool("page_read").is_none(), "a tool every turn uses is no agent's");
    }

    #[test]
    fn the_list_says_each_state_and_the_jobs_and_unknown_words_change_nothing() {
        let folder = TestFolder::new("team");
        let broker = broker_in(folder.0.clone());
        let said = answer(&broker, "", &["hunter"], t(10, 0), chrono::FixedOffset::east_opt(0).unwrap()).unwrap();
        assert!(said.contains("  mail: idle. "), "{said}");
        assert!(said.contains("  hunter: working now. "), "{said}");
        assert!(said.contains("    @gmail new-mail  every 15 min"), "{said}");
        assert!(said.contains("    runs no job by itself"), "{said}");
        ask(&broker, "archive instagram", t(10, 5));
        let said = ask(&broker, "list", t(10, 6));
        assert!(said.contains("  instagram: archived since 2026-12-30 10:05. "), "{said}");
        assert!(said.contains("next: when its agent is back"), "{said}");
        assert_eq!(ask(&broker, "archive", t(10, 7)), USAGE);
        assert_eq!(ask(&broker, "dismiss mail", t(10, 7)), USAGE);
        assert!(ask(&broker, "archive lumi", t(10, 7)).starts_with("No agent is named lumi."));
        assert_eq!(changes(&broker).unwrap().len(), 1);
    }
}
