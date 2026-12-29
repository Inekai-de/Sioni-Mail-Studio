use crate::store::{self, n, on, s, setting};
use anyhow::{ensure, Result};
use html5ever::{
    tendril::StrTendril,
    tokenizer::{BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::cell::RefCell;
use url::{Host, Url};

mod identity_checks;
#[cfg(test)]
mod image_trust_tests;
#[cfg(test)]
mod inspection_tests;
#[cfg(test)]
mod web_trust_tests;
mod redirect;
// Reserved flags 2048/4096 and 8192 are set by sender_identity and spam_similarity.
const MAX_SCAN_BYTES: usize = 256 * 1024;
const MAX_LINKS: usize = 256;
const MAX_URL_BYTES: usize = 8192;
const MAX_LABEL_CHARS: usize = 2048;
const BRAND_MISMATCH: i64 = 16384;
const INVISIBLE: i64 = 32768;
const MIXED: i64 = 65536;
// Internal provenance, never a permission or a reason to suppress a warning.
// The old INVISIBLE flag alone cannot distinguish prose from a spoofed address.
const PROSE_BREAK: i64 = 1 << 17;
const IDENTITY_ALERTS: i64 = BRAND_MISMATCH
    | INVISIBLE
    | MIXED
    | crate::sender_identity::NAME_CHANGE
    | crate::sender_identity::DOMAIN_FAIL;

pub(crate) fn text_flags(text: &str) -> i64 {
    let mut end = text.len().min(MAX_SCAN_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    identity_checks::check(&text[..end], false)
}
const DISPLAY_ADDRESS: i64 = 1;
const LINK_MISMATCH: i64 = 2;
const LINK_IDENTITY: i64 = 4;
const LINK_IP: i64 = 8;
const LINK_SCRIPT: i64 = 16;
const PASSWORD_FIELD: i64 = 32;
const FILE_ACTIVE: i64 = 64;
const FILE_DISGUISED: i64 = 128;
const LINK_DOWNGRADE: i64 = 256;
const REPLY_ADDRESS: i64 = 512;
const LINK_LOCAL: i64 = 1024;

pub fn bidi(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
pub fn file_flags(name: &str) -> i64 {
    let leaf = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.'])
        .to_lowercase();
    let (stem, ext) = leaf.rsplit_once('.').unwrap_or(("", ""));
    let active = matches!(
        ext,
        "exe"
            | "com"
            | "scr"
            | "pif"
            | "msi"
            | "msp"
            | "bat"
            | "cmd"
            | "ps1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "lnk"
            | "hta"
            | "chm"
            | "url"
            | "reg"
            | "iso"
            | "img"
            | "dmg"
            | "jar"
            | "docm"
            | "xlsm"
            | "pptm"
    );
    let double = stem.rsplit_once('.').is_some_and(|(_, e)| {
        matches!(
            e,
            "pdf"
                | "doc"
                | "docx"
                | "xls"
                | "xlsx"
                | "txt"
                | "jpg"
                | "jpeg"
                | "png"
                | "rtf"
                | "zip"
        )
    });
    (if active { FILE_ACTIVE } else { 0 })
        | (if name.chars().any(bidi) || active && double {
            FILE_DISGUISED
        } else {
            0
        })
}
fn plain_host(u: &Url) -> &str {
    let h = u.host_str().unwrap_or("").trim_end_matches('.');
    h.strip_prefix("www.").unwrap_or(h)
}
fn printed_url(label: &str) -> Option<Url> {
    let mut l = label.trim();
    if l.len() > MAX_LABEL_CHARS * 4 {
        return None;
    }
    if l.chars().any(char::is_whitespace) {
        // An explanatory caption can precede a displayed URL. Do not treat
        // arbitrary words, product names or abbreviations as domains.
        l = l
            .split_whitespace()
            .map(|w| w.trim_matches(['(', ')', '<', '>', '«', '»', ',', ';']))
            .find(|word| {
                ["https://", "http://", "www."].iter().any(|prefix| {
                    word.get(..prefix.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                })
            })?;
    }
    if let Ok(u) = Url::parse(l) {
        if matches!(u.scheme(), "http" | "https") && u.host().is_some() {
            return Some(u);
        }
    }
    let host = l.split(['/', '?', '#']).next()?;
    // A mail address or ordinary punctuated sentence isn't a displayed web domain.
    if !host.contains('.')
        || !host.rsplit('.').next()?.chars().all(char::is_alphabetic)
        || !host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
    {
        return None;
    }
    Url::parse(&format!("https://{l}")).ok()
}
fn hop_flags(url: &Url, label: &str, skip_web: bool) -> i64 {
    if !matches!(url.scheme(), "http" | "https") {
        return 0;
    }
    let mut f = 0;
    if !url.username().is_empty() || url.password().is_some() {
        f |= LINK_IDENTITY;
    }
    // A downgrade remains a distinct warning, including for a trusted sender.
    // Skip the comparison itself, rather than discarding its result afterwards.
    let downgrade = url.scheme() == "http" && label.to_ascii_lowercase().contains("https://");
    if !skip_web || downgrade {
        if let Some(shown) = printed_url(label) {
            if downgrade {
                f |= LINK_DOWNGRADE;
            }
            if !skip_web {
                let explicit_path = shown.path().trim_end_matches('/');
                if plain_host(&shown) != plain_host(url)
                    || shown.port() != url.port()
                    || !explicit_path.is_empty() && explicit_path != url.path().trim_end_matches('/')
                {
                    f |= LINK_MISMATCH;
                }
            }
        }
    }
    match url.host() {
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => f |= LINK_IP,
        Some(Host::Domain(host)) => {
            let clean = host.trim_end_matches('.');
            if !clean.contains('.') || clean.ends_with(".local") || clean.ends_with(".localhost") {
                f |= LINK_LOCAL;
            }
            if clean.contains("xn--") {
                let (unicode, _) = idna::domain_to_unicode(clean);
                for label in unicode.split('.') {
                    let latin = label
                        .chars()
                        .any(|c| c.is_ascii_alphabetic() || matches!(c, '\u{00c0}'..='\u{024f}'));
                    let other = label.chars().any(|c| matches!(c, '\u{0370}'..='\u{052f}'));
                    if latin && other {
                        f |= LINK_SCRIPT;
                        break;
                    }
                }
            }
        }
        _ => (),
    }
    if label.chars().any(bidi) {
        f |= LINK_SCRIPT;
    }
    f
}
fn inspect_target(raw: &str, url: &Url, label: &str, skip_web: bool) -> (i64, Vec<Url>) {
    let chain = redirect::destinations(url);
    let mut flags = identity_checks::check(raw, true);
    if !skip_web {
        flags |= identity_checks::check(label, true);
    }
    for (index, hop) in std::iter::once(url).chain(&chain).enumerate() {
        // A visible tracking URL is not masquerading as its embedded site.
        let shown = if index == chain.len() && (chain.is_empty() || raw.trim() != label.trim()) {
            label
        } else {
            ""
        };
        flags |= hop_flags(hop, shown, skip_web);
        if hop.as_str().contains('%') {
            let decoded = percent_encoding::percent_decode_str(hop.as_str()).decode_utf8_lossy();
            flags |= identity_checks::check(&decoded, true);
        }
    }
    if url.scheme() == "mailto" && store::valid_email(label.trim()) {
        if let Ok(draft) = mailto_draft(url) {
            if !s(&draft, "to").eq_ignore_ascii_case(label.trim()) {
                flags |= LINK_MISMATCH;
            }
        }
    }
    (flags, chain)
}

pub(crate) fn inspect_links(a: &Value) -> Result<Value> {
    let links = a["links"]
        .as_array()
        .filter(|a| a.len() <= MAX_LINKS)
        .ok_or_else(|| anyhow::anyhow!("Die Linkprüfung ist unvollständig."))?;
    Ok(Value::Array(links.iter().map(|link| {
        let raw=s(link,"url");
        let label=s(link,"label");
        if raw.len()<=MAX_URL_BYTES && label.chars().take(MAX_LABEL_CHARS + 1).count()<=MAX_LABEL_CHARS {
            if let Ok(url)=Url::parse(raw) {
                if matches!(url.scheme(),"http"|"https"|"mailto") {
                    let (flags,chain)=inspect_target(raw,&url,label,false);
                    return json!({"destinations":chain.iter().map(|u|u.as_str()).collect::<Vec<_>>(),"reasons":reasons(flags)});
                }
            }
        }
        json!({"destinations":[],"reasons":["Die Linkprüfung ist unvollständig."]})
    }).collect()))
}
fn header_flags(h: &Value) -> i64 {
    let sender = s(h, "sender").trim();
    let name = s(h, "sender_name").trim();
    let (displayed, _) = if name.contains('@') {
        crate::mime::address(name)
    } else {
        (String::new(), String::new())
    };
    let mut f = if name.chars().any(bidi)
        || store::valid_email(&displayed) && !displayed.eq_ignore_ascii_case(sender)
    {
        DISPLAY_ADDRESS
    } else {
        0
    };
    let (reply, _) = crate::mime::address(s(h, "reply_to"));
    if let (Some((_, a)), Some((_, b))) = (sender.rsplit_once('@'), reply.rsplit_once('@')) {
        if !a.eq_ignore_ascii_case(b) {
            f |= REPLY_ADDRESS;
        }
    }
    f | identity_checks::brand(name, sender)
        | identity_checks::check(name, true)
        | identity_checks::check(sender, true)
        | identity_checks::check(s(h, "reply_to"), true)
        | text_flags(s(h, "subject"))
}
#[derive(Default)]
struct MarkupState {
    visible: String,
    anchor: Option<(String, String)>,
    flags: i64,
    links: usize,
    ignored: String,
    check_prose: bool,
    skip_web: bool,
    in_link: bool,
    sensitive_break: bool,
}
impl MarkupState {
    fn finish(&mut self) {
        if let Some((href, label)) = self.anchor.take() {
            if let Ok(u) = Url::parse(&href) {
                self.flags |= inspect_target(&href, &u, &label, self.skip_web).0;
            }
        }
    }
}
#[derive(Default)]
struct Markup(RefCell<MarkupState>);
impl TokenSink for Markup {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut st = self.0.borrow_mut();
        match token {
            Token::TagToken(t) => {
                let name = t.name.as_ref();
                if st.check_prose {
                    if matches!(name, "a" | "area") && t.kind == TagKind::StartTag
                        && st.links >= MAX_LINKS
                    {
                        st.sensitive_break = true;
                    }
                    if name == "a" {
                        st.in_link = t.kind == TagKind::StartTag;
                    }
                    for attr in &t.attrs {
                        let value = attr.value.as_ref();
                        if (attr.name.local.as_ref() == "href" && value.len() > MAX_URL_BYTES)
                            || sensitive_text(value)
                            || (value.contains('%')
                                && sensitive_text(
                                    &percent_encoding::percent_decode_str(value)
                                        .decode_utf8_lossy(),
                                ))
                        {
                            st.sensitive_break = true;
                        }
                    }
                }
                if !st.ignored.is_empty() {
                    if t.kind == TagKind::EndTag && name == st.ignored {
                        st.ignored.clear();
                    }
                    return TokenSinkResult::Continue;
                }
                if t.kind == TagKind::StartTag
                    && matches!(name, "script" | "style" | "title" | "textarea")
                {
                    st.ignored = name.into();
                    return TokenSinkResult::Continue;
                }
                if matches!(
                    name,
                    "p" | "div"
                        | "br"
                        | "li"
                        | "td"
                        | "tr"
                        | "th"
                        | "hr"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "section"
                ) {
                    st.visible.push(' ');
                }
                if name == "a" || name == "area" {
                    st.finish();
                    if t.kind == TagKind::StartTag && st.links < MAX_LINKS {
                        st.links += 1;
                        if let Some(h) = t.attrs.iter().find(|a| {
                            a.name.local.as_ref() == "href" && a.value.len() <= MAX_URL_BYTES
                        }) {
                            let label = if name == "area" {
                                t.attrs
                                    .iter()
                                    .find(|a| a.name.local.as_ref() == "alt")
                                    .map(|a| a.value.chars().take(MAX_LABEL_CHARS).collect())
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            };
                            st.anchor = Some((h.value.to_string(), label));
                        }
                    }
                } else if name == "img" && t.kind == TagKind::StartTag {
                    if let Some((_, label)) = &mut st.anchor {
                        if let Some(alt) = t.attrs.iter().find(|a| a.name.local.as_ref() == "alt") {
                            if label.len() < MAX_LABEL_CHARS {
                                label.extend(alt.value.chars().take(MAX_LABEL_CHARS - label.len()));
                            }
                        }
                    }
                } else if name == "input"
                    && t.kind == TagKind::StartTag
                    && t.attrs.iter().any(|a| {
                        a.name.local.as_ref() == "type" && a.value.eq_ignore_ascii_case("password")
                    })
                {
                    st.flags |= PASSWORD_FIELD;
                }
            }
            Token::CharacterTokens(t) if !st.ignored.is_empty() && st.check_prose => {
                if t.chars().any(bidi) {
                    st.sensitive_break = true;
                }
            }
            Token::CharacterTokens(t) if st.ignored.is_empty() => {
                if st.check_prose && st.in_link && sensitive_text(&t) {
                    st.sensitive_break = true;
                }
                st.visible.push_str(&t);
                if let Some((_, label)) = &mut st.anchor {
                    if label.len() < MAX_LABEL_CHARS {
                        label.extend(t.chars().take(MAX_LABEL_CHARS - label.len()));
                    }
                }
            }
            _ => (),
        }
        TokenSinkResult::Continue
    }
}
pub fn content_flags(html: &str) -> i64 {
    content_flags_for(html, false)
}
pub(crate) fn content_flags_for(html: &str, skip_web: bool) -> i64 {
    if html.is_empty() {
        return 0;
    }
    let mut end = html.len().min(MAX_SCAN_BYTES);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let state = scan_markup(&html[..end], false, skip_web);
    state.flags | text_flags(&state.visible)
}
fn scan_markup(html: &str, check_prose: bool, skip_web: bool) -> MarkupState {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let parser = Markup::default();
    parser.0.borrow_mut().check_prose = check_prose;
    parser.0.borrow_mut().skip_web = skip_web;
    let tokenizer = Tokenizer::new(parser, Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut state = tokenizer.sink.0.into_inner();
    state.finish();
    state
}

pub(crate) fn sensitive_text(value: &str) -> bool {
    identity_checks::check(value, true) & INVISIBLE != 0 || value.contains(['\u{200c}', '\u{200d}'])
}

// Permit only ordinary word wrapping. Never classify URL-like text, addresses,
// direction overrides or unrecognized token separators as harmless formatting.
fn prose_only(text: &str) -> bool {
    text.split_whitespace().all(|token| {
        if text_flags(token) & INVISIBLE == 0 {
            return true;
        }
        let word = token.trim_matches(['.', ',', ';', ':', '!', '?', '(', ')', '„', '“', '"']);
        word.chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\u{ad}' | '\u{200b}' | '\u{2060}'))
    })
}

#[cfg(test)]
fn only_prose_breaks(m: &Value) -> bool {
    only_prose_breaks_for(m, false)
}
fn only_prose_breaks_for(m: &Value, skip_web: bool) -> bool {
    let text = s(m, "body_text");
    let html = s(m, "body_html");
    // Missing headers, encrypted content or a truncated scan cannot provide proof.
    if s(m, "body_state") != "full"
        || !m["reply_to"].is_string()
        || !s(m, "pgp_kind").is_empty()
        || !s(m, "smime_kind").is_empty()
        || text.len() > MAX_SCAN_BYTES
        || html.len() > MAX_SCAN_BYTES
        || [
            "sender",
            "sender_name",
            "subject",
            "reply_to",
            "recipient",
            "cc",
            "bcc",
        ]
        .iter()
        .any(|key| sensitive_text(s(m, key)))
        || header_flags(m) != 0
        || !prose_only(text)
    {
        return false;
    }
    let state = scan_markup(html, true, skip_web);
    !state.sensitive_break
        && state.flags == 0
        && prose_only(&state.visible)
        && (text_flags(text) | text_flags(&state.visible)) == INVISIBLE
}

pub(crate) fn prose_image_exception(db: &Connection, id: i64, flags: i64) -> Result<bool> {
    if flags != (INVISIBLE | PROSE_BREAK) {
        return Ok(false);
    }
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM mail_screening WHERE message=?1
        AND complete IN (2,-2) AND reviewed<=0 AND server_mark<=0 AND engine!='spam' AND filed=''
        AND NOT EXISTS(SELECT 1 FROM mail_file_notices WHERE message=?1))",
        )?
        .query_row([id], |r| r.get(0))?)
}
fn reasons(flags: i64) -> Vec<&'static str> {
    [
        (BRAND_MISMATCH, "Der Firmenname passt nicht zu den bekannten Absenderdomains."),
        (INVISIBLE, "Die Nachricht enthält auffällige unsichtbare Zeichen."),
        (MIXED, "Ein Wort enthält Zeichen aus verschiedenen Schriftsystemen."),
        (
            crate::sender_identity::NAME_CHANGE,
            "Du kennst diesen Absendernamen unter einer anderen Domain.",
        ),
        (8192, "Diese Nachricht ähnelt mehreren von dir bestätigten Spam-Mails."),
        (crate::sender_identity::DOMAIN_FAIL, "Dein Postfachanbieter konnte die Absenderdomain nicht bestätigen."),
        (
            DISPLAY_ADDRESS,
            "Der angezeigte Absendername nennt eine andere Adresse oder enthält Richtungswechsel.",
        ),
        (
            LINK_MISMATCH,
            "Bei einem Link weicht die sichtbare Internetadresse vom Ziel ab.",
        ),
        (
            LINK_IDENTITY,
            "Die Webadresse enthält eingebettete Zugangsdaten.",
        ),
        (LINK_IP, "Ein Link führt direkt zu einer IP-Adresse."),
        (
            LINK_SCRIPT,
            "Ein Link enthält verwechselbare Schriftzeichen oder Richtungswechsel.",
        ),
        (LINK_LOCAL, "Ein Link führt zu einem lokalen Netzwerkziel."),
        (
            LINK_DOWNGRADE,
            "Ein als HTTPS angezeigter Link führt zu unverschlüsseltem HTTP.",
        ),
        (
            PASSWORD_FIELD,
            "Im ursprünglichen Nachrichtentext befindet sich ein Passworteingabefeld.",
        ),
        (
            FILE_ACTIVE,
            "Ein Anhang hat einen ausführbaren oder aktiven Dateityp.",
        ),
        (
            FILE_DISGUISED,
            "Ein Anhang hat einen verdeckten Dateityp oder Zeichen, die seinen Namen umkehren.",
        ),
        (
            REPLY_ADDRESS,
            "Antworten gehen an eine andere Domain als die Absenderadresse.",
        ),
    ]
    .into_iter()
    .filter_map(|(bit, reason)| (flags & bit != 0).then_some(reason))
    .collect()
}
fn deceptive(flags: i64) -> bool {
    let evidence = [
        flags & DISPLAY_ADDRESS != 0,
        flags & (LINK_MISMATCH | LINK_IDENTITY | LINK_SCRIPT | LINK_DOWNGRADE) != 0,
        flags & FILE_DISGUISED != 0,
        flags & PASSWORD_FIELD != 0,
    ];
    evidence.into_iter().filter(|e| *e).count() >= 2
}
pub fn notice(flags: i64) -> bool {
    flags & !(REPLY_ADDRESS | LINK_IP | LINK_LOCAL) != 0
}
pub(crate) fn inspect_summary(m: &Value) -> Value {
    let mut flags = header_flags(m)
        | content_flags(s(m, "body_html"))
        | text_flags(s(m, "body_text"))
        | n(m, "attachment_flags");
    for a in m["attachments"].as_array().into_iter().flatten() {
        flags |= file_flags(s(a, "filename"));
    }
    record(flags, "")
}
fn record(flags: i64, filed: &str) -> Value {
    let flags = flags & !PROSE_BREAK;
    json!({"primary":reasons(flags & (BRAND_MISMATCH|INVISIBLE|MIXED)).first(), "flags":flags,"warn":notice(flags)||!filed.is_empty(),"reasons":reasons(flags),"filed":filed})
}
pub fn register_header(db: &Connection, id: i64, h: &Value, server: i64) -> Result<bool> {
    db.execute("INSERT INTO mail_screening(message,flags,inbound,server_mark) VALUES(?,?,1,?) ON CONFLICT(message) DO UPDATE SET inbound=1,server_mark=excluded.server_mark,flags=flags|excluded.flags",params![id,header_flags(h),server])?;
    crate::sender_identity::capture(db,id,h)?;
    if server > 0 {
        return file_if_allowed(db, id, "server");
    }
    Ok(false)
}
pub(crate) fn eligible_for_learning(db: &Connection, id: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM mail_screening s
        JOIN messages m ON m.id=s.message JOIN folders f ON f.id=m.folder_id
        WHERE s.message=? AND s.inbound=1 AND s.reviewed=0 AND s.server_mark>=0
        AND s.filed='' AND f.kind='inbox' AND f.trash_root IS NULL
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id))")?
        .query_row([id], |r|r.get(0))?)
}
pub(crate) fn file_if_allowed(db: &Connection, id: i64, reason: &str) -> Result<bool> {
    let candidate = db.prepare_cached("SELECT coalesce(m.account_id,0),m.sender FROM mail_screening s
        JOIN messages m ON m.id=s.message JOIN folders f ON f.id=m.folder_id WHERE s.message=?
        AND s.inbound=1 AND s.reviewed=0 AND s.server_mark>=0 AND s.filed='' AND f.kind='inbox'")?
        .query_row([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
    let Some((owner,sender)) = candidate else { return Ok(false) };
    if !on(&setting(db, "guard_sort", json!(true))?) ||
        (reason != "windows" && crate::rules::sender_status(db,owner,&sender)? == Some(false)) {
        return Ok(false);
    }
    store::action(db, id, "junk", &Value::Null)?;
    db.execute(
        "UPDATE mail_screening SET filed=? WHERE message=?",
        params![reason, id],
    )?;
    Ok(true)
}
// Full scan version 2. A negative marker means the optional web address
// comparison was omitted. Older releases see it as incomplete and recheck.
fn scan_mode(skip_web: bool) -> i64 {
    if skip_web { -2 } else { 2 }
}
pub fn body(db: &Connection, id: i64, h: &Value, content: i64, size: usize, skip_web: bool) -> Result<()> {
    let flags = header_flags(h) | content;
    db.execute("INSERT INTO mail_screening(message,flags,complete) VALUES(?,?,?) ON CONFLICT(message) DO UPDATE SET complete=excluded.complete,flags=excluded.flags",params![id,flags,scan_mode(skip_web)])?;
    crate::rules::complete_pending(db,id)?;
    if deceptive(flags) {
        file_if_allowed(db, id, "local")?;
    }
    if size <= crate::mail_scanner::MAX_BYTES && crate::mail_scanner::enabled(db)? {
        db.execute("UPDATE mail_screening SET engine='pending' WHERE message=? AND inbound=1 AND reviewed=0 AND server_mark>=0 AND filed='' AND engine='' AND EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=message AND f.kind='inbox')",[id])?;
    }
    Ok(())
}
pub fn block_windows(db: &Connection, id: i64, hash: &str) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let note = "Die Windows-Inhaltsprüfung hat diesen Nachrichteninhalt gesperrt.";
    tx.execute(
        "INSERT OR IGNORE INTO blocked_mail_files VALUES(?,?)",
        params![hash, note],
    )?;
    tx.execute(
        "UPDATE messages SET body_state='blocked',body_note=? WHERE id=?",
        params![note, id],
    )?;
    file_if_allowed(&tx, id, "windows")?;
    tx.commit()?;
    Ok(())
}
pub fn pop3_subject(db: &Connection, id: i64, subject: &str, enabled: bool) -> Result<bool> {
    if enabled && subject.trim_start().get(..6).is_some_and(|v| v.eq_ignore_ascii_case("[spam]")) {
        return file_if_allowed(db, id, "pop3");
    }
    Ok(false)
}
pub fn engine_spam(db: &Connection, id: i64) -> Result<bool> {
    file_if_allowed(db, id, "engine")
}
#[cfg(test)]
pub fn known(db: &Connection, id: i64) -> Result<(i64, String)> {
    Ok(db
        .query_row(
            "SELECT flags,filed FROM mail_screening WHERE message=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}
// A full, revocable mailbox grant takes precedence over textual heuristics.
// Preserve stored evidence so manual inspection and revocation still work.
// Active files, password fields and unsafe targets retain independent protections.
fn display_flags(flags: i64, granted: bool) -> i64 {
    if granted {
        flags & !(INVISIBLE | PROSE_BREAK | MIXED | BRAND_MISMATCH
            | crate::sender_identity::NAME_CHANGE | 8192)
    } else {
        flags
    }
}

// Downloads and link clicks can occur as the user changes trust in another
// window. Never reuse a verdict from the other mode. Only the reader writes
// cached results, so a policy poll cannot move mail or mark it read.
pub(crate) fn policy_verdict(db: &Connection, id: i64, skip_web: bool) -> Result<(i64, String)> {
    let (mut flags, filed, mode): (i64, String, i64) = db.prepare_cached(
        "SELECT flags,filed,complete FROM mail_screening WHERE message=?"
    )?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?.unwrap_or_default();
    if mode != scan_mode(skip_web) && (mode == -2 || (skip_web && flags & LINK_MISMATCH != 0)) {
        let html: Option<String> = db.prepare_cached(
            "SELECT body_html FROM messages WHERE id=? AND body_state='full'"
        )?.query_row([id], |r| r.get(0)).optional()?;
        if let Some(html) = html.filter(|v| !v.is_empty()) {
            flags = (flags & !LINK_MISMATCH) | content_flags_for(&html, skip_web);
        }
    }
    Ok((display_flags(flags, skip_web), filed))
}

pub fn reading(db: &Connection, id: i64, m: &Value) -> Result<Value> {
    let cached: Option<(i64, String, i64)> = db
        .query_row(
            "SELECT flags,filed,complete FROM mail_screening WHERE message=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (mut flags, filed, complete) = cached.unwrap_or_default();
    // Check stored and new mail against the current mailbox-specific grant.
    // Refresh only on a policy change or a legacy (0/1) scan. Retain all
    // unrelated findings, including attachment and independent identity flags.
    let skip_web = crate::safe_senders::lookup(db, n(m,"account_id"),s(m,"sender"))?
        .granted_for(db, id)?;
    let mode = scan_mode(skip_web);
    if complete != mode && s(m, "body_state") == "full" {
        let html = s(m, "body_html");
        if !html.is_empty() || matches!(complete, 0 | 1) {
            flags &= !LINK_MISMATCH;
        }
        flags |= header_flags(m) | content_flags_for(html, skip_web) | text_flags(s(m, "body_text"));
        for a in m["attachments"].as_array().into_iter().flatten() {
            flags |= file_flags(s(a, "filename"));
        }
        // Reading an older stored message never retroactively files it or queues its contents for a provider.
        let updated = db.execute(
            "INSERT INTO mail_screening(message,flags,complete)
             SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM messages WHERE id=?1
                AND raw_path=?4 AND body_state='full' AND sender=?5 AND coalesce(account_id,0)=?6)
             ON CONFLICT(message) DO UPDATE SET flags=(flags & ~?7)|excluded.flags,complete=excluded.complete",
            params![id,flags,mode,s(m,"raw_path"),s(m,"sender"),n(m,"account_id"),LINK_MISMATCH],
        )?;
        ensure!(updated == 1, "Die Nachricht hat sich geändert. Bitte öffne sie erneut.");
    }
    let mut campaign = 0;
    if !skip_web && crate::spam_similarity::recurring(db, id, m)? {
        campaign = 8192;
    }
    let (identity, outcome) =
        crate::sender_identity::identity(db, id, s(m, "sender_name"), s(m, "sender"))?;
    let mask = crate::sender_identity::NAME_CHANGE
        | crate::sender_identity::DOMAIN_FAIL
        | 8192
        | PROSE_BREAK;
    let mut next = (flags & !mask) | identity | campaign;
    // Re-evaluate old and new messages alike while the full body and Reply-To
    // header are present. Revoking trust never requires changing the message.
    if !skip_web && next == INVISIBLE && only_prose_breaks_for(m, false) {
        next |= PROSE_BREAK;
    }
    if flags != next {
        db.execute(
            "UPDATE mail_screening SET flags=(flags & ~?1)|?2 WHERE message=?3
             AND EXISTS (SELECT 1 FROM messages WHERE id=?3 AND raw_path=?4)",
            params![mask, next & mask, id, s(m, "raw_path")],
        )?;
    }
    let mut result = record(display_flags(next, skip_web), &filed);
    result["provider_auth"] = outcome.into();
    Ok(result)
}
#[cfg(test)]
pub fn private_notice(m: &Value, inner: &Value, outer: (i64, String)) -> Value {
    private_notice_for(m, inner, outer, false)
}
pub(crate) fn private_screening(db: &Connection, id: i64, m: &Value, inner: &Value) -> Result<Value> {
    let skip = crate::safe_senders::skip_web_comparison(db, id)?;
    Ok(private_notice_for(m, inner, policy_verdict(db,id,skip)?, skip))
}
fn private_notice_for(m: &Value, inner: &Value, outer: (i64, String), skip_web: bool) -> Value {
    let mut f = outer.0
        | header_flags(m)
        | content_flags_for(s(inner, "body_html"), skip_web)
        | text_flags(s(inner, "body_text"))
        | n(inner, "attachment_flags");
    for a in inner["attachments"].as_array().into_iter().flatten() {
        f |= file_flags(s(a, "filename"));
    }
    record(display_flags(f, skip_web), &outer.1)
}
pub fn links_blocked(db: &Connection, id: i64) -> Result<bool> {
    let row = db.prepare_cached(
        "SELECT coalesce(m.account_id,0),m.sender,m.body_state='blocked' OR f.kind='junk'
            OR coalesce(s.reviewed,0)>0 OR EXISTS(SELECT 1 FROM folders j WHERE j.account_id IS f.account_id AND j.kind='junk'
                AND coalesce(j.delimiter,f.delimiter,'/')!=''
                AND instr(coalesce(f.remote_name,f.name),coalesce(j.remote_name,j.name)||coalesce(j.delimiter,f.delimiter,'/'))=1),
            coalesce(s.reviewed,0),coalesce(s.filed,'')!='' OR coalesce(s.server_mark,0)>0 OR s.engine IS 'spam'
         FROM messages m JOIN folders f ON f.id=m.folder_id LEFT JOIN mail_screening s ON s.message=m.id WHERE m.id=?"
    )?.query_row([id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?,
        r.get::<_,i64>(3)?,r.get::<_,bool>(4)?))).optional()?;
    let Some((owner,sender,blocked,reviewed,suspect)) = row else { return Ok(true) };
    if blocked { return Ok(true); }
    let policy=crate::rules::sender_status(db,owner,&sender)?;
    Ok(policy == Some(true) || (reviewed==0 && suspect && policy != Some(false)))
}

fn mailto_draft(url: &Url) -> Result<Value> {
    fn decode(raw: &str) -> Result<String> {
        Ok(percent_encoding::percent_decode_str(raw).decode_utf8()?.into_owned())
    }
    fn add_addresses(list: &mut Vec<String>, value: &str) -> Result<()> {
        for address in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
            ensure!(store::valid_email(address) && !address.chars().any(bidi), "Ungültige Empfängeradresse im Link.");
            if !list.iter().any(|v| v.eq_ignore_ascii_case(address)) {
                list.push(address.to_owned());
            }
        }
        Ok(())
    }
    let mut to = Vec::new();
    let mut cc = Vec::new();
    let mut subject = String::new();
    let mut text = String::new();
    ensure!(url.host().is_none() && url.fragment().is_none(), "Ungültige E-Mail-Adresse im Link.");
    let path = decode(url.path())?;
    ensure!(!path.chars().any(char::is_control), "Ungültige E-Mail-Adresse im Link.");
    add_addresses(&mut to, &path)?;
    for field in url.query().unwrap_or("").split('&') {
        let Some((name, raw)) = field.split_once('=') else { continue };
        let key = decode(name)?.to_ascii_lowercase();
        if !matches!(key.as_str(), "to" | "cc" | "subject" | "body") { continue; }
        let value = decode(raw)?;
        if key == "body" {
            ensure!(!value.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')), "Ungültiger Nachrichtentext im Link.");
            text = value.replace("\r\n", "\n").replace('\r', "\n");
        } else {
            ensure!(!value.chars().any(|c| c.is_control() || bidi(c)), "Ungültiges Feld im E-Mail-Link.");
            match key.as_str() {
                "to" => add_addresses(&mut to, &value)?,
                "cc" => add_addresses(&mut cc, &value)?,
                _ => subject = value,
            }
        }
    }
    Ok(json!({"type":"new","to":to.join(", "),"cc":cc.join(", "),"subject":subject,"text":text}))
}

pub fn link(db: &Connection, a: &Value, launch: bool) -> Result<Value> {
    let id = n(a, "id");
    ensure!(
        !links_blocked(db, id)?,
        "Links aus Spam oder gesperrten Nachrichten sind deaktiviert."
    );
    let raw = s(a, "url");
    ensure!(
        raw.len() <= MAX_URL_BYTES && !raw.chars().any(|c| c.is_control() || bidi(c)),
        "Diese Linkadresse ist gesperrt."
    );
    let u = Url::parse(raw)?;
    ensure!(
        matches!(u.scheme(), "https" | "http" | "mailto")
            && u.username().is_empty()
            && u.password().is_none(),
        "Diese Linkadresse ist gesperrt."
    );
    let label = s(a, "label");
    let skip_web = crate::safe_senders::skip_web_comparison(db, id)?;
    let (flags, chain) = inspect_target(raw, &u, label, skip_web);
    let (flags_mail, _) = policy_verdict(db, id, skip_web)?;
    let draft = if u.scheme() == "mailto" {
        Some(mailto_draft(&u)?)
    } else {
        None
    };
    let caution = on(&setting(db, "guard_links", json!(true))?)
        && (flags != 0
            || deceptive(flags_mail)
            || flags_mail & IDENTITY_ALERTS != 0
            || on(&a["private_warning"]));
    let host = u.host_str().unwrap_or(u.path());
    if caution && !on(&a["once"]) {
        return Ok(
            json!({"ask":true,"target":u.as_str(),"host":host,"destinations":chain.iter().map(|u|u.as_str()).collect::<Vec<_>>(),"reasons":reasons(flags | (flags_mail & IDENTITY_ALERTS))}),
        );
    }
    if let Some(draft) = draft {
        return Ok(json!({"ask":false,"compose":draft}));
    }
    if launch {
        crate::profile::external(u.as_str())?;
    }
    Ok(json!({"ask":false}))
}
pub fn reviewed(db: &Connection, id: i64, spam: bool) -> Result<()> {
    db.execute("INSERT INTO mail_screening(message,reviewed) VALUES(?,?) ON CONFLICT(message) DO UPDATE SET reviewed=excluded.reviewed,filed='',engine=CASE WHEN engine='pending' THEN '' ELSE engine END",params![id,if spam{1}else{-1}])?;
    Ok(())
}
pub fn skip_rules(db: &Connection, id: i64) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM mail_screening s JOIN messages m ON m.id=s.message JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND s.filed!='' AND f.kind='junk')",[id],|r|r.get(0))?)
}
