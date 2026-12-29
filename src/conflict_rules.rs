// Rules restrict automatic replies. They never relax sender validation,
// override the opt-in or make a series eligible for automatic rejection.
use super::*;
const KEY:&str = "invite_conflict_rules";

#[derive(serde::Serialize,serde::Deserialize,Debug,Default,PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Rules {
    pub before:u16,
    pub after:u16,
    pub absence_only:bool,
    except:Vec<String>,
}

impl Rules {
    fn parse(value:Value)->Result<Self> {
        let mut rules=serde_json::from_value::<Self>(value).context("Ungültige Konfliktregel.")?;
        ensure!(rules.before<=240 && rules.after<=240,"Bitte 0 bis 240 Minuten eingeben.");
        for name in &mut rules.except {
            *name=name.trim().to_lowercase();
            let valid=match name.strip_prefix('@') {
                Some(domain)=>domain.contains('.') && !domain.contains('@') && store::valid_email(&format!("user@{domain}")),
                None=>store::valid_email(name)
            };
            ensure!(valid && !name.contains(['*','?']),"Bitte eine E-Mail-Adresse oder @domain.de pro Ausnahme eingeben.");
        }
        rules.except.sort();rules.except.dedup();
        Ok(rules)
    }
    pub(super) fn load(db:&Connection)->Result<Self>{
        Self::parse(store::setting(db,KEY,json!(Self::default()))?)
    }
    pub(super) fn excludes(&self,address:&str)->bool{
        self.except.iter().any(|name|name==address || name.starts_with('@') && address.ends_with(name))
    }
}
pub fn rules_command(db:&mut Connection,cmd:&str,a:&Value)->Result<Value>{
    if cmd=="inviteRules" {return Ok(json!(Rules::load(db)?));}
    let rules=Rules::parse(a["rules"].clone())?;
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current=Rules::load(&tx)?;
    if rules!=current {
        if enabled(&tx,AUTO)?{
            // Don't re-evaluate older requests under a new, wider buffer.
            let high:i64=tx.query_row("SELECT COALESCE(MAX(id),0) FROM messages",[],|row|row.get(0))?;
            store::set(&tx,FLOOR,&json!(high))?;
        }
        store::set(&tx,KEY,&json!(rules))?;
    }
    tx.commit()?;
    Ok(json!(rules))
}
