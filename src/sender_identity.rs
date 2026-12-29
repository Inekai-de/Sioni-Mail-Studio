use crate::store::{self, n, s};
use anyhow::{ensure, Result};
use mailparse::MailHeader;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(crate) const NAME_CHANGE: i64 = 2048;
pub(crate) const DOMAIN_FAIL: i64 = 4096;

fn domain(value: &str) -> Option<String> {
    let d = idna::domain_to_ascii(value.trim().trim_end_matches('.'))
        .ok()?
        .to_ascii_lowercase();
    (d.len() <= 253
        && d.contains('.')
        && d.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }))
    .then_some(d)
}

pub(crate) fn headers(headers: &[MailHeader<'_>]) -> Value {
    let mut trace = Vec::new();
    for h in headers.iter().take(160) {
        let key = h.get_key_ref();
        if key.eq_ignore_ascii_case("Authentication-Results")
            || key.eq_ignore_ascii_case("Received")
        {
            let v = h.get_value();
            if v.len() > 4096 || trace.len() >= 48 {
                return Value::Null;
            }
            trace.push(json!([key.eq_ignore_ascii_case("Received"), v]));
        }
    }
    trace.into()
}

fn service(host: &str, custom: &str) -> Option<String> {
    if !custom.is_empty() {
        return domain(custom);
    }
    match host.to_ascii_lowercase().as_str() {
        "imap.gmail.com" | "pop.gmail.com" | "imap.googlemail.com" | "pop.googlemail.com" => {
            Some("mx.google.com".into())
        }
        _ => None,
    }
}

pub(crate) fn configure(db: &Connection, a: &Value) -> Result<()> {
    let account = store::account(db, n(a, "account"))?;
    let server = s(&account, "imap_host");
    let value = s(a, "host").trim();
    if value.is_empty() {
        db.execute(
            "DELETE FROM mailbox_auth_services WHERE owner=?",
            [n(a, "account")],
        )?;
    } else {
        let host = domain(value)
            .filter(|v| v.parse::<std::net::IpAddr>().is_err())
            .ok_or_else(|| anyhow::anyhow!("Gib den vollständigen Namen des Prüfservers ein."))?;
        ensure!(
            matches!(s(&account, "imap_security"), "ssl" | "starttls"),
            "Für die Absenderprüfung ist eine verschlüsselte Postfachverbindung erforderlich."
        );
        db.execute(
            "INSERT OR REPLACE INTO mailbox_auth_services(owner,endpoint,host) VALUES(?,?,?)",
            params![n(a, "account"), server, host],
        )?;
    }
    Ok(())
}

fn result(value: &str, service: &str, from: &str) -> Option<&'static str> {
    // Discard comments and quoted strings before interpreting method and property tokens.
    let mut clean = String::new();
    let (mut comment, mut quote, mut escaped) = (0usize, false, false);
    for ch in value.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if (comment > 0 || quote) && ch == '\\' {
            escaped = true;
            continue;
        }
        if !quote && ch == '(' {
            comment += 1;
            clean.push(' ');
            continue;
        }
        if comment > 0 {
            if ch == ')' {
                comment -= 1;
            }
            continue;
        }
        if ch == '"' {
            quote = !quote;
            clean.push(' ');
            continue;
        }
        if !quote {
            clean.extend(ch.to_lowercase());
        }
    }
    if comment != 0 || quote || escaped {
        return None;
    }
    let mut clauses = clean.split(';');
    let head = clauses.next()?.trim();
    if head != service {
        return None;
    }
    let mut verdict = None;
    for clause in clauses {
        let mut words = clause.split_ascii_whitespace();
        let method = words.next().unwrap_or("");
        if !method.starts_with("dmarc=") {
            continue;
        }
        if verdict.is_some() {
            return None;
        }
        let mut authors = words.filter_map(|p| p.strip_prefix("header.from="));
        if domain(authors.next()?)?.as_str() != from || authors.next().is_some() {
            return None;
        }
        verdict = Some(match method {
            "dmarc=pass" => "pass",
            "dmarc=fail" => "fail",
            _ => return None,
        });
    }
    verdict
}

