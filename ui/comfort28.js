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
 async function notices(){
   const p=panel(),result=panel(),filter=node("select"),info=node("small");
   for(const v of ["Alle Anfragen","Offen","Gesperrt"])filter.add(new Option(v,v));
   filter.ariaLabel="Status der Anfragen";
   let rows=[],before=0,loading=false;
   function show(){
     result.replaceChildren();
     for(const m of rows){
       const reason=m.info.blocked||(!m.account_id?"Kein zugeordnetes Postfach":"");
       if(filter.selectedIndex===1&&reason||filter.selectedIndex===2&&!reason)continue;
       const item=panel();item.append(btn(m.sender+" · "+m.subject,()=>read(m.id)),node("small",m.info.fields.join(" · ")),node("small",reason?"Gesperrt · "+reason:m.body_state==="full"?"Offen · Prüfung beim Öffnen":"Offen · nur Kopfzeile vorhanden"));result.append(item);
     }
     info.textContent=result.children.length+" von "+rows.length+" geladenen Anfragen · Kein automatischer Versand."
   }
   const more=btn("Weitere 100 laden",()=>load(false));
   async function load(reset){
     if(loading)return;loading=true;
     try{const items=await api("notices",{before:reset?0:before});if(AppLock.locked||!p.isConnected)return;
     rows=reset?items:rows.concat(items);before=items.at(-1)?.id||0;more.hidden=items.length<100;show()}finally{loading=false}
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
   p.append(filter,info,result,more,scan,node("small","Die Liste nutzt lokal verfügbare Angaben. Erst beim Öffnen prüft Sioni alle Versandbedingungen."));filter.onchange=show;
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
   p.append(btn("Zeitgrenze übernehmen",async()=>{if(!late.value||!late.checkValidity())throw Error("0 bis 10080 Minuten.");await api("late",{id:+late.value});notify("Zeitgrenze gespeichert.")}));
   const delta=input(p,"Auswahl um Minuten verschieben · auch negative Werte","number",60);
   const preview=panel(),items=[];
   const update=()=>{preview.replaceChildren();for(const [m,c] of items)if(c.checked)preview.append(node("small",m.subject+" · "+stamp(m.due)+" → "+stamp(m.due+60*Number(delta.value))))};
   for(const m of data.items){
     const c=input(p,m.subject+" · "+stamp(m.due),"checkbox",false);items.push([m,c]);c.onchange=update;
     if(m.error)p.append(node("small",m.error));
     p.append(btn("Versand bearbeiten …",()=>MailTools.outboxMenu({...m,send_state:m.state,send_due:m.due})))
   }
   delta.oninput=update;p.append(preview);
   modal("Geplanter Versand",p,async()=>{
     const selected=items.filter(([,c])=>c.checked).map(([m])=>({id:m.id,due:m.due}));
     if(!selected.length||!Number.isInteger(+delta.value)||!+delta.value)throw Error("Mails und Zeitverschiebung wählen.");
     await api("shift",{items:selected,delta:60*Number(delta.value)});mail()
   },"Auswahl verschieben")
 }
 async function news(item){
   const p=panel(),data=await api("news",{id:item.id}),v=data.value;
   p.append(node("strong",item.sender),node("small",data.list||"Keine eindeutige Listenkennung · Näherung nach Absender ohne List-ID"));
   if(v)p.append(node("p","Angefragt am "+stamp(v.stamp)+" · "+v.amount+" neue Mails nach Ablauf der Frist."),btn("Beobachtung entfernen",async()=>{await api("news",{id:item.id,days:-1});formDone()}));
   const d=input(p,"Wartefrist in Tagen","number",v?.days??7);d.min=0;d.max=90;
   p.append(node("small","Nur lokal vormerken. Sioni ruft keine Links auf und verschickt keine Abmeldung."));
   modal("Newsletter beobachten",p,async()=>{if(!d.value||!d.checkValidity())throw Error("0 bis 90 Tage.");await api("news",{id:item.id,days:+d.value});notify("Abmeldeanfrage vorgemerkt.")},"Heute als angefragt merken")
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
   const p=node("div","","board28"),names=["Offen","In Arbeit","Wartet","Erledigt"];
   const data=(await call("organizer",{table:"tasks"})).filter(t=>!t.dav_source);
   const lane=t=>t.done?3:t.lane28||0;
   let busy=false;
   async function move(t,n){
    if(!t||busy||lane(t)===n)return;busy=true;
    try{
     if(n!==3)await api("lane",{id:t.id,lane:n});
     if(!!t.done!==(n===3))await call("saveItem",{table:"tasks",data:{id:t.id,done:n===3}});
     await Forms.section("tasks");await board()
    }finally{busy=false}
   }
   names.forEach((name,i)=>{
    const col=panel(),rows=data.filter(t=>lane(t)===i);
    col.append(node("strong",name+" · "+rows.length));p.append(col);
    col.ondragover=e=>e.preventDefault();col.ondrop=e=>{e.preventDefault();const id=Number(e.dataTransfer.getData("application/x-sioni-board"));if(id)wrap(()=>move(data.find(t=>t.id===id),i))()};
    let offset=0;
    function page(){
     const more=btn("Mehr laden",()=>{more.remove();page()});
     for(const t of rows.slice(offset,offset+50)){
      const card=panel(),select=node("select");card.draggable=true;card.ondragstart=e=>e.dataTransfer.setData("application/x-sioni-board",String(t.id));
      names.forEach((n,j)=>select.add(new Option(n,j)));select.value=i;select.ariaLabel="Status · "+t.title;select.onchange=wrap(()=>move(t,+select.value));
      card.append(node("span",t.title),node("small",t.due||""),select);col.append(card)
     }
     offset+=50;if(offset<rows.length)col.append(more)
    }page()
   });
   modal("Aufgabenboard · lokal",p)
 }
 function trace(text){
   if(AppLock.locked||!state.root)return;
   try{const k="updates28:"+state.root,items=JSON.parse(localStorage.getItem(k)||"[]");
   if(items[0]?.text===text&&Date.now()-items[0].time<5000)return;
   localStorage.setItem(k,JSON.stringify([{text,time:Date.now()},...items].slice(0,10)))}catch{}
 }
 function history(){
   const p=panel();let items=[];
   try{const a=JSON.parse(localStorage.getItem("updates28:"+state.root)||"[]");if(Array.isArray(a))items=a.filter(x=>x&&typeof x.text==="string").slice(0,10)}catch{}
   for(const x of items)p.append(node("small",new Date(x.time).toLocaleString()+" · "+x.text));
   if(!items.length)p.append(node("small","Noch keine Einträge."));modal("Letzte zehn Update-Schritte",p)
 }
 return {api,decision,notices,title,alerts,plans,news,reports,eml,holidays,snooze,future,board,trace,history}
})();
