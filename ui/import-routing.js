"use strict";
const ImportRouting=(()=>{
  const el=(tag,cls,text)=>{const node=document.createElement(tag);if(cls)node.className=cls;if(text!==undefined)node.textContent=text;return node;};
  function field(text,input){const label=el("label","field",text);input.setAttribute("aria-label",text);label.append(input);return label;}
  const accounts=()=>state.accounts||[];
  function suggest(sources){return call("mailImportTargets",{sources});}
  function picker(box,sources,guesses,local,changed){
    const single=local && sources.length===1;
    const rows=[],master=el("input"),all=el("label","scope-all");
    master.type="checkbox";master.checked=true;
    all.append(master,document.createTextNode(tr("Alle Quellen")));if(!single)box.append(all);
    for(const s of sources){
      const row=el("div","import-map-row"),label=el("label","scope-item"),check=el("input"),identity=el("span","import-identity");
      check.type="checkbox";check.checked=true;check.ariaLabel=tr("{source} auswählen",{source:s.name});
      identity.append(el("strong","",s.name));
      if(s.addresses?.length && s.addresses.join(", ")!==s.name)identity.append(el("small","",s.addresses.join(", ")));
      if(Number.isInteger(s.count))identity.append(el("small","",I18n.counted(s.count,"{count} Nachricht","{count} Nachrichten")));
      if(s.fileInfo)identity.append(el("small","",s.fileInfo));
      if(single)row.append(identity);else label.append(check,identity);
      const select=el("select","import-target");select.ariaLabel=tr("Ziel für {source}",{source:s.name});
      select.add(new Option(I18n.translate("Zielpostfach wählen …"),""));
      for(const a of accounts())select.add(new Option(a.email+" · "+(a.protocol==="pop3"?"POP3":"IMAP"),String(a.id)));
      if(local)select.add(new Option(tr("Lokales Archiv unter „Lokale Ordner“"),"0"));
      const proposed=guesses[s.key];
      if(proposed!=null)select.value=String(proposed);
      else if(local && accounts().length===1)select.value=String(accounts()[0].id);
      else if(!accounts().length && local)select.value="0";
      rows.push({s,check,select});if(!single)row.append(label);row.append(select);box.append(row);
    }
    const selected=()=>rows.filter(r=>r.check.checked);
    const update=()=>{
      for(const r of rows)r.select.disabled=!r.check.checked;
      const on=selected();master.checked=on.length===rows.length;master.indeterminate=on.length>0&&on.length<rows.length;
      changed(on.length>0&&on.every(r=>r.select.value!==""),on.some(r=>r.select.value==="0"),on.some(r=>r.select.value&&accounts().some(a=>a.id===+r.select.value&&a.protocol!=="pop3")),on.some(r=>Number(r.select.value)>0));
    };
    master.onchange=()=>{for(const r of rows)r.check.checked=master.checked;update();};
    for(const r of rows){r.check.onchange=update;r.select.onchange=update;}
    update();
    return ()=>{const on=selected();if(!on.length||on.some(r=>r.select.value===""))throw Error(tr("Bitte für jede gewählte Quelle ein Zielpostfach angeben."));
      return {mailboxes:on.map(r=>r.s.key),targets:Object.fromEntries(on.map(r=>[r.s.key,Number(r.select.value)]))};};
  }
  function container(){
    const box=el("fieldset","mailbox-select import-map");box.append(el("legend","",I18n.translate("Quelle und Zielpostfach")));return box;
  }
  function duplicateChoice(){
    const select=el("select");
    select.add(new Option(I18n.translate("Vorhandene Mails überspringen"),"skip"));
    select.add(new Option(I18n.translate("Vorhandene Mails ersetzen"),"replace"));
    return select;
  }
  function outerArchive(){
    const label=el("label","check"),input=el("input");input.type="checkbox";
    label.append(input,document.createTextNode(tr("Äußeren Archivordner auch ohne erkennbare Standardordner auflösen")));
    return {label,input};
  }
  function serverChoice(){
    const label=el("label","check import-server"),input=el("input");input.type="checkbox";
    const caption=el("span","",tr("Fehlende Mails beim nächsten Abgleich auch auf den IMAP-Server übertragen"));
    caption.append(el("small","import-server-note",tr("Ohne Häkchen bleiben die importierten Mails auf diesem Gerät im gewählten Postfach.")));
    label.append(input,caption);
    label.title=tr("Vorhandene Servermails bleiben erhalten. POP3-Importe werden im gewählten Postfach auf diesem Gerät gespeichert.");
    return {label,enabled:()=>!label.hidden&&input.checked};
  }
  async function open(path,source){
    const data=source.kind?{mailboxes:source.choices}:await call("mailImportSources",{path,backupPassword:source.backupPassword});
    if(data.needsPassword){
      const pass=el("input");pass.type="password";pass.autocomplete="off";pass.required=true;
      const panel=el("div","import-routing");panel.append(field(tr("Sicherungskennwort"),pass));
      modal(tr("Sicherung öffnen"),panel,async()=>open(path,{...source,backupPassword:pass.value}),tr("Sicherung öffnen"));
      pass.focus();return;
    }
    const choices=data.mailboxes;
    const basename=(path||"").split(/[\\/]/).filter(Boolean).pop()||I18n.translate("Mailarchiv");
    const title=source.name||(source.directory?basename:basename.replace(/\.(pst|mbox|mbx|eml|zip)$/i,""))||I18n.translate("Mailarchiv");
    const fileInfo=Number.isFinite(data.size)?basename+" · "+(data.size<1024?I18n.number(data.size)+" B":data.size<1048576?I18n.number(Math.ceil(data.size/1024))+" KiB":I18n.number(Math.round(data.size/1048576*10)/10)+" MiB"):"";
    const sources=choices.length?choices:[{key:"single",name:title,fileInfo}];
    const displayedSources=data.kind==="sioni"
      ? sources.map(s=>s.key==="0" && s.name==="Lokale Ordner" ? {...s,name:tr("Lokale Ordner")} : s)
      : sources;
    const guesses=await suggest(sources);
    const panel=el("div","import-routing"),map=container(),archive=el("input"),policy=duplicateChoice();
    archive.value=title.replace(/[\\/]/g," ").slice(0,170);archive.maxLength=180;
    const archiveField=field(tr("Archivname unter „Lokale Ordner“"),archive);
    const notes=el("p","dialog-detail import-target-help"),policyNote=el("p","dialog-detail import-policy-help");
    const server=serverChoice(),outer=outerArchive(),advanced=el("details","review-extra");
    const system=el("label","check"),include=el("input");
    include.type="checkbox";include.checked=true;
    system.append(include,document.createTextNode(tr("Auch leere Outlook-Systemordner im Mailbaum anzeigen")));
    const mayContainOutlook=source.kind==="outlook" || source.directory || /\.(pst|zip)$/i.test(path) || source.paths?.some(p=>/\.pst$/i.test(p));
    system.hidden=!mayContainOutlook;
    advanced.append(el("summary","",tr("Weitere Importoptionen")),outer.label,system,server.label);
    function policyHelp(){
      policyNote.textContent=policy.value==="skip"?tr("Die vorhandene Mail bleibt erhalten."):tr("Nachrichtentext und Anhänge werden aus der Quelle übernommen. Persönliche Zuordnungen bleiben erhalten.");
    }
    policy.onchange=policyHelp;policyHelp();
    panel.append(map,archiveField,notes,field(tr("Vorhandene Mails im Sioni-Zielordner"),policy),policyNote,advanced);
    if (data.hasFavorites) panel.append(el("p", "dialog-detail", I18n.translate("Für Absender mit einer vorhandenen Favoritenzuordnung gilt dieselbe Auswahl. Beim Überspringen behalten sie ihre Farbe, beim Ersetzen erhalten sie die Farbe aus der Sicherung.")));
    const backupBefore=BackupSchedule.importOption(panel);
    let selection;
    modal(I18n.translate("Postfächer importieren"),panel,async()=>{
      const v=selection();
      if(!archiveField.hidden && (!archive.value.trim() || /[\\/\x00-\x1f]/.test(archive.value)))throw Error(tr("Bitte einen gültigen lokalen Archivnamen eingeben."));
      const args={path,paths:source.paths,source:source.kind,backupPassword:source.backupPassword,archive:archiveField.hidden?I18n.translate("Mailimport"):archive.value.trim(),duplicatePolicy:policy.value,targets:v.targets,includeOutlookFolders:include.checked,publishImap:server.enabled(),outerArchive:!outer.label.hidden&&outer.input.checked};
      if(choices.length)args.mailboxes=v.mailboxes;
      const dialog=closingDialog;
      const detached=await backupBefore();
      if(!detached){if(closingDialog!==dialog || !$("#dialog").open)return false;formDone();}
      await Forms.finishImport("import",args,I18n.translate("Postfächer importieren"));
    },I18n.translate("Importieren"));
    function showTargets(valid,hasLocal,imap,hasAccount){
      outer.label.hidden=!hasAccount;server.label.hidden=!imap;archiveField.hidden=!hasLocal;
      advanced.hidden=!hasAccount&&!mayContainOutlook;
      function showLocation(){
        notes.textContent=valid?tr("Fehlende Ordner und Unterordner werden angelegt, auch wenn sie leer sind."):tr("Wähle das Postfach, in dem die Ordner und Mails erscheinen sollen.");
        if(valid && imap && !server.enabled())notes.textContent+=" "+tr("Der Import bleibt auf diesem Gerät.");
      }
      server.label.querySelector("input").onchange=showLocation;
      showLocation();$("#dialog .submit").disabled=!valid;
    }
    selection=picker(map,displayedSources,guesses,true,showTargets);
  }
  async function archives(preselected=0){
    if(!accounts().length){notify(tr("Richte zuerst das Zielpostfach unter Einstellungen → Konten ein."));return;}
    const roots=await call("localImportArchives");
    if(!roots.length){notify(tr("Es gibt kein lokales Archiv mit Nachrichten zum Zuordnen."));return;}
    if(preselected || roots.length===1)return configure(preselected||roots[0].id);
    const list=el("select");for(const r of roots)list.add(new Option(r.name+" · "+I18n.counted(r.count,"{count} Nachricht","{count} Nachrichten"),String(r.id)));
    modal(tr("Lokales Archiv auswählen"),field(tr("Archiv unter „Lokale Ordner“"),list),()=>configure(Number(list.value)),I18n.translate("Weiter"));
  }
  async function configure(root){
    const data=await call("localImportPreview",{root});
    const panel=el("div","import-routing"),mode=el("select"),slot=el("div");
    mode.add(new Option(tr("Gesamtes Archiv einem Postfach zuordnen"),"whole"));
    if(data.parts.length)mode.add(new Option(tr("Erste Ordnerebene enthält einzelne Postfächer"),"parts"));
    mode.value=data.split?"parts":"whole";
    const server=serverChoice(),policy=duplicateChoice(),outer=outerArchive();
    panel.append(field(tr("Aufbau des Archivs"),mode),slot,server.label,outer.label,field(I18n.translate("Duplikate im Zielpostfach"),policy),
      el("p","dialog-detail",tr("Die gewählten Archivordner gehen im Zielpostfach auf. Doppelte Mails werden zusammengeführt. Vollständig übernommene Quellordner werden aufgeräumt.")));
    const [whole,parts]=await Promise.all([suggest(data.whole),suggest(data.parts)]);
    let selection;
    function draw(){const box=container();slot.replaceChildren(box);
      selection=picker(box,data[mode.value],mode.value==="parts"?parts:whole,false,(valid,local,imap)=>{server.label.hidden=!imap;$("#dialog .submit").disabled=!valid;});}
    modal(I18n.translate("Lokales Archiv zuordnen"),panel,async()=>{
      const args={root,split:mode.value==="parts",mergeSource:true,outerArchive:outer.input.checked,duplicatePolicy:policy.value,publishImap:server.enabled(),...selection()};formDone();await Forms.finishImport("assignLocalArchive",args,tr("Archiv zuordnen"));
    },tr("In Postfächer verschieben"));mode.onchange=draw;draw();
  }
  async function cancelUpload(account){
    const who=accounts().find(a=>a.id===account)?.email || tr("alle IMAP-Postfächer");
    const body=el("div","import-routing");
    body.append(el("p","dialog-detail",tr("Ausstehende Importmails und Ordner für {account} aus der Übertragungsliste entfernen? Die Mails bleiben in Sioni. Eine bereits begonnene Serveranfrage kann noch fertig werden.",{account:who})));
    modal(I18n.translate("IMAP-Übertragung dauerhaft abbrechen"),body,async()=>{
      const result=await call("changeImportUpload",{account,action:"cancel"});
      if(!account || state.progress?.importUploadAccount===account){
        if(state.progress?.importUploadAccount){state.progress=null;state.job="Postfachabgleich";}
      }
      await snap();status();
      notify(tr("Aufträge entfernt · Nachrichten {messages} · Ordner {folders}",{messages:I18n.number(result.messages),folders:I18n.number(result.folders)}));
    },I18n.translate("Dauerhaft abbrechen"));
    $("#dialog .cancel").textContent=I18n.translate("Zurück");
  }
  async function uploads(){
    const jobs=await call("importUploadStatus");
    const body=el("div","import-routing");
    if(!jobs.length)body.append(el("p","dialog-detail",tr("Es stehen keine IMAP-Übertragungen für importierte Mails oder Ordner aus.")));
    for(const item of jobs){
      const row=el("section","import-queue-row"),info=el("div","import-identity");
      info.append(el("strong","",item.email));
      if(item.active || item.folders)info.append(el("small","",tr("Zur Übertragung · Nachrichten {messages} · Ordner {folders}",{messages:I18n.number(item.active),folders:I18n.number(item.folders)})));
      if(item.held || item.heldFolders)info.append(el("small","",tr("Angehalten · Nachrichten {messages} · Ordner {folders}",{messages:I18n.number(item.held),folders:I18n.number(item.heldFolders)})));
      const actions=el("div","toolrow");
      if(item.held || item.heldFolders)actions.append(button(I18n.translate("Fortsetzen"),"refresh",async()=>{
        await call("changeImportUpload",{account:item.id,action:"resume"});await snap();status();await uploads();
      }));
      actions.append(button(I18n.translate("Dauerhaft abbrechen"),"close",()=>cancelUpload(item.id)));
      row.append(info,actions);body.append(row);
    }
    if(jobs.length>1)body.append(button(tr("Alle dauerhaft abbrechen"),"close",()=>cancelUpload(0)));
    modal(I18n.translate("IMAP-Übertragungen"),body);
  }
  async function mergeFolders(preselected=0){
    const owners=accounts();
    if(!owners.length){notify(tr("Richte zuerst ein Postfach ein."));return;}
    const active=preselected || state.folders.find(f=>f.id===state.folder)?.account_id || state.account;
    const panel=el("div","import-routing"),account=el("select"),policy=duplicateChoice(),outer=outerArchive();
    const rows=el("div","import-merge-list"),others=el("div","review-other"),hidden=el("details","review-extra");
    const hiddenList=el("div");hidden.append(el("summary","",tr("Ausgeblendete Ordner")),hiddenList);hidden.hidden=true;
    const manual=el("details","review-extra"),from=el("select"),to=el("select");
    manual.append(el("summary","",tr("Ordner selbst zuordnen")),field(I18n.translate("Quellordner"),from),field(I18n.translate("Zielordner"),to));
    panel.append(field(I18n.translate("Postfach"),account),outer.label,manual,others,rows,hidden,field(I18n.translate("Duplikate im Zielordner"),policy));
    let revision=0,counts=new Map(),busy=true,plan=null;
    for(const a of owners)account.add(new Option(a.email,String(a.id)));
    if(owners.some(a=>a.id===active))account.value=String(active);
    function caption(){
      for(const option of account.options){
        const a=owners.find(x=>x.id===Number(option.value)),n=counts.get(a.id)||0;
        option.text=a.email+" · "+(a.protocol==="pop3"?"POP3":"IMAP")+(n?" · "+I18n.counted(n,"{count} Vorschlag","{count} Vorschläge"):"");
      }
    }
    function populateManual(){
      const all=state.folders.filter(f=>f.account_id===Number(account.value) && !f.trash_root);
      from.replaceChildren(new Option(I18n.translate("Ordner wählen"),""));to.replaceChildren(new Option(I18n.translate("Ordner wählen"),""));
      for(const f of all){
        const name=f.path||f.name;
        if(f.kind==="custom")from.add(new Option(name,String(f.id)));
        to.add(new Option(f.kind==="custom"?name:FolderNav.label(f,false),String(f.id)));
      }
      manual.hidden=!all.some(f=>f.kind==="custom");
    }
    function selected(){return [...rows.querySelectorAll("input:checked")].map(check=>check.mapping);}
    function ready(){if(panel.isConnected)$("#dialog .submit").disabled=busy||selected().length===0;}
    async function load(){
      const id=Number(account.value),version=++revision;
      busy=true;plan=null;rows.replaceChildren();others.replaceChildren();hidden.hidden=true;ready();
      outer.label.hidden=manual.open;
      if(manual.open && (!from.value||!to.value||from.value===to.value)){
        rows.textContent=tr("Wähle Quelle und Ziel für die Vorschau.");return;
      }
      const requested=manual.open?{source:Number(from.value),target:Number(to.value)}:null;
      rows.textContent=tr("Ordner werden geprüft …");
      let review;
      try{review=await call("mailboxFolderReview",{account:id,outerArchive:outer.input.checked,manual:requested});}
      catch(e){if(version===revision && panel.isConnected)rows.textContent=e.message||String(e);return;}
      if(version!==revision || !panel.isConnected)return;
      rows.replaceChildren();plan=requested;busy=false;
      if(!review.entries.length){
        const who=owners.find(a=>a.id===id)?.email||tr("dieses Postfach");
        rows.append(el("p","dialog-detail",tr("Keine automatische Zuordnung für {account} gefunden.",{account:who})));
        for(const a of owners.filter(a=>a.id!==id&&counts.get(a.id)>0)){
          others.append(button(tr("{account} prüfen",{account:a.email}),"folder",()=>{account.value=String(a.id);changedAccount();}));
        }
      }
      for(const entry of review.entries){
        const row=el("label","import-merge-row"),check=el("input"),names=el("span","import-identity");
        check.type="checkbox";check.checked=entry.recommended!==false;check.disabled=!!requested;check.mapping=entry;check.onchange=ready;
        names.append(el("strong","",entry.from),el("small","",entry.action==="hide"?tr("Leerer Ordner · In der Mailansicht ausblenden"):tr("Ziel: {target}",{target:entry.to})+" · "+I18n.counted(entry.count,"{count} Nachricht","{count} Nachrichten")));
        row.append(check,names);rows.append(row);
      }
      hiddenList.replaceChildren();hidden.hidden=!review.hidden.length;
      for(const item of review.hidden){
        const row=el("div","import-queue-row");
        row.append(el("span","",item.name),button(tr("Einblenden"),"folder",async()=>{
          await call("restoreOutlookFolder",{account:id,folder:item.id});
          await snap();if(state.page==="mail")folders();await load();
        }));hiddenList.append(row);
      }
      ready();
    }
    function changedAccount(){manual.open=false;populateManual();return load();}
    modal(I18n.translate("Importordner zusammenführen"),panel,async()=>{
      const list=selected();if(!list.length || busy)return false;
      const id=Number(account.value);
      const result=await call("mergeMailboxFolders",{account:id,folders:list,manual:plan,outerArchive:outer.input.checked,duplicatePolicy:policy.value});
      await snap();if(state.page==="mail"){if(state.folder&&!state.folders.some(f=>f.id===state.folder))await FolderNav.openOwner(id);else{folders();await loadList(false);}}status();
      const body=el("div","import-routing"),owner=owners.find(a=>a.id===id);
      body.append(el("strong","",owner.email),el("p","dialog-detail",tr("Einsortiert {count} · Duplikate zusammengeführt {duplicates} · Ordner zugeordnet {folders}",{count:I18n.number(result.count),duplicates:I18n.number(result.duplicates),folders:I18n.number(result.folders)})));
      if(result.hidden)body.append(el("p","dialog-detail",I18n.counted(result.hidden,"{count} leerer Outlook-Ordner ausgeblendet.","{count} leere Outlook-Ordner ausgeblendet.")));
      body.append(button(I18n.translate("Postfach öffnen"),"inbox",async()=>{formDone();await navigate("mail");await FolderNav.openOwner(id);}));
      modal(tr("Postfach zusammengeführt"),body);
    },I18n.translate("Zusammenführen"));
    ready();caption();
    account.onchange=wrap(changedAccount);outer.input.onchange=wrap(load);
    manual.ontoggle=wrap(load);from.onchange=wrap(load);to.onchange=wrap(load);
    const start=revision;
    const summary=await call("mailboxReviewAccounts");
    if(!panel.isConnected)return;
    counts=new Map(summary.map(s=>[s.account,s.count]));caption();
    if(start===revision && !owners.some(a=>a.id===active)){
      const match=owners.find(a=>counts.get(a.id)>0);if(match)account.value=String(match.id);
    }
    if(start===revision)await changedAccount();
    else if(!manual.open)await load();
  }

  async function popDuplicates(preselected=0){
    const owners=accounts().filter(a=>a.protocol==="pop3");
    if(!owners.length)return;
    const panel=el("div","import-routing"),account=el("select"),rows=el("div","import-merge-list");
    for(const a of owners)account.add(new Option(a.email,String(a.id)));
    const active=preselected||state.folders.find(f=>f.id===state.folder)?.account_id||state.account;
    if(owners.some(a=>a.id===active))account.value=String(active);
    panel.append(field(tr("POP3-Postfach"),account),el("p","dialog-detail",tr("Sioni vergleicht den Posteingang mit vollständig importierten Mails. Wähle die Ordner, in denen du die Nachrichten behalten möchtest.")),rows);
    let token=null,revision=0;
    const chosen=()=>Array.from(rows.querySelectorAll("input:checked"),node=>Number(node.value));
    function ready(){if(panel.isConnected)$("#dialog .submit").disabled=!token||!chosen().length;}
    async function load(){
      const index=++revision,id=Number(account.value);
      token=null;ready();rows.textContent=tr("Nachrichten werden verglichen …");
      let result;
      try{result=await call("popImportReview",{account:id});}
      catch(error){if(index===revision&&panel.isConnected)rows.textContent=error.message||String(error);return;}
      if(index!==revision||!panel.isConnected)return;
      rows.replaceChildren();token=result.token;
      if(!result.count)rows.append(el("p","dialog-detail",tr("Keine eindeutigen doppelten Importmails in diesem Postfach gefunden.")));
      for(const group of result.groups){
        const row=el("label","import-merge-row"),check=el("input"),name=el("span","import-identity");
        check.type="checkbox";check.value=String(group.id);check.checked=true;check.onchange=ready;
        name.append(el("strong","",group.name),el("small","",I18n.counted(group.count,"{count} doppelte Nachricht","{count} doppelte Nachrichten")));
        row.append(check,name);rows.append(row);
      }
      ready();
    }
    modal(I18n.translate("POP3-Duplikate prüfen"),panel,async()=>{
      const selection=chosen();if(!token||!selection.length)return false;
      account.disabled=true;
      try{
        const result=await call("popImportRepair",{account:Number(account.value),folders:selection,token});
        await snap();if(state.page==="mail"){folders();await loadList(false);}status();
        notify(I18n.counted(result.count,"{count} doppelte Importmail zusammengeführt.","{count} doppelte Importmails zusammengeführt."));
      }catch(error){account.disabled=false;await load();throw error;}
    },I18n.translate("Zusammenführen"));
    ready();account.onchange=wrap(load);await load();
  }
  return {open,archives,mergeFolders,uploads,cancelUpload,popDuplicates,duplicateChoice,serverChoice,outerArchive};
})();
