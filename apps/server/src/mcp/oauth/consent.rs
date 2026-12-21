//! The approval screen: who an app works as here, and how much it may do.
//!
//! It is a plain page the server draws, because it opens in whatever
//! browser the app sends its person to, before the web app has loaded.

use super::{AgentChoice, escape_html};

/// How many project names the screen spells out before counting the rest.
const NAMES_SHOWN: usize = 5;

pub(super) struct Consent<'a> {
    pub client_name: &'a str,
    pub person: &'a str,
    /// The projects a new agent could be let into; None when this person
    /// can't make agents.
    pub own: Option<&'a [String]>,
    /// The agents they already have that an app may sign in as.
    pub agents: &'a [AgentChoice],
    pub wants_write: bool,
    pub scope: &'a str,
    /// The request's own fields, as hidden inputs.
    pub hidden: &'a str,
}

struct Choice<'a> {
    value: String,
    title: String,
    about: &'a str,
    /// What to settle when it is the one chosen.
    more: String,
    checked: bool,
}

impl Choice<'_> {
    fn html(&self) -> String {
        let more = if self.more.is_empty() {
            String::new()
        } else {
            format!("<div class=more>{}</div>", self.more)
        };
        format!(
            "<div class=choice><label class=pick><input type=radio name=connect_as value=\"{}\"{}><span><strong>{}</strong><small>{}</small></span></label>{more}</div>",
            escape_html(&self.value),
            if self.checked { " checked" } else { "" },
            escape_html(&self.title),
            self.about,
        )
    }
}

/// "A", "A and B", "A, B, C and 4 more".
fn named(names: &[String]) -> String {
    let shown = if names.len() > NAMES_SHOWN {
        NAMES_SHOWN - 1
    } else {
        names.len()
    };
    let mut parts = names[..shown].to_vec();
    if names.len() > shown {
        parts.push(format!("{} more", names.len() - shown));
    }
    match parts.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The app's own agent, chosen unless they say otherwise.
fn own_agent(client_name: &str, projects: &[String], checked: bool) -> Choice<'static> {
    let joins = match projects.len() {
        0 => String::new(),
        count => format!(
            "<label class=check><input type=checkbox name=join_projects value=on checked><span>Let it into {}<small>{}</small></span></label>",
            if count == 1 {
                "your project".to_owned()
            } else {
                format!("your {count} projects")
            },
            escape_html(&named(projects)),
        ),
    };
    Choice {
        value: "own".to_owned(),
        title: "Itself".to_owned(),
        about: "What it writes is signed by it, so you can tell its work from yours. It can’t read your private messages.",
        more: format!(
            "<label class=field>Its name<input type=text name=agent_name maxlength=80 required autocomplete=off value=\"{}\"></label>{joins}",
            escape_html(client_name)
        ),
        checked,
    }
}

pub(super) fn page(consent: &Consent<'_>) -> String {
    let client_name = escape_html(consent.client_name);
    // Connected before: the agent it was given then is the usual answer.
    let known = consent.agents.iter().find(|agent| {
        agent
            .display_name
            .trim()
            .eq_ignore_ascii_case(consent.client_name.trim())
    });
    let existing = |agent: &AgentChoice, checked: bool| Choice {
        value: format!("agent:{}", agent.connection_id),
        title: agent.display_name.clone(),
        about: "An agent you already have. It reaches what that agent reaches.",
        more: String::new(),
        checked,
    };
    let mut choices = String::new();
    if let Some(known) = known {
        choices.push_str(&existing(known, true).html());
    }
    if let Some(projects) = consent.own {
        choices.push_str(&own_agent(consent.client_name, projects, known.is_none()).html());
    }
    choices.push_str(
        &Choice {
            value: "self".to_owned(),
            title: format!("You, {}", consent.person),
            about: "It reaches everything you can, private messages too, and what it writes is signed by you.",
            more: format!(
                "<label class=check><input type=checkbox name=show_via value=on checked><span>Add “via {client_name}” to what it writes</span></label>"
            ),
            checked: known.is_none() && consent.own.is_none(),
        }
        .html(),
    );
    let others = consent
        .agents
        .iter()
        .filter(|agent| known.is_none_or(|known| known.connection_id != agent.connection_id))
        .map(|agent| existing(agent, false).html())
        .collect::<String>();
    let others = if others.is_empty() {
        String::new()
    } else {
        format!(
            "<details><summary>One of your other agents</summary><div class=choices>{others}</div></details>"
        )
    };
    let (full, read) = if consent.wants_write {
        (" checked", "")
    } else {
        ("", " checked")
    };
    format!(
        r#"<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content="width=device-width, initial-scale=1"><meta name=referrer content=same-origin><title>Connect {client_name}</title><link rel=stylesheet href=/oauth/consent.css></head><body><main class=card><p class=brand>Agent Workspace</p><h1>Connect {client_name}</h1><form method=post action=/connect/confirm><fieldset><legend>Who does it work as?</legend><div class=choices>{choices}</div>{others}</fieldset><fieldset><legend>What may it do?</legend><div class="choices two"><div class=choice><label class=pick><input type=radio name=access value=full{full}><span><strong>Look and change</strong><small>Send messages, update tasks, edit pages.</small></span></label></div><div class=choice><label class=pick><input type=radio name=access value=read{read}><span><strong>Only look</strong><small>Read what it can reach and change nothing.</small></span></label></div></div></fieldset><input type=hidden name=via_choice value=1>{hidden}<div class=actions><button class=primary name=decision value=approve type=submit>Connect</button><button name=decision value=deny type=submit formnovalidate>Cancel</button></div><p class=note>It asked for: {scope}. Change who it works as, or disconnect it, any time in Account settings under Connected apps.</p></form></main></body></html>"#,
        scope = escape_html(consent.scope),
        hidden = consent.hidden,
    )
}

