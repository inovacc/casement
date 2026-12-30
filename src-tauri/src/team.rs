//! Lumi's agents: who they are, whether each one works, rests or is archived, and the brake on an archived one (operator:
//! "Eso debería ser fácil de hacer, inclusive archivar agentes. Y archivado el agente no hace absolutamente nada"; the
//! specification's R-14.82).
//!
//! An agent is one of Casement's specialists: an instruction, the tools only it uses, and the jobs the scheduler runs for its
//! application. Lumi, who calls them, is not one of them (L32) and is never listed.
//!
//! Archived, an agent does nothing: its instruction and its tools do not reach the model ([`awake`], [`withheld`]), a call of one
//! of its tools is refused even in the middle of a turn ([`guarded`]), and its jobs are not run (`schedule.rs`). Brought back, it
//! makes up for nothing: a job that came due meanwhile waits a whole interval from the moment it came back.
//!
//! Each change is a row of `agent_change` (who, when, why); the latest row of an agent is its state, and an agent with no row
//! was never archived. When the table cannot be read, every agent counts as archived: the brake never fails open.

use std::sync::{Arc, Mutex, PoisonError};

use broker::Broker;
use chrono::{DateTime, Utc};
use lumi::tools::{Behavior, Entry, ToolError};
use lumi::turn::instruction::Specialist;
use rusqlite::{params, Connection};
use tauri::{AppHandle, Manager};

use crate::app_state::DOMAIN;
use crate::schedule::Job;

/// One of Lumi's agents.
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

/// The agents, in the order they are listed.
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
/// The code of a refused call; its words are in `src/code-words.ts`.
const REFUSED: &str = "agent.archived";

/// What `/team` answers to words it does not understand.
const USAGE: &str = "Usage: /team [list] | /team archive <agent> [why] | /team enable <agent> [why]";

/// The latest change of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) agent: String,
    pub(crate) archived: bool,
    pub(crate) at: String,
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
        .prepare("SELECT agent, to_state, at FROM agent_change WHERE seq IN (SELECT MAX(seq) FROM agent_change GROUP BY agent)")
        .map_err(|e| e.to_string())?;
    let rows = read
        .query_map([], |r| Ok(Change { agent: r.get(0)?, archived: r.get::<_, String>(1)? != ENABLED, at: r.get(2)? }))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn changes(broker: &Broker) -> Result<Vec<Change>, String> {
    broker.shell_read(DOMAIN, changes_in)
}

/// The latest change of the agent that owns the jobs of `application`.
pub(crate) fn change_of_application<'a>(changes: &'a [Change], application: &str) -> Option<&'a Change> {
    let agent = of_application(application)?;
    changes.iter().find(|c| c.agent == agent.id)
}

/// The ids of the archived agents; every agent when the table could not be read.
fn archived_ids(changes: &Result<Vec<Change>, String>) -> Vec<&'static str> {
    let is = |id: &str| changes.as_ref().map_or(true, |all| all.iter().any(|c| c.agent == id && c.archived));
    AGENTS.iter().map(|a| a.id).filter(|id| is(id)).collect()
}

/// The ids of the agents that are archived now.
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

/// Whether the scheduled job `command` of `application` is running for an agent that was archived meanwhile: it asks between two of
/// its steps and ends there. What the person asks for by hand is not the agent's job and goes on.
pub(crate) fn halted(app: &AppHandle, application: &str, command: &str) -> bool {
    crate::schedule::is_running(application, command) && application_rests(app, application)
}

/// The specialists a turn may route to: all but the archived agents'.
pub(crate) fn awake(all: &[Specialist], archived: &[&str]) -> Vec<Specialist> {
    all.iter().filter(|s| !archived.contains(&s.id.as_str())).cloned().collect()
}

/// The tools of the archived agents, which no turn declares.
pub(crate) fn withheld(archived: &[&str]) -> Vec<&'static str> {
    AGENTS.iter().filter(|a| archived.contains(&a.id)).flat_map(|a| a.tools.iter().copied()).collect()
}

