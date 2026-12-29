use crate::store::{self, s};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

fn domain_key(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '*' | '@' | '/' | '\\' | ':' | '%' | '#' | '?' | '[' | ']'
                )
        })
    {
        return None;
    }
    let url::Host::Domain(host) = url::Host::parse(value).ok()? else {
        return None;
    };
    let valid = host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        });
    valid.then_some(host)
}

fn mailbox(value: &str) -> Option<(String, String)> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 1024
        || value
            .chars()
            .any(|c| c.is_control() || crate::protection::bidi(c))
    {
        return None;
    }
    let raw = if store::valid_email(value) {
        value.to_owned()
    } else {
        let list = mailparse::addrparse(value).ok()?;
        let [mailparse::MailAddr::Single(single)] = list.as_slice() else {
            return None;
        };
        if !store::valid_email(&single.addr) {
            return None;
        }
        single.addr.clone()
    };
    // A hidden character in the actual mailbox must not disappear during IDNA conversion.
    if crate::protection::sensitive_text(&raw) { return None; }
    let (local, host) = raw.rsplit_once('@')?;
    let domain = domain_key(host);
    let address = format!(
        "{}@{}",
        local.to_lowercase(),
        domain.as_deref().unwrap_or(host).to_lowercase()
    );
    Some((address, domain.unwrap_or_default()))
}

// Older sender rules stored internationalised domains as entered.
fn legacy_address(canonical: &str) -> std::borrow::Cow<'_, str> {
    if let Some((local, domain)) = canonical.rsplit_once('@') {
        if domain.split('.').any(|label| label.starts_with("xn--")) {
            return format!("{}@{}", local, url::quirks::domain_to_unicode(domain)).into();
        }
    }
    canonical.into()
}

pub(crate) fn rule_keys(source: &str) -> Option<(String, String)> {
    let (address, _) = mailbox(source)?;
    let legacy = legacy_address(&address).into_owned();
    Some((address, legacy))
}

fn entered_domain(value: &str) -> Option<String> {
    let raw = value.strip_prefix("*@").or_else(|| value.strip_prefix('@')).unwrap_or(value);
    if raw.trim() != raw { return None; }
    domain_key(raw)
}

pub(crate) fn block(db: &Connection, kind: &str, source: &str) -> Result<()> {
    db.execute("INSERT INTO global_sender_rules(kind,source,blocked) VALUES(?1,?2,1)
        ON CONFLICT(kind,source) DO UPDATE SET blocked=1", params![kind,source])?;
    Ok(())
}

pub fn migrate_blocks(db: &Connection) -> Result<()> {
    // Store::open runs this inside the profile migration transaction. Legacy allowances stay per mailbox.
    let old = store::rows(db,"SELECT DISTINCT 'address' AS kind,address AS source FROM spam_senders WHERE blocked=1
        UNION SELECT 'domain',domain FROM mail_blocked_domains",[])?;
    for row in old {
        let source = s(&row,"source").trim();
        let (kind, key) = if s(&row,"kind") == "domain" || source.starts_with("*@") {
            ("domain",entered_domain(source))
        } else { ("address",rule_keys(source).map(|pair| pair.0)) };
        let key = key.unwrap_or_else(|| source.to_lowercase());
        db.execute("INSERT OR IGNORE INTO global_sender_rules(kind,source,blocked) VALUES(?,?,1)",params![kind,key])?;
    }
    db.execute("DELETE FROM spam_senders WHERE blocked=1",[])?;
    db.execute("DELETE FROM mail_blocked_domains",[])?;
    Ok(())
}

#[derive(Default, Serialize)]
pub struct Sources {
    pub address: String,
    pub domain: String,
    pub address_safe: bool,
    pub domain_safe: bool,
    pub domain_blocked: bool,
    pub always_allowed: bool,
    pub sender_rule: Option<bool>,
}
impl Sources {
    pub fn trusted(&self) -> bool {
        self.sender_rule != Some(true) && (self.always_allowed
            || (!self.domain_blocked && (self.address_safe || self.domain_safe)))
    }
    // A picture-only permission, a ham verdict or a spam override is not
    // the per-mailbox consent given under "Sichere Absender und Domains".
    pub(crate) fn full_grant(&self) -> bool {
        !self.domain_blocked && self.sender_rule != Some(true)
            && (self.address_safe || self.domain_safe)
    }
    pub(crate) fn granted_for(&self, db: &Connection, id: i64) -> Result<bool> {
        Ok(self.full_grant() && crate::sender_identity::provider_outcome(db,id)? != "fail")
    }
    pub fn spam_policy(&self) -> Option<bool> {
        if self.sender_rule == Some(true) { Some(true) }
        else if self.always_allowed { Some(false) }
        else if self.domain_blocked { Some(true) }
        else if self.address_safe || self.domain_safe { Some(false) }
        else { self.sender_rule }
    }
}

pub fn lookup(db: &Connection, owner: i64, value: &str) -> Result<Sources> {
    let Some((address, domain)) = mailbox(value) else {
        return Ok(Sources::default());
    };
    let (address_safe, domain_safe, domain_blocked, global_address, local_rule) = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM mail_trusted_sources WHERE owner=?1 AND kind='address' AND source=?2 COLLATE NOCASE),
                EXISTS(SELECT 1 FROM mail_trusted_sources WHERE owner=?1 AND kind='domain' AND source=?3 COLLATE NOCASE),
                EXISTS(SELECT 1 FROM global_sender_rules WHERE kind='domain' AND source=?3 AND blocked=1),
                (SELECT blocked FROM global_sender_rules WHERE kind='address' AND source=?2),
                (SELECT blocked FROM spam_senders WHERE owner=?1 AND address IN (?2,?4) ORDER BY blocked DESC LIMIT 1)"
    )?.query_row(params![owner,address,domain,legacy_address(&address).as_ref()], |r|
        Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get::<_,Option<bool>>(3)?,r.get::<_,Option<bool>>(4)?)))?;
    Ok(Sources {address,domain,address_safe,domain_safe,domain_blocked,
        always_allowed:global_address==Some(false),sender_rule:global_address.filter(|v| *v).or(local_rule)})

}