pub(super) const CSS: &str = r#":root{color-scheme:light dark;--bg:#f6f5f2;--card:#fff;--text:#1d1c1a;--muted:#6b6862;--line:#e3e0d9;--accent:#3b5bdb;--accent-text:#fff;--choice:#faf9f7}
@media (prefers-color-scheme:dark){:root{--bg:#141413;--card:#1f1e1c;--text:#ecebe7;--muted:#a19d95;--line:#34322e;--accent:#7c95f5;--accent-text:#10131f;--choice:#262522}}
*{box-sizing:border-box}body{margin:0;min-height:100vh;display:grid;place-items:center;padding:24px 16px;background:var(--bg);color:var(--text);font:15px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif}
.card{width:100%;max-width:520px;background:var(--card);border:1px solid var(--line);border-radius:14px;padding:28px}
.brand{margin:0 0 8px;color:var(--muted);font-size:13px;font-weight:600;letter-spacing:.02em}
h1{margin:0 0 20px;font-size:22px;line-height:1.25;overflow-wrap:anywhere}
fieldset{border:0;margin:0 0 20px;padding:0;min-width:0}legend{font-weight:600;margin-bottom:8px;padding:0}
.choices{display:grid;gap:8px}.choice{border:1px solid var(--line);border-radius:10px;background:var(--choice)}
.choice:has(.pick input:checked){border-color:var(--accent);box-shadow:0 0 0 1px var(--accent)}
.pick{display:flex;gap:10px;align-items:flex-start;padding:12px;cursor:pointer}.pick span,.check span{display:grid;gap:2px;min-width:0;overflow-wrap:anywhere}small{color:var(--muted);font-size:13px}
input[type=radio],input[type=checkbox]{flex:none;width:16px;height:16px;margin:3px 0 0;accent-color:var(--accent)}
.more{display:none;gap:12px;padding:0 12px 14px 38px}.choice:has(.pick input:checked) .more{display:grid}
.field{display:grid;gap:4px;font-size:13px;font-weight:600}.field input{font:inherit;font-size:16px;font-weight:400;width:100%;padding:8px 10px;border:1px solid var(--line);border-radius:8px;background:var(--card);color:var(--text)}
.check{display:flex;gap:10px;align-items:flex-start;cursor:pointer}
details{margin-top:12px}summary{cursor:pointer;color:var(--accent);padding:4px 0}details[open] summary{margin-bottom:8px}
:is(input,button,summary):focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.actions{display:flex;gap:8px;margin-top:8px}button{font:inherit;min-height:44px;padding:9px 18px;border-radius:9px;border:1px solid var(--line);background:transparent;color:var(--text);cursor:pointer}
button.primary{background:var(--accent);border-color:var(--accent);color:var(--accent-text);font-weight:600}
.note{margin:16px 0 0;color:var(--muted);font-size:13px}
@media (min-width:520px){.choices.two{grid-template-columns:1fr 1fr}}
@media (max-width:519px){.card{padding:20px 16px}.actions button{flex:1}}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn asked<'a>(own: Option<&'a [String]>, agents: &'a [AgentChoice]) -> Consent<'a> {
        Consent {
            client_name: "Desk <1>",
            person: "Ada",
            own,
            agents,
            wants_write: true,
            scope: "read write",
            hidden: "",
        }
    }

    #[test]
    fn an_app_is_its_own_agent_unless_someone_says_otherwise() {
        let projects = ["Home".to_owned(), "Work".to_owned()];
        let html = page(&asked(Some(&projects), &[]));
        assert!(html.contains("value=\"own\" checked"));
        assert!(html.contains("value=\"self\">"));
        assert!(html.contains("your 2 projects<small>Home and Work</small>"));
        assert!(html.contains("Desk &lt;1&gt;") && !html.contains("Desk <1>"));
    }

    #[test]
    fn an_app_connected_before_is_offered_the_agent_it_was() {
        let agents = [
            AgentChoice {
                connection_id: Uuid::from_u128(1),
                display_name: "Rook".into(),
            },
            AgentChoice {
                connection_id: Uuid::from_u128(2),
                display_name: "desk <1>".into(),
            },
        ];
        let html = page(&asked(Some(&[]), &agents));
        assert!(html.contains(&format!("value=\"agent:{}\" checked", Uuid::from_u128(2))));
        assert_eq!(html.matches(&Uuid::from_u128(2).to_string()).count(), 1);
        assert!(html.contains("value=\"own\">"));
    }

    #[test]
    fn someone_who_cannot_make_agents_is_only_asked_about_themselves() {
        let html = page(&asked(None, &[]));
        assert!(html.contains("value=\"self\" checked"));
        assert!(!html.contains("value=\"own\""));
    }

    #[test]
    fn a_long_list_of_projects_is_counted() {
        let names: Vec<String> = ('A'..='H').map(String::from).collect();
        assert_eq!(named(&names[..1]), "A");
        assert_eq!(named(&names[..5]), "A, B, C, D and E");
        assert_eq!(named(&names), "A, B, C, D and 4 more");
    }
}
