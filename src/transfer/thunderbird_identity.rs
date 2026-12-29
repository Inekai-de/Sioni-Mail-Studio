use super::*;
use std::collections::{BTreeMap,BTreeSet};

const LIMIT:u64=4*1024*1024;
fn parse(text:&str)->BTreeMap<String,String>{
    let mut prefs=BTreeMap::new();
    for line in text.lines(){
        let Some(data)=line.trim().strip_prefix("user_pref(").and_then(|x|x.strip_suffix(");"))else{continue};
        let Some((key,value))=data.split_once(',')else{continue};
        if !key.contains("mail."){continue;}
        if let (Ok(k),Ok(v))=(serde_json::from_str::<String>(key.trim()),serde_json::from_str::<String>(value.trim())){prefs.insert(k,v);}
    }
    prefs
}
fn addresses(prefs:&BTreeMap<String,String>,source:&str)->Vec<String>{
    let mut found=BTreeSet::new();
    for (key,server) in prefs{
        let Some(account)=key.strip_prefix("mail.account.").and_then(|s|s.strip_suffix(".server"))else{continue};
        let source_key=format!("mail.server.{server}.");
        let relative=prefs.get(&(source_key.clone()+"directory-rel")).or_else(||prefs.get(&(source_key.clone()+"directory")));
        let Some(dir)=relative.map(|d|d.replace('\\',"/").trim_start_matches("[ProfD]").trim_start_matches('/').to_owned())else{continue};
        if dir!=source && !dir.ends_with(&format!("/{source}")){continue;}
        if let Some(ids)=prefs.get(&format!("mail.account.{account}.identities")){
            for id in ids.split(',').map(str::trim){
                if let Some(email)=prefs.get(&format!("mail.identity.{id}.useremail")).filter(|e|e.contains('@')){found.insert(email.trim().to_lowercase());}
            }
        }
        if found.is_empty(){
            if let Some(email)=prefs.get(&(source_key+"userName")).filter(|e|e.contains('@')){found.insert(email.trim().to_lowercase());}
        }
    }
    found.into_iter().collect()
}
pub(super) fn directory_identities(dir:&Path,sources:&mut [Source]){
    let Ok(file)=File::open(dir.join("prefs.js"))else{return};
    let mut text=String::new();if file.take(LIMIT+1).read_to_string(&mut text).is_err() || text.len() as u64>LIMIT{return;}
    let prefs=parse(&text);for source in sources{source.addresses=addresses(&prefs,&source.key);}
}
pub(super) fn zip_identities(zip:&mut ZipArchive<File>,sources:&mut [Source]){
    let mut manifests=BTreeMap::new();
    for source in sources{
        let root=tb_root(&source.key);
        let prefs=manifests.entry(root.to_string()).or_insert_with(||{
            let name=if root.is_empty(){"prefs.js".into()}else{format!("{root}/prefs.js")};
            let mut text=String::new();
            if let Ok(mut f)=zip.by_name(&name){
                if f.size()<=LIMIT{let _=Read::by_ref(&mut f).take(LIMIT+1).read_to_string(&mut text);}
            }
            if text.len() as u64>LIMIT{text.clear();}parse(&text)
        });
        let relative=source.key.strip_prefix(root).unwrap_or(&source.key).trim_start_matches('/');
        source.addresses=addresses(prefs,relative);
    }
}
