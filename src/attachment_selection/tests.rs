use super::*;
use crate::{mime, pdf_search, store};
use rusqlite::params;

const SHARED: &[u8] = b"From: family@example.test\r\nSubject: Family\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nMeeting\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=Plan.PDF\r\n\r\n%PDF-1.4\r\n%%EOF\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <logo>\r\nContent-Disposition: inline; filename=logo.png\r\n\r\nLogo\r\n--b--\r\n";
const PRIVATE: &[u8] = b"From: family@example.test\r\nSubject: Sealed\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n--b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--b--\r\n";

#[test]
fn selected_messages_keep_inline_images_and_protected_content_out_of_the_plan() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db,"guard_attachments",&json!(false))?;
    let inbox = store::folder(&db,None,"Inbox","inbox",None)?;
    let first = mime::store_raw(&store,&db,SHARED,inbox,None,None,None)?;
    let private = mime::store_raw(&store,&db,PRIVATE,inbox,None,None,None)?;
    let headers = db.query_row("INSERT INTO messages(folder_id,source_key,body_state,unread)
        VALUES(?,'remote','headers',1) RETURNING id",[inbox],|r|r.get::<_,i64>(0))?;
    for old in [false,true] {
        if old { db.execute("UPDATE messages SET protected_parts=NULL",[])?; }
        let plan = for_messages(&store,&db,&[first,private,headers,1000000])?;
        let files = plan["files"].as_array().unwrap();
        assert_eq!(files.len(),1);
        assert_eq!(files[0]["filename"],"Plan.PDF");
        assert_eq!(files[0]["message_id"],first);
        let reasons:Vec<_> = plan["pending"].as_array().unwrap().iter().map(|m|m["reason"].as_str().unwrap()).collect();
        assert_eq!(reasons,["protected","fetch","missing"]);
    }
    db.execute("UPDATE messages SET body_state='blocked' WHERE id=?",[first])?;
    db.execute("UPDATE messages SET attachment_checked=1,has_attachments=0 WHERE id=?",[headers])?;
    let plan=for_messages(&store,&db,&[first,headers])?;
    assert_eq!(plan["files"],json!([]));
    assert_eq!(plan["pending"].as_array().unwrap().len(),1);
    assert_eq!(plan["pending"][0]["reason"],"blocked");
    assert!(db.query_row("SELECT unread FROM messages WHERE id=?",[headers],|r|r.get::<_,bool>(0))?);
    Ok(())
}

#[test]
fn combined_filter_runs_before_pagination_and_pdf_page_matches() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db,"guard_attachments",&json!(false))?;
    let inbox = store::folder(&db,None,"Inbox","inbox",None)?;
    let mail = mime::store_raw(&store,&db,SHARED,inbox,None,None,None)?;
    let pdf:i64 = db.query_row("SELECT id FROM attachments WHERE message_id=? AND is_attachment=1",[mail],|r|r.get(0))?;
    for i in 0..110 {
        db.execute("INSERT INTO attachments(message_id,filename,content_type,size,path) VALUES(?,?,'application/octet-stream',1,'attachments/sample')",
            params![mail,format!("School-{i}.DOCX")])?;
    }
    let find=|kind:&str,query:&str,offset:i64|pdf_search::find(&db,&json!({"fileType":kind,"query":query,"offset":offset}),true,100);
    assert_eq!(find("pdf","",0)?[0]["id"],pdf);
    assert_eq!(find("document","School",100)?.len(),10);
    assert!(find("archive","",0)?.is_empty());
    db.execute("INSERT INTO pdf_search_pages(attachment,page,body) VALUES(?,1,'UniqueTerm'),(?,2,'UniqueTerm')",params![pdf,pdf])?;
    assert_eq!(find("pdf","Uniqueter",0)?.len(),2);
    assert!(find("document","Uniqueter",0)?.is_empty());
    assert_eq!(file_type("scan","IMAGE/TIFF; name=Scan"),"image");
    assert_eq!(file_type("sheet.xlsx","application/zip"),"document");
    assert_eq!(file_type("a.TAR.GZ","application/octet-stream"),"archive");
    assert_eq!(file_type("music.flac","audio/flac"),"other");
    Ok(())
}

#[test]
fn compose_selection_deduplicates_ids_and_checks_combined_actual_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db,"guard_attachments",&json!(false))?;
    let inbox = store::folder(&db,None,"Inbox","inbox",None)?;
    let mail = mime::store_raw(&store,&db,SHARED,inbox,None,None,None)?;
    let pdf:i64 = db.query_row("SELECT id FROM attachments WHERE message_id=? AND is_attachment=1",[mail],|r|r.get(0))?;
    let result = for_compose(&store,&db,&json!({"ids":[pdf,pdf]}))?;
    assert_eq!(result.as_array().unwrap().len(),1);
    assert!(for_compose(&store,&db,&json!({"ids":[pdf,999999]})).is_err());
    db.execute("INSERT INTO mail_file_notices VALUES(?,'Plan.PDF','Vom Virenschutz gesperrt')",[mail])?;
    assert!(for_compose(&store,&db,&json!({"ids":[pdf],"reviewed":true})).is_err());
    db.execute("DELETE FROM mail_file_notices WHERE message=?",[mail])?;
    let large=store.root.join("attachments").join("large-for-test.dat");
    std::fs::File::create(large)?.set_len(23*1024*1024)?;
    let ids:Vec<i64> = ["first","second"].iter().map(|name| db.query_row("INSERT INTO attachments(message_id,filename,content_type,size,path)
        VALUES(?,?,'application/octet-stream',1,'attachments/large-for-test.dat') RETURNING id",params![mail,name],|r|r.get(0))).collect::<rusqlite::Result<_>>()?;
    let files=for_compose(&store,&db,&json!({"ids":ids}))?;
    assert_eq!(files.as_array().unwrap().len(),2);
    for f in files.as_array().unwrap(){ assert_eq!(f["size"],23*1024*1024); }
    std::fs::OpenOptions::new().write(true).open(store.root.join("attachments/large-for-test.dat"))?.set_len(44*1024*1024)?;
    assert_eq!(for_compose(&store,&db,&json!({"ids":[ids[0]]}))?[0]["size"],44*1024*1024);
    Ok(())
}
