"use strict";
const ProtocolWizard = (() => {
  const tr = (key,args) => I18n.translate(key,args);
  const number = I18n.number;
  function node(tag, text, cls) {
    const e=document.createElement(tag);
    if (text) e.textContent=text;
    if (cls) e.className=cls;
    return e;
  }
  function input(parent, title, type, options) {
    const label=node("label",title,"field"), field=node(options ? "select" : "input");
    if(options) for(const [value,text] of options) field.add(new Option(text,value));
    else field.type=type;
    field.setAttribute("aria-label",title);
    label.append(field);parent.append(label);
    return field;
  }
  let progressLabel;
  function progress(p) {
    if (progressLabel?.isConnected && p.label) {
      const suffix=p.total>0 ? " · "+number(p.current||0)+" / "+number(p.total) : "";
      progressLabel.textContent=(I18n.progress(p.label,p)||p.label)+suffix;
    }
  }
  function confirmFile(account, review) {
    const body=node("div","","protocol-wizard");
    body.append(node("strong",account.email),node("p",tr("Gleiche den Dateinamen mit der Meldung deines Virenschutzes ab. Wenn diese Datei in Quarantäne liegt, kannst du den Wechsel mit den übrigen Mails fortsetzen.")));
    const item=node("div","","protocol-summary");
    item.append(node("strong",review.subject || tr("(Ohne Betreff)")),node("div",review.folder),node("code",review.file));
    body.append(item,node("p",tr("Die Kopfzeilen dieser Mail bleiben sichtbar. Ihr Inhalt und ihre Anhänge bleiben gesperrt.")));
    const dialog=$("#dialog");
    return new Promise(resolve=>{
      function finish(answer) {
        dialog.removeEventListener("close",onClose);
        resolve(answer);
      }
      function onClose() {if(!dialog.open || !body.isConnected) finish(false);}
      modal(tr("Nachrichtendatei prüfen"),body,()=>{
        finish(true);formDone();return false;
      },tr("Gesperrt lassen und fortfahren"));
      dialog.addEventListener("close",onClose);
    });
  }
  async function runSwitch(cmd,data,title,account) {
    for (;;) {
      const result=await job(cmd,data,title);
      if(!result.fileReview) return result;
      if(!await confirmFile(account,result.fileReview))return {cancelled:true};
      data.confirmedFile=result.fileReview.token;
      // Mail checks may start while the user compares the two filenames.
      while(state.busy) await new Promise(resolve=>setTimeout(resolve,250));
    }
  }
  async function open(account) {
    const toImap=account.protocol==="pop3", target=toImap?"IMAP":"POP3";
    const title=tr(toImap?"Auf IMAP umstellen":"Auf POP3 umstellen");
    const panel=node("div","","protocol-wizard");
    const identity=node("p","","protocol-identity");
    identity.append(node("strong",account.email),node("span",account.protocol.toUpperCase()+" → "+target));
    const meaning=node("p",tr(toImap?
      "Sioni vergleicht deine Ordner mit dem Server. Lokale Mails werden nur auf deinen Wunsch hochgeladen.":
      "Deine Ordner bleiben auf diesem Gerät. Sioni lädt fehlende Mails samt Anhängen herunter und lässt die Originale auf dem Server. Danach ruft POP3 den Posteingang ab."));
    const status=node("p",tr("Postfach wird geprüft …"),"protocol-summary");
    status.setAttribute("role","status");
    const details=node("details"), heading=node("summary",tr("Serverdaten"));
    details.append(heading);
    const fields=node("div","","protocol-fields");details.append(fields);
    const host=input(fields,tr("{protocol}-Server",{protocol:target}),"text");
    const user=input(fields,tr("Benutzername"),"text");
    const port=input(fields,tr("{protocol}-Port",{protocol:target}),"number");
    port.min="1";port.max="65535";
    const tls=input(fields,tr("Verschlüsselung"),"",[["ssl","SSL/TLS"],["starttls","STARTTLS"]]);
    const password=input(fields,tr("Passwort oder App-Passwort"),"password");
    password.autocomplete="new-password";
    const credentialHint=node("small","","dialog-detail");fields.append(credentialHint);
    const choices=node("div","","protocol-choices");
    const retry=button(tr("Vorschau aktualisieren"),"refresh",()=>prepare());
    retry.hidden=true;
    panel.append(identity,meaning,status,choices,details,retry);
    let base, report, ready=false, sequence=0, activePreview=false, committing=false, again=false;
    let chosen=new Set(), pendingTimer;
    const valid=()=>host.value.trim() && user.value.trim() && Number(port.value)>0 && Number(port.value)<=65535;
    const canReuse=()=>base?.reuse && base.host.toLowerCase()===host.value.trim().toLowerCase() && base.username===user.value.trim();
    const canConnect=()=>valid() && (canReuse() || !!password.value);
    const args=()=>({account:account.id,email:account.email,from:account.protocol,host:host.value.trim(),port:Number(port.value),
      security:tls.value,username:user.value.trim(),password:password.value});
    function available(value) {
      ready=value;
      if (panel.isConnected) $("#dialog .submit").disabled=!ready;
    }
    function explainCredential() {
      credentialHint.textContent=tr(canReuse()?"Sioni verwendet die gespeicherte Anmeldung.":"Gib die Anmeldung für diesen Empfangsserver ein.");
    }
    function folderRows(summary) {
      choices.replaceChildren();chosen=new Set();
      status.textContent=tr("{matched} bereits auf dem Server · {missing} nur lokal",{matched:number(summary.matched),missing:number(summary.missing)});
      if(summary.serverOnly)choices.append(node("small",tr("Weitere Nachrichten auf dem Server: {count}. Sioni prüft sie beim nächsten IMAP-Abruf.",{count:number(summary.serverOnly)})));
      if(summary.uncertain)choices.append(node("small",tr("{count} nicht eindeutig zuordenbar. Diese Mails bleiben lokal.",{count:number(summary.uncertain)})));
      if(summary.cache)choices.append(node("small",tr("{count} fehlende Inhalte werden vor dem Wechsel per POP3 gesichert.",{count:number(summary.cache)})));
      const options=summary.folders.filter(f=>f.selectable);
      const selection=node("details"), label=node("summary",tr("Ordner ansehen und Upload auswählen"));
      selection.append(label);
      const upload=node("label","","check"), all=node("input"), summaryText=node("small","","dialog-detail");
      all.type="checkbox";upload.append(all,document.createTextNode(tr("Alle angebotenen Ordner hochladen")));
      if(options.length) selection.append(upload);
      const items=node("div","","protocol-folder-list"), rows=[];
      for(const f of summary.folders) {
        const row=node("label","","protocol-folder"), check=node("input");
        check.type="checkbox";check.disabled=!f.selectable;check.setAttribute("aria-label",f.name);
        const values=node("small",tr("{matched} auf dem Server · {missing} nur lokal",{matched:number(f.matched),missing:number(f.missing)}));
        if(f.serverOther)values.append(document.createTextNode(" · "+tr("{count} weitere auf dem Server",{count:number(f.serverOther)})));
        if(f.uncertain) values.append(document.createTextNode(" · "+tr("{count} unklar",{count:number(f.uncertain)})));
        if(f.local) values.append(document.createTextNode(" · "+tr("{count} bleiben lokal",{count:number(f.local)})));
        const text=node("span");text.append(node("strong",f.name),values);row.append(check,text);items.append(row);
        if(f.selectable){rows.push([f,check]);check.onchange=update;}
      }
      for(const folder of summary.serverFolders||[]) {
        const row=node("div","","protocol-folder"), text=node("span");
        text.append(node("strong",folder.name),node("small",tr("Neuer Serverordner · {count} weitere Nachrichten",{count:number(folder.count)})));
        row.append(node("span",""),text);items.append(row);
      }
      function update() {
        chosen=new Set(rows.filter(([,check])=>check.checked).map(([f])=>f.id));
        const mails=rows.reduce((n,[f,check])=>n+(check.checked?f.missing:0),0);
        all.checked=rows.length>0 && chosen.size===rows.length;all.indeterminate=chosen.size>0 && chosen.size<rows.length;
        summaryText.textContent=chosen.size?tr("Für den Upload vorgemerkt: {folders} Ordner · {mails} Mails.",{folders:number(chosen.size),mails:number(mails)}):
          tr("Beim Wechsel wird nichts hochgeladen.");
      }
      all.onchange=()=>{for(const [,check] of rows)check.checked=all.checked;update();};
      selection.append(items);choices.append(selection,summaryText);update();
    }
    async function prepare() {
      if (!panel.isConnected || !$("#dialog").open || committing || !base) return;
      clearTimeout(pendingTimer);
      if(activePreview){again=true;return;}
      if(!canConnect()){available(false);details.open=true;retry.hidden=true;status.textContent=tr("Bitte ergänze die Zugangsdaten.");return;}
      if(!toImap){available(!!report);return;}
      if(state.busy){status.textContent=tr("Der laufende Abruf wird zuerst abgeschlossen.");clearTimeout(pendingTimer);pendingTimer=setTimeout(()=>{if(!report&&!activePreview)prepare();},450);return;}
      const current=++sequence;available(false);activePreview=true;retry.hidden=true;again=false;progressLabel=status;
      status.textContent=tr("Sioni vergleicht die Ordner …");
      try {
        const result=await job("imapSwitchPreview",args(),tr("IMAP-Postfach prüfen"));
        if(current!==sequence || !panel.isConnected)return;
        if(result.cancelled)throw Error(tr("Die Prüfung wurde abgebrochen."));
        report=result;folderRows(result);available(true);
      } catch(error) {
        if(current!==sequence || !panel.isConnected)return;
        status.textContent=error.message;details.open=true;retry.hidden=false;
      } finally {
        activePreview=false;if(progressLabel===status)progressLabel=null;
        if(again && panel.isConnected)prepare();
      }
    }
    function changed() {
      if(!base)return;
      sequence++; if(toImap){report=null;choices.replaceChildren();chosen.clear();}
      available(!toImap && !!report && canConnect());
      explainCredential();
      if(toImap){retry.hidden=!canConnect();status.textContent=tr("Prüfe die geänderten Zugangsdaten.");}
    }
    for(const field of [host,user,port,tls,password])field.addEventListener("input",changed);
    for(const field of [host,user,port,tls,password])field.addEventListener("change",()=>{
      if(toImap && !ready && !activePreview && canConnect()) {clearTimeout(pendingTimer);pendingTimer=setTimeout(prepare,200);}
    });
    password.addEventListener("keydown",e=>{if(toImap && e.key==="Enter" && !ready){e.preventDefault();prepare();}});
    modal(title,panel,async()=>{
      if(!ready || committing)return false;
      committing=true;
      const data=args();
      if(toImap){data.token=report.token;data.folders=[...chosen];}
      if(state.busy){
        panel.querySelectorAll("input,select,button").forEach(control=>control.disabled=true);
        status.textContent=tr("Der laufende Abruf wird zuerst abgeschlossen.");
        while(state.busy && panel.isConnected && $("#dialog").open) await new Promise(resolve=>setTimeout(resolve,250));
        if(!panel.isConnected || !$("#dialog").open){data.password="";return false;}
      }
      formDone();password.value="";
      try {
        const result=await runSwitch(toImap?"imapSwitch":"popSwitch",data,title,account);
        if(result.cancelled){notify(tr("Wechsel abgebrochen. Das bisherige Protokoll ist weiter aktiv."));return;}
        const complete=tr("Dieses Postfach verwendet jetzt {protocol}.",{protocol:target});
        if(result.blocked>0) {
          const info=node("div","","protocol-wizard");
          info.append(node("strong",account.email),node("p",complete),node("p",tr("Gesperrte Mails: {count}. Ihre Kopfzeilen bleiben im Postfach.",{count:number(result.blocked)})));
          modal(tr("Wechsel abgeschlossen"),info);
        } else {notify(complete);}
        try {
          await snap();
          if (state.page==="settings") await Forms.section("settings");
          else if(state.page==="mail"){folders();await loadList(false);}
        } catch(error) {showError(error);}
      } catch(error) {
        const msg=node("div","","protocol-wizard");
        msg.append(node("strong",account.email),node("p",error.message));
        modal(tr("Wechsel nicht abgeschlossen"),msg,()=>open(account),tr("Erneut prüfen"));
      } finally {data.password="";}
    },tr("Wechsel bestätigen"));
    available(false);
    const dlg=$("#dialog");
    const onClose=()=>{if(!dlg.open || !panel.isConnected){sequence++;clearTimeout(pendingTimer);if(activePreview && state.job===tr("IMAP-Postfach prüfen"))call("cancel").catch(()=>{});password.value="";
      dlg.removeEventListener("close",onClose);}};
    dlg.addEventListener("close",onClose);
    try {
      const [defaults,stats]=await Promise.all([call("switchDefaults",{account:account.id}),toImap?Promise.resolve(null):call("popSwitchPreview",{account:account.id})]);
      if(!panel.isConnected || !dlg.open)return;
      base=defaults;host.value=base.host;user.value=base.username;port.value=base.port;tls.value=base.security;
      explainCredential();details.open=!base.reuse;
      if(!toImap){
        report=stats;status.textContent=tr("{folders} lokale Ordner · {messages} Mails · {headers} bisher nur als Kopfzeile",
          {folders:number(stats.folders),messages:number(stats.messages),headers:number(stats.headers)});
        if(stats.uploads||stats.pending)choices.append(node("small",tr("Offene IMAP-Aufträge für dieses Konto enden beim Wechsel.")));
        available(!!canConnect());
      }else{await prepare();}
    }catch(error){if(panel.isConnected){status.textContent=error.message;}}
  }
  return {open,progress,runSwitch};
})();
