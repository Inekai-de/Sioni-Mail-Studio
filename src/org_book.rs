// Work accounts only. Graph is read-only here: Exchange distribution groups
// cannot be managed through Graph's group membership write endpoints.
use crate::store::{self, n, s, Store};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::HashMap, path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, LazyLock, Mutex}, time::{Duration, Instant},
};
use uuid::Uuid;

mod directory;

const USER: &str = "id,displayName,mail,userPrincipalName,businessPhones,department,jobTitle,officeLocation";
const GROUP: &str = "id,displayName,mail,mailEnabled,securityEnabled,groupTypes,onPremisesSyncEnabled";
const CHANGED: &str = "Die Daten in Exchange haben sich geändert. Bitte den Verteiler erneut öffnen.";
const DENIED: &str = "Die Berechtigung für diesen Verteiler fehlt.";
const UNVERIFIED: &str = "Änderung nicht bestätigt. Bitte vor einem neuen Versuch den Mitgliedsstand in Exchange prüfen.";
const MODULE: &str = "Für diese Funktion wird ExchangeOnlineManagement ab Version 3 unter Windows benötigt.";
const IDENTITY: &str = "Das angemeldete Microsoft-Konto stimmt nicht mit dem Postfach überein.";

fn id(raw: &str) -> Result<String> {
    let v = Uuid::parse_str(raw).context("Ungültige Verzeichnis-ID.")?;
    ensure!(!v.is_nil() && v.to_string().eq_ignore_ascii_case(raw), "Ungültige Verzeichnis-ID.");
    Ok(v.to_string())
}
fn valid_mail(value: &str) -> bool {
    !value.contains([';', ',', '<', '>', '"', '\\', '*', '?', '[', ']'])
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        && value.parse::<lettre::Address>().is_ok()
}
fn entry(v: &Value, kind: &str) -> Result<Value> {
    let mail = s(v,"mail").trim();
    let mail = if valid_mail(mail) { mail } else { "" };
    let name = s(v,"displayName").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut row = json!({"id":id(s(v,"id"))?,"name":name,"email":mail,"kind":kind});
    if kind == "group" {
        let classic = v["mailEnabled"] == true && v["securityEnabled"] == false
            && v["groupTypes"].as_array().is_some_and(|t| t.is_empty());
        row["distribution"] = classic.into();
        row["cloud"] = (classic && (v["onPremisesSyncEnabled"] == false
            || v.get("onPremisesSyncEnabled").is_some_and(Value::is_null))).into();
    }
    Ok(row)
}
fn query_path(a:&Value) -> Result<String> {
    let op = s(a,"op");
    let (route, query) = match op {
        "people" | "groups" => {
            let term = s(a,"term").trim();
            ensure!(!term.is_empty() && term.chars().count()<=100 && !term.chars().any(char::is_control),
                "Bitte einen Namen oder eine E-Mail-Adresse eingeben.");
            let text = term.replace('\'',"''");
            let mut fields = vec!["displayName","mail"];
            let (path,select) = if op == "people" {
                fields.extend(["givenName","surname","userPrincipalName"]);
                ("users",USER)
            } else { ("groups",GROUP) };
            let mut expr = fields.iter().map(|f|format!("startswith({f},'{text}')")).collect::<Vec<_>>().join(" or ");
            if op=="groups" {expr=format!("mailEnabled eq true and ({expr})");}
            let filter = url::form_urlencoded::byte_serialize(expr.as_bytes()).collect::<String>().replace('+',"%20");
            (path.to_string(), format!("$select={select}&$filter={filter}&$top=50&$count=true"))
        },
        "members" | "owners" => (format!("groups/{}/{op}",id(s(a,"group"))?), "$select=id,displayName,mail&$top=100".into()),
        _ => bail!("Ungültige Verzeichnisabfrage."),
    };
    let next = s(a,"next");
    if next.is_empty() {return Ok(format!("{route}?{query}"));}
    // Never use a host, path, projection or filter supplied by the UI.
    let url = url::Url::parse(next)?;
    ensure!(url.origin().ascii_serialization()=="https://graph.microsoft.com"
        && url.username().is_empty() && url.password().is_none() && url.fragment().is_none()
        && url.path()==format!("/v1.0/{route}"), "Ungültige Microsoft-Folgeseite.");
    let mut tokens = url.query_pairs().filter(|(k,_)|k.eq_ignore_ascii_case("$skiptoken"));
    let token = tokens.next().context("Ungültige Microsoft-Folgeseite.")?.1;
    ensure!(tokens.next().is_none() && !token.is_empty() && token.len()<=16384, "Ungültige Microsoft-Folgeseite.");
    let encoded = url::form_urlencoded::byte_serialize(token.as_bytes()).collect::<String>();
    Ok(format!("{route}?{query}&$skiptoken={encoded}"))
}
fn page(a:&Value, data:Value) -> Result<Value> {
    let mut rows = vec![];
    for v in data["value"].as_array().context("Unvollständige Microsoft-Antwort.")? {
        let kind = match s(a,"op") {
            "people"=>"person",
            "groups" if v["mailEnabled"]==true =>"group",
            "groups"=>continue,
            _=>match s(v,"@odata.type") {
                "#microsoft.graph.user"=>"person",
                "#microsoft.graph.group"=>"group",
                _=>"other"
            }
        };
        rows.push(entry(v,kind)?);
    }
    let next=s(&data,"@odata.nextLink");
    if !next.is_empty() {
        let mut follow=a.clone();
        follow["next"]=next.into();
        query_path(&follow)?;
    }
    Ok(json!({"rows":rows,"next":next}))
}

