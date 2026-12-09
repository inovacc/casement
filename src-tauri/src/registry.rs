//! The registry of the domains (`docs/designs/platform-architecture.md`, "Registry"; slice P4): one typed entry per
//! domain, written from that domain's contract crate. Version 1 is Rust, not a file. Reading it starts nothing.
//!
//! Of an entry this slice holds the id, the contract's version and the Lumi block's tools; limits, capabilities,
//! events, schedules and agents come with the slices that use them. Lumi's catalogue is built from here
//! (`engine.rs`), and a call of one of these tools is routed to the domain's runtime (`tools.rs`).
//!
//! A tool's class is the shell's: an entry asks for `read` or `write` and the shell may only make it stricter
//! (the design, "Lumi", citing R-23.7). Every tool of a domain is treated here as returning outside text.

use serde_json::Value;

/// The version of the registry's own shape.
pub(crate) const VERSION: u32 = 1;

/// One tool of a domain, as the shell holds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolEntry {
    pub name: &'static str,
    pub domain: &'static str,
    pub description: &'static str,
    /// The tool's arguments as a JSON Schema object: the body of `request`.
    pub parameters: Value,
    /// The request of the domain's contract the tool is.
    pub request: &'static str,
    pub write: bool,
    pub kinds: &'static [&'static str],
    /// English, Brazilian Portuguese.
    pub label: (&'static str, &'static str),
    /// The fields of one item of the result that name it to the person.
    pub item_fields: &'static [&'static str],
    /// The members of the result holding the items and how many exist.
    pub items: &'static str,
    pub total: &'static str,
    /// For a paged tool: the result's member that says where the next page begins, and the request's argument for it.
    pub cursor: Option<(&'static str, &'static str)>,
    /// The fixed sentence of the reading list, English and Brazilian Portuguese.
    pub listing: (&'static str, &'static str),
    /// The source whose one-time bring filled the store this tool reads, when the store is a copy (R-22.53).
    pub copy_of: Option<&'static str>,
    /// The one pack and script the tool reads a page with (docs/designs/packs-and-page-scripts.md, R-29); `None` for
    /// a tool that runs no script. The pack host runs a script only for a call of the tool that names it.
    pub script: Option<(&'static str, &'static str)>,
    /// The fixed details the tool's runtime may word a refusal with. Only these, and what the shell itself said, reach
    /// the model or the person as a refusal's detail (R-27b).
    pub fixed_details: &'static [&'static str],
    /// For a tool with a cap of its own and no next page: the most items one read takes. Whether a read was cut is
    /// counted by the shell from the facts of its script's run against this number, and never from a member of the
    /// runtime's answer (the Lumi specification, R-02.95; `tools::enveloped`).
    pub cap: Option<u64>,
}

impl ToolEntry {
    /// `read` or `write`, as `/tools` says it.
    pub(crate) fn class(&self) -> &'static str {
        if self.write {
            "write"
        } else {
            "read"
        }
    }

    /// How many items exist and how many this result holds: what the history keeps of a call, and nothing else.
    pub(crate) fn counts(&self, result: &Value) -> (u64, u64) {
        (result[self.total].as_u64().unwrap_or(0), result[self.items].as_array().map_or(0, |items| items.len() as u64))
    }
}

/// One domain's entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DomainEntry {
    pub id: &'static str,
    pub contract_version: u32,
    pub tools: Vec<ToolEntry>,
    /// What the domain's runtime may ask the shell for, by the protocol's names (the design, "IPC", Authorization):
    /// anything not listed is `unauthorized` (`page_host::asked`).
    pub asks: &'static [&'static str],
}

/// Every domain's entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Domains(Vec<DomainEntry>);

/// The entry of the `jobs` domain, from its contract.
fn jobs() -> DomainEntry {
    use jobs_contract as c;
    let tools = c::TOOLS
        .iter()
        .filter_map(|t| {
            Some(ToolEntry {
                name: t.name,
                domain: c::DOMAIN,
                description: t.description,
                parameters: c::tool_parameters(t.name)?,
                request: t.request,
                write: t.write,
                kinds: t.kinds,
                label: t.label,
                item_fields: t.item_fields,
                items: t.items,
                total: t.total,
                cursor: t.cursor,
                listing: t.listing,
                // The saved postings are a copy of postings brought from elsewhere once; a tool that reads no store
                // (the open page) reads the source itself.
                copy_of: t.reads_store.then_some(c::DOMAIN),
                script: c::tool_script(t.name),
                fixed_details: c::tool_fixed_details(t.name),
                cap: t.cap,
            })
        })
        .collect();
    DomainEntry { id: c::DOMAIN, contract_version: c::VERSION, tools, asks: c::SHELL_ASKS }
}

