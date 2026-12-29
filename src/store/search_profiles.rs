//! Saved areas use stable account and folder ids. A mailbox denotes its
//! non-archive folders. Archive selections are exact, even below a shared root.
use serde_json::Value;
use std::collections::BTreeSet;

fn ids(values:&Value) -> Option<String> {
    let ids = values.as_array()?.iter().map(|value| value.as_i64().filter(|n| *n>0))
        .collect::<Option<BTreeSet<_>>>()?;
    Some(ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
}

/// Supports both positional and named-parameter queries. No text from a
/// profile is embedded: only decimal formatting of checked integer IDs.
pub(crate) fn clause(profile:&Value)->String {
    let (Some(accounts),Some(archives))=(ids(&profile["accounts"]),ids(&profile["archives"])) else {
        return "0".into();
    };
    let mut branches=vec![];
    if !accounts.is_empty(){
        branches.push(format!("(f.account_id IN ({accounts}) AND f.id NOT IN (SELECT id FROM searchable_archives126))"));
    }
    if !archives.is_empty(){
        branches.push(format!("(f.id IN ({archives}) AND {})",crate::pdf_search::ARCHIVE_FOLDERS));
    }
    if branches.is_empty(){return "0".into();}
    format!("({}) AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)",branches.join(" OR "))
}

#[cfg(test)]
mod tests {
    use crate::store::{Store,selection_ids,workspace_search};
    use anyhow::Result;
    use serde_json::json;
    #[test]
    fn search_profiles_apply_to_headers_names_attachments_and_archive_text()->Result<()>{
        let tmp=tempfile::tempdir()?;
        let db=Store::open(tmp.path())?.db()?;
        db.execute_batch("DELETE FROM folders; INSERT INTO accounts(id,email) VALUES(1,'a@example.test'),(2,'b@example.test'),(3,'c@example.test');
            INSERT INTO folders(id,account_id,name,kind) VALUES
            (1,1,'A','inbox'),(2,2,'B','inbox'),(3,3,'C','inbox'),(4,1,'Archiv','archive'),
            (5,NULL,'Archiv','archive'),(6,NULL,'Archiv/A','custom'),(7,NULL,'Archiv/B','custom');
            INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,body_state,date)
            SELECT id,account_id,id,'a@example.test','Rubrik','profil'||id,'full',datetime('now') FROM folders WHERE id<=7;
            INSERT INTO attachments(id,message_id,filename,content_type,size,path,is_attachment)
            SELECT id,id,'Rubrik.pdf','application/pdf',240,'attachments/'||id,1 FROM messages;
            INSERT INTO pdf_search_pages(attachment,page,body) SELECT id,1,'Rubrik' FROM attachments;
            INSERT INTO messages(id,account_id,folder_id,subject,body_state,source_key)
            SELECT id+10,account_id,id,'Rubrik','headers','header'||id FROM folders WHERE id<=7;")?;
        let profile=json!({"accounts":[1,2],"archives":[6]});
        let mut a=json!({"kind":"all","query":"Rubrik","search_active":true,"search_profile":profile,"coverage":true});
        let mut selected=selection_ids(&db,&a)?;
        selected.sort_unstable();
        assert_eq!(selected,vec![1,2,6,11,12,16]);
        for group in ["files","pdf"]{
            a["group"]=group.into();
            let found=workspace_search(&db,&a)?;
            assert_eq!(found["incomplete"],3);
            let mut selected=found[group].as_array().unwrap().iter().map(|r|r["message_id"].as_i64().unwrap()).collect::<Vec<_>>();
            selected.sort_unstable();
            assert_eq!(selected,vec![1,2,6]);
        }
        let restored:Value=serde_json::from_str(&a.to_string())?;
        assert_eq!(restored["search_profile"],profile);
        for bad in [json!({"accounts":[],"archives":[]}),json!({"accounts":[],"archives":[1,999]}),
                json!({"accounts":["1) OR 1"],"archives":[6]}),json!(null),json!({"accounts":[1]})]{
            a["search_profile"]=bad;
            assert!(selection_ids(&db,&a)?.is_empty());
            assert!(workspace_search(&db,&a)?["pdf"].as_array().unwrap().is_empty());
        }
        Ok(())
    }
    use serde_json::Value;
}
