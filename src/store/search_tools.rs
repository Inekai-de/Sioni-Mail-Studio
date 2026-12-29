//! Ranked local mail and file suggestions. The list query still controls the
//! active mailbox, filters, visibility and folder. Suggestions never change its
//! pagination, sort, read status or keyboard selection.
use super::{list_source,params_from_iter,rows,search_fold,Connection,Result,Value};
use serde_json::json;

pub(super) fn fts(term:&str)->String {
    term.split_whitespace().take(12)
        .map(|t|format!("\"{}\"*",t.replace('"',"\"\"")))
        .collect::<Vec<_>>().join(" AND ")
}

// Substitute a separate term match while keeping all the user's other filters.
fn source(scope:&Value)->(String,Vec<super::Sql>){
    let mut args=if scope.is_object(){scope.clone()}else{json!({"kind":"all"})};
    args["search_active"]=true.into();
    args["query"]=Value::Null;
    let (filtered,parameters,_,_)=list_source(&args);
    (filtered,parameters)
}

pub(super) fn ranked(db:&Connection,term:&str,scope:&Value)->Result<Vec<Value>> {
    let (filtered,mut args)=source(scope);
    args.push(fts(term).into());
    args.push(search_fold(term.to_owned()).into());
    // Order exact subject/address hits and subject prefixes first, then use
    // FTS5 with a larger weight for subjects and senders than body mentions.
    let sql=format!("WITH allowed AS NOT MATERIALIZED ({filtered}), hits AS MATERIALIZED (
        SELECT rowid AS id, bm25(messages_fts,8.0,6.0,5.0,2.0,1.0) AS relevance
        FROM messages_fts WHERE messages_fts MATCH ?), needle(term) AS (VALUES(?))
        SELECT m.id,m.folder_kind,m.subject AS title,coalesce(nullif(m.sender_name,''),m.sender) AS hint,
          CASE WHEN sioni_search_fold(m.subject)=term THEN 0
               WHEN sioni_search_fold(m.sender)=term OR sioni_search_fold(m.sender_name)=term THEN 1
               WHEN instr(sioni_search_fold(m.subject),term)=1 THEN 2
               WHEN instr(sioni_search_fold(m.subject),term)>0 THEN 3 ELSE 4 END AS tier
        FROM hits JOIN allowed m ON m.id=hits.id CROSS JOIN needle
        WHERE m.folder_kind NOT IN ('junk','outbox') AND m.body_state<>'blocked'
        ORDER BY tier,hits.relevance,m.date_epoch DESC,m.id DESC LIMIT 3");
    rows(db,&sql,params_from_iter(args))
}

