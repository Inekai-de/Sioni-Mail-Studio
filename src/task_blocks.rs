//! A task may reserve several independent pieces of time in a local calendar.
//! The association and estimate never enter the VTODO or VEVENT payload.
use crate::{calendar_books,store::{self,n,s}};
use anyhow::{ensure,Context,Result};
use chrono::{Local,NaiveDateTime,TimeZone};
use rusqlite::{params,Connection,TransactionBehavior};
use serde_json::{json,Value};

const STALE:&str="Die Aufgabe oder der Kalender wurde geändert. Bitte erneut öffnen.";
const TIME:&str="Bitte Beginn und Dauer der Zeitblöcke prüfen.";
const EFFORT:&str="Bitte den Zeitaufwand in Minuten angeben.";

pub fn estimate(db:&Connection,task:i64,value:&Value)->Result<()> {
    let minutes=value.as_i64().context(EFFORT)?;
    ensure!((0..=i32::MAX as i64).contains(&minutes),EFFORT);
    if minutes==0 {
        db.execute("DELETE FROM task_estimates WHERE task=?",[task])?;
    } else {
        db.execute("INSERT INTO task_estimates(task,minutes) VALUES(?,?)
            ON CONFLICT(task) DO UPDATE SET minutes=excluded.minutes",params![task,minutes])?;
    }
    Ok(())
}

fn interval(row:&Value)->Result<(i64,i64)> {
    let parse=|k|->Result<i64>{
        let stamp=NaiveDateTime::parse_from_str(s(row,k),"%Y-%m-%dT%H:%M").context(TIME)?;
        ensure!(stamp.format("%Y-%m-%dT%H:%M").to_string()==s(row,k),TIME);
        Ok(Local.from_local_datetime(&stamp).single().context(TIME)?.timestamp())
    };
    let start=parse("start")?;
    let end=parse("end")?;
    ensure!(end>start,TIME);
    Ok((start,end))
}

fn book(db:&Connection,a:&Value,task:&Value)->Result<Value>{
    let id=n(task,"id");
    ensure!(n(task,"done")==0 && task["title"]==a["title"] && task["due"]==a["due"]
        && task["estimate"]==a["estimate"] && n(a,"dav_source")==0,STALE);
    ensure!(db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0))?==n(a,"revision"),STALE);
    calendar_books::validate_assignment(db,a)?;
    let blocks=a["blocks"].as_array().context(TIME)?;
    ensure!(!blocks.is_empty(),TIME);
    let mut times=blocks.iter().map(interval).collect::<Result<Vec<_>>>()?;
    times.sort_unstable();
    ensure!(times.windows(2).all(|pair|pair[0].1<=pair[1].0),TIME);
    let mut ids=Vec::new();
    for row in blocks {
        // Private by default, even when the target calendar is shared. No
        // task notes, mail references or participant data are copied.
        db.execute("INSERT INTO events(title,start,end,uid,show_as,calendar_private,local_calendar)
            VALUES(?,?,?,?,'busy',1,?)",params![s(task,"title"),s(row,"start"),s(row,"end"),
            uuid::Uuid::new_v4().to_string(),a["local_calendar"].as_i64()])?;
        let event=db.last_insert_rowid();
        db.execute("INSERT INTO task_blocks(event,task) VALUES(?,?)",params![event,id])?;
        ids.push(event);
    }
    Ok(json!(ids))
}

pub fn command(db:&mut Connection,a:&Value)->Result<Value>{
    let op=s(a,"op");
    if op=="list" {
        return Ok(store::rows(db,"SELECT t.id,t.title,t.due,t.done,coalesce(x.minutes,0) AS estimate,
            (SELECT count(*) FROM task_blocks b WHERE b.task=t.id) AS planned
            FROM tasks t LEFT JOIN task_estimates x ON t.id=x.task
            WHERE t.done=0 ORDER BY t.due='',t.due,t.priority DESC,t.id",[])?.into());
    }
    if op=="event" {
        return Ok(store::rows(db,"SELECT t.id,t.title,t.done FROM task_blocks b JOIN tasks t ON b.task=t.id WHERE b.event=?",
            [n(a,"event")])?.pop().unwrap_or(Value::Null));
    }
    let tx=db.transaction_with_behavior(if op=="book"{TransactionBehavior::Immediate}else{TransactionBehavior::Deferred})?;
    let id=n(a,"task");
    let task=store::rows(&tx,"SELECT t.id,t.title,t.done,t.due,coalesce(e.minutes,0) AS estimate
        FROM tasks t LEFT JOIN task_estimates e ON e.task=t.id WHERE t.id=?",[id])?.pop().context(STALE)?;
    let out=match op {
        "task"=>{
            let blocks=store::rows(&tx,"SELECT e.id,e.title,e.start,e.end,e.all_day,e.local_calendar,e.recurrence
                FROM events e JOIN task_blocks b ON b.event=e.id WHERE b.task=? ORDER BY e.start,e.id",[id])?;
            json!({"task":task,"blocks":blocks})
        },
        "book"=>book(&tx,a,&task)?,
        _=>anyhow::bail!(STALE)
    };
    tx.commit()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_blocks_keep_deadline_across_restart_and_refuse_stale_booking()->Result<()>{
        let dir=tempfile::tempdir()?;
        let mut db=store::Store::open(dir.path())?.db()?;
        let id=crate::planning::save_task(&db,&json!({"title":"Budget","due":"2031-02-25","estimate":180}))?;
        let revision=|db:&Connection|db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0));
        let mut args=json!({"op":"book","task":id,"title":"Budget","due":"2031-02-25","estimate":180,"revision":revision(&db)?,
            "blocks":[{"start":"2031-02-19T13:00","end":"2031-02-19T14:00"},{"start":"2031-02-19T13:30","end":"2031-02-19T14:00"}]});
        assert!(command(&mut db,&args).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM events",[],|r|r.get::<_,i64>(0))?,0);
        args["blocks"][1]=json!({"start":"2031-02-21T11:00","end":"2031-02-21T13:00"});
        let ids=command(&mut db,&args)?;
        assert_eq!(ids.as_array().unwrap().len(),2);
        assert!(command(&mut db,&args).is_err());
        drop(db);
        let mut db=store::Store::open(dir.path())?.db()?;
        let loaded=command(&mut db,&json!({"op":"task","task":id}))?;
        assert_eq!(loaded["task"]["estimate"],180);
        assert_eq!(loaded["task"]["due"],"2031-02-25");
        assert_eq!(loaded["blocks"].as_array().unwrap().len(),2);
        assert_eq!(command(&mut db,&json!({"op":"event","event":ids[1]}))?["id"],id);
        assert_eq!(db.query_row("SELECT count(*) FROM events WHERE calendar_private=1",[],|r|r.get::<_,i64>(0))?,2);
        db.execute("DELETE FROM events WHERE id=?",[ids[0].as_i64()])?;
        assert_eq!(command(&mut db,&json!({"op":"task","task":id}))?["blocks"].as_array().unwrap().len(),1);
        args["revision"]=revision(&db)?.into();
        crate::planning::save_task(&db,&json!({"id":id,"done":true}))?;
        assert!(command(&mut db,&args).is_err());
        db.execute("DELETE FROM tasks WHERE id=?",[id])?;
        assert!(command(&mut db,&json!({"op":"event","event":ids[1]}))?.is_null());
        assert_eq!(db.query_row("SELECT count(*) FROM events",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }
}
