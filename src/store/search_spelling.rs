// Local suggestions drawn only from the same view as the failed query.
// No dictionary of private data is persisted and accepting a suggestion is explicit.
use super::{list_source, params_from_iter, search_fold, Connection, Result, Value};
use std::collections::BTreeMap;

fn near(a: &[char], b: &[char]) -> bool {
    if a.len().abs_diff(b.len()) > 1 { return false; }
    let i = a.iter().zip(b).take_while(|(l,r)| l == r).count();
    if a.len() > b.len() { return a[i+1..] == b[i..]; }
    if b.len() > a.len() { return b[i+1..] == a[i..]; }
    i < a.len() && (a[i+1..] == b[i+1..] ||
        (i+1 < a.len() && a[i] == b[i+1] && a[i+1] == b[i] && a[i+2..] == b[i+2..]))
}

pub(super) fn suggest(db: &Connection, term: &str, scope: &Value) -> Result<Vec<String>> {
    let words: Vec<_> = term.split_whitespace().collect();
    if words.is_empty() || words.len() > 5 || words.iter().any(|w|
        w.chars().count()>44 || !w.chars().all(char::is_alphanumeric)) {
        return Ok(vec![]);
    }
    let folded: Vec<_> = words.iter().map(|w|search_fold(w.to_string())).collect();
    let mut candidates: BTreeMap<String,(String,usize)> = BTreeMap::new();
    let mut args = if scope.is_object() {scope.clone()} else {serde_json::json!({"kind":"all"})};
    args["query"]=Value::Null;
    args["search_active"]=true.into();
    let (filtered, params, _, _) = list_source(&args);
    // Keep the work on a failed lookup bounded, including for large IMAP profiles.
    let mut stmt=db.prepare(&format!("SELECT substr(subject,1,320),substr(sender_name,1,128),substr(sender,1,160)
        FROM ({filtered}) WHERE folder_kind NOT IN ('trash','junk','outbox') AND body_state<>'blocked'
        ORDER BY id DESC LIMIT 1200"))?;
    let mut headers=stmt.query(params_from_iter(params))?;
    while let Some(row)=headers.next()? {
        let header=format!("{} {} {}", row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?);
        let tokens:Vec<_>=header.split(|c:char|!c.is_alphanumeric()).filter(|w|!w.is_empty())
            .map(|w|(w,search_fold(w.to_owned()))).collect();
        let mut missing=folded.iter().enumerate().filter(|(_,key)|!tokens.iter().any(|(_,t)|t.starts_with(key.as_str())));
        let Some((index,key))=missing.next() else {continue};
        if missing.next().is_some() {continue;}
        let input:Vec<_>=key.chars().collect();
        if input.len()<4 || !input.iter().all(|c|c.is_alphabetic()) {continue;}
        let mut seen=std::collections::HashSet::new();
        for (original,token) in tokens {
            if token.chars().count().abs_diff(input.len())>1 || !token.chars().all(char::is_alphabetic)
                || !near(&input,&token.chars().collect::<Vec<_>>()) || !seen.insert(token.clone()) {continue;}
            let mut suggestion=words.clone();
            suggestion[index]=original;
            let name=suggestion.join(" ");
            candidates.entry(search_fold(name.clone())).or_insert((name,0)).1+=1;
        }
    }
    let mut ranked:Vec<_>=candidates.into_values().collect();
    ranked.sort_by(|a,b|b.1.cmp(&a.1).then_with(||a.0.cmp(&b.0)));
    Ok(ranked.into_iter().take(3).map(|p|p.0).collect())
}

pub(super) fn files(db:&Connection, term:&str, page:i64)->Result<Vec<Value>> {
    super::search_tools::files(db,term,&serde_json::json!({"kind":"all"}),page,9)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{folder, workspace_search, Store};
    use serde_json::json;
    use rusqlite::params;

    #[test]
    fn local_search_hints_honour_filters_and_never_mutate_mail() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let db=Store::open(dir.path())?.db()?;
        let inbox=folder(&db,None,"Inbox","inbox",None)?;
        let other=folder(&db,None,"Other","custom",None)?;
        let spam=folder(&db,None,"Spam","junk",None)?;
        let trash=folder(&db,None,"Trash","trash",None)?;
        for (i,f,subject) in [(1,inbox,"Rechnung März"),(2,other,"Zechnung März"),
                 (3,spam,"Wechnung März"),(4,trash,"Lechnung März")] {
            db.execute("INSERT INTO messages(id,folder_id,subject,unread,source_key,body_state)
                VALUES(?,?,?,1,?,'full')",params![i,f,subject,format!("demo{i}")])?;
            db.execute("INSERT INTO attachments(message_id,filename,content_type,is_attachment,size,path)
                VALUES(?,'Überblick.xlsx','application/octet-stream',1,4,'')",[i])?;
        }
        let ask=|q:&str|workspace_search(&db,&json!({"query":q,"group":"spelling","scope":{"folder":inbox}}));
        for typo in ["Rechnugn","Rechnunng","Rechung","Xechnung","Rechmung"] {
            assert_eq!(ask(typo)?["spelling"],json!(["Rechnung"]));
        }
        assert_eq!(ask("Rechung März")?["spelling"],json!(["Rechnung März"]));
        for q in ["Rechnung","Rechung April","rechnung@foo.org","Rech","März"] {
            assert_eq!(ask(q)?["spelling"],json!([]));
        }
        assert_eq!(workspace_search(&db,&json!({"query":"Xechnung","group":"spelling"}))?["spelling"],json!(["Rechnung","Zechnung"]));
        let files=workspace_search(&db,&json!({"query":"ÜBERBLICK","group":"files"}))?;
        assert_eq!(files["files"].as_array().unwrap().len(),2);
        assert!(files["files"][0].get("path").is_none());
        assert_eq!(db.query_row("SELECT SUM(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,4);
        Ok(())
    }
}
