use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct MailTree {
    identities: Vec<String>,
    pub(super) outer_archive: bool,
    archive_envelopes: HashSet<String>,
    roles: HashMap<String,String>,
    children: HashMap<String,HashSet<&'static str>>,
}

#[derive(Debug,PartialEq)]
pub(super) enum Part { Standard(&'static str), Named(String) }

fn normal(name:&str)->String { name.trim().to_lowercase() }

fn known_role(name:&str)->Option<&'static str>{
    match routing::folder_role(name,None) { "custom"=>None, role=>Some(role) }
}

fn archive_name(name:&str)->bool {
    matches!(normal(name).as_str(),"archive"|"archives"|"archiv"|"personal archive"|"persönliches archiv"|"outlook-archiv"|"outlook archive")
}

impl MailTree {
    pub(super) fn new(label:&str,email:&str,outer_archive:bool)->Self{
        Self{outer_archive,identities:[label,email].iter().map(|v|normal(v)).filter(|v|!v.is_empty()).collect(),..Self::default()}
    }
    fn envelope(&self,name:&str)->bool{
        let lower=normal(name);
        matches!(lower.as_str(),"outlook-datendatei"|"outlook data file"|"persönliche ordner"|"personal folders"|
            "top of information store"|"top of personal folders"|"oberste ebene des informationsspeichers"|"ipm_subtree"|"[gmail]"|"[google mail]") ||
            self.identities.iter().any(|v| lower.contains('@') && (lower==*v || lower.strip_prefix("postfach - ")==Some(v) || lower.strip_prefix("mailbox - ")==Some(v)))
    }
    fn role(&self,name:&str,archived:bool)->Option<&'static str>{
        if let Some(role)=known_role(name){return Some(role);}
        let lower=normal(name);
        for suffix in [" (nur dieser computer)"," (this computer only)"]{
            if let Some(base)=lower.strip_suffix(suffix){return known_role(base);}
        }
        for separator in [" - "," – "," — "]{
            if let Some((base,qualifier))=lower.split_once(separator){
                if archived || qualifier.contains('@') || self.identities.iter().any(|v|v==qualifier){return known_role(base);}
            }
        }
        None
    }
    pub(super) fn observe(&mut self,path:&str,explicit:Option<&str>){
        if let Some(kind)=explicit{
            self.roles.insert(path.into(),kind.into());
        }
        let Some((parent,leaf))=path.rsplit_once('/')else{return};
        let envelope=parent.rsplit('/').next().unwrap_or(parent);
        // Ordinary mail folders can also contain subfolders called Inbox and Sent.
        // For nonstandard wrapper names, require evidence from the source itself.
        let name=normal(envelope);
        let file_wrapper=name.ends_with(".pst");
        let stored=explicit.and_then(outlook_folders::standard_role);
        if let Some(role)=stored.or_else(||if file_wrapper { self.role(leaf,false) } else { None }) {
            let roles=self.children.entry(parent.to_owned()).or_default();
            roles.insert(role);
            if roles.len()>=2 && known_role(envelope).is_none() {
                self.archive_envelopes.insert(parent.into());
            }
        }
        if (archive_name(envelope) || self.role(envelope,false)==Some("archive"))
            && (self.role(leaf,true).is_some() || self.envelope(leaf) || explicit.is_some_and(|v|v!="custom")){
            self.archive_envelopes.insert(parent.into());
        }
    }
    pub(super) fn parts(&self,path:&str)->Vec<Part>{
        if path.is_empty(){
            return vec![Part::Standard(self.roles.get("").and_then(|r|outlook_folders::standard_role(r)).unwrap_or("inbox"))];
        }
        let mut parts=Vec::new();
        let mut components=path.split('/').filter(|s|!s.is_empty()).peekable();
        let mut prefix=String::new();
        while let Some(leaf)=components.next(){
            if !prefix.is_empty(){prefix.push('/');} prefix.push_str(leaf);
            let explicit=self.roles.get(&prefix).and_then(|v|outlook_folders::standard_role(v));
            let root=parts.is_empty();
            let namespace=matches!(parts.as_slice(),[Part::Standard("inbox")]) && path.starts_with("INBOX/") && !self.roles.contains_key("INBOX");
            if (root||namespace) && (self.archive_envelopes.contains(&prefix) && !self.roles.contains_key(&prefix) || self.outer_archive && archive_name(leaf)) && (components.peek().is_some() || !archive_name(leaf) && self.role(leaf,false)!=Some("archive")){
                parts.clear();continue;
            }
            if root && !self.roles.contains_key(&prefix) && self.envelope(leaf){continue;}
            let role=explicit.or_else(||{
                if root || namespace && !self.roles.contains_key(&prefix){
                    self.role(leaf,prefix.rsplit_once('/').is_some_and(|(p,_)|self.archive_envelopes.contains(p)))
                }else{None}
            });
            if let Some(role)=role{
                parts.clear();parts.push(Part::Standard(role));
            }else{parts.push(Part::Named(leaf.into()));}
        }
        if parts.is_empty(){parts.push(Part::Standard("inbox"));}
        parts
    }
    pub(super) fn destination(&self,db:&Connection,owner:i64,path:&str,publish:Option<i64>)->Result<i64>{
        let mut parent=None;
        for part in self.parts(path){
            let (name,role)=match &part{Part::Standard(role)=>("",*role),Part::Named(name)=>(name.as_str(),"custom")};
            parent=Some(routing::destination(db,owner,parent,name,role,publish)?);
        }
        Ok(parent.expect("mailbox path contains a destination"))
    }
}