struct Approval { root:PathBuf, account:i64, at:Instant, operation:Value }
static APPROVALS:LazyLock<Mutex<HashMap<String,Approval>>> = LazyLock::new(||Mutex::new(HashMap::new()));
fn approval(root:&Path,a:&Value,prepare:Option<Value>)->Result<Value>{
    let mut all=APPROVALS.lock().map_err(|_|anyhow::anyhow!(CHANGED))?;
    all.retain(|_,entry|entry.at.elapsed()<Duration::from_secs(300));
    if let Some(operation)=prepare {
        let ticket=Uuid::new_v4().to_string();
        ensure!(all.len()<128,CHANGED);
        all.insert(ticket.clone(),Approval{root:root.into(),account:n(a,"account"),at:Instant::now(),operation});
        return Ok(ticket.into())
    }
    ensure!(a["confirmed"]==true, DENIED);
    let entry=all.remove(s(a,"ticket")).context(CHANGED)?;
    ensure!(entry.root==root && entry.account==n(a,"account"),CHANGED);
    Ok(entry.operation)
}

fn dispatch(root:&Path, mail:&str, a:&Value, mut get:impl FnMut(&str)->Result<Value>,
            mut exchange:impl FnMut(&Value)->Result<Value>) -> Result<Value> {
    let op=s(a,"op");
    if matches!(op,"people"|"groups"|"members"|"owners") {
        return page(a,get(&query_path(a)?)?);
    }
    ensure!(matches!(op,"inspect"|"review"|"apply"), "Ungültige Verzeichnisabfrage.");
    let saved = if op=="apply" {approval(root,a,None)?} else {Value::Null};
    let (gid,email) = if op=="apply" {(s(&saved["group"],"id"),s(&saved["group"],"email"))}
        else {(s(a,"group"),s(a,"email"))};
    let gid = id(gid)?;
    let me = get("me?$select=id,mail,userPrincipalName")?;
    let upn = s(&me,"userPrincipalName");
    ensure!(valid_mail(upn) && valid_mail(mail)
        && (upn.eq_ignore_ascii_case(mail) || s(&me,"mail").eq_ignore_ascii_case(mail)),IDENTITY);
    let actor = id(s(&me,"id"))?;
    let group=entry(&get(&format!("groups/{gid}?$select={GROUP}"))?,"group")?;
    ensure!(group["id"]==gid && group["distribution"]==true && !email.is_empty()
        && s(&group,"email").eq_ignore_ascii_case(email),CHANGED);
    let mut req=json!({"actor":actor,"upn":upn,"group":group,"action":"inspect"});
    if op=="inspect" {
        let info=exchange(&req)?;
        ensure!(info["owners"].is_array(),DENIED);
        let writable=group["cloud"]==true;
        return Ok(json!({"owners":info["owners"],"tenant":id(s(&info,"tenant"))?,
            "add":writable && info["add"]==true,"remove":writable && info["remove"]==true}))
    }
    let (pid,address,action,tenant) = if op=="apply" {
        (s(&saved["person"],"id"),s(&saved["person"],"email"),s(&saved,"action"),s(&saved,"tenant"))
    } else {(s(a,"person"),s(a,"address"),s(a,"action"),s(a,"tenant"))};
    ensure!(group["cloud"]==true && matches!(action,"add"|"remove"),DENIED);
    let pid=id(pid)?;
    let person=entry(&get(&format!("users/{pid}?$select={USER}"))?,"person")?;
    ensure!(person["id"]==pid && !address.is_empty() && s(&person,"email").eq_ignore_ascii_case(address),CHANGED);
    req["person"]=person;
    req["action"]=action.into();
    req["tenant"]=id(tenant)?.into();
    if op=="review" {
        req["ticket"]=approval(root,a,Some(req.clone()))?;
        return Ok(req)
    }
    // Consume the one-time authorization before any network call, then
    // compare the entire operation to what the user saw in the confirmation.
    ensure!(req==saved,CHANGED);
    let result=exchange(&req)?;
    ensure!(result["tenant"]==req["tenant"] && result["actor"]==actor &&
        result["group"]==gid && result["person"]==pid &&
        result["present"]==(action=="add") && result["authorized"]==true,UNVERIFIED);
    Ok(json!({"present":result["present"],"person":req["person"]}))
}

pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    if matches!(s(a,"op"),"savePerson"|"syncReview"|"syncApply"|"compare"|"batchReview"|"batchApply") {
        return directory::handle(store,db,a,c)
    }
    let account=store::account(db,n(a,"account"))?;
    dispatch(&store.root,s(&account,"email"),a,|path|{
        ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
        crate::work_graph::request(store,a,c,"directory","GET",path,&Value::Null)
    },|data|{
        ensure!(!store.access.status().locked,"Die App ist gesperrt.");
        crate::inbox_focus::require_online(db)?;
        exchange(data,c,store)
    })
}
#[cfg(not(windows))]
fn exchange(_:&Value,_:&AtomicBool,_:&Store)->Result<Value>{bail!(MODULE)}

// Fixed command text, no expression evaluation or string substitution. JSON
// travels over a pipe. Authentication and MFA stay inside the official module.
// The member commands operate only on a directly owned, static, cloud DL.
#[cfg(any(test,windows))]
const SCRIPT:&str=r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$WarningPreference = 'SilentlyContinue'
$stage = 'module'
$connected = $false
function Read-Context {
    $cx = @(Get-ConnectionInformation -ErrorAction Stop)
    if ($cx.Count -ne 1 -or $cx[0].State -ne 'Connected' -or
        $cx[0].UserPrincipalName -ne $r.upn -or -not $cx[0].TenantID) { throw 'account' }
    $tenant = ([guid]$cx[0].TenantID).ToString()
    if ($r.tenant -and $tenant -ne $r.tenant) { throw 'tenant' }
    $self = @(Get-Recipient -Identity $r.upn -ErrorAction Stop)
    if ($self.Count -ne 1 -or $self[0].ExternalDirectoryObjectId -ne $r.actor) { throw 'account' }
    $list = @(Get-DistributionGroup -Identity $r.group.email -ErrorAction Stop)
    if ($list.Count -ne 1) { throw 'group' }
    $g = $list[0]
    if ($g.ExternalDirectoryObjectId -ne $r.group.id -or
        [string]$g.PrimarySmtpAddress -ne $r.group.email -or
        $g.RecipientTypeDetails -ne 'MailUniversalDistributionGroup') { throw 'group' }
    $owners = @()
    $owner = $false
    foreach ($ref in $g.ManagedBy) {
        if (-not [string]::IsNullOrWhiteSpace([string]$ref)) {
            try {
                $obj = @(Get-Recipient -Identity ([string]$ref) -ErrorAction Stop)
                if ($obj.Count -ne 1) { throw 'owner' }
                if ($obj[0].ExternalDirectoryObjectId -eq $r.actor) { $owner=$true }
                $owners += @{name=[string]$obj[0].DisplayName;email=[string]$obj[0].PrimarySmtpAddress}
            } catch {
                $owners += @{name=[string]$ref;email=''}
            }
        }
    }
    $editable = $owner -and $g.IsDirSynced -eq $false -and $r.group.cloud -eq $true -and
        [bool](Get-Command Get-DistributionGroupMember -ListImported -ErrorAction SilentlyContinue)
    $add = $editable -and [bool](Get-Command Add-DistributionGroupMember -ListImported -ErrorAction SilentlyContinue)
    $remove = $editable -and [bool](Get-Command Remove-DistributionGroupMember -ListImported -ErrorAction SilentlyContinue)
    return @{tenant=$tenant;add=$add;remove=$remove;owners=$owners;groupGuid=[string]$g.Guid}
}
function Read-Membership([string]$groupGuid) {
    if (-not $groupGuid -or [guid]$groupGuid -eq [guid]::Empty) { throw 'group' }
    $person = @(Get-Recipient -Identity $r.person.email -ErrorAction Stop)
    if ($person.Count -ne 1 -or $person[0].ExternalDirectoryObjectId -ne $r.person.id -or
        [string]$person[0].PrimarySmtpAddress -ne $r.person.email) { throw 'member' }
    $memberGuid = [string]$person[0].Guid
    if (-not $memberGuid -or [guid]$memberGuid -eq [guid]::Empty) { throw 'member' }
    $found = @(Get-DistributionGroupMember -Identity $groupGuid -ResultSize Unlimited -ErrorAction Stop |
        Where-Object { $_.ExternalDirectoryObjectId -eq $r.person.id -or [string]$_.PrimarySmtpAddress -eq $r.person.email })
    if ($found.Count -gt 1 -or ($found.Count -eq 1 -and
        [string]$found[0].PrimarySmtpAddress -ne $r.person.email)) { throw 'member' }
    if ($found.Count -eq 1 -and $found[0].ExternalDirectoryObjectId -and
        $found[0].ExternalDirectoryObjectId -ne $r.person.id) { throw 'member' }
    return @{present=($found.Count -eq 1);memberGuid=$memberGuid}
}
function Change-One {
        if (($r.action -ne 'add' -and $r.action -ne 'remove') -or -not $ctx[$r.action]) { throw 'access' }
        $wanted = $r.action -eq 'add'
        $script:stage = 'changed'
        $before = Read-Membership $ctx.groupGuid
        if ($before.present -eq $wanted) { throw 'changed' }
        $script:stage = 'unverified'
        if ($wanted) {
            Add-DistributionGroupMember -Identity $ctx.groupGuid -Member $before.memberGuid -Confirm:$false -ErrorAction Stop | Out-Null
        } else {
            Remove-DistributionGroupMember -Identity $ctx.groupGuid -Member $before.memberGuid -Confirm:$false -ErrorAction Stop | Out-Null
        }
        $after = Read-Context
        if (-not $after[$r.action]) { throw 'access' }
        if ($after.groupGuid -ne $ctx.groupGuid) { throw 'group' }
        $check = Read-Membership $after.groupGuid
        $present = $check.present
        if ($check.memberGuid -ne $before.memberGuid -or $present -ne $wanted) { throw 'verify' }
        return @{tenant=$after.tenant;actor=$r.actor;group=$r.group.id;person=$r.person.id;present=$present;authorized=$true}
}
try {
    $reader = [System.IO.StreamReader]::new([Console]::OpenStandardInput(),[Text.Encoding]::UTF8)
    $r = ConvertFrom-Json -InputObject ($reader.ReadToEnd())
    $reader.Dispose()
    $paths = @((Join-Path $env:ProgramFiles 'WindowsPowerShell\Modules'),(Join-Path $PSHOME 'Modules'))
    $docs = [Environment]::GetFolderPath('MyDocuments')
    if ($docs) { $paths += (Join-Path $docs 'WindowsPowerShell\Modules') }
    $env:PSModulePath = $paths -join ';'
    $module = Get-Module -ListAvailable -Name ExchangeOnlineManagement |
        Where-Object { $_.Version -ge [version]'3.0.0' } | Sort-Object Version -Descending | Select-Object -First 1
    if (-not $module) { throw 'module' }
    Import-Module -Name $module.Path -ErrorAction Stop
    $stage = 'login'
    Connect-ExchangeOnline -UserPrincipalName $r.upn -ShowBanner:$false -ShowProgress:$false -ErrorAction Stop | Out-Null
    $connected = $true
    $stage = 'access'
    $ctx = Read-Context
    if ($r.action -eq 'inspect') {
        $out = $ctx
    } else {
        if ($r.action -eq 'batch') {
            # One connection, no wholesale replacement. Verify every change and
            # stop at the first uncertain result. Never replay a partial batch.
            $done = @()
            $expectedGroup = $ctx.groupGuid
            foreach ($item in $r.items) {
                try {
                    $ctx = Read-Context
                    if ($ctx.groupGuid -ne $expectedGroup) { throw 'group' }
                    $r.action = $item.action
                    $r | Add-Member -NotePropertyName person -NotePropertyValue $item.person -Force
                    $verified = Change-One
                    $done += $verified
                } catch {
                    if ($done.Count -eq 0 -and $stage -eq 'access') { throw }
                    break
                }
            }
            $out = @{tenant=$r.tenant;actor=$r.actor;group=$r.group.id;done=$done}
        } else {
            $out = Change-One
        }
    }
} catch {
    $out = @{failure=$stage}
} finally {
    if ($connected) { try { Disconnect-ExchangeOnline -Confirm:$false -ErrorAction SilentlyContinue | Out-Null } catch {} }
}
$json = ConvertTo-Json -InputObject $out -Depth 6 -Compress
[Console]::Out.WriteLine('SIONI-EXO:'+[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($json)))
"#;