fn message_sender(db: &Connection, id: i64) -> Result<(i64, String)> {
    db.prepare_cached("SELECT coalesce(account_id,0),sender FROM messages WHERE id=?")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .context("Diese Nachricht existiert nicht mehr.")
}

pub(crate) fn skip_web_comparison(db: &Connection, id: i64) -> Result<bool> {
    let (owner, sender) = message_sender(db, id)?;
    lookup(db, owner, &sender)?.granted_for(db, id)
}

pub fn for_message(db: &Connection, id: i64) -> Result<Value> {
    let (owner, sender) = message_sender(db, id)?;
    let mut result = serde_json::to_value(lookup(db, owner, &sender)?)?;
    result["owner"] = json!(owner);
    Ok(result)
}

pub fn allow_spam_sender(db: &mut Connection, id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let sender: String = tx.query_row("SELECT m.sender FROM messages m JOIN folders f ON f.id=m.folder_id
        WHERE m.id=? AND f.kind='junk' AND f.trash_root IS NULL", [id], |r|r.get(0))
        .optional()?.context("Die Nachricht liegt nicht mehr im Spamordner.")?;
    let (address, _) = mailbox(&sender).context("Keine eindeutige Absenderadresse")?;
    tx.execute("INSERT INTO global_sender_rules(kind,source,blocked) VALUES('address',?,0)
        ON CONFLICT(kind,source) DO UPDATE SET blocked=0",[&address])?;
    let mut result=crate::rules::mark_batch(&tx,&[id],false,Some("inbox"),false,&[id].into_iter().collect())?;
    result["source"]=json!(address);
    tx.commit()?;
    Ok(result)
}

pub fn change(db: &mut Connection, args: &Value) -> Result<Value> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut kind = s(args,"kind");
    ensure!(matches!(kind,"address" | "domain"), "Ungültige Art der Freigabe.");
    let scope = args["scope"].as_str().unwrap_or("full");
    let enabled = args["enabled"].as_bool().context("Freigabe fehlt.")?;
    let global = matches!(scope,"blocked" | "always");
    let (owner, source) = if let Some(id) = args["id"].as_i64() {
        let (owner, sender) = message_sender(&tx,id)?;
        let (address, domain) = mailbox(&sender).context("Keine eindeutige Absenderadresse")?;
        let source = if kind=="address" {address} else {domain};
        ensure!(!source.is_empty(),"Bitte eine vollständige Domain eingeben.");
        (owner,source)
    } else {
        let owner = if global {-1} else {args["owner"].as_i64().context("Postfach fehlt.")?};
        ensure!(global || owner==0 || tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?)",[owner],|r|r.get::<_,bool>(0))?,
            "Das Postfach existiert nicht mehr.");
        let value=s(args,"source").trim();
        if scope=="blocked" && (value.starts_with("*@") || value.starts_with('@') || !value.contains('@')) {
            kind="domain";
        }
        let source=if kind=="domain" {
            entered_domain(value).context("Bitte eine vollständige Domain eingeben.")?
        } else {
            ensure!(store::valid_email(value) && !(scope=="blocked" && value.contains('*')),"Bitte die genaue Absenderadresse eingeben.");
            mailbox(value).context("Bitte die genaue Absenderadresse eingeben.")?.0
        };
        (owner,source)
    };
    match (scope,kind,enabled) {
        ("blocked",_,true)=>block(&tx,kind,&source)?,
        ("blocked",_,false) | ("always","address",false)=>{
            tx.execute("DELETE FROM global_sender_rules WHERE kind=? AND source=? AND blocked=?",params![kind,source,scope=="blocked"])?;
        }
        ("full",_,true)=>{
            let blocked=if kind=="address" {lookup(&tx,owner,&source)?.spam_policy()==Some(true)}
                else {tx.query_row("SELECT EXISTS(SELECT 1 FROM global_sender_rules WHERE kind='domain' AND source=? AND blocked=1)",[&source],|r|r.get(0))?};
            ensure!(!blocked,"Diese Sperre gilt für alle Postfächer. Entferne sie unter Gesperrt oder lasse die genaue Adresse im Spamordner zu.");
            tx.execute("INSERT OR IGNORE INTO mail_trusted_sources(owner,kind,source) VALUES(?,?,?)",params![owner,kind,source])?;
        }
        ("full",_,false)=>{
            tx.execute("DELETE FROM mail_trusted_sources WHERE owner=? AND kind=? AND source=? COLLATE NOCASE",params![owner,kind,source])?;
        }
        ("filter","address",false)=>{
            tx.execute("DELETE FROM spam_senders WHERE owner=? AND address IN (?2,?3) AND blocked=0",
                params![owner,source,legacy_address(&source).as_ref()])?;
        }
        _=>anyhow::bail!("Ungültige Absenderregel."),
    }
    let owner=if global {-1} else {owner};
    let mailbox:Option<String>=tx.query_row("SELECT email FROM accounts WHERE id=?",[owner],|r|r.get(0)).optional()?;
    tx.commit()?;
    Ok(json!({"owner":owner,"mailbox":mailbox,"source":source,"kind":kind,"enabled":enabled,"scope":scope}))
}