/// The tools running now, by the agent that owns each.
static WORKING: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// An agent's mark of working; dropping it takes the mark away.
struct Working(&'static str);

impl Working {
    fn begin(id: &'static str) -> Self {
        WORKING.lock().unwrap_or_else(PoisonError::into_inner).push(id);
        Self(id)
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut all = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = all.iter().position(|id| *id == self.0) {
            all.remove(i);
        }
    }
}

/// `entry` with its agent's brake: a call is refused while the agent is archived, one archived in the middle of a turn too, and
/// the agent shows as working while the call runs. A tool that is no agent's is left as it is.
pub(crate) fn guarded(app: &AppHandle, entry: Entry) -> Entry {
    let app = app.clone();
    guarded_by(entry, move |id| archived(&app).contains(&id))
}

fn guarded_by(mut entry: Entry, rests: impl Fn(&str) -> bool + 'static) -> Entry {
    let Some(agent) = of_tool(&entry.declaration.name) else { return entry };
    entry.behavior = match entry.behavior {
        Behavior::Read(read) => Behavior::Read(Box::new(move |scope, args| run_as(agent, rests(agent.id), || read(scope, args)))),
        other => other,
    };
    entry
}

/// Does `work` as `agent`, which shows as working meanwhile; refused, with nothing done, while it `rests`.
fn run_as<T>(agent: &Agent, rests: bool, work: impl FnOnce() -> Result<T, ToolError>) -> Result<T, ToolError> {
    if rests {
        return Err(ToolError::reason(REFUSED, "this agent is archived and does nothing until the person brings it back"));
    }
    let _working = Working::begin(agent.id);
    work()
}

/// Archives `agent` or brings it back; `false` when it already was so, and then nothing is written.
fn set_archived(broker: &Broker, agent: &Agent, archive: bool, why: &str, at: &str) -> Result<bool, String> {
    broker.shell_write(DOMAIN, &format!("team-{at}"), CHANGED, |conn| {
        let was = changes_in(conn)?.iter().any(|c| c.agent == agent.id && c.archived);
        if was == archive {
            return Ok((false, 0));
        }
        let word = |archived: bool| if archived { ARCHIVED } else { ENABLED };
        conn.execute(
            "INSERT INTO agent_change(agent, from_state, to_state, who, at, reason) VALUES (?1, ?2, ?3, 'person', ?4, ?5)",
            params![agent.id, word(was), word(archive), at, why],
        )
        .map_err(|e| e.to_string())?;
        Ok((true, 1))
    })
}

/// What `/team` lists: each agent, whether it works, rests or is archived, what it does, and its jobs with their last run.
fn list_text(changes: &[Change], jobs: &[Job], working: &[&str], now: DateTime<Utc>, offset: chrono::FixedOffset) -> String {
    let mut lines = vec![format!("Lumi's agents: {}.", AGENTS.len())];
    for agent in AGENTS {
        let own: Vec<&Job> = jobs.iter().filter(|j| agent.application == Some(j.application.as_str())).collect();
        let running = own.iter().any(|j| crate::schedule::is_running(&j.application, &j.command));
        let state = match changes.iter().find(|c| c.agent == agent.id && c.archived) {
            Some(c) if running => format!("archived since {}; its job ends at its next step", crate::app_state::shown(&c.at, offset)),
            Some(c) => format!("archived since {}", crate::app_state::shown(&c.at, offset)),
            None if running || working.contains(&agent.id) => "working now".to_owned(),
            None => "idle".to_owned(),
        };
        lines.push(format!("  {}: {state}. {}", agent.id, agent.does));
        if own.is_empty() {
            lines.push("    runs no job by itself".to_owned());
        }
        lines.extend(own.iter().map(|j| format!("    {}", crate::schedule::job_line(j, now, offset))));
    }
    lines.push("/team archive <agent> stops one; /team enable <agent> brings it back.".to_owned());
    lines.join("\n")
}

/// Does what `/team <words>` asks and answers what to tell the person.
fn answer(broker: &Broker, words: &str, working: &[&str], now: DateTime<Utc>, offset: chrono::FixedOffset) -> Result<String, String> {
    let mut parts = words.trim().splitn(3, char::is_whitespace);
    let (verb, name, why) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or("").trim());
    let archive = match verb.to_lowercase().as_str() {
        "" | "list" => return Ok(list_text(&changes(broker)?, &crate::schedule::jobs(broker)?, working, now, offset)),
        "archive" => true,
        "enable" => false,
        _ => return Ok(USAGE.to_owned()),
    };
    if name.is_empty() {
        return Ok(USAGE.to_owned());
    }
    let Some(agent) = named(name) else {
        let all: Vec<&str> = AGENTS.iter().map(|a| a.id).collect();
        return Ok(format!("No agent is named {name}. The agents are {}.", all.join(", ")));
    };
    let changed = set_archived(broker, agent, archive, why, &crate::history::stamp(now))?;
    Ok(match (changed, archive) {
        (true, true) => {
            format!("{} is archived: Lumi does not call it and its jobs do not run. /team enable {} brings it back.", agent.id, agent.id)
        }
        (true, false) => format!("{} is back. Nothing it missed is made up for: each job waits for its next time.", agent.id),
        (false, true) => format!("{} was already archived; nothing changed.", agent.id),
        (false, false) => format!("{} is not archived; nothing changed.", agent.id),
    })
}

/// `/team [list | archive <agent> [why] | enable <agent> [why]]`.
#[tauri::command]
pub(crate) async fn team_run(app: AppHandle, args: String) -> String {
    let offset = *chrono::Local::now().offset();
    let working = WORKING.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let done = crate::app_state::blocking(app, move |broker| answer(broker, &args, &working, Utc::now(), offset)).await;
    done.unwrap_or_else(|e| format!("The agents could not be read or changed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn t(hour: u32, minute: u32) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("2026-12-30T{hour:02}:{minute:02}:00Z")).unwrap().with_timezone(&Utc)
    }

    fn ask(broker: &Broker, words: &str, at: DateTime<Utc>) -> String {
        answer(broker, words, &[], at, chrono::FixedOffset::east_opt(0).unwrap()).unwrap()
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
            Ok(WORKING.lock().unwrap().contains(&"instagram"))
        };
        assert!(run_as(agent, true, call).is_err());
        assert!(!ran.get(), "refused before anything is read");
        assert!(run_as(agent, false, call).unwrap(), "marked while it runs");
        assert!(ran.get());
        assert!(!WORKING.lock().unwrap().contains(&"instagram"), "the mark goes when the call ends");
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
        assert_eq!(ask(&broker, "delete mail", t(10, 7)), USAGE);
        assert!(ask(&broker, "archive lumi", t(10, 7)).starts_with("No agent is named lumi."));
        assert_eq!(changes(&broker).unwrap().len(), 1);
    }
}
