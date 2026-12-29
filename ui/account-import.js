"use strict";
const AccountImport = (() => {
  const mailFiles = ["zip", "sionimail", "pst", "mbox", "mbx", "eml", "emlx", "msg", "csv", "vcf", "ics", "sqlite"];
  const batchFiles = ["pst", "mbox", "mbx", "eml", "emlx", "msg"];
  const node = (tag, cls, text) => {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text) el.textContent = text;
    return el;
  };

  // The same control serves a new account and a later import into an existing one.
  function chooser(parent, email, protocol, changed, optional) {
    const box = node("fieldset","account-import"), legend = node("legend");
    legend.innerHTML = icon("tray_in");
    legend.append(document.createTextNode(tr(optional ? "Vorhandene Daten übernehmen?" : "Importquelle")));
    const select = node("select"), placeholder = new Option(tr(optional ? "Später importieren" : "Quelle wählen …"),"");
    select.setAttribute("aria-label",legend.textContent);
    select.add(placeholder);
    for (const [value,title] of [["file","Datei wählen"],["directory","Profil- oder Mailordner wählen"],
      ["files","Mehrere Maildateien wählen"],["profiles","Thunderbird-Profile suchen"],["outlook","Outlook-Postfächer wählen"]]) {
      select.add(new Option(tr(title),value));
    }
    const hint = node("p","dialog-detail",tr("Sioni-Pakete und Sicherungen, Outlook, Thunderbird, Apple Mail, EML, MBOX und Maildir. Auch Kontakte und Kalender lassen sich übernehmen."));
    const preview = node("div","account-import-preview"), status = node("p","account-import-status");
    status.setAttribute("role","status");
    box.append(legend,select,hint,status,preview);
    parent.append(box);
    const safety=node("div");safety.hidden=true;box.append(safety);
    const beforeImport=BackupSchedule.importOption(safety);
    let version = 0, loading = false, pending = false, source = null, currentOption, getSelection, rematch;

    function reset() {
      currentOption?.remove(); currentOption=null;
      pending=false; source=null; getSelection=null; rematch=null; preview.replaceChildren(); hint.hidden=false;
    }
    function ready() {
      safety.hidden=!source;
      const picked = source ? getSelection() : null;
      changed(!loading && !pending && (source ? picked !== null : optional),Boolean(source));
    }
    function readyWithError(error) {
      loading=false;
      status.textContent=I18n.error(error.message || String(error));
      ready();
    }
    function awaitChoice(label) {
      reset();pending=true;hint.hidden=true;
      currentOption=new Option(label,"pending",false,true);select.add(currentOption,1);select.value="pending";select.title=label;
      ready();
    }
    function unlock(path,extra) {
      const name=displayPath(path).split(/[\\\\/]/).pop();
      awaitChoice(name);
      const field=node("label","field",tr("Sicherungskennwort")),input=node("input");
      input.type="password";input.autocomplete="off";field.append(input);
      const submit=button(tr("Sicherung öffnen"),"lock",async()=>{
        if(!input.value || loading)return;
        const request=++version,pass=input.value;
        loading=true;submit.disabled=true;status.textContent=tr("Quelle wird geprüft …");ready();
        try {
          const data=await call("mailImportSources",{path,backupPassword:pass});
          if(request!==version || !box.isConnected)return;
          input.value="";show(path,{...extra,backupPassword:pass},data);status.textContent="";
        }catch(error){if(request===version && box.isConnected){readyWithError(error);input.select();}}
        finally {if(request===version && box.isConnected){loading=false;submit.disabled=false;ready();}}
      });
      input.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();submit.click();}};
      preview.append(field,submit);input.focus();
    }
    function show(path, extra, data) {
      reset();
      const name = extra.name || displayPath(path).split(/[\\/]/).filter(Boolean).pop() || tr("Mailarchiv");
      source = {path, extra, data};
      currentOption = new Option(name,"chosen",false,true);
      select.add(currentOption,1);
      select.value="chosen"; select.title=displayPath(path) || name;
      hint.hidden=true;
      const choices=data.mailboxes || [], rows=[];
      const localIdentity=email().trim().toLowerCase();
      if(choices.length>1) {
        const group=node("fieldset","mailbox-select account-import-sources"),all=node("input"),master=node("label","scope-all");
        group.append(node("legend","",tr("Postfächer aus der Quelle")));
        all.type="checkbox";master.append(all,document.createTextNode(tr("Alle Quellen")));group.append(master);
        const update = () => {
          const checked=rows.filter(r=>r.check.checked).length;
          all.checked=checked===rows.length;all.indeterminate=checked>0 && checked<rows.length;ready();
        };
        let manual=false;
        for(const entry of choices) {
          const label=node("label","scope-item"),check=node("input");
          check.type="checkbox";
          const identities=[entry.name,...(entry.addresses || [])].map(x=>String(x).trim().toLowerCase());
          check.checked=extra.kind==="files" || Boolean(localIdentity && identities.includes(localIdentity));
          label.append(check,document.createTextNode(entry.key==="0" && entry.name==="Lokale Ordner" ? tr("Lokale Ordner") : entry.name));
          group.append(label);rows.push({key:entry.key,check,identities});
          check.onchange=()=>{manual=true;update();};
        }
        rematch=()=>{
          if(manual || extra.kind==="files")return;
          const address=email().trim().toLowerCase();
          for(const row of rows)row.check.checked=Boolean(address && row.identities.includes(address));
          update();
        };
        all.onchange=()=>{manual=true;for(const row of rows)row.check.checked=all.checked;update();};
        preview.append(group);
        const count=rows.filter(r=>r.check.checked).length;all.checked=count===rows.length;all.indeterminate=count>0&&count<rows.length;
      }
      const organizer=!extra.kind && !extra.directory && /\.(ics|vcf|csv|sqlite)$/i.test(path);
      if(organizer) {
        preview.append(node("p","dialog-detail",tr(/\.ics$/i.test(path) ? "Termine und Aufgaben erscheinen im Kalender und in den Aufgaben." : "Die Einträge erscheinen unter Kontakte.")));
      } else {
        preview.append(node("p","dialog-detail",tr("Ordner und Unterordner werden übernommen. Vorhandene Mails werden standardmäßig übersprungen.")));
      }
      if(extra.kind==="outlook" || /\.pst$/i.test(path) || extra.paths?.some(p=>/\.pst$/i.test(p)))
        preview.append(node("p","dialog-detail",tr("Für PST wird klassisches Outlook für Windows benötigt.")));
      const advanced=node("details","review-extra"), policy=ImportRouting.duplicateChoice(), server=ImportRouting.serverChoice(), outer=ImportRouting.outerArchive();
      const policyLabel=node("label","field",tr("Duplikate im Zielordner"));policyLabel.append(policy);
      advanced.append(node("summary","",tr("Weitere Importoptionen")),policyLabel,outer.label,server.label);
      server.label.hidden=protocol()!=="imap";
      if(!organizer)preview.append(advanced);
      getSelection=()=>{
        const selected = choices.length===1 ? [choices[0].key] : rows.filter(r=>r.check.checked).map(r=>r.key);
        if(choices.length && !selected.length)return null;
        const args={path,duplicatePolicy:policy.value,outerArchive:outer.input.checked,
          publishImap:!organizer && protocol()==="imap" && server.enabled(),archive:tr("Mailimport")};
        if(extra.kind)args.source=extra.kind;
        if(extra.paths)args.paths=extra.paths;
        if(extra.backupPassword)args.backupPassword=extra.backupPassword;
        if(choices.length)args.mailboxes=selected;
        return args;
      };
    }
    async function choose(kind) {
      const request=++version;
      status.textContent="";loading=false;
      if(!kind){reset();select.title="";ready();return;}
      if(kind==="chosen" || kind==="pending")return;
      select.value=source?"chosen":pending?"pending":"";
      loading=true;status.textContent=tr("Quelle wird geprüft …");ready();
      const live=()=>request===version && box.isConnected;
      try {
        let path="",extra={},data;
        if(kind==="file" || kind==="directory" || kind==="files") {
          const title=kind==="file" ? "Datei importieren" : kind==="files" ? "Mehrere Maildateien wählen" : "Thunderbird- oder Mailordner wählen";
          const result=await pick(kind,tr(title),kind==="file" ? mailFiles : kind==="files" ? batchFiles : [],"",kind==="file");
          if(!live() || !result || Array.isArray(result) && !result.length)return;
          if(kind==="files" && result.length>1) {
            extra={kind:"files",paths:result,name:tr("Postfachdateien")};
            data=await call("mailImportSources",{paths:result});
          } else {path=Array.isArray(result)?result[0]:result;extra.directory=kind==="directory";}
        } else if(kind==="outlook") {
          extra={kind:"outlook",name:tr("Outlook-Archiv")};
          data={mailboxes:await call("outlookChoices")};
          if(!data.mailboxes.length)throw Error(tr("Klassisches Outlook meldet keine geöffneten Postfächer."));
        } else if(kind==="profiles") {
          const locations=await call("locations");
          if(!live())return;
          if(!locations.length)throw Error(tr("Kein Thunderbird-Profil im Standardordner gefunden."));
          if(locations.length>1) {
            awaitChoice(tr("Thunderbird-Profil"));const group=node("div","account-profile-choice");
            group.append(node("span","field",tr("Thunderbird-Profil")));
            for(const where of locations)group.append(button(displayPath(where),"folder",async()=>{
              await profile(where);
            }));
            preview.append(group);return;
          }
          path=locations[0];extra.directory=true;
        }
        data ??= await call("mailImportSources",{path});
        if(live()){if(data.needsPassword)unlock(path,extra);else show(path,extra,data);}
      } catch(error) {if(live()){if(!source && !pending)awaitChoice(tr("Quelle erneut wählen"));readyWithError(error);}return;}
      finally {if(live()){loading=false;if(status.textContent===tr("Quelle wird geprüft …"))status.textContent="";ready();}}
    }
    async function profile(path) {
      const request=++version;loading=true;status.textContent=tr("Quelle wird geprüft …");ready();
      try {
        const data=await call("mailImportSources",{path});
        if(request===version && box.isConnected){show(path,{directory:true},data);status.textContent="";}
      }catch(error){if(request===version && box.isConnected)readyWithError(error);}
      finally {if(request===version && box.isConnected){loading=false;ready();}}
    }
    select.onchange=()=>choose(select.value);
    function protocolChanged() {
      const server=preview.querySelector(".import-server");if(server)server.hidden=protocol()!=="imap";
    }
    return {beforeImport,read(){
      if(loading)throw Error(tr("Quelle wird geprüft …"));
      if(pending)throw Error(tr("Bitte die Importquelle prüfen oder später importieren."));
      if(!source)return null;
      const args=getSelection();
      if(!args)throw Error(tr("Wähle mindestens ein Postfach."));
      return args;
    },protocolChanged,identityChanged(){rematch?.();}};
  }
  return {chooser,mailFiles};
})();