pub(super) fn files(db:&Connection,term:&str,scope:&Value,page:i64,limit:i64)->Result<Vec<Value>> {
    let (filtered,mut args)=source(scope);
    args.push(search_fold(term.to_owned()).into());
    args.push(limit.into());
    args.push(page.into());
    // Return metadata only. File content and security checks stay behind the
    // existing previewAttachment command, exclusively on explicit selection.
    let sql=format!("WITH allowed AS NOT MATERIALIZED ({filtered}), needle(term) AS (VALUES(?))
        SELECT m.id,m.folder_kind,m.id AS message_id,a.id AS attachment_id,
            a.filename,a.filename AS title,a.content_type,a.size,
            coalesce(nullif(m.subject,''),m.sender) AS hint
        FROM attachments a JOIN allowed m ON m.id=a.message_id CROSS JOIN needle
        WHERE m.folder_kind NOT IN ('junk','trash','outbox') AND m.body_state='full'
          AND a.is_attachment=1 AND instr(sioni_search_fold(a.filename),term)>0
          AND NOT EXISTS(SELECT 1 FROM mail_file_notices w WHERE w.message=m.id
              AND w.reason='Vom Virenschutz gesperrt' AND w.filename IN ('',a.filename))
        ORDER BY CASE WHEN sioni_search_fold(a.filename)=term THEN 0
            WHEN instr(sioni_search_fold(a.filename),term)=1 THEN 1 ELSE 2 END,
          m.date_epoch DESC,m.id DESC,a.id LIMIT ? OFFSET ?");
    rows(db,&sql,params_from_iter(args))
}

// A header cannot tell us whether the missing body matches. Count possible
// gaps within the actual search scope, before FTS, grouping and pagination.
pub(crate) fn gaps(scope:&Value)->(String,Vec<rusqlite::types::Value>){
    let mut scope=if scope.is_object(){scope.clone()}else{json!({"kind":"all"})};
    for k in ["query","body","attachment_type","full_only","archive_group"] {scope[k]=Value::Null;}
    source(&scope)
}

pub(super) fn incomplete(db:&Connection,scope:&Value)->Result<i64>{
    let (filtered,args)=gaps(scope);
    Ok(db.query_row(&format!("SELECT count(*) FROM ({filtered}) WHERE body_state='headers'"),
        params_from_iter(args),|r|r.get(0))?)
}

pub(super) fn highlights(db:&Connection,term:&str,a:&Value)->Result<Value> {
    let mut result=json!({});
    if a["coverage"]==true {result["incomplete"]=incomplete(db,&a["scope"])?.into();}
    if a["top"]==true {result["top"]=ranked(db,term,&a["scope"])?.into();}
    if a["files"]==true {result["files"]=files(db,term,&a["scope"],0,3)?.into();}
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{folder,selection_ids,workspace_search,Store};
    use rusqlite::params;

    #[test]
    fn search_tools_rank_exact_hits_before_recency_and_keep_scope()->Result<()> {
        let temp=tempfile::tempdir()?;
        let db=Store::open(temp.path())?.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(5,'demo@example.test')",[])?;
        let inbox=folder(&db,Some(5),"Inbox","inbox",None)?;
        let bin=folder(&db,Some(5),"Deleted","trash",None)?;
        let nested=folder(&db,Some(5),"Deleted/Old","custom",None)?;
        let junk=folder(&db,Some(5),"Spam","junk",None)?;
        let local=folder(&db,None,"Local","custom",None)?;
        for (i,dest,subject,body) in [
            (1,inbox,"Projekt",""),(2,inbox,"Projekt Alpha",""),(3,inbox,"Info","Projekt"),
            (4,bin,"Projekt",""),(5,nested,"Projekt",""),(6,junk,"Projekt",""),(7,local,"Projekt","")
        ] {
            db.execute("INSERT INTO messages(id,account_id,folder_id,sender,subject,body_text,date,source_key,unread,body_state)
                VALUES(?,?,?,?,?,?,?,?,1,'full')",
                params![i,(dest!=local).then_some(5),dest,format!("post{i}@demo.test"),subject,body,
                    format!("2026-01-0{i}T12:00:00Z"),format!("s{i}")])?;
        }
        let query=json!({"kind":"all","account":5,"query":"Projekt"});
        let mut ids=selection_ids(&db,&query)?;
        ids.sort_unstable();
        assert_eq!(ids,vec![1,2,3,6]);
        let mut scope=query.clone();
        scope["include_trash"]=true.into();
        let mut included=selection_ids(&db,&scope)?;
        included.sort_unstable();
        assert_eq!(included,vec![1,2,3,4,5,6]);
        let top=ranked(&db,"Projekt",&query)?;
        assert_eq!(top.iter().map(|m|m["id"].as_i64().unwrap()).collect::<Vec<_>>(),[1,2,3]);
        assert_eq!(ranked(&db,"Projekt",&json!({"local_only":true}))?[0]["id"],7);
        assert_eq!(ranked(&db,"Projekt",&json!({"from":"post3","folder":inbox}))?[0]["id"],3);
        assert_eq!(ranked(&db,"Projekt",&scope)?[0]["id"],5);
        assert_eq!(ranked(&db,"Projekt",&json!({"folder":bin}))?[0]["id"],4);
        assert_eq!(workspace_search(&db,&json!({"group":"highlights","query":"Projekt"}))?,json!({}));
        assert_eq!(db.query_row("SELECT SUM(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,7);
        Ok(())
    }

    #[test]
    fn search_tools_files_respect_guards_scope_and_pagination()->Result<()> {
        let temp=tempfile::tempdir()?;
        let db=Store::open(temp.path())?.db()?;
        let inbox=folder(&db,None,"Inbox","inbox",None)?;
        let other=folder(&db,None,"Other","custom",None)?;
        let trash=folder(&db,None,"Trash","trash",None)?;
        for (i,dest,body) in [(1,inbox,"full"),(2,inbox,"headers"),(3,other,"full"),(4,trash,"full")] {
            db.execute("INSERT INTO messages(id,folder_id,subject,body_state,source_key) VALUES(?,?,'Plan',?,?)",
                params![i,dest,body,format!("s{i}")])?;
            for j in 0..5 {
                db.execute("INSERT INTO attachments(id,message_id,filename,is_attachment,content_type,size,path)
                    VALUES(?,?,?,?,'text/plain',32,'invisible')",params![10*i+j,i,format!("Übersicht-{j}.txt"),j>0])?;
            }
        }
        db.execute("INSERT INTO mail_file_notices VALUES(1,'Übersicht-1.txt','Vom Virenschutz gesperrt')",[])?;
        let args=json!({"group":"highlights","query":"ÜBERsicht","files":true,"scope":{"folder":inbox}});
        let matches=workspace_search(&db,&args)?;
        assert!(matches.get("top").is_none());
        let files=matches["files"].as_array().unwrap();
        assert_eq!(files.len(),3);
        assert_eq!(files[0]["attachment_id"],12);
        assert!(files.iter().all(|v|v["message_id"]==1 && v.get("path").is_none()));
        let later=workspace_search(&db,&json!({"group":"files","query":"Übersicht","offset":4}))?;
        assert_eq!(later["files"].as_array().unwrap().len(),3);
        Ok(())
    }
}
