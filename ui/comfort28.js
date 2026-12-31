"use strict";
// Keep controls in the familiar dialogs. Dynamic values are always text, never markup.
const Comfort28=(()=>{
 const api=(op,args={})=>call("comfort28",{op,...args});
 const node=(name,text="",cls="")=>{const x=document.createElement(name);x.textContent=text;x.className=cls;return x};
 const panel=()=>node("div","","work19"),btn=(text,action)=>button(text,"",action);
 function input(box,label,type,value){
   const l=node("label",label,type==="checkbox"?"check":"field"),x=node("input");x.type=type;
   if(type==="checkbox"){x.checked=!!value;l.prepend(x)}else{x.value=value??"";l.append(x)}
   box.append(l);return x
 }
 const stamp=t=>new Date(t*1000).toLocaleString();
 const read=id=>call("window",{mode:"reader",seed:{id}});
 function decision(meta,m){
   const d=m.decision28;if(!d)return;
   const label=d.action==="Beauftragt"?({ready:"Im Postausgang",sending:"Versand läuft",failed:"Versand fehlgeschlagen",uncertain:"Versandstatus unklar"})[d.state]||"Nicht mehr im Postausgang · Versand nicht bestätigt":d.action;
   meta.append(node("div",["Lesebestätigung",label,d.target,d.stamp?stamp(d.stamp):""].filter(Boolean).join(" · "),"attachments"))
 }
 function accounts29(){
   const select=node("select");select.ariaLabel="Postfach";select.add(new Option("Alle Postfächer",0));
   for(const a of state.accounts)select.add(new Option(a.email,a.id));
   return select
 }
 async function decisions(){
   const p=panel(),result=panel(),account=accounts29(),action=node("select");
   action.ariaLabel="Entscheidung";action.add(new Option("Alle Entscheidungen",""));
   for(const label of ["Abgelehnt","Beauftragt","Gesendet"])action.add(new Option(label));
   p.append(account,action);
   const from=input(p,"Seit","date",""),q=input(p,"Zieladresse","search","");
   let seq=0,before=0;
   const more=btn("Weitere Entscheidungen",()=>load(false));
   async function load(reset){
     const key=++seq;
     const rows=await api("decisions",{account:+account.value,action:action.value,q:q.value.trim(),since:from.value?+new Date(from.value+"T00:00")/1000:0,before:reset?0:before});
     if(!p.isConnected||key!==seq||AppLock.locked)return;
     if(reset)result.replaceChildren();
     for(const d of rows){const line=panel();line.append(node("strong",d.email));decision(line,{decision28:d});result.append(line)}
     before=rows.at(-1)?.rid||0;more.hidden=rows.length<100;
     if(!result.children.length)result.append(node("small","Keine passenden Entscheidungen."))
   }
   for(const x of [account,action,from,q])x.oninput=wrap(()=>load(true));
   p.append(result,more);modal("Lesebestätigungen · Entscheidungen",p);await load(true)
 }
 async function notices(){
   const p=panel(),result=panel(),filter=node("select"),info=node("small");
   for(const v of ["Alle Anfragen","Offen","Gesperrt"])filter.add(new Option(v,v));
   filter.ariaLabel="Status der Anfragen";
   const account=accounts29();let rows=[],before=0,seq=0;
   function show(){
     result.replaceChildren();
     for(const m of rows){
       const reason=m.info.blocked||(!m.account_id?"Kein zugeordnetes Postfach":"");
       if(filter.selectedIndex===1&&reason||filter.selectedIndex===2&&!reason)continue;
       const item=panel();item.append(node("strong",m.owner29||"Kein Postfach"),btn(m.sender+" · "+m.subject,()=>read(m.id)),node("small","Gewünschtes Ziel · "+m.info.fields.map(v=>v.split(" → ").slice(1).join(" → ")).join(" · ")),node("small",m.info.fields.map(v=>v.split(" → ")[0]).join(" · ")),node("small",reason?"Gesperrt · "+reason:m.body_state==="full"?"Offen · Prüfung beim Öffnen":"Offen · nur Kopfzeile vorhanden"));result.append(item);
     }
     info.textContent=result.children.length+" von "+rows.length+" geladenen Anfragen · Kein automatischer Versand."
   }
   const more=btn("Weitere 100 laden",()=>load(false));
   async function load(reset){
     const ticket=++seq;more.disabled=true;
     try{const items=await api("notices",{account:+account.value,filter:filter.selectedIndex,before:reset?0:before});if(ticket!==seq||AppLock.locked||!p.isConnected)return;
     rows=reset?items:rows.concat(items);before=items.at(-1)?.id||0;more.hidden=items.length<100;show()}finally{if(ticket===seq)more.disabled=false}
   }
   const scan=btn("Ältere lokale Kopfzeilen prüfen",async()=>{
     scan.disabled=true;let after=0;
     try{while(p.isConnected&&!AppLock.locked){
       const page=await api("scan",{after});after=page.after;
       info.textContent="Lokale Kopfzeilen werden geprüft …";
       if(!page.more)break;
       await new Promise(resolve=>setTimeout(resolve,12))
     }if(p.isConnected)await load(true)}finally{scan.disabled=false}
   });
   p.append(filter,account,btn("Entscheidungen …",decisions),info,result,more,scan,node("small","Die Liste nutzt lokal verfügbare Angaben. Erst beim Öffnen prüft Sioni alle Versandbedingungen."));account.onchange=filter.onchange=wrap(()=>load(true));
   modal("Lesebestätigungen · alle Postfächer",p);await load(true)
 }
 function title(m){
   const p=panel();p.append(node("small","Original · "+m.subject));
   const t=input(p,"Eigener Titel · leer lassen zum Entfernen","text",m.title28);t.maxLength=180;
   modal("Lokaler Titel",p,async()=>{await api("title",{id:m.id,title:t.value});mail()});t.focus()
 }
 async function alerts(m){
   const p=panel(),only=input(p,"Nur beobachtete Gespräche melden","checkbox",await api("watch"));
   only.onchange=wrap(()=>api("watch",{value:only.checked}));
   p.append(node("small","Ruhezeiten und Postfachregeln gelten weiterhin. Sicherheitswarnungen bleiben aktiv."));
   const save=async(id,until)=>{await api("alert",{id,until});return alerts(m)};
   if(m){
     p.append(node("strong",m.subject),btn("Antworten melden",()=>save(m.id,-1)));
     const date=new Date();date.setDate(date.getDate()+1);date.setHours(8,0,0,0);
     const custom=input(p,"Stumm bis","datetime-local",Planner.iso(date)+"T08:00");
     p.append(btn("Bis morgen um 8 Uhr",()=>save(m.id,+date/1000)),btn("Sieben Tage",()=>save(m.id,Math.floor(Date.now()/1000)+604800)),btn("Bis zum gewählten Zeitpunkt",()=>{
       if(!custom.value)throw Error("Zeitpunkt fehlt.");return save(m.id,+new Date(custom.value)/1000)
     }))
   }
   p.append(node("strong","Aktive Unterhaltungen"));
   for(const a of await api("alerts"))p.append(btn((a.until_time<0?"Beobachtet":"Stumm bis "+stamp(a.until_time))+" · "+a.subject+" · Aufheben",()=>save(a.id,0)));
   modal("Hinweise für Unterhaltungen",p)
 }
 async function plans(){
   const p=panel(),data=await api("plans");
   const late=input(p,"Bei Verspätung anhalten ab Minuten · 0 = aus","number",data.late);
   late.min=0;late.max=10080;
   p.append(btn("Zeitgrenze übernehmen",async()=>{if(!late.value||!late.checkValidity())throw Error("0 bis 10080 Minuten.");const expired=data.items.filter(m=>m.state==="ready"&&m.due*1000<=Date.now());
     if(+late.value&&expired.length&&!await Planning133.confirmText("Überfällige Mails anhalten",expired.map(m=>m.subject+" · "+stamp(m.due)).join(" / "),"Anhalten und Grenze aktivieren"))return;
     await api("late",{id:+late.value,hold29:true});notify("Zeitgrenze gespeichert.")}));
   const delta=input(p,"Auswahl um Minuten verschieben · auch negative Werte","number",60);
   const day=input(p,"Alternativ auf diesen Tag legen · Uhrzeit beibehalten","date","");
   function target(m){
     if(!day.value)return m.due+60*Number(delta.value);
     const old=new Date(m.due*1000),time=old.toTimeString().slice(0,8),d=new Date(day.value+"T"+time);
     if(d.toTimeString().slice(0,8)!==time)throw Error("Diese Uhrzeit entfällt bei der Zeitumstellung.");
     return +d/1000
   }
   const preview=panel(),items=[];
   const update=()=>{delta.disabled=!!day.value;preview.replaceChildren();for(const [m,c] of items)if(c.checked){
     try{preview.append(node("small",m.subject+" · "+stamp(m.due)+" → "+stamp(target(m))))}catch(e){preview.append(node("small",e.message))}
   }};
   day.oninput=update;
   for(const m of data.items){
     const c=input(p,m.subject+" · "+stamp(m.due),"checkbox",false);items.push([m,c]);c.onchange=update;
     if(m.error)p.append(node("small",m.error));
     p.append(btn("Versand bearbeiten …",()=>MailTools.outboxMenu({...m,send_state:m.state,send_due:m.due})))
   }
   delta.oninput=update;p.append(preview);
   modal("Geplanter Versand",p,async()=>{
     const selected=items.filter(([,c])=>c.checked).map(([m])=>({id:m.id,due:m.due,target:target(m)}));
     if(!selected.length||(!day.value&&(!Number.isInteger(+delta.value)||!+delta.value)))throw Error("Mails und Zeitverschiebung wählen.");
     await api("shift",{items:selected,delta:day.value?1:60*Number(delta.value)});mail()
   },"Auswahl verschieben")
 }
 async function news(item){
   const p=panel(),data=await api("news",{id:item.id}),v=data.value;
   p.append(node("strong",item.sender),node("small",data.list||"Keine eindeutige Listenkennung · Näherung nach Absender ohne List-ID"));
   if(v)p.append(node("p","Angefragt am "+stamp(v.stamp)+" · "+v.amount+" neue Mails nach Ablauf der Frist."),btn("Beobachtung entfernen",async()=>{await api("news",{id:item.id,days:-1});formDone()}));
   p.append(btn("Alle Beobachtungen …",async()=>{
     const list=panel();modal("Newsletter · nur lokal verfügbare Nachrichten",list);
     for(const w of await api("watchlist")){
       if(!list.isConnected||AppLock.locked)return;
       const label=w.key.split(":").slice(3).join(":"),owner=state.accounts.find(a=>a.id===+w.key.split(":")[1]);
       const group=node("details"),summary=node("summary",[owner?.email,label,"Frist bis "+stamp(w.stamp+w.days*86400)].join(" · "));group.append(summary);list.append(group);
       if(!w.mid){group.append(node("small","Ältere Beobachtung · bitte über die ursprüngliche Mail aktualisieren."));continue}
       try{
         const r=(await api("news",{id:w.mid})).value;
         if(!r)throw Error();
         summary.append(" · "+r.amount+" neue Mails");
         for(const m of r.matches)group.append(btn(m.subject,()=>read(m.id)))
       }catch{group.append(node("small","Ursprüngliche Mail nicht verfügbar."))}
     }
     if(!list.children.length)list.append(node("small","Keine Beobachtungen."))
   }));
   const date=input(p,"Abgemeldet am · optional","date",v?Planner.iso(new Date(v.stamp*1000)):"");date.max=Planner.iso(new Date());
   p.append(node("small","Gezählt werden lokal verfügbare Mails im Eingang ab Fristende. Der Bestand kann unvollständig sein."));
   const d=input(p,"Wartefrist in Tagen","number",v?.days??7);d.min=0;d.max=90;
   p.append(node("small","Nur lokal vormerken. Sioni ruft keine Links auf und verschickt keine Abmeldung."));
   modal("Newsletter beobachten",p,async()=>{if(!d.value||!d.checkValidity())throw Error("0 bis 90 Tage.");if(!date.checkValidity())throw Error("Datum prüfen.");await api("news",{id:item.id,days:+d.value,stamp:date.value?(v&&date.value===Planner.iso(new Date(v.stamp*1000))?v.stamp:+new Date(date.value+"T00:00")/1000):undefined});notify("Abmeldeanfrage vorgemerkt.")},"Beobachtung speichern")
 }
 async function reports(id,box){
   const found=await api("reports",{id});if(!box.isConnected)return;
   const linked=found.filter(v=>v.linked);
   box.append(node("small","Ergebnis offen · Zuordnung anhand der Nachrichtenkennung. Absender prüfen."));
   if(linked.length===1)box.append(btn("Zugehörige Nachricht · "+linked[0].sender,()=>read(linked[0].id)));
   else box.append(btn("Lokale Berichtssuche",()=>{
     const p=panel();p.append(node("small",found.length?"Mögliche Treffer im selben Postfach · Zuordnung unbestätigt":"Keine lokalen Treffer für Rückruf oder Recall."));
     for(const m of found)p.append(btn(m.sender+" · "+m.subject,()=>read(m.id)));modal("Rückrufberichte",p)
   }))
 }
 async function batch29(ids){
   const p=panel(),jobs=[],log=node("small");p.append(node("small","Angekreuzte Anlagen werden nur aus den Kopien entfernt. Geschützte Mails werden übersprungen."),log);
   let busy=true;
   modal("Bereinigte EML-Kopien",p,async()=>{
     if(busy)throw Error("Prüfung läuft noch.");
     const selected=jobs.map(j=>({...j,omit:j.checks.filter(x=>x[1].checked).map(x=>x[0])})).filter(j=>j.omit.length);
     if(!selected.length)throw Error("Mindestens eine Anlage wählen.");
     const folder=await pick("directory","Zielordner wählen");if(!folder)return false;
     let ok=0;
     for(const j of selected){
       if(AppLock.locked||!p.isConnected)return false;
       try{await call("eml28",{id:j.id,digest:j.digest,omit:j.omit,path:folder+"/Mail-"+j.id+".eml"});ok++}
       catch(e){p.append(node("small","Mail "+j.id+" · "+e.message))}
     }
     log.textContent=ok+" von "+selected.length+" Kopien gespeichert.";return false
   },"Kopien speichern …");
   for(const id of ids){
     if(!p.isConnected||AppLock.locked)return;
     try{
       const data=await call("eml28",{id}),group=panel();group.append(node("strong",data.subject+" · "+id));p.append(group);
       jobs.push({id,digest:data.digest,checks:data.files.map(f=>[f.index,input(group,f.name,"checkbox",false)])})
     }catch(e){p.append(node("small","Übersprungen · "+id+" · "+e.message))}
   }busy=false
 }
 async function eml(m){
   const p=panel(),data=await call("eml28",{id:m.id});
   p.append(node("small","Angekreuzte Anlagen fehlen in der neuen Kopie. Original und eingebettete Bilder bleiben erhalten. Nur lokal verfügbare, ungeschützte Mails."));
   const choices=data.files.map(f=>[f.index,input(p,f.name,"checkbox",false)]);
   modal("Anlagen aus EML-Kopie entfernen",p,async()=>{
     const omit=choices.filter(([,c])=>c.checked).map(([i])=>i);
     if(!omit.length)throw Error("Mindestens eine Anlage wählen.");
     const path=await pick("save","Bearbeitete Kopie speichern",["eml"],"Bearbeitete Kopie.eml");if(!path)return false;
     await call("eml28",{id:m.id,digest:data.digest,omit,path});notify("Kopie gespeichert.")
   },"Speichern unter …")
 }
 async function holidays(){
   const p=panel(),v=await api("holidays");
   const list=v.items.map(r=>[r.id,input(p,r.name,"checkbox",v.selected.includes(r.id))]);
   p.append(node("small","Importierte Feiertage ausgewählter Kalender bei Aufgaben und beim Zurückstellen überspringen."));if(!list.length)p.append(node("p","Bitte zuerst Feiertage im Kalender importieren."));
   modal("Feiertagskalender",p,()=>api("select",{ids:list.filter(([,c])=>c.checked).map(([id])=>id)}))
 }
 async function snooze(apply){
   const d=new Date();d.setDate(d.getDate()+1);
   const target=await api("day",{date:Planner.iso(d)}),day=new Date(target+"T12:00"),time=CalendarActions.hours(day).start;
   const date=new Date(target+"T"+time);if(!Number.isFinite(+date))throw Error("Arbeitsbeginn prüfen.");
   const p=panel();p.append(node("strong",date.toLocaleString()),btn("Feiertagskalender …",holidays));
   modal("Mein nächster Arbeitstag",p,()=>apply(+date/1000),"Zurückstellen")
 }
 function future(t){
   const p=panel(),dir=node("select"),preview=node("p");dir.ariaLabel="Auf Arbeitstag verschieben";
   for(const [text,key] of [["Unverändert",0],["Vorheriger Arbeitstag",-1],["Nächster Arbeitstag",1]])dir.add(new Option(text,key));
   dir.value=t.shift28||0;
   const update=async save=>{const shift=+dir.value,list=await api("future",{id:t.id,shift,save});if(shift===+dir.value)preview.textContent=list.map(d=>new Date(d+"T12:00").toLocaleDateString()).join(" · ")};
   dir.onchange=wrap(()=>update(false));p.append(node("strong",t.title),dir,preview,btn("Feiertagskalender …",holidays));
   modal("Nächste drei Fälligkeiten",p,async()=>{await update(true);await Forms.section("tasks")});return update(false)
 }
 async function board(){
   const p=node("div","","board28"),names=["Offen","In Arbeit","Wartet","Erledigt"],tools=panel();
   tools.style.gridColumn="1/-1";p.append(tools);
   const q=input(tools,"Aufgaben durchsuchen","search",""),filter=node("select");
   filter.ariaLabel="Fälligkeit";for(const v of ["Alle","Überfällig","Heute","Ohne Termin"])filter.add(new Option(v));tools.append(filter);
   let busy=false,timer;
   const cols=names.map((name,i)=>{
     const col=panel(),head=node("strong",name),cards=panel(),more=btn("Mehr laden",()=>load(i,true));
     col.append(head,cards,more);p.append(col);
     col.ondragover=e=>e.preventDefault();
     col.ondrop=e=>{e.preventDefault();const id=Number(e.dataTransfer.getData("application/x-sioni-board"));const item=p.querySelector('[data-task29="'+id+'"]');if(item)wrap(()=>move(item.task,+item.dataset.lane,i))()};
     return {col,head,cards,more,seq:0}
   });
   async function load(i,append=false,pages=1){
     const c=cols[i],seq=++c.seq,frag=document.createDocumentFragment();
     let offset=append?c.cards.children.length:0,data;
     c.more.disabled=true;
     try{
       do{
         data=await api("board29",{lane:i,q:q.value.trim(),filter:filter.selectedIndex,today:Planner.iso(new Date()),offset});
         if(seq!==c.seq||!p.isConnected||AppLock.locked)return;
         for(const t of data.items){
           const card=panel(),select=node("select");card.draggable=true;card.ondragstart=e=>e.dataTransfer.setData("application/x-sioni-board",String(t.id));
           names.forEach((v,j)=>select.add(new Option(v,j)));select.value=i;select.ariaLabel="Status · "+t.title;
           select.dataset.task29=t.id;select.dataset.lane=i;select.task=t;
           select.onchange=wrap(async()=>{const dest=+select.value;select.value=i;await move(t,i,dest)});
           card.append(node("span",t.title),node("small",t.due||""),select);frag.append(card)
         }
         offset+=data.items.length
       }while(--pages>0&&offset<data.count&&data.items.length);
       if(append)c.cards.append(frag);else c.cards.replaceChildren(frag);
       c.head.textContent=names[i]+" · "+data.count+" / "+data.total;c.more.hidden=offset>=data.count;
     }finally{if(seq===c.seq)c.more.disabled=false}
   }
   async function move(t,from,to){
     if(busy||to===from)return;
     busy=true;
     try{
       await api("move29",{id:t.id,from,lane:to});
       await Promise.all([from,to].map(i=>load(i,false,Math.max(1,Math.ceil(cols[i].cards.children.length/50)))));
       const focus=p.querySelector('[data-task29="'+t.id+'"]')||cols[to].cards.querySelector("select")||q;
       focus.focus({preventScroll:true})
     }finally{busy=false}
   }
   const refresh=()=>Promise.all(cols.map((_,i)=>load(i)));
   q.oninput=()=>{clearTimeout(timer);timer=setTimeout(wrap(refresh),160)};filter.onchange=wrap(refresh);
   modal("Aufgabenboard · lokal",p);
   const watcher=new MutationObserver(()=>{
     if(p.isConnected&&document.getElementById("dialog").open)return;
     watcher.disconnect();clearTimeout(timer);
     if(!AppLock.locked&&state.page==="tasks")wrap(()=>Forms.section("tasks"))()
   });
   watcher.observe(document.getElementById("dialog"),{attributes:true,childList:true,subtree:true,attributeFilter:["open"]});
   await refresh()
 }
 function trace(text,version=""){
   try{
     const k="runs29:"+state.root,a=JSON.parse(localStorage.getItem(k)||"[]"),time=Date.now();
     if(!a.length||text==="GitHub-Prüfung gestartet"||time-a[0].time>3600000)a.unshift({time,version:state.version,steps:[]});
     const run=a[0];if(version)run.target=version;
     if(run.steps.at(-1)?.text!==text)run.steps.push({text,time});
     run.steps=run.steps.slice(-100);localStorage.setItem(k,JSON.stringify(a.slice(0,10)))
   }catch{}
 }
 function pending29(version){
   try{const k="install29:"+state.root;if(version)localStorage.setItem(k,version);else localStorage.removeItem(k)}catch{}
 }
 function verify29(){
   try{
     const goal=localStorage.getItem("install29:"+state.root);if(!goal||!state.version)return;
     const norm=v=>String(v).replace(/^v/,"").replace(/^(\d+\.\d+)\.0$/,"$1");
     const label=norm(state.version)===norm(goal)?"Installation bestätigt · "+goal:"Update prüfen · Ziel "+goal+" · gestartet "+state.version+" · Einstellungen → Updates → Jetzt prüfen";
     trace(label,goal);pending29("");notify(label)
   }catch{}
 }
 function history(){
   const p=panel();
   try{
     for(const run of JSON.parse(localStorage.getItem("runs29:"+state.root)||"[]")){
       const d=node("details");d.append(node("summary",[new Date(run.time).toLocaleString(),run.version,run.target,run.steps.at(-1)?.text].filter(Boolean).join(" · ")));
       for(const x of run.steps)d.append(node("small",new Date(x.time).toLocaleTimeString()+" · "+x.text));p.append(d)
     }
     for(const x of JSON.parse(localStorage.getItem("updates28:"+state.root)||"[]").slice(0,10))p.append(node("small","Früher · "+new Date(x.time).toLocaleString()+" · "+x.text))
   }catch{}
   if(!p.children.length)p.append(node("small","Noch keine Einträge."));modal("Letzte zehn Updateprüfungen",p)
 }
 return {api,decision,notices,title,alerts,plans,news,reports,eml,batch29,holidays,snooze,future,board,trace,history,pending29,verify29}
})();
