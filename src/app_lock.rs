use crate::store::{s, Store};
use aes_gcm::{aead::{Aead, Payload}, Aes256Gcm, KeyInit, Nonce};
use anyhow::{anyhow, bail, ensure, Context, Result};
use data_encoding::BASE32_NOPAD;
use rand::{rngs::OsRng, RngCore};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const DOMAIN: &[u8] = b"Sioni Mail Studio app access v1";
const INVALID: &str = "Passwort oder Code ungültig. Bereits verwendete Authenticator-Codes sind verbraucht.";

#[derive(Clone, Copy, Default, Serialize)]
pub struct Status {
    pub enabled: bool,
    pub locked: bool,
    pub totp: bool,
    pub epoch: u64,
}
#[derive(Default)]
pub struct Session {
    state: Mutex<Status>,
    enrollment: Mutex<Option<Enrollment>>,
    credentials: Mutex<()>,
}
struct Enrollment {
    epoch: u64,
    expires: i64,
    secret: Zeroizing<[u8; 20]>,
    recovery_hash: [u8; 32],
}
#[derive(Serialize, Deserialize)]
struct Record {
    salt: [u8; 16],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
    totp: bool,
    last_step: i64,
    recovery_used: bool,
    failures: u32,
    retry_at: i64,
}
impl Record {
    fn load(db: &Connection) -> Result<Option<Self>> {
        let raw: Option<String> = db.query_row("SELECT record FROM app_access WHERE id=1", [], |r| r.get(0)).optional()?;
        raw.map(|v| serde_json::from_str(&v).context("Die Daten des Passwortschutzes sind beschädigt.")).transpose()
    }
    fn save(&self, db: &Connection) -> Result<()> {
        db.execute("INSERT INTO app_access(id,record) VALUES(1,?) ON CONFLICT(id) DO UPDATE SET record=excluded.record", [serde_json::to_string(self)?])?;
        Ok(())
    }
}
impl Session {
    pub fn initialize(&self, db: &Connection) -> Result<()> {
        let record = Record::load(db)?;
        *self.state.lock().unwrap() = Status {enabled: record.is_some(), locked: record.is_some(),
            totp: record.is_some_and(|r| r.totp), epoch: 0};
        Ok(())
    }
    pub fn status(&self) -> Status { *self.state.lock().unwrap() }
    pub fn lock(&self) -> Result<Status> {
        let mut state = self.state.lock().unwrap();
        ensure!(state.enabled, "Der Passwortschutz ist ausgeschaltet.");
        state.epoch += 1;
        state.locked = true;
        Ok(*state)
    }
}
pub fn preserve_on_restore(previous: &std::path::Path, target: &std::path::Path) -> Result<()> {
    if !previous.is_file() {return Ok(());}
    let old=Connection::open_with_flags(previous,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::vault20::unlock(&old,previous.parent().unwrap())?;
    let present:bool=old.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='app_access')",[],|r|r.get(0))?;
    if present {
        if let Some(active)=Record::load(&old)? {
            let db=Connection::open(target)?;
            db.execute_batch(SCHEMA)?;
            active.save(&db)?;
        }
    }
    Ok(())
}
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS app_access(id INTEGER PRIMARY KEY CHECK(id=1),record TEXT NOT NULL);";
pub fn is_command(cmd: &str) -> bool {
    matches!(cmd, "appLockStatus" | "appLockNow" | "appUnlock" | "appLockEnroll" | "appLockConfigure")
}
pub fn allowed_locked(cmd: &str) -> bool { matches!(cmd, "appLockStatus" | "appUnlock" | "close" | "desktopClosePrompt" | "desktopCancel" | "desktopMinimize" | "desktopDraftReady") }

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    OsRng.try_fill_bytes(&mut bytes).map_err(|_| anyhow!("Sichere Zufallsdaten sind nicht verfügbar."))?;
    Ok(bytes)
}
fn derive(password: &str, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    scrypt::scrypt(password.as_bytes(), salt, &scrypt::Params::new(17, 8, 1, 32)?, key.as_mut())
        .map_err(|_| anyhow!("Passwort konnte nicht verarbeitet werden."))?;
    Ok(key)
}
#[cfg(windows)]
fn totp_mac(secret: &[u8], step: i64) -> Result<[u8; 20]> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_HMAC_SHA1_ALG_HANDLE};
    let mut out = [0; 20];
    let status = unsafe { BCryptHash(BCRYPT_HMAC_SHA1_ALG_HANDLE, secret.as_ptr(), secret.len().try_into()?,
        step.to_be_bytes().as_ptr(), 8, out.as_mut_ptr(), 20) };
    ensure!(status >= 0, "Der Authenticator-Code konnte nicht geprüft werden.");
    Ok(out)
}
#[cfg(not(windows))]
fn totp_mac(secret: &[u8], step: i64) -> Result<[u8; 20]> {
    let key = openssl::pkey::PKey::hmac(secret)?;
    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha1(), &key)?;
    signer.update(&step.to_be_bytes())?;
    let mut out = [0; 20];
    ensure!(signer.sign(&mut out)?==20, "Ungültige Prüfsumme.");
    Ok(out)
}
fn otp(secret: &[u8], step: i64) -> Result<String> {
    let mac = totp_mac(secret, step)?;
    let offset = (mac[19] & 15) as usize;
    let number = u32::from_be_bytes(mac[offset..offset+4].try_into()?) & 0x7fffffff;
    Ok(format!("{:06}", number % 1_000_000))
}
fn valid_step(secret: &[u8], candidate: &str, now: i64, last: i64) -> Result<Option<i64>> {
    if candidate.len() != 6 || !candidate.bytes().all(|b| b.is_ascii_digit()) {return Ok(None);}
    let step = now / 30;
    for current in [step, step-1, step+1] {
        if current > last && bool::from(otp(secret, current)?.as_bytes().ct_eq(candidate.as_bytes())) {
            return Ok(Some(current));
        }
    }
    Ok(None)
}
fn recovery_hash(code: &str) -> [u8; 32] {
    let clean = Zeroizing::new(code.replace([' ', '-'], "").to_ascii_uppercase());
    Sha256::digest(clean.as_bytes()).into()
}
// The authenticated plaintext is one byte for password-only, or a version byte,
// a 20-byte TOTP key and a 32-byte digest of the single-use recovery code.
fn protect(password: &str, enrollment: Option<&Enrollment>, last_step: i64) -> Result<Record> {
    let mut payload = Zeroizing::new(vec![1]);
    if let Some(e) = enrollment {payload.extend_from_slice(e.secret.as_ref()); payload.extend_from_slice(&e.recovery_hash);}
    seal_password(password, &payload, enrollment.is_some(), last_step)
}
fn seal_password(password: &str, payload: &[u8], totp: bool, last_step: i64) -> Result<Record> {
    let salt = random()?;
    let nonce = random()?;
    let key = derive(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())?;
    let ciphertext = cipher.encrypt(Nonce::from_slice(&nonce), Payload {msg: payload, aad: DOMAIN})
        .map_err(|_| anyhow!("Der Passwortschutz konnte nicht gespeichert werden."))?;
    Ok(Record {salt, nonce, ciphertext, totp, last_step, recovery_used:false, failures:0, retry_at:0})
}
struct Proof {
    payload: Zeroizing<Vec<u8>>,
    recovered: bool,
}
fn authenticate(db: &Connection, data: &mut Record, password: &str, code: &str, now: i64) -> Result<Proof> {
    if data.retry_at > now {bail!("Zu viele Versuche. Bitte noch {} Sekunden warten.", data.retry_at-now);}
    ensure!(password.len() <= 1024 && code.len() <= 128, "{INVALID}");
    let key = derive(password, &data.salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())?;
    let payload = cipher.decrypt(Nonce::from_slice(&data.nonce), Payload {msg: &data.ciphertext, aad: DOMAIN}).ok().map(Zeroizing::new);
    let mut authenticated=false;
    let mut recovered=false;
    if let Some(ref raw) = payload {
        match (raw.first(), raw.len(), data.totp) {
            (Some(1),1,false) => authenticated=true,
            (Some(1),53,true) => {
                if let Some(step)=valid_step(&raw[1..21], code.trim(), now, data.last_step)? {
                    data.last_step=step;
                    authenticated=true;
                } else if !data.recovery_used && bool::from(raw[21..].ct_eq(&recovery_hash(code))) {
                    data.recovery_used=true;
                    recovered=true;
                    authenticated=true;
                }
            }
            _ => bail!("Die gespeicherten Anmeldedaten sind beschädigt."),
        }
    }
    if !authenticated {
        data.failures=data.failures.saturating_add(1);
        if data.failures>=5 {
            let wait=15i64 << (data.failures-5).min(6);
            // Password verification can itself take longer than the first waiting period.
            data.retry_at=chrono::Utc::now().timestamp().max(now)+wait;
        }
        data.save(db)?;
        bail!("{INVALID}");
    }
    data.failures=0;
    data.retry_at=0;
    Ok(Proof {payload: payload.context(INVALID)?, recovered})
}
fn enroll(session:&Session, state:Status, now:i64) -> Result<Value> {
    let key = Zeroizing::new(random::<20>()?);
    let serial = Zeroizing::new(BASE32_NOPAD.encode(&random::<15>()?));
    let recovery = serial.as_bytes().chunks(4).map(std::str::from_utf8).collect::<std::result::Result<Vec<_>,_>>()?.join("-");
    let response=json!({"secret":BASE32_NOPAD.encode(key.as_ref()),"recovery":recovery});
    *session.enrollment.lock().unwrap()=Some(Enrollment {epoch:state.epoch,expires:now+900,secret:key,recovery_hash:recovery_hash(&recovery)});
    Ok(response)
}
pub fn run(store:&Store, cmd:&str, a:&Value) -> Result<Value> {
    let session=&store.access;
    if cmd=="appLockStatus" {return Ok(json!(session.status()));}
    if cmd=="appLockNow" {return Ok(json!(session.lock()?));}
    let _exclusive=session.credentials.lock().unwrap();
    let initial=session.status();
    ensure!(!initial.locked || cmd=="appUnlock", "Die App ist gesperrt.");
    let now=chrono::Utc::now().timestamp();
    if cmd=="appLockEnroll" {return enroll(session,initial,now);}
    let db=store.db()?;
    let mut record=Record::load(&db)?;
    ensure!(record.is_some()==initial.enabled, "Der Passwortschutz hat sich geändert. Bitte neu starten.");
    if cmd=="appUnlock" {
        if !initial.locked {return Ok(json!(initial));}
        let data=record.as_mut().context("Der Passwortschutz ist nicht eingerichtet.")?;
        let proof=authenticate(&db,data,s(a,"password"),s(a,"code"),now)?;
        if proof.recovered {*data=protect(s(a,"password"),None,-1)?;}
        let mut state=session.state.lock().unwrap();
        ensure!(state.epoch==initial.epoch,"Die App wurde erneut gesperrt.");
        data.save(&db)?;
        state.totp=data.totp;
        state.epoch+=1;
        state.locked=false;
        return Ok(json!(*state));
    }
    ensure!(cmd=="appLockConfigure","Unbekannte Anmeldung.");
    let target=s(a,"target");
    ensure!(matches!(target,"off"|"password"|"totp"|"change"),"Unbekannte Einstellung für den Passwortschutz.");
    let current=s(a,"password");
    ensure!(initial.enabled || matches!(target,"password"|"totp"), "Der Passwortschutz ist ausgeschaltet.");
    let new_password=s(a,"newPassword");
    let choosing=!initial.enabled || target=="change";
    let password=if choosing {new_password} else {current};
    if choosing {
        ensure!(!password.is_empty(), "Bitte gib ein Passwort ein.");
        ensure!(password.len()<=1024, "Das eingegebene Passwort überschreitet 1024 Byte.");
    }
    let mut pending=session.enrollment.lock().unwrap();
    let mut step=-1;
    let enrollment=if target=="totp" {
        let e=pending.as_ref().filter(|e|e.epoch==initial.epoch && e.expires>=now).context("Bitte die Einrichtung des Authenticators neu öffnen.")?;
        step=valid_step(e.secret.as_ref(),s(a,"enrollmentCode").trim(),now,-1)?.context("Der Bestätigungscode des neuen Authenticators stimmt nicht.")?;
        Some(e)
    } else {None};
    let proof=record.as_mut().map(|r|authenticate(&db,r,current,s(a,"code"),now)).transpose()?;
    let next=match target {
        "off" => None,
        "change" => {
            let old=record.as_ref().context("Der Passwortschutz ist ausgeschaltet.")?;
            let checked=proof.context("Bitte das aktuelle Passwort bestätigen.")?;
            if checked.recovered { Some(protect(new_password,None,-1)?) } else {
                let mut updated=seal_password(new_password,&checked.payload,old.totp,old.last_step)?;
                updated.recovery_used=old.recovery_used;
                Some(updated)
            }
        }
        _ => Some(protect(password,enrollment,step)?),
    };
    let mut state=session.state.lock().unwrap();
    ensure!(state.epoch==initial.epoch && !state.locked,"Die App wurde inzwischen gesperrt.");
    match next {Some(ref r)=>r.save(&db)?,None=>{db.execute("DELETE FROM app_access WHERE id=1",[])?;}}
    state.epoch+=1;
    state.enabled=next.is_some();
    state.totp=next.as_ref().is_some_and(|r|r.totp);
    *pending=None;
    Ok(json!(*state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service;
    use std::sync::atomic::AtomicBool;
    #[test]
    fn authenticator_matches_rfc_and_rejects_reuse() -> Result<()> {
        let secret=b"12345678901234567890";
        for (time,expected) in [(59,"287082"),(1111111109,"081804"),(1111111111,"050471"),(1234567890,"005924"),(2000000000,"279037"),(20000000000,"353130")] {
            assert_eq!(otp(secret,time/30)?,expected);
            assert_eq!(valid_step(secret,expected,time,-1)?,Some(time/30));
            assert_eq!(valid_step(secret,expected,time,time/30)?,None);
        }
        Ok(())
    }
    #[test]
    fn app_access_persists_blocks_data_and_recovers_with_both_credentials() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let invoke=|profile:&Store,cmd:&str,args:Value|service::run(profile,cmd,&args,&AtomicBool::new(false),&|_|{});
        let pass="Dieser private Satz ist mein Testpasswort.";
        assert_eq!(invoke(&store,"appLockStatus",json!({}))?["enabled"],false);
        assert!(invoke(&store,"appLockConfigure",json!({"target":"password","newPassword":""})).is_err());
        let pending=invoke(&store,"appLockEnroll",json!({}))?;
        let secret=BASE32_NOPAD.decode(s(&pending,"secret").as_bytes())?;
        let now=chrono::Utc::now().timestamp();
        let code=otp(&secret,now/30)?;
        invoke(&store,"appLockConfigure",json!({"target":"totp","newPassword":pass,"enrollmentCode":code}))?;
        let store=Store::open(dir.path())?;
        assert!(store.access.status().locked);
        for cmd in ["snapshot","list","message","appLockEnroll","appLockConfigure","export"] {
            assert!(invoke(&store,cmd,json!({})).is_err(),"{cmd}");
        }
        assert!(invoke(&store,"appUnlock",json!({"password":pass,"code":code})).is_err());
        assert!(invoke(&store,"appUnlock",json!({"password":"falsch","code":pending["recovery"]})).is_err());
        let db=store.db()?;
        let record=Record::load(&db)?.unwrap();
        assert_eq!(record.failures,2);
        assert!(!serde_json::to_string(&record)?.contains(pass));
        let future=otp(&secret,chrono::Utc::now().timestamp()/30+1)?;
        let result=invoke(&store,"appUnlock",json!({"password":pass,"code":future}))?;
        assert_eq!(result["totp"],true);
        invoke(&store,"appLockNow",json!({}))?;
        let next=invoke(&store,"appUnlock",json!({"password":pass,"code":pending["recovery"]}))?;
        assert_eq!(next["totp"],false);assert_eq!(next["enabled"],true);
        invoke(&store,"snapshot",json!({}))?;
        let reopened=Store::open(dir.path())?;
        assert!(reopened.access.status().locked);
        let mut record=Record::load(&db)?.unwrap();record.failures=4;record.save(&db)?;
        assert!(invoke(&reopened,"appUnlock",json!({"password":"wrong"})).is_err());
        let throttle=invoke(&Store::open(dir.path())?,"appUnlock",json!({"password":pass})).unwrap_err();
        assert!(throttle.to_string().contains("Sekunden"));
        let mut record=Record::load(&db)?.unwrap();record.retry_at=0;record.save(&db)?;
        invoke(&reopened,"appUnlock",json!({"password":pass}))?;
        assert!(invoke(&reopened,"appLockConfigure",json!({"target":"off","password":"wrong"})).is_err());
        invoke(&reopened,"appLockConfigure",json!({"target":"off","password":pass}))?;
        assert!(!Store::open(dir.path())?.access.status().enabled);
        Ok(())
    }
    #[test]
    fn changing_a_short_password_preserves_paired_authenticator_and_recovery() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let invoke=|profile:&Store,cmd:&str,args:Value|service::run(profile,cmd,&args,&AtomicBool::new(false),&|_|{});
        let enrollment=invoke(&store,"appLockEnroll",json!({}))?;
        let secret=BASE32_NOPAD.decode(s(&enrollment,"secret").as_bytes())?;
        let t=chrono::Utc::now().timestamp()/30;
        invoke(&store,"appLockConfigure",json!({"target":"totp","newPassword":"x","enrollmentCode":otp(&secret,t-1)?}))?;
        let changed=invoke(&store,"appLockConfigure",json!({"target":"change","password":"x","code":otp(&secret,t)?,"newPassword":"ü"}))?;
        assert_eq!(changed["totp"],true);
        let reopened=Store::open(dir.path())?;
        assert!(invoke(&reopened,"appUnlock",json!({"password":"x","code":enrollment["recovery"]})).is_err());
        assert!(invoke(&reopened,"appUnlock",json!({"password":"ü","code":otp(&secret,t)?})).is_err());
        let unlocked=invoke(&reopened,"appUnlock",json!({"password":"ü","code":otp(&secret,chrono::Utc::now().timestamp()/30+1)?}))?;
        assert_eq!(unlocked["totp"],true);
        invoke(&reopened,"appLockNow",json!({}))?;
        assert_eq!(invoke(&reopened,"appUnlock",json!({"password":"ü","code":enrollment["recovery"]}))?["totp"],false);
        Ok(())
    }

}