impl Domains {
    /// The registry of this application. Adding a domain adds a line here and edits no other domain.
    pub(crate) fn of_app() -> Self {
        Self(vec![jobs()])
    }

    #[cfg(test)]
    pub(crate) fn of(entries: Vec<DomainEntry>) -> Self {
        Self(entries)
    }

    pub(crate) fn entries(&self) -> &[DomainEntry] {
        &self.0
    }

    /// Every tool, in the order of the entries.
    pub(crate) fn tools(&self) -> impl Iterator<Item = &ToolEntry> {
        self.0.iter().flat_map(|d| d.tools.iter())
    }

    pub(crate) fn tool(&self, name: &str) -> Option<&ToolEntry> {
        self.tools().find(|t| t.name == name)
    }

    /// Whether the runtime of `domain` may ask the shell for `what`. A domain with no entry may ask for nothing.
    pub(crate) fn may_ask(&self, domain: &str, what: &str) -> bool {
        self.0.iter().any(|d| d.id == domain && d.asks.contains(&what))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_is_built_from_the_contracts_and_every_tool_s_domain_is_one_an_application_names() {
        let domains = Domains::of_app();
        let named: Vec<&str> = crate::apps::APPS.iter().filter_map(|a| a.domain).collect();
        for entry in domains.entries() {
            assert!(named.contains(&entry.id), "{} is the domain of no application", entry.id);
            assert!(entry.tools.iter().all(|t| t.domain == entry.id));
        }
        let tool = domains.tool(jobs_contract::SAVED_LIST_TOOL).expect("the contract's tool is in the registry");
        assert_eq!((tool.domain, tool.request, tool.class()), ("jobs", jobs_contract::SAVED_LIST, "read"));
        assert_eq!(tool.parameters, jobs_contract::tool_parameters(tool.name).unwrap());
        assert_eq!(domains.tools().count(), jobs_contract::TOOLS.len(), "no tool is written here by hand");
        assert!(domains.tool("page_read").is_none(), "the shell's own page tool belongs to no domain");
        let page = domains.tool(jobs_contract::PAGE_OPEN_TOOL).expect("the page tool is in the registry");
        assert_eq!((page.domain, page.request, page.class(), page.copy_of), ("jobs", jobs_contract::PAGE_OPEN, "read", None));
        assert!(tool.copy_of.is_some(), "the saved postings are a copy");
        // The listing reads a page with one script of one pack; the two older tools run none.
        let listed = domains.tool(jobs_contract::PAGE_LISTED_TOOL).expect("the listing tool is in the registry");
        assert_eq!(
            (listed.request, listed.class(), listed.copy_of, listed.script),
            (jobs_contract::PAGE_LISTED, "read", None, Some(("linkedin-jobs", "listing")))
        );
        assert_eq!(listed.fixed_details.len(), 2);
        assert_eq!((tool.script, page.script, tool.fixed_details.len(), page.fixed_details.len()), (None, None, 0, 0));
        // The pack a tool names is one an application of its domain names, and it is loaded with that script.
        let host = crate::pack_host::PackHost::of_app();
        for tool in domains.tools() {
            if let Some((pack, script)) = tool.script {
                assert!(
                    crate::apps::APPS.iter().any(|a| a.domain == Some(tool.domain) && a.packs.contains(&pack)),
                    "{} names a pack no application of {} has",
                    tool.name,
                    tool.domain
                );
                assert!(host.packs().pack(pack).is_some_and(|p| p.script(script).is_some()), "{}", tool.name);
            }
        }
    }

    #[test]
    fn a_domain_may_ask_the_shell_only_for_what_its_entry_lists_by_the_protocol_s_names() {
        let domains = Domains::of_app();
        assert!(domains.may_ask("jobs", "store") && domains.may_ask("jobs", "page") && domains.may_ask("jobs", "script"));
        for what in ["secret", "net", "schedule", "blob", "sql", ""] {
            assert!(!domains.may_ask("jobs", what), "{what}");
        }
        assert!(!domains.may_ask("alpha", ipc::runtime::PAGE), "a domain with no entry asks for nothing");
    }

    #[test]
    fn a_tool_s_names_are_unique_and_its_counts_come_from_the_members_its_contract_names() {
        let domains = Domains::of_app();
        let mut names: Vec<&str> = domains.tools().map(|t| t.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), domains.tools().count());
        let tool = domains.tool(jobs_contract::SAVED_LIST_TOOL).unwrap();
        let page = serde_json::json!({ "postings": [{ "title": "a" }, { "title": "b" }], "total": 129 });
        assert_eq!(tool.counts(&page), (129, 2));
        assert_eq!(tool.counts(&Value::Null), (0, 0));
    }
}