#[cfg(any(test,windows))]
fn exchange_response(line:&str, failure:&'static str)->Result<Value>{
    use base64::{engine::general_purpose::STANDARD, Engine};
    let encoded=line.strip_prefix("SIONI-EXO:").context(failure)?;
    let result:Value=serde_json::from_slice(&STANDARD.decode(encoded).context(failure)?).context(failure)?;
    match s(&result,"failure"){
        "module"=>bail!(MODULE),
        "login"=>bail!("Anmeldung bei Exchange Online fehlgeschlagen oder abgebrochen."),
        "access"=>bail!(DENIED),
        "changed"=>bail!(CHANGED),
        ""=>Ok(result),
        _=>bail!(failure)
    }
}
#[cfg(windows)]
fn exchange(data:&Value,c:&AtomicBool,store:&Store)->Result<Value>{
    use std::{io::{BufRead,BufReader,Write},os::windows::process::CommandExt,
        process::{Command,Stdio},thread};
    let failure=if data["action"]=="inspect" {DENIED} else {UNVERIFIED};
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    let ps=PathBuf::from(std::env::var_os("SystemRoot").context(MODULE)?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let bytes=serde_json::to_vec(data)?;
    let mut child=Command::new(ps)
        // Keep a console handle for interactive WAM authentication.
        .creation_flags(0x10)
        .args(["-NoLogo","-NoProfile","-NonInteractive","-WindowStyle","Hidden","-Command",SCRIPT])
        .stdin(Stdio::piped()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn().context(MODULE)?;
    let stdout=child.stdout.take().context(MODULE)?;
    let output=thread::spawn(move || {
        BufReader::new(stdout).lines().map_while(|line|line.ok())
            .filter(|s|s.starts_with("SIONI-EXO:")).last()
    });
    let start=Instant::now();
    let result=(||->Result<()>{
        child.stdin.take().context(MODULE)?.write_all(&bytes).context(failure)?;
        loop{
            if let Some(status)=child.try_wait().context(failure)? {
                ensure!(status.success(),failure);
                return Ok(());
            }
            ensure!(!c.load(Ordering::Relaxed) && !store.access.status().locked && start.elapsed()<Duration::from_secs(300),failure);
            thread::sleep(Duration::from_millis(100));
        }
    })();
    if let Err(e)=result {let _=child.kill();let _=child.wait();return Err(e);}
    let line=output.join().ok().flatten().context(failure)?;
    exchange_response(&line,failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT:&str="/test-directory";
    const MAIL:&str="me@example.test";
    const ACTOR:&str="10000000-1000-1000-1000-100000000001";
    const GID:&str="20000000-2000-2000-2000-200000000002";
    const PID:&str="30000000-3000-3000-3000-300000000003";
    const TENANT:&str="40000000-4000-4000-4000-400000000004";
    fn group()->Value{
        json!({"id":GID,"displayName":"Team","mail":"all@example.test","groupTypes":[],
               "mailEnabled":true,"securityEnabled":false,"onPremisesSyncEnabled":null})
    }
    fn graph(path:&str)->Result<Value>{
        Ok(if path==format!("groups/{GID}?$select={GROUP}"){group()}
        else if path==format!("users/{PID}?$select={USER}"){
            json!({"id":PID,"mail":"sam@example.test","displayName":"Sam"})
        }else if path=="me?$select=id,mail,userPrincipalName"{
            json!({"id":ACTOR,"mail":MAIL,"userPrincipalName":"login@example.test"})
        }else{panic!("Unexpected path {path}")})
    }
    fn review(action:&str)->Value{
        json!({"account":1,"group":GID,"email":"all@example.test","person":PID,"address":"sam@example.test",
            "op":"review","action":action,"tenant":TENANT})
    }
    fn no_exchange(_: &Value)->Result<Value>{panic!("Exchange must not be called")}
    fn apply(action:&str)->Value{
        let pending=dispatch(Path::new(ROOT),MAIL,&review(action),graph,no_exchange).unwrap();
        assert_eq!(pending["person"]["id"],PID);
        assert_eq!(pending["group"]["email"],"all@example.test");
        assert_eq!(pending["upn"],"login@example.test");
        json!({"op":"apply","account":1,"confirmed":true,"ticket":pending["ticket"]})
    }
    fn result(present:bool)->Value{
        json!({"tenant":TENANT,"actor":ACTOR,"group":GID,"person":PID,"present":present,"authorized":true})
    }
    #[test]
    fn search_quotes_terms_and_pins_pagination(){
        let mut a=json!({"op":"people","term":"O'Brien & März+#"});
        let path=query_path(&a).unwrap();
        assert!(path.starts_with("users?$select="));
        assert!(path.contains("O%27%27Brien%20%26%20M%C3%A4rz%2B%23"));
        a["next"]="https://graph.microsoft.com/v1.0/users?$skiptoken=ab%2Bx%2Fy%3D&$select=other".into();
        assert_eq!(query_path(&a).unwrap(),format!("{path}&$skiptoken=ab%2Bx%2Fy%3D"));
        for url in ["https://graph.microsoft.com.evil.test/v1.0/users?$skiptoken=t",
                "https://graph.microsoft.com/v1.0/groups?$skiptoken=t",
                "https://user@graph.microsoft.com/v1.0/users?$skiptoken=t",
                "https://graph.microsoft.com/v1.0/users?$skiptoken=t&$skiptoken=z",
                "https://graph.microsoft.com/v1.0/users?$filter=other"]{
            a["next"]=url.into();assert!(query_path(&a).is_err());
        }
        assert!(query_path(&json!({"op":"people","term":"   "})).is_err());
        assert!(query_path(&json!({"op":"members","group":"../me/contacts"})).is_err());
        let path=query_path(&json!({"op":"groups","term":"Team"})).unwrap();
        assert!(path.starts_with("groups?")&&path.contains("mailEnabled%20eq%20true"));
    }
    #[test]
    fn permissions_and_address_restrictions(){
        let r=dispatch(Path::new(ROOT),MAIL,&json!({"op":"members","group":GID}),|path|{
            assert_eq!(path,format!("groups/{GID}/members?$select=id,displayName,mail&$top=100"));
            Ok(json!({"value":[{"id":PID},{"id":ACTOR,"@odata.type":"#microsoft.graph.user",
                "mail":"a@example.test,b@example.test","displayName":"A\nB"}]}))
        },no_exchange).unwrap();
        assert_eq!(r["rows"][0]["email"],"");
        assert_eq!(r["rows"][1]["name"],"A B");
        assert_eq!(r["rows"][1]["email"],"");
        let err=dispatch(Path::new(ROOT),MAIL,&json!({"op":"owners","group":GID}),|p|{
            assert!(p.contains("/owners?"));bail!("403")
        },no_exchange).unwrap_err();
        assert_eq!(err.to_string(),"403");
        for (key,value) in [("groupTypes",json!(["Unified"])),("groupTypes",json!(["DynamicMembership"])),
            ("securityEnabled",json!(true)),("onPremisesSyncEnabled",json!(true))] {
            let mut v=group();v[key]=value;
            assert_eq!(entry(&v,"group").unwrap()["cloud"],false);
            assert!(dispatch(Path::new(ROOT),MAIL,&review("add"),|p|{
                if p.starts_with("groups/"){Ok(v.clone())}else{graph(p)}
            },no_exchange).is_err());
        }
    }
    #[test]
    fn owners_do_not_imply_write_access(){
        let mut a=review("add");a["op"]="inspect".into();
        let data=dispatch(Path::new(ROOT),MAIL,&a,graph,|request|{
            assert_eq!(request["action"],"inspect");
            Ok(json!({"owners":[{"name":"Sam"}],"add":false,"tenant":TENANT}))
        }).unwrap();
        assert_eq!(data["owners"][0]["name"],"Sam");
        assert_eq!(data["add"],false);
        assert_eq!(data["remove"],false);
    }
    #[test]
    fn add_and_remove_only_once_after_confirmation(){
        for action in ["add","remove"]{
            let mut a=apply(action);
            a["confirmed"]=false.into();
            assert!(dispatch(Path::new(ROOT),MAIL,&a,graph,no_exchange).is_err());
            a["confirmed"]=true.into();
            a["person"]=GID.into();
            a["action"]="untrusted".into();
            let data=dispatch(Path::new(ROOT),MAIL,&a,graph,|request|{
                assert_eq!(request["actor"],ACTOR);
                assert_eq!(request["tenant"],TENANT);
                assert_eq!(request["action"],action);
                assert_eq!(request["person"]["id"],PID);
                assert_eq!(request["group"]["id"],GID);
                Ok(result(action=="add"))
            }).unwrap();
            assert_eq!(data["present"],action=="add");
            assert!(dispatch(Path::new(ROOT),MAIL,&a,graph,no_exchange).is_err());
        }
    }
    #[test]
    fn refuse_switched_accounts_and_stale_group_or_member(){
        let root=Path::new(ROOT);
        let mut a=apply("add");a["account"]=2.into();
        assert!(dispatch(root,MAIL,&a,graph,no_exchange).is_err());
        assert!(dispatch(Path::new("other"),MAIL,&apply("add"),graph,no_exchange).is_err());
        assert!(dispatch(root,"someone@example.test",&apply("remove"),graph,no_exchange).is_err());
        for route in ["groups/","users/","me?"]{
            assert!(dispatch(root,MAIL,&apply("add"),|p|{
                let mut v=graph(p)?;
                if p.starts_with(route){v["id"]=TENANT.into();}
                Ok(v)
            },no_exchange).is_err());
        }
    }
    #[test]
    fn unexpected_readback_is_never_success(){
        for (field,val) in [("present",json!(false)),("authorized",json!(false)),
              ("actor",json!(GID)),("tenant",json!(ACTOR)),("group",json!(PID)),("person",json!(GID))]{
            let mut bad=result(true);bad[field]=val;
            let e=dispatch(Path::new(ROOT),MAIL,&apply("add"),graph,|_|Ok(bad.clone())).unwrap_err();
            assert_eq!(e.to_string(),UNVERIFIED);
        }
    }
    #[test]
    fn exchange_pipe_and_fixed_commands(){
        use base64::{engine::general_purpose::STANDARD,Engine};
        let line=format!("SIONI-EXO:{}",STANDARD.encode(result(true).to_string()));
        assert_eq!(exchange_response(&line,DENIED).unwrap(),result(true));
        assert!(exchange_response("No result",UNVERIFIED).is_err());
        for forbidden in ["Invoke-Expression","BypassSecurityGroupManagerCheck","Install-Module","-Credential","-AccessToken"]{
            assert!(!SCRIPT.contains(forbidden));
        }
        assert!(SCRIPT.contains("Read-Context") && SCRIPT.contains("$after = Read-Context"));
        assert!(SCRIPT.contains("Add-DistributionGroupMember -Identity $ctx.groupGuid -Member $before.memberGuid"));
        assert!(SCRIPT.contains("Remove-DistributionGroupMember -Identity $ctx.groupGuid -Member $before.memberGuid"));
        assert!(SCRIPT.contains("Get-DistributionGroupMember -Identity $groupGuid -ResultSize Unlimited"));
        assert!(SCRIPT.contains("Get-ConnectionInformation"));
    }
}