fn from_boundary(trace: &Value, service: &str, from: &str) -> Option<&'static str> {
    let trace = trace.as_array()?;
    // Only accept an unambiguous report at the provider's delivery hop. Imported headers never enter here.
    // Ignore local delivery timestamps. The first SMTP transfer must be the configured
    // gateway. Received fields further down the sender's message cannot establish trust.
    let mut gateway = None;
    for (i, row) in trace.iter().enumerate().filter(|(_, r)| r[0] == true) {
        let hop = row[1].as_str()?.to_ascii_lowercase();
        let mut words = hop.split_ascii_whitespace();
        match words.next() {
            Some("by") => {
                if words.next()?.trim_end_matches(';') == service {
                    gateway = Some(i);
                    break;
                }
            }
            Some("from") => {
                let mut clean = String::new();
                let mut depth = 0usize;
                for c in hop.chars() {
                    match c {
                        '(' => {
                            depth += 1;
                            clean.push(' ');
                        }
                        ')' => {
                            depth = depth.saturating_sub(1);
                        }
                        ';' if depth == 0 => break,
                        _ if depth == 0 => clean.push(c),
                        _ => {}
                    }
                }
                let mut fields = clean.split_ascii_whitespace();
                if !fields.any(|p| p == "by") || fields.next()?.trim_end_matches('.') != service {
                    return None;
                }
                gateway = Some(i);
                break;
            }
            _ => return None,
        }
    }
    let gateway = gateway?;
    let mut reports = trace.iter().enumerate().filter(|(_, r)| {
        r[0] == false
            && r[1]
                .as_str()
                .and_then(|s| s.split(';').next())
                .is_some_and(|s| s.trim().eq_ignore_ascii_case(service))
    });
    let (index, row) = reports.next()?;
    // A report below the external ingress header can have travelled in the submitted message.
    if reports.next().is_some() || index > gateway {
        return None;
    }
    let (lo, hi) = (index.min(gateway), index.max(gateway));
    if trace[lo + 1..hi].iter().any(|r| r[0] == true) {
        return None;
    }
    result(row[1].as_str()?, service, from)
}

pub(crate) fn capture(db: &Connection, id: i64, h: &Value) -> Result<()> {
    let Some((_, from)) = s(h, "sender").rsplit_once('@') else {
        return Ok(());
    };
    let Some(from) = domain(from) else {
        return Ok(());
    };
    let endpoint:Option<(String,String)>=db.query_row("SELECT a.imap_host,coalesce(p.host,'') FROM messages m JOIN accounts a ON a.id=m.account_id
        LEFT JOIN mailbox_auth_services p ON p.owner=a.id AND p.endpoint=a.imap_host WHERE m.id=? AND a.imap_security IN ('ssl','starttls')",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    if let Some(host) = endpoint.and_then(|(endpoint, custom)| service(&endpoint, &custom)) {
        if let Some(outcome) = from_boundary(&h["auth_trace"], &host, &from) {
            db.execute(
                "INSERT OR REPLACE INTO provider_auth_results(message,outcome,host) VALUES(?,?,?)",
                params![id, outcome, host],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn provider_outcome(db: &Connection, id: i64) -> Result<String> {
    let provider:Option<(String,String,String,String)>=db.query_row("SELECT r.outcome,r.host,a.imap_host,coalesce(p.host,'') FROM provider_auth_results r
        JOIN messages m ON m.id=r.message JOIN accounts a ON m.account_id=a.id LEFT JOIN mailbox_auth_services p ON p.owner=a.id AND p.endpoint=a.imap_host
        WHERE r.message=? AND a.imap_security IN ('ssl','starttls')",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    let outcome = provider
        .filter(|(_, h, ep, c)| service(ep, c).as_ref() == Some(h))
        .map(|v| v.0)
        .unwrap_or_default();
    Ok(outcome)
}

pub(crate) fn identity(
    db: &Connection,
    id: i64,
    name: &str,
    sender: &str,
) -> Result<(i64, String)> {
    let outcome = provider_outcome(db, id)?;
    let mut flags = if outcome == "fail" { DOMAIN_FAIL } else { 0 };
    let name = name.trim();
    if name.chars().count() >= 3 && name.len() <= 256 && !name.contains('@') {
        let mut contacts=store::rows(db,"SELECT name,email,contact_details,raw_vcard FROM contacts WHERE name=? COLLATE NOCASE LIMIT 65",[name])?;
        let mut addresses = Vec::new();
        if contacts.len() < 65 {
            for contact in &mut contacts {
                crate::contact_details::expand(contact);
                addresses.push(s(contact, "email").to_owned());
                addresses.extend(crate::contact_details::addresses(contact));
            }
            let mut q=db.prepare_cached("SELECT s.source FROM mail_trusted_sources s WHERE s.kind='address' AND EXISTS(
                SELECT 1 FROM messages m WHERE m.sender_name=?1 COLLATE NOCASE AND m.sender=s.source COLLATE NOCASE AND m.account_id=s.owner) LIMIT 65")?;
            for row in q.query_map([name], |r| r.get::<_, String>(0))? {
                addresses.push(row?);
            }
        }
        let known: HashSet<_> = addresses
            .iter()
            .filter_map(|a| domain(a.rsplit_once('@')?.1))
            .collect();
        if addresses.len() < 65
            && known.len() == 1
            && sender
                .rsplit_once('@')
                .and_then(|p| domain(p.1))
                .is_some_and(|d| !known.contains(&d))
        {
            flags |= NAME_CHANGE;
        }
    }
    Ok((flags, outcome))
}
