"use strict";
const Comfort18=(()=>{
 const api=(op,args={})=>call("studio16",{...args,op});
 function el(tag,text=""){const x=document.createElement(tag);x.textContent=text;return x}
 const btn=(name,action)=>button(name,"",action);
 function box(){const p=el("div");p.className="s16";return p}
 const key=k=>"comfort18:"+state.root+":"+k;
 const account=id=>state.accounts.find(a=>a.id===id)?.email||"";
 function option(p,label,checked){const l=el("label"),c=el("input");c.type="checkbox";c.checked=checked;l.className="check";l.append(c,label);p.append(l);return c}
 let active=false;
 async function branches(m){
  if(m)await api("branch18",{id:m.id});
  const all=await api("branches18");active=all.length>0;
  localStorage.setItem(key("branches"),String(+active));
  const p=box();p.append(el("small","Antworten mit passendem Verweis werden in der normalen Eingangsansicht ausgeblendet. In der Suche bleiben sie erreichbar."));
  for(const b of all)p.append(btn("Wieder anzeigen · "+account(b.owner)+" · "+(b.subject||b.token),async()=>{await api("branch18",{remove:true,id:b.owner,token:b.token});await branches()}));
  modal("Ausgeblendete Antwortzweige",p);await loadList(false)
 }
 async function travel(){
  const p=box(),picked=[],status=el("small");let stop=false;
  p.append(el("p","Noch nicht geladene Nachrichten. Der Abruf speichert je Nachricht das vollständige Original einschließlich Anhängen. Die Größen sind Schätzungen."));
  const period=el("select");for(const n of [0,7,30,90,365])period.add(new Option(n?"Letzte "+n+" Tage":"Alle Zeiträume",n));p.append(period);
  const small=option(p,"Kleine Originale zuerst laden",false),summary=el("div");
  p.append(btn("Reisecheck für ausgewählte Ordner",async()=>{
    summary.replaceChildren();let total=0;const mib=n=>(n/1048576).toFixed(1)+" MiB";
    for(const [f,c] of picked)if(c.checked){
     const x=await api("travel21",{id:f.id,days:+period.value});total++;
     summary.append(el("p",account(f.account_id)+" · "+f.name+" · Originale "+x.originals+" · nur Text "+x.texts+" · ohne Inhalt "+x.missing+" · nachzuladen ca. "+mib(x.bytes)+" · unbekannte Größen "+x.unknown+" · Kontobudget frei "+(x.remaining==null?"unbegrenzt":mib(x.remaining))))
    }if(!total)summary.textContent="Zuerst Ordner auswählen."
  }),summary);
  let scan=null,paused=false;
  let gaps=[],previous=await api("load21",{key:"scan24"});
  const repair=btn("Fehlende Dateien prüfen",async()=>{
    if(!gaps.length)return notify("Keine Lücken aus der Prüfung.");
    const issues=await api("gaps24",{ids:gaps});
    const search={repair24:gaps,search_active:true},stats=await call("offlineStatus",{search});
    const detail=box();detail.append(el("strong",stats.pending+" IMAP-Nachrichten nachladen"),el("small","Lokale Archive und beschädigte Vollkopien bleiben zur manuellen Prüfung unverändert."));
    const totals=new Map();
    for(const item of issues){const label=account(item.account_id)||"Lokale Ordner";totals.set(label,(totals.get(label)||0)+1)}
    for(const [name,count] of totals)detail.append(el("p",name+" · "+count));
    for(const item of issues.slice(0,200))detail.append(el("p",item.protocol+" · "+item.subject+" · "+(item.body_state==="headers"?"Kopfzeile":"Kopie prüfen")));
    if(issues.length>200)detail.append(el("small","Erste 200 von "+issues.length));
    modal("Lücken prüfen",detail,stats.pending?async()=>{
      const result=await job("offlineFetch",{search,ticket:stats.ticket,confirmed:true},"IMAP-Lücken nachladen");
      notify(result.count+" Nachrichten geladen. Bitte erneut prüfen.")
    }:undefined,"Nachladen")
  });repair.hidden=true;
  const report=el("p"),pause=btn("Pausieren",()=>{paused=true;pause.disabled=true});
  const read=btn("Lesbarkeit prüfen",async()=>{
    const folders=picked.filter(([,c])=>c.checked).map(([f])=>f.id),days=+period.value;
    if(!folders.length)throw Error("Zuerst Ordner auswählen.");
    const key=JSON.stringify([folders,days]);
    if(scan?.key!==key){scan={key,after:0,ok:0,bad:0,missing:0};gaps=[];await api("scan25",{reset:true,data:null})}
    repair.hidden=true;
    paused=false;read.disabled=true;pause.disabled=false;
    try{
      scan.total=await api("count22",{folders,days});
      while(!paused&&p.isConnected&&!state.locked&&$("#dialog").open){
        const result=await api("read22",{folders,days,after:scan.after});
        for(const k of ["ok","bad","missing"])scan[k]+=result[k];
        scan.after=result.after;
        report.textContent="Dateien · lesbar "+scan.ok+" · fehlend "+scan.missing+" · unlesbar "+scan.bad+" · ungeprüft "+Math.max(0,scan.total-scan.ok-scan.bad-scan.missing);
        gaps.push(...(result.ids24||[]));
        if(result.done){
          scan=null;
          await api("scan25",{ids:result.ids24||[],data:gaps.length?{finished25:true,blocks25:true,folders,days}:null});
          break
        }
        if(!state.locked)await api("scan25",{ids:result.ids24||[],data:{scan,folders,days,blocks25:true,day:new Date().toDateString()}});
        await new Promise(resolve=>setTimeout(resolve,12))
      }
    }finally{repair.hidden=!gaps.length;read.disabled=false;pause.disabled=true;read.querySelector(".txt").textContent=scan?"Prüfung fortsetzen":"Lesbarkeit prüfen"}
  });pause.disabled=true;p.append(read,pause,report);
  const only=option(p,"Nur IMAP-Klartext vorladen · ohne Anhänge, bis 1 MiB pro Nachricht",false);
  p.append(el("small","Reine HTML-Mails, verschlüsselte Nachrichten und nicht eindeutig lesbare Teile werden übersprungen. Für Anhänge anschließend das Original laden."));
  let cursor=0;const out=box();
  const next=btn("Gespeicherte Texte lesen",async()=>{
    const page=await api("texts18",{id:cursor});
    for(const item of page){
      const d=el("details"),body=el("p");body.style.whiteSpace="pre-wrap";d.append(el("summary",item.sender+" · "+item.subject),body);
      d.ontoggle=async()=>{if(d.open)body.textContent=(await api("text18",{id:item.id})).content;else body.textContent=""};
      out.append(d);cursor=item.id
    }
    next.hidden=page.length<50;next.textContent="Weitere Texte";if(!cursor)out.append(el("small","Keine Texte vorhanden."))
  });
  p.append(next,out,btn("Vorgeladene Texte entfernen",async()=>{if(await Planning133.confirmText("Textkopien entfernen","Originale bleiben erhalten.","Entfernen")){await api("clearText18");out.replaceChildren();cursor=0;next.hidden=false}}));
  for(const f of await api("travel18"))picked.push([f,option(p,account(f.account_id)+" · "+f.name+" · "+f.pending+" · "+Math.ceil(f.bytes/1048576)+" MiB",false)]);
  const start=btn("Auswahl offline laden",async()=>{
    start.disabled=true;stop=false;
    try{for(const [f,c] of picked){
      if(!c.checked||stop||!p.isConnected||state.locked)continue;
      const search={kind:"all",account:f.account_id,folder:f.id,search_active:true,small21:small.checked,period_days:+period.value,text18:only.checked};
      const stats=await call("offlineStatus",{search});
      if(stats.pending){status.textContent=f.name;const report=await job("offlineFetch",{search,ticket:stats.ticket,confirmed:true},"Offlineabruf");p.append(el("p",f.name+" · "+report.count+" von "+stats.pending+" geladen · "+(report.issues||[]).join(" ")));if(report.cancelled)stop=true}
      c.checked=false
    }status.textContent=stop?"Gestoppt":"Abruf beendet"}finally{start.disabled=false}
  });
  p.append(repair);
  if(previous?.finished25){
    gaps=(await api("scan25",{load:true})).map(x=>x.id);
    repair.hidden=!gaps.length;report.textContent="Letzte Prüfung · "+gaps.length+" Lücken";
    p.append(btn("Ergebnis verwerfen",async()=>{await api("scan25",{reset:true,data:null});gaps=[];repair.hidden=true;report.textContent=""}))
  }
  if(previous?.scan){
    const resume=btn("Gespeicherte Prüfung fortsetzen",async()=>{
      if(previous.folders.some(id=>!picked.some(([f])=>f.id===id)))return notify("Ordner geändert. Bitte neu prüfen.");
      for(const [f,c] of picked)c.checked=previous.folders.includes(f.id);
      period.value=String(previous.days);scan=previous.scan;gaps=previous.blocks25?(await api("scan25",{load:true})).map(x=>x.id):previous.gaps||[];
      if(!previous.blocks25)await api("scan25",{reset:true,ids:gaps});
      if(previous.days&&previous.day!==new Date().toDateString()){scan=null;gaps=[];notify("Neuer Kalendertag · Zeitraum wird neu geprüft.")}
      resume.remove();read.click()
    });
    p.append(resume,btn("Prüfstand verwerfen",async()=>{await api("scan25",{reset:true,data:null});scan=null;gaps=[];resume.remove();notify("Prüfstand gelöscht.")}))
  }
  p.append(status,start,btn("Nach diesem Ordner stoppen",()=>stop=true));modal("Ordner offline verfügbar machen",p)
 }
 async function rwz(){
  const path=await pick("file","Outlook-Regeldatei prüfen",["rwz"]);if(!path)return;
  const r=await call("planning133",{op:"rwz18",path}),p=box();
  p.append(el("p",r.bytes+" Byte · "+r.addresses.length+" mögliche Adressen. Binärformat, Zuordnung und Aktionen sind nicht verifiziert. Nur nach eigener Prüfung als deaktivierte Absenderregel vorbereiten. Keine automatische Übernahme."));
  for(const addr of r.addresses)p.append(btn("Als Absender prüfen · "+addr,()=>Forms.rule({name:"Prüfen · "+addr,enabled:false,owner:state.account||-1,conditions:[{field:"sender",operator:"equals",value:addr}],actions:[{type:"category",value:"Prüfen"}]})));
  modal("Outlook-Regeldatei",p)
 }
 function masked(){
  const p=box(),token=el("input"),label=el("input"),out=box();
  token.type="password";token.autocomplete="off";token.placeholder="Fastmail API-Token · nur für diese Sitzung";label.placeholder="Beschreibung des Dienstes";
  const send=args=>call("planning133",{op:"mask18",token:token.value,...args});
  const find=el("input"),filter=el("select");find.type="search";find.placeholder="Dienst oder Adresse";for(const [k,v] of [["","Alle"],["enabled","Aktiv"],["disabled","Deaktiviert"]])filter.add(new Option(v,k));
  p.append(find,filter);find.oninput=filter.onchange=()=>{for(const r of out.children)r.hidden=(!!filter.value&&filter.value!==r.dataset.state)||!r.textContent.toLowerCase().includes(find.value.toLowerCase())};
  async function load(){
   const data=await send({action:"list"});out.replaceChildren();
   for(const m of data.list.filter(m=>["enabled","disabled"].includes(m.state))){
    const line=el("p",m.email+" · "+(m.description||"")+" "),on=m.state==="enabled";
    const name=el("input");name.value=m.description||"";name.placeholder="Beschreibung";
    line.append(name,btn("Beschreibung speichern",async()=>{const text=name.value.trim();if(!text||!await Planning133.confirmText(m.email,text,"Speichern"))return;
      await send({action:"rename21",owner:data.accountId,remote:m.id,label:text,confirmed:true});
      const fresh=await send({action:"list"});if(!fresh.list.some(x=>x.id===m.id&&x.description===text))throw Error("Änderung nicht bestätigt. Bitte neu laden.");await load()
    }));
    line.dataset.state=m.state;line.append(btn("Kopieren",async()=>{await navigator.clipboard.writeText(m.email);notify("Adresse kopiert.")}));line.append(btn(on?"Deaktivieren":"Aktivieren",async()=>{
     if(await Planning133.confirmText(m.email,on?"Künftige Nachrichten landen im Papierkorb.":"Wieder Nachrichten empfangen?","Bestätigen")){
      await send({action:on?"off":"on",owner:data.accountId,remote:m.id,confirmed:true});await load()
     }
    }));out.append(line);line.hidden=(!!filter.value&&filter.value!==m.state)||!line.textContent.toLowerCase().includes(find.value.toLowerCase())
   }
  }
  p.append(el("p","Nur mit Fastmail und Berechtigung für Masked Email. Der Schlüssel wird nicht in den Einstellungen gespeichert."),token,btn("Adressen abrufen",load),label,btn("Neue Adresse erstellen",async()=>{
    if(label.value.trim()&&await Planning133.confirmText("Fastmail",label.value,"Adresse erstellen")){
     await send({action:"new",label:label.value,confirmed:true});await load()
    }
  }),out);modal("Fastmail · Maskierte Adressen",p);
  $("#dialog").addEventListener("close",()=>token.value="",{once:true})
 }
 function share(f,insert){
  const p=box(),days=el("input");days.type="number";days.min=1;days.max=30;days.value=7;
  p.append(el("p",f.filename+" · Bis 64 MiB. Nach Bestätigung wird eine separate Kopie in OneDrive gespeichert. Jeder in der Organisation mit dem Link kann sie lesen. Ablauf in Tagen (1–30)."),days);
  modal("Anhang als Link",p,async()=>{
   const auth=await WorkGraph.args("files");if(!auth)return false;
   const mailbox=state.accounts.find(x=>x.id===+auth.account)?.email||"";
   const domain=mailbox.split("@").pop().toLowerCase();
   function restricted26(){
     const targets=["to","cc","bcc"].flatMap(k=>document.querySelector("#c-"+k)?.value.split(/[;,]/)||[]).filter(s=>s.trim());
     return !domain||!targets.length||targets.some(t=>t.match(/@([^<>\s,;]+)>?\s*$/)?.[1]?.toLowerCase()!==domain);
   }
   if(restricted26())throw Error("Organisationslink nicht eingefügt. Externe oder unklare Empfänger könnten keinen Zugriff haben. Bitte die Datei als Anhang senden.");
   if(!await Planning133.confirmText("Datei hochladen",f.filename+" · "+account(auth.account)+" · Nur für die Organisation. Externe Empfänger können den Link möglicherweise nicht öffnen. · "+days.value+" Tage","Hochladen und freigeben"))return false;
   const r=await call("planning133",{...auth,op:"upload18",confirmed:true,path:f.path,days:+days.value});
   const key18=key("links"),list=JSON.parse(localStorage.getItem(key18)||"[]");
   list.push({...auth,item:r.item,permission:r.permission,name:f.filename,expires:r.expires});localStorage.setItem(key18,JSON.stringify(list));
   if(!restricted26()&&await Planning133.confirmText("Link einfügen",r.url+" · Ablauf laut Server: "+(r.expires||"nicht bestätigt")+" · Anhang durch Link ersetzen? Abbrechen behält die Datei. Widerruf unter Postfachkomfort.","Ersetzen"))insert(r.url)
  },"Freigabe prüfen")
 }
 function links(){
  const p=box(),k=key("links");p.append(el("small","Widerruf deaktiviert den Link. Die hochgeladene Kopie bleibt in OneDrive."));
  const checks=[],go=btn("Ausgewählte Freigaben prüfen",async()=>{go.disabled=true;try{for(const [c,verify,info] of checks){if(!p.isConnected||state.locked)break;if(c.checked)try{await verify()}catch{info.textContent="Unbekannt · Zugriff prüfen"}}}finally{go.disabled=false}});p.append(go);
  const links22=JSON.parse(localStorage.getItem(k)||"[]"),filter=el("select"),render=[];
  for(const [id,title] of [["","Alle Freigaben"],["soon","Läuft binnen 7 Tagen ab"],["expired","Abgelaufen"],["unknown","Unbekannt"]])filter.add(new Option(title,id));
  p.append(filter);filter.onchange=()=>render.forEach(f=>f());
  for(const v of links22){
   const row=box();p.append(row);
   const chosen=option(row,account(v.account)+" · "+v.name,false);
   const info=el("small");
   async function verify(){
    try{
     const r=await call("planning133",{...v,op:"linkStatus19",confirmed:true});
     v.present22=r.present;v.expires=r.expires||"";return !r.present
    }catch(e){v.present22=null;v.expires="";throw e}
    finally{v.checked22=Date.now();localStorage.setItem(k,JSON.stringify(links22));draw()}
   }
   function draw(){
     const delta=Date.parse(v.expires)-Date.now(),kind=v.present22===false?"gone":!Number.isFinite(delta)?"unknown":delta<=0?"expired":delta<=604800000?"soon":"later";
     row.hidden=!!filter.value&&filter.value!==kind;chosen.disabled=row.hidden;if(row.hidden)chosen.checked=false;
     info.textContent=(kind==="gone"?"Freigabe nicht mehr vorhanden":kind==="unknown"?"Ablauf unbekannt":(kind==="expired"?"Abgelaufen · ":"Ablauf · ")+new Date(v.expires).toLocaleString())+" · "+(v.checked22?"Geprüft "+new Date(v.checked22).toLocaleString():"Noch nicht geprüft");
     b.disabled=kind==="gone"
   }
   checks.push([chosen,verify,info]);row.append(btn("Status prüfen · "+v.name,verify),info);
   const b=btn("Widerrufen · "+account(v.account)+" · "+v.name,async()=>{
    if(!await Planning133.confirmText("Freigabe widerrufen",v.name,"Widerrufen"))return;
    await call("planning133",{...v,op:"revoke18",confirmed:true});await verify()
   });row.append(b);render.push(draw);draw()
  }modal("OneDrive-Freigaben",p)
 }
 async function newsletters25(offset=0){
  const p=box(),items=await api("news25",{offset});
  p.append(el("small","Mögliche Newsletter im Posteingang nach Absender und Betreff. „Sonstige“ ist eine lokale Zuordnung. Abmelden öffnet nach Bestätigung die Anbieterseite."));
  if(!items.length)p.append(el("p","Keine passenden Absender."));
  for(const item of items.slice(0,50)){
   const row=box();row.append(el("strong",item.sender+" · "+item.amount),el("small",(account(item.owner)||"Lokal")+" · "+item.last));
   row.append(btn("Abmeldung beobachten …",()=>Comfort28.news(item)),btn("Lokal zuordnen",()=>MailFocus.classification(item)),btn("Abmeldung prüfen",async()=>{
    if(!await api("newsSafe25",{id:item.id}))return notify("Nicht sicher geprüft. Nur lokale Zuordnung verfügbar.");
    const headers=await call("originalHeaders",{id:item.id});
    const match=String(headers).replace(/\r?\n[ \t]+/g," ").match(/^List-Unsubscribe:.*?<((?:https:)[^>\s]+)>/im);
    if(!match)return notify("Kein HTTPS-Abmeldelink in der letzten Nachricht.");
    const u=new URL(match[1]),domain=item.sender.split("@").pop().toLowerCase();
    if(u.protocol!=="https:"||u.username||u.password||u.port||!domain.includes(".")||!(u.hostname===domain||u.hostname.endsWith("."+domain)))return notify("Keine passende Anbieteradresse. Nur lokale Zuordnung verfügbar.");
    confirmBox("Abmeldeseite öffnen?",item.sender+" · "+u.hostname+" · Der Anbieter erfährt von diesem Aufruf. Er kann die Abmeldung direkt auslösen.",async()=>{
      if(await api("newsSafe25",{id:item.id}))await MailGuard.openLink(item.id,u.href,u.hostname,false,()=>!state.locked,item.owner)
    },"Anbieterseite öffnen")
   }));p.append(row)
  }
  if(offset)p.append(btn("Zurück",()=>newsletters25(offset-50)));
  if(items.length>50)p.append(btn("Weitere Absender",()=>newsletters25(offset+50)));
  modal("Newsletter verwalten",p)
 }
 function menu(){
  const p=box(),pin=option(p,"Schnellfilter beim Ordnerwechsel behalten",localStorage.getItem(key("pin"))==="1");
  pin.onchange=()=>localStorage.setItem(key("pin"),String(+pin.checked));
  const by=option(p,"Schnellfilter je Ordner merken",localStorage.getItem(key("byFolder"))==="1");
  by.onchange=()=>{localStorage.setItem(key("byFolder"),String(+by.checked));pin.disabled=by.checked};pin.disabled=by.checked;
  const limit=document.createElement("input"),label=document.createElement("label");limit.type="number";limit.min=0;limit.max=64;limit.value=localStorage.getItem("limit24:"+state.root)??10;
  label.textContent="Link ab MiB vorschlagen (0 = aus)";label.append(limit);p.append(label);
  limit.onchange=()=>{if(limit.checkValidity()&&limit.value)localStorage.setItem("limit24:"+state.root,limit.value)};
  p.classList.add("comfort20");
  p.append(el("strong","Posteingang und Suche"),btn("Ausgeblendete Antwortzweige",()=>branches()),btn("Ungeprüfte Absender",Work19.first),btn("Suchgruppen",Work19.groups),btn("Ordner offline verfügbar machen",travel));
  p.append(el("strong","Bearbeiten und organisieren"));Work19.extras(p);p.append(el("strong","Dienste und Datenschutz"),btn("OneDrive-Freigaben",links),btn("Fastmail · Maskierte Adressen",masked),btn("Outlook-Regeldatei prüfen",rwz),btn("Datenschutz und Verschlüsselung",Work19.protection));
  const images=["conversation","user","search","briefcase","mail","settings","history","settings","drafts","clock","layout","calendar","archive","drive","shield","rules","lock"];
  p.querySelectorAll("button").forEach((b,i)=>b.insertAdjacentHTML("afterbegin",icon(images[i])));
  p.append(btn("Lesebestätigungen",Comfort28.notices),btn("Hinweise für Unterhaltungen",()=>Comfort28.alerts()),btn("Geplanter Versand",Comfort28.plans),btn("Newsletter verwalten",()=>newsletters25()));modal("Postfachkomfort",p)
 }
 function folderKey(){return key("folder:"+state.account+":"+state.kind+":"+state.folder+":"+Number(!!state.localScope))}
 function remember24(){
  if(!state.searchActive && !state.category && !state.filters.favorite_label && state.tab!=="spam" && localStorage.getItem(key("byFolder"))==="1")
   localStorage.setItem(folderKey(),JSON.stringify({tab:["starred","unread"].includes(state.tab)?state.tab:"",filters:Object.fromEntries(["attachments","unread","starred"].filter(k=>state.filters[k]).map(k=>[k,true]))}))
 }
 function keep(tab,label){
  if(localStorage.getItem(key("byFolder"))==="1")return tab||label||state.category?{}:JSON.parse(localStorage.getItem(folderKey())||"{}");
  if(tab||label||state.tab==="spam"||localStorage.getItem(key("pin"))!=="1")return {};
  return {tab:["starred","unread"].includes(state.tab)?state.tab:"",filters:Object.fromEntries(["attachments","unread","starred"].filter(k=>state.filters[k]).map(k=>[k,true]))}
 }
 return {scope28:()=>localStorage.getItem(key("byFolder"))==="1"?"Je Ordner":localStorage.getItem(key("pin"))==="1"?"Überall":"Einmalig",remember24,menu,share,branches,keep,hidden:()=>active||localStorage.getItem(key("branches"))==="1"}
})();
