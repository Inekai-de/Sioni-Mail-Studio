"use strict";
const Work19=(()=>{
 const api=(op,args={})=>call("studio16",{...args,op});
 function el(tag,text="",cls=""){const v=document.createElement(tag);v.textContent=text;v.className=cls;return v}
 const box=()=>el("div","","work19"),btn=(t,f)=>button(t,"",f),key=k=>"work19:"+state.root+":"+k;
 function input(p,title,type="text",val=""){
  const l=el("label",title,type==="checkbox"?"check":""),i=el(type==="select"||type==="textarea"?type:"input");
  if(i.tagName==="INPUT")i.type=type;
  if(type==="checkbox"){i.checked=!!val;l.prepend(i)}else{i.value=val;l.append(i)}
  p.append(l);return i
 }
 const check=(p,t,v)=>input(p,t,"checkbox",v);
 function accounts(p){const a=input(p,"Postfach","select");for(const v of state.accounts)a.add(new Option(v.email,v.id));if(state.account>0)a.value=state.account;return a}
 const time=m=>String(Math.floor(m/60)).padStart(2,"0")+":"+String(m%60).padStart(2,"0");
 const minute=i=>i.valueAsNumber/60000;
 const saved=(k,f)=>JSON.parse(localStorage.getItem(key(k))||"null")??f;
 const save=(k,v)=>localStorage.setItem(key(k),JSON.stringify(v));
 const address=v=>v.value.trim().toLowerCase();
 async function config(){
  const prefs=await api("prefs19"),p=box(),a=accounts(p),fields=box();p.append(fields);
  if(!a.value)throw Error("Zuerst ein Konto wählen.");
  let read;
  function show(){
   const v=JSON.parse(prefs.find(x=>x.owner===+a.value)?.data||"{}");fields.replaceChildren();
   const schedule=check(fields,"Desktop-Hinweise nur im folgenden Zeitfenster",v.schedule),week=el("div","","tags19");fields.append(week);
   const days=["Mo","Di","Mi","Do","Fr","Sa","So"].map((n,i)=>check(week,n,(v.days||[0,1,2,3,4]).includes(i)));
   const begin=input(fields,"Von","time",time(v.start??480)),end=input(fields,"Bis · über Mitternacht möglich","time",time(v.end??1080));
   const only=check(fields,"Nur folgende Absender oder Ordner melden",v.only),senders=input(fields,"Adressen · mit Semikolon trennen","text",(v.senders||[]).join("; "));
   const folders=input(fields,"Ordner · Strg für mehrere","select");folders.multiple=true;
   for(const f of state.folders.filter(f=>f.account_id===+a.value&&!["junk","trash","drafts","sent","outbox"].includes(f.kind)))folders.add(new Option(f.path||f.name,f.id,false,v.folders?.includes(f.id)));
   const mute=check(fields,"Hinweise für ausgeblendete Zweige unterdrücken",v.mute),direct=check(fields,"Antworten direkt an die Kontoadresse trotzdem zeigen",v.direct);
   const aliases=input(fields,"Eigene Aliasadressen im An-Feld · mit Semikolon trennen","text",(v.aliases||[]).join("; "));
   const budget=input(fields,"Offline-Budget in MiB · 0 ohne Begrenzung, inklusive vorhandener Originale","number",v.budget||0);
   const reply=check(fields,"Antwort für direkte Einzelmails vorbereiten · kein automatischer Versand",v.reply);
   const sender=input(fields,"Hauptadresse eines bekannten Kontakts","email",v.sender||""),body=input(fields,"Antwortvorlage","textarea",v.body||"");body.maxLength=12000;
   const pairs=[];
   function addPair(v={}){pairs.push([input(fields,"Weitere Kontaktadresse","email",v.sender||""),input(fields,"Antwortvorlage · zum Entfernen beide Felder leeren","textarea",v.body||"")])}
   (v.extraReplies||[]).forEach(addPair);fields.append(btn("Weitere Vorlage",()=>addPair()));
   read=()=>({aliases:address(aliases).split(/[;,\s]+/).filter(Boolean),extraReplies:pairs.map(([i,j])=>({sender:address(i),body:j.value.trim()})).filter(x=>x.sender||x.body),schedule:schedule.checked,days:days.flatMap((x,i)=>x.checked?[i]:[]),start:minute(begin),end:minute(end),only:only.checked,senders:address(senders).split(/[;,\s]+/).filter(Boolean),folders:[...folders.selectedOptions].map(x=>+x.value),mute:mute.checked,direct:direct.checked,budget:+budget.value,reply:reply.checked,sender:address(sender),body:body.value});
   const sample=input(fields,"Testabsender","email"),info=el("small");
   fields.append(btn("Hinweis jetzt testen",async()=>{const d=new Date();info.textContent=(await api("preview19",{data:read(),email:address(sample),folder:+folders.value,day:(d.getDay()+6)%7,minute:d.getHours()*60+d.getMinutes()}))?"Kontofilter lässt den Hinweis zu. Globale Ruhezeit gilt zusätzlich.":"Zeitfenster oder Absender- und Ordnerauswahl blockieren den Hinweis."}),info)
  }
  show();a.onchange=show;modal("Postfach · Hinweise, Offline und Antwort",p,async()=>{
   const data=read();
   if(data.schedule&&(!data.days.length||!Number.isFinite(data.start+data.end)||data.start===data.end))throw Error("Tage und Zeit prüfen.");
   if(!Number.isInteger(data.budget)||data.budget<0||data.budget>10000000)throw Error("Budget prüfen.");
   if(data.reply&&(!data.sender.includes("@")||!data.body.trim()))throw Error("Adresse und Vorlage eingeben.");
   if(data.aliases.some(x=>!/^\S+@[^@\s]+$/.test(x)))throw Error("Aliasadressen prüfen.");
   if(data.reply&&(data.extraReplies.some(x=>!x.sender.includes("@")||!x.body)||new Set([data.sender,...data.extraReplies.map(x=>x.sender)]).size!==data.extraReplies.length+1))throw Error("Pro Adresse genau eine vollständige Vorlage wählen.");
   await api("save19",{id:+a.value,data});await loadList(false)
  })
 }
 async function aside(id=0){
  const list=await api("aside19",{id}),p=box();
  p.append(el("small","Nur aus dem normalen Eingang ausgeblendet. Originale, Zähler und Serverordner bleiben erhalten."));
  const selected=new Set();
  if(list.length)p.append(btn("Auswahl zurückholen",async()=>{if(selected.size){await api("aside21",{ids:[...selected]});await aside()}}));
  for(const m of list){const c=check(p,"Auswählen");c.onchange=()=>c.checked?selected.add(m.id):selected.delete(m.id);p.append(btn(m.sender+" · "+m.subject,()=>open(m.id)),btn("Zurück in die Liste",async()=>{await api("aside19",{id:m.id,remove:true});await aside()}))}
  if(!list.length)p.append(el("p","Keine beiseitegelegten Nachrichten."));
  modal("Für später",p);if(saved("pin",false))folders();await loadList(false)
 }
 const open=id=>call("window",{mode:"reader",seed:{id}});
 async function drafts(){
  const p=box(),jobs=await api("drafts19");p.append(el("small",jobs.length?"Empfänger und Inhalt im Schreibfenster vor dem Senden prüfen.":"Keine vorbereiteten Antworten."));
  for(const m of jobs){
   const row=box();p.append(row);
   const done=async()=>{await api("done19",{id:m.id});row.remove()};
   row.append(el("strong",m.sender+" · "+m.subject),el("pre",m.body),btn("Antwort bearbeiten",async()=>{await call("window",{mode:"compose",seed:{type:"reply",text:m.body,id:m.id,account:m.account_id}});await done()}),btn("Verwerfen",done))
  }modal("Vorbereitete Antworten",p)
 }
 async function first(){
  const p=box(),a=accounts(p),known=check(p,"Bereits bestätigte Absender"),out=box(),more=btn("Weitere Absender",()=>load(false));p.append(out,more);
  const chosen=new Set(),waiting=new Set();let undo=null;
  let waiting22=new Map(await api("load21",{key:"wait22"})||[]);
  const date=input(p,"Zurückstellen bis","date"),later=box();
  async function defer(days){
    const t=new Date();t.setHours(0,0,0,0);t.setDate(t.getDate()+days);
    const until=days?+t:Date.parse(date.value+"T00:00:00");
    if(!(until>Date.now())||!chosen.size)throw Error("Absender und zukünftiges Datum auswählen.");
    for(const email of chosen)waiting22.set(a.value+"|"+email,until);
    await storeWaiting()
  }
  async function storeWaiting(){await api("save21",{key:"wait22",data:[...waiting22]});await load()}
  const deferred=box(),showDeferred=el("details");
  deferred.append(btn("Morgen",()=>defer(1)),btn("Nächste Woche",()=>defer(7)),btn("Bis zum Datum",()=>defer(0)));
  showDeferred.append(el("summary","Zurückgestellte Absender"),later);out.before(date.parentElement,deferred,showDeferred);
  const back=btn("Letzte Bestätigung rückgängig",async()=>{if(undo){await api("contacts21",{...undo,undo:true});undo=null;back.hidden=true;await load()}});
  back.hidden=true;
  const apply=btn("Auswahl bestätigen",async()=>{if(!chosen.size||known.checked)return;const id=+a.value,emails=await api("contacts21",{id,emails:[...chosen]});undo={id,emails};back.hidden=!emails.length;await load()});
  out.before(apply,back);
  let page=0,gen=0;
  async function load(reset=true){
   const g=++gen,id=+a.value,k=known.checked;if(reset){
    waiting.clear();later.replaceChildren();
    for(const [key,until] of waiting22){
      if(until<=Date.now()){waiting22.delete(key);continue}
      if(!key.startsWith(id+"|"))continue;
      waiting.add(key);later.append(btn(key.split("|").slice(1).join("|")+" · bis "+new Date(until).toLocaleDateString()+" · zurückholen",()=>{waiting22.delete(key);return storeWaiting()}))
    }
    chosen.clear();apply.hidden=deferred.hidden=k;showDeferred.hidden=k||!waiting.size;page=0;out.replaceChildren()}more.disabled=true;
   const rows=await api(k?"knownList19":"first18",{id,offset:page});if(g!==gen)return;
   for(const m of rows){
    const row=box(),email=m.sender_key||m.email,details=box();if(!k&&waiting.has(id+"|"+email))continue;out.append(row);
    if(!k){const c=check(row,"Auswählen");c.onchange=()=>{if(c.checked&&chosen.size>=100){c.checked=false;return notify("Maximal 100 Absender.")}c.checked?chosen.add(email):chosen.delete(email)}}
    row.append(btn(email+(k?"":" ("+m.amount+")"),async()=>{details.replaceChildren();for(const v of await api("from19",{id,email}))details.append(btn(v.subject||"Ohne Betreff",()=>open(v.id)))}),btn(k?"Zuordnung aufheben":"Kenne ich",async()=>{await api(k?"forget19":"known18",{id,email});chosen.delete(email);row.remove();page--}),details)
   }page+=rows.length;more.hidden=rows.length<100;more.disabled=false
  }
  a.onchange=known.onchange=wrap(()=>load());modal("Ungeprüfte Absender",p);await load()
 }
 async function cleanup(){
  const p=box(),f=input(p,"Ordner","select"),days=input(p,"Mails älter als … Tage · 0 für alle","number",30),info=el("p");
  for(const v of await api("textFolders19"))f.add(new Option((state.accounts.find(a=>a.id===v.account_id)?.email||"")+" · "+v.name,v.id));
  if(!f.value)throw Error("Keine vorgeladenen Texte.");
  let selection;const remove=btn("Nur diese Textkopien entfernen",async()=>{if(!selection)return;await api("textStats19",{...selection,remove:true});formDone();notify("Textkopien entfernt.")});
  f.onchange=days.oninput=()=>{selection=null;remove.disabled=true;info.textContent=""};remove.disabled=true;
  p.append(btn("Auswahl prüfen",async()=>{const id=+f.value,n=+days.value,before=await api("textStats19",{id,days:n});if(+f.value!==id||+days.value!==n)return;selection={id,days:n,before};info.textContent=before.amount+" Texte · "+before.bytes+" Byte Inhalt. Originale bleiben erhalten.";remove.disabled=!before.amount}),info,remove);
  modal("Offline-Texte entfernen",p)
 }
 function params24(s,offset,limit){
   return {...s.filters,...Mail14.scopes(s.filters||{}),kind:s.folder_only?s.kind||"all":"all",folder:s.folder_only?s.folder_id||0:0,query:s.query||"",account:s.account_id||0,local_only:!!s.local_only,search_active:true,limit,offset,sort:"date",direction:"desc"}
 }
 function home24(head){
   if(!FolderNav.mailboxInbox()||state.searchActive||state.tab==="spam")return;
   const ids=saved("home24",[]);
   if(!ids.length)return;
   const area=box();area.style.cssText="max-height:24vh;overflow:auto;grid-column:1/-1";
   const unique=saved("unique28",false),groups=[];
   const loaded29=new Map();
   for(const id of ids){
     const search=state.prefs.saved_searches?.find(x=>x.id===id);if(!search)continue;
     const group=el("details"),body=box(),summary=el("summary",search.name);
     group.append(summary,body);area.append(group);
     groups.push({search,body,summary});
     group.ontoggle=async()=>{
       if(state.locked)return;
       if(!group.open){
         loaded29.delete(id);body.replaceChildren();summary.textContent=search.name;
         for(const g of groups)if(g.body.parentElement.open){g.body.parentElement.ontoggle();break}
         return
       }
       try{
         const limits=saved("limits25",{}),limit=[5,10,25].includes(limits[id])?limits[id]:10;
         const r=await call("list",params24(search,0,limit));
         if(!group.isConnected||!group.open||state.locked)return;loaded29.set(id,r);
         body.replaceChildren();
         for(const m of (r.rows||r.items||r).slice(0,limit)){const b=btn(m.sender+" · "+m.subject,()=>open(m.id));b.dataset.mid=m.id;body.append(b)}
         if(unique){
           const ranked=[];
           for(const g of groups){
             const cap=saved("limits25",{})[g.search.id]||10;
             const data=loaded29.get(g.search.id)||[];
             ranked.push(new Set((data.rows||data.items||data).slice(0,cap).map(x=>String(x.id))))
           }
           groups.forEach((g,i)=>{
             let visible=0;for(const mid of ranked[i])if(!ranked.slice(0,i).some(x=>x.has(mid)))visible++;
             g.summary.textContent=g.search.name+(loaded29.has(g.search.id)?" · "+visible:"");
             for(const b of g.body.querySelectorAll("[data-mid]")){
               b.hidden=ranked.slice(0,i).some(x=>x.has(b.dataset.mid));
               const other=groups.filter((x,j)=>j>i&&ranked[j].has(b.dataset.mid));
               b.title="";if(!other.length&&b.dataset.also){b.lastChild.remove();delete b.dataset.also}
               if(other.length){b.title="Auch in "+other.map(x=>x.search.name).join(", ");if(!b.dataset.also){b.append(" ↔");b.dataset.also="1"}}
             }
           })
         }
         if(!body.children.length)body.textContent="Keine Treffer.";
         const amount=el("select");amount.ariaLabel="Trefferzahl · "+search.name;
         for(const v of [5,10,25])amount.add(new Option(v+" Treffer",v));amount.value=limit;
         amount.onchange=()=>{save("limits25",{...saved("limits25",{}),[id]:+amount.value});group.ontoggle()};
         body.append(amount,btn("Alle Treffer öffnen",()=>{
           MailComfort.rememberSearchOrigin();
           Object.assign(state,{filters:{...search.filters},searchActive:true,searchFolderScope:!!search.folder_only,kind:search.folder_only?search.kind||"all":"all",folder:search.folder_only?search.folder_id||0:0,account:search.account_id||0,localScope:!!search.local_only,category:search.category||"",title:search.name,query:search.query||"",tab:search.tab||"",selected:0});
           state.checked.clear();$("#search").value=state.query;mail()
         }))
       }catch(e){showError(e)}
     }
   }
   if(area.children.length){
     const key="side26"+MailList.scope(),shell=head.parentElement;
     const change=btn("",()=>{save(key,!saved(key,false));place()});
     area.prepend(change);head.append(area);
     function place(){
       const right=saved(key,false),wide=right&&shell.clientWidth>=980;
       change.textContent=right?"Über der Liste anzeigen":"Rechts daneben anzeigen";
       shell.classList.toggle("right26",wide);area.classList.add("area26");
       const target=wide?shell:head;if(area.parentElement!==target)target.append(area)
     }
     place();const observer=new ResizeObserver(()=>shell.isConnected?place():observer.disconnect());observer.observe(shell)
   }
 }
 function usage24(id){return saved("sets",[]).filter(s=>s.items.some(v=>v.id===id)).map(s=>s.title).concat(saved("home24",[]).includes(id)?["Posteingang"]:[])}
 function replace24(id,other){
   const sets=saved("sets",[]);
   for(const s of sets)s.items=s.items.map(v=>v.id===id?{id:other.id,name:other.name}:v).filter((v,i,a)=>!v.id||a.findIndex(x=>x.id===v.id)===i);
   save("sets",sets);save("home24",[...new Set(saved("home24",[]).map(v=>v===id?other.id:v))])
 }
 async function merged24(out,searches){
   const rows=box(),seen=new Map(),more=btn("Weitere Treffer",load);
   const sources=searches.map(s=>({s,offset:0,done:false}));out.replaceChildren(rows,more);
   async function load(){
     more.disabled=true;
     try{
       for(const source of sources.filter(v=>!v.done)){
         const r=await call("list",params24(source.s,source.offset,25));
         if(!more.isConnected||state.locked)return;
         const items=(r.rows||r.items||r).slice(0,25);source.offset+=items.length;source.done=items.length<25;
         for(const m of items){
           if(!seen.has(m.id))seen.set(m.id,{m,names:new Set()});
           seen.get(m.id).names.add(source.s.name)
         }
       }
       rows.replaceChildren();
       for(const {m,names} of [...seen.values()].sort((a,b)=>Date.parse(b.m.date)-Date.parse(a.m.date)||b.m.id-a.m.id))
         rows.append(btn([...names].join(" / ")+" · "+m.sender+" · "+m.subject,()=>open(m.id)));
       if(!seen.size)rows.textContent="Keine Treffer.";more.hidden=sources.every(v=>v.done)
     }finally{more.disabled=false}
   }
   await load()
 }
 function groups(){
  const p=box(),savedSearch=state.prefs.saved_searches||[],sets=saved("sets",[]),pick=input(p,"Gespeicherte Kombination","select"),checks=[],out=box();
  pick.add(new Option("Eigene Auswahl",""));sets.forEach((s,i)=>pick.add(new Option(s.title,i)));
  const list=box();p.append(list);
  let order=[];for(const s of savedSearch){
   const c=check(list,s.name);checks.push([s,c]);c.onchange=()=>{order=order.filter(v=>v!==s);if(c.checked)order.push(s)}
  }
  const missing=el("small");p.append(missing);
  let unresolved=0;
  pick.onchange=()=>{
    missing.replaceChildren();unresolved=0;
    order=(sets[pick.value]?.items||[]).map((v,i)=>{
      const hit=savedSearch.find(s=>v.id?s.id===v.id:s.name===(v.name||v));if(hit)return hit;
      unresolved++;
      const line=box(),selector=input(line,"Fehlende Suche · "+(v.name||v),"select");
      savedSearch.forEach((s,j)=>selector.add(new Option(s.name,j)));
      line.append(btn("Ersetzen",async()=>{
        const replacement=savedSearch[+selector.value],idx=+pick.value,item=sets[idx];
        if(!replacement||item.items.some(x=>x.id===replacement.id))throw Error("Andere Suche auswählen.");
        if(!await Planning133.confirmText("Suche ersetzen",item.title+" · "+(v.name||v)+" → "+replacement.name,"Ersetzen"))return;
        item.items[i]={id:replacement.id,name:replacement.name};save("sets",sets);pick.value=idx;pick.onchange()
      }));missing.append(line);return null
    }).filter(Boolean);
    title.value=sets[pick.value]?.title||"";for(const [s,c] of checks)c.checked=order.includes(s)
  };
  const title=input(p,"Name der Kombination"),valid=()=>{if(unresolved)throw Error("Fehlende Suchen zuerst ersetzen.");if(!order.length||order.length>4)throw Error("Eine bis vier Suchen wählen.")};
  p.append(btn("Kombination speichern",()=>{valid();const t=title.value.trim();if(!t)throw Error("Name fehlt.");save("sets",[...sets.filter(v=>v.title!==t),{title:t,items:order.map(s=>({id:s.id,name:s.name}))}]);groups()}),btn("Kombination löschen",()=>{if(pick.value!==""){sets.splice(+pick.value,1);save("sets",sets);groups()}}));
  const unique=check(p,"Nur im ersten passenden Bereich zeigen",saved("unique28",false));
  unique.onchange=()=>save("unique28",unique.checked);
  p.append(btn("Im Posteingang anzeigen",()=>{valid();save("home24",order.map(s=>s.id));notify("Beim nächsten Öffnen des Posteingangs sichtbar.")}),
    btn("Bereiche im Posteingang entfernen",()=>{save("home24",[]);notify("Bereiche entfernt.")}),
    btn("Zusammenführen",async()=>{valid();await merged24(out,[...order])}));
  p.append(btn("Gruppen laden",async()=>{
   valid();out.replaceChildren();const byId=new Map(),groups29=[];
   function update29(id){
      const links=byId.get(id)||[];
      links.sort((a,b)=>a.group.rank-b.group.rank);
      for(const [idx,{b,group}] of links.entries()){
         const hide=unique.checked&&idx>0;
         if(b.hidden!==hide){group.count+=hide?-1:1;b.hidden=hide}
         group.head.textContent=group.name+" · "+group.count;
         const names=links.filter(x=>x.b!==b).map(x=>x.group.name);
         b.title=names.length?"Auch in "+names.join(", "):"";
         b.textContent=b.dataset.base29+(names.length?" ↔":"");
         b.setAttribute("aria-label",b.textContent+" "+b.title);
         b.onkeydown=e=>{
           if(e.key==="ArrowRight"&&names.length){
             e.preventDefault();const next=links[(idx+1)%links.length].group;
             next.head.parentElement.open=true;next.head.focus()
           }
         }
      }
   }
   unique.onchange=()=>{save("unique28",unique.checked);byId.forEach((v,id)=>update29(id))};

   for(const s of [...order]){
    const g=el("details");g.open=true;g.append(el("summary",s.name));out.append(g);
    const params={...s.filters,...Mail14.scopes(s.filters||{}),kind:s.folder_only?s.kind||"all":"all",folder:s.folder_only?s.folder_id||0:0,query:s.query||"",account:s.account_id||0,local_only:!!s.local_only,search_active:true,limit:25};
    const info={rank:groups29.length,name:s.name,head:g.querySelector("summary"),count:0};groups29.push(info);info.head.textContent=s.name+" · 0";
    let pages=[],revision=0;
    const signature=rows=>JSON.stringify(rows.map(x=>[x.id,x.subject,x.unread,x.starred,x.folder_id]));
    const refresh=btn("Neue Treffer anzeigen",async()=>{
      const scroll=$("#dialog-body"),top=scroll.getBoundingClientRect().top;
      const anchor=[...g.querySelectorAll(".item21")].find(x=>x.getBoundingClientRect().bottom>=top);
      const y=anchor?.getBoundingClientRect().top,amount=pages.length;
      for(const mid of local){byId.set(mid,(byId.get(mid)||[]).filter(v=>v.group!==info));update29(mid)}
      info.count=0;info.head.textContent=s.name+" · 0";
      revision++;g.querySelectorAll(".item21,small").forEach(e=>e.remove());local.clear();offset=0;pages=[];refresh.hidden=true;
      for(let i=0;i<amount;i++){await load();if(more.hidden)break}
      const target=anchor&&g.querySelector('[data-mid="'+anchor.dataset.mid+'"]');if(target)scroll.scrollTop+=target.getBoundingClientRect().top-y
    });
    refresh.hidden=true;g.append(refresh);
    g.oncheck21=async()=>{
      const seq=++revision;
      const snapshot=pages.slice();
      for(let i=0;i<snapshot.length;i+=10){
        if(!g.isConnected||state.locked||seq!==revision)return;
        const batch=snapshot.slice(i,i+10);
        const r=await call("list",{...params,offset:batch[0].offset,limit:batch.length*25});if(seq!==revision)return;
        const items=r.rows||r.items||r;
        if(batch.some((page,j)=>signature(items.slice(j*25,(j+1)*25))!==page.sig)){refresh.hidden=false;return}
        await new Promise(resolve=>setTimeout(resolve,25))
      }
    };g.classList.add("group21");
    let offset=0;const local=new Set(),more=btn("Weitere 25 Treffer",load);g.append(more);
    async function load(){
     if(!g.isConnected||state.locked)return;const ticket29=revision;more.disabled=true;
     try{
      const r=await call("list",{...params,offset});
      if(ticket29!==revision||!g.isConnected||AppLock.locked)return;
      const rows=(r.rows||r.items||r).slice(0,25);
      for(const m of rows)if(!local.has(m.id)){
        const b=btn(m.sender+" · "+m.subject,()=>open(m.id));b.classList.add("item21");b.dataset.mid=m.id;b.dataset.base29=b.textContent;
        more.before(b);local.add(m.id);info.count++;
        if(!byId.has(m.id))byId.set(m.id,[]);
        byId.get(m.id).push({b,group:info});update29(m.id)
      }
      pages.push({offset,sig:signature(rows)});
      
      offset+=rows.length;more.hidden=rows.length<25;if(!offset)g.append(el("small","Keine Treffer."))
     }finally{more.disabled=false}
    }
    await load()
   }
  }),out);modal("Suchgruppen",p)
 }
 function times(){
  const p=box(),v=saved("times",["18:00","09:00"]),x=input(p,"Abend","time",v[0]),y=input(p,"Nächster Werktag · Mo bis Fr","time",v[1]);
  modal("Zurückstellen",p,()=>{if(!x.value||!y.value)throw Error("Uhrzeiten prüfen.");save("times",[x.value,y.value])})
 }
 function choices(apply){
  const [a,b]=saved("times",["18:00","09:00"]),last=saved("last",0);
  const target=(clock,work)=>{const d=new Date();d.setHours(...clock.split(":").map(Number),0,0);if(work||d<=new Date())d.setDate(d.getDate()+1);while(work&&[0,6].includes(d.getDay()))d.setDate(d.getDate()+1);return d};
  const today=target(a,false);
  return [["Mein nächster Arbeitstag …","calendar",()=>Comfort28.snooze(apply)],[(today.toDateString()===new Date().toDateString()?"Heute ":"Morgen ")+a,"clock",()=>apply(+target(a,false)/1000)],["Nächster Werktag · "+b,"calendar",()=>apply(+target(b,true)/1000)],...(last?[["Wieder in "+last+" Minuten","clock",()=>apply(Math.floor(Date.now()/1000)+last*60)]]:[])]
 }
 const tabs=[],closed=[];let current=0,remember=false,initialized="";
 const pinned=new Set();
 async function restoreTabs(){
  if(initialized===state.root&&initialized!=="")return;
  pinned.clear();tabs.length=closed.length=0;current=0;remember=false;
  const data=await api("load21",{key:"tabs"});
  if(data?.enabled){remember=true;tabs.push(...(await api("restore21",{ids:data.ids})).map(x=>x.id));for(const id of data.pins||[])if(tabs.includes(id))pinned.add(id);current=Math.max(0,tabs.indexOf(data.focus))}
  initialized=state.root
 }
 async function persist(){await api("save21",{key:"tabs",data:remember?{enabled:true,ids:[...tabs.filter(x=>pinned.has(x)),...tabs.filter(x=>!pinned.has(x)).slice(-Math.max(1,100-pinned.size))].slice(0,100),pins:[...pinned],focus:tabs[current]}:null})}
 async function reopen(){
  await restoreTabs();
  while(closed.length){const id=closed.pop();if((await api("restore21",{ids:[id]})).length)return reading([id])}
  notify("Keine geschlossene Nachricht verfügbar.")
 }
 document.addEventListener("keydown",e=>{if(e.ctrlKey&&e.shiftKey&&e.key.toLowerCase()==="t"&&!state.locked&&initialized&&closed.length){e.preventDefault();reopen().catch(showError)}});
 async function preferences21(){
  await restoreTabs();const p=box(),restore=check(p,"Bis zu 100 Nachrichtentabs beim nächsten Öffnen wiederherstellen",remember),pin=check(p,"Für später als Favorit",saved("pin",false));
  modal("Lesen und Favoriten",p,async()=>{remember=restore.checked;await persist();save("pin",pin.checked);folders();await loadList(false)})
 }
 async function reading(ids){
  await restoreTabs();
  if(!ids.length&&!tabs.length)return notify("Keine offenen Nachrichten.");
  const pair=ids.length===2,view=pair?[...ids]:tabs;
  if(ids.length===1){if(!tabs.includes(ids[0]))tabs.push(ids[0]);current=tabs.indexOf(ids[0])}
  const p=box(),bar=el("div","","tags19"),main=box();p.classList.add("reading19");p.append(bar,main);
  if(!pair){
    const find=input(box(),"Tab finden","search");find.placeholder="Tab finden · Betreff, Absender oder Konto";
    find.ariaLabel=find.placeholder;const results=box();bar.before(find,results);
    let meta;
    find.oninput=async()=>{
      const q=find.value.trim().toLowerCase();results.replaceChildren();if(!q)return;
      try{
        const items=await(meta??=api("restore21",{ids:[...tabs],meta24:true}));
        if(!find.isConnected||state.locked||find.value.trim().toLowerCase()!==q)return;
        for(const m of items){
          const text=[m.subject,m.sender,state.accounts.find(a=>a.id===m.account_id)?.email].join(" · ");
          if(view.includes(m.id)&&text.toLowerCase().includes(q))results.append(btn(text,()=>{at=view.indexOf(m.id);find.value="";results.replaceChildren();return draw()}))
        }
        if(!results.children.length)results.textContent="Keine Treffer."
      }catch(e){showError(e)}
    };
    find.onkeydown=e=>{if(["Enter","Escape"].includes(e.key)){e.preventDefault();e.stopPropagation();if(e.key==="Enter")results.querySelector("button")?.click();else{find.value="";results.replaceChildren();p.focus()}}}
  }
  let at=pair?0:current,generation=0;const mobile=matchMedia("(max-width:750px)");
  async function draw(){
   const token=++generation;p.focus({preventScroll:true});bar.replaceChildren();main.replaceChildren();main.className=pair&&!mobile.matches?"pair19":"work19";
   view.forEach((id,i)=>{const b=btn((!pair&&pinned.has(id)?"📌 ":"")+(i===at?"✓ ":"")+(state.list.find(m=>m.id===id)?.subject||"Mail "+id).slice(0,42),()=>{at=i;return draw()});bar.append(b)});
   if(!pair){current=at;if(remember)await persist();if(token!==generation||!p.isConnected)return;bar.append(btn(pinned.has(view[at])?"Lösen":"Anheften",()=>{
     const id=view[at];pinned.has(id)?pinned.delete(id):pinned.add(id);
     view.sort((a,b)=>Number(pinned.has(b))-Number(pinned.has(a)));at=view.indexOf(id);return draw()
    }),btn("Andere schließen",()=>{
     const id=view[at];closed.push(...view.filter(x=>x!==id&&!pinned.has(x)));closed.splice(0,Math.max(0,closed.length-10));
     view.splice(0,view.length,...view.filter(x=>x===id||pinned.has(x)));at=view.indexOf(id);return draw()
    }),btn("Suchen · Strg+F",find22),btn("Tab schließen",close))}
   for(const id of pair&&!mobile.matches?view:[view[at]]){
    const m=await call("message",{id});if(token!==generation||!p.isConnected||state.locked)return;
    const c=box();main.append(c);
    c.append(el("strong",m.subject),el("small",m.sender+" · "+m.date),el("pre",m.body_text||"Kein lokaler Klartext. Bitte im Lesefenster öffnen."),btn("Im Lesefenster öffnen",()=>open(id)))
    const term=state.query?.trim();
    if(pair&&term&&m.body_text){const pre=c.querySelector("pre"),re=new RegExp(term.replace(/[.*+?^${}()|[\]\\]/g,"\\$&"),"gi"),hits=[];let start=0,pos=0;
     pre.replaceChildren();for(const hit of m.body_text.matchAll(re)){const mark=el("mark",hit[0]);pre.append(m.body_text.slice(start,hit.index),mark);hits.push(mark);start=hit.index+hit[0].length;if(hits.length===300)break}pre.append(m.body_text.slice(start));
     if(hits.length){const jump=()=>hits[pos++%hits.length].scrollIntoView({block:"center"});pre.before(btn("Nächster Treffer · "+hits.length,jump));requestAnimationFrame(jump)}
    }
   }
  }
  function find22(){
    const pre=main.querySelector("pre");if(!pre||pair)return;
    const existing=main.querySelector("input");if(existing){existing.focus();return}
    const original=pre.textContent,tools=el("div","","toolrow"),q=el("input"),count=el("small");
    q.type="search";q.placeholder="Im Text suchen";let offsets=[],i=0,timer;
    function jump(delta=0){
      pre.textContent=original;count.textContent="0 Treffer";if(!offsets.length)return;
      i=(i+delta+offsets.length)%offsets.length;const start=offsets[i],end=start+q.value.length,mark=el("mark",original.slice(start,end));
      count.textContent=(i+1)+" / "+offsets.length;pre.replaceChildren(original.slice(0,start),mark,original.slice(end));mark.scrollIntoView({block:"center"})
    }
    function search(){offsets=[];i=0;if(q.value){const regex=new RegExp(q.value.replace(/[.*+?^${}()|[\]\\]/g,"\\$&"),"gi");let hit;while((hit=regex.exec(original)))offsets.push(hit.index)}jump()}
    q.oninput=()=>{clearTimeout(timer);offsets=[];timer=setTimeout(search,120)};
    const done=()=>{clearTimeout(timer);pre.textContent=original;tools.remove();p.focus()};
    tools.append(q,count,btn("Zurück",()=>jump(-1)),btn("Vor",()=>jump(1)),btn("Suche schließen",done));tools.dismiss=done;tools.classList.add("find22");pre.before(tools);q.focus();
    q.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();if(!offsets.length){clearTimeout(timer);search()}else jump(e.shiftKey?-1:1)}}
  }
  function close(){pinned.delete(view[at]);closed.push(...view.splice(at,1));if(closed.length>10)closed.shift();if(remember&&!view.length)persist().catch(showError);at=current=Math.max(0,Math.min(at,view.length-1));if(!view.length)return formDone();return draw()}
  p.onkeydown=e=>{
    if(!pair&&e.ctrlKey&&e.key.toLowerCase()==="f"){e.preventDefault();e.stopPropagation();find22();return}
    if(e.key==="Escape"&&main.querySelector(".find22")){e.preventDefault();e.stopPropagation();main.querySelector(".find22").dismiss();return}
    if(e.ctrlKey&&(e.key==="Tab"||e.key.toLowerCase()==="w")){e.preventDefault();e.stopPropagation();if(e.key==="Tab"){at=(at+(e.shiftKey?-1:1)+view.length)%view.length;draw().catch(showError)}else if(pair)formDone();else close()}};
  p.tabIndex=-1;modal(pair?"Nachrichten vergleichen":"Nachrichtentabs",p);p.focus();
  const dlg=$("#dialog"),key22=e=>{if(dlg.open&&p.isConnected&&e.ctrlKey&&e.key.toLowerCase()==="f")p.onkeydown(e)};
  dlg.addEventListener("keydown",key22,true);
  dlg.addEventListener("close",()=>dlg.removeEventListener("keydown",key22,true),{once:true});
  let narrow=mobile.matches;
  const observer=new ResizeObserver(()=>{if(!p.isConnected||!$("#dialog").open){observer.disconnect();return}if(narrow!==mobile.matches){narrow=mobile.matches;draw().catch(showError)}});observer.observe(p);
  return draw()
 }
 async function lists21(){
  const p=box(),a=accounts(p),out=box(),hidden=check(p,"Ausgeblendete Listen anzeigen"),more=btn("Weitere 500 Kopfzeilen",()=>load(false));
  p.append(el("small","Nur lokal gespeicherte Kopfzeilen im Posteingang."),out,more);let before=0,groups=new Map(),seq=0;
  async function load(reset=true){
   const id=+a.value,token=++seq;if(reset){groups.clear();out.replaceChildren();before=0}
   const skip=await api("load21",{key:"lists",id})||[],data=await api("lists21",{id,before});
   if(token!==seq)return;before=data.before;more.hidden=!before;
   for(const x of data.rows){
    const muted=skip.includes(x.name);if(muted&&!hidden.checked)continue;
    if(!groups.has(x.name)){
     const d=el("details");out.append(d);d.append(el("summary",x.name),btn("Als Suchordner speichern",()=>{
       const panel=box(),title=input(panel,"Name","text",x.name),deep=check(panel,"Unterordner einbeziehen",true);
       panel.append(el("small","Keine Ordnerauswahl durchsucht das gesamte Postfach einschließlich Archiv."));
       const folders22=state.folders.filter(f=>f.account_id===id).map(f=>[f.id,check(panel,f.path||f.name)]);
       modal("Mailingliste · "+x.name,panel,async()=>{
         if(!title.value.trim())throw Error("Name fehlt");
         const filters={list_id22:x.name,in14:folders22.filter(([,c])=>c.checked).map(([v])=>v),deep14:deep.checked};
         const value=[...(state.prefs.saved_searches||[]),{id:Views139.uid(),account_id:id,name:title.value.trim(),filters,query:""}];
         await call("setting",{key:"saved_searches",value});state.prefs.saved_searches=value;folders()
       })
     }),btn(muted?"Einblenden":"Ausblenden",async()=>{await api("save21",{key:"lists",id,data:muted?skip.filter(t=>t!==x.name):[...skip,x.name]});await load()}));groups.set(x.name,d)
    }groups.get(x.name).append(btn(x.subject||"Ohne Betreff",()=>open(x.id)))
   }
   if(!groups.size)out.textContent="Keine sichtbare Liste in den geprüften Kopfzeilen."
  }
  a.onchange=hidden.onchange=wrap(()=>load());modal("Mailinglisten",p);await load()
 }
 function extras(p){
  p.append(btn("Mailinglisten",lists21),btn("Lesen und Favoriten",preferences21),btn("Zuletzt geschlossenen Tab öffnen",reopen),btn("Hinweise, Offline-Budget und Antwortregeln",config),btn("Vorbereitete Antworten",drafts),btn("Für später",()=>aside()),btn("Nachrichtentabs",()=>reading([])),btn("Zeiten zum Zurückstellen",times),btn("Offline-Textkopien verwalten",cleanup))
 }
 function keyDialog201(s){
  const p=box(),field=t=>{const i=input(p,t,"password");i.autocomplete="off";i.maxLength=100;return i};
  p.append(el("div","Windows öffnet die Datenbank im angemeldeten Benutzerkonto. Im Mastermodus fragt Sioni bei jedem Start nach deinem Masterpasswort oder dem S201-Schlüssel. Die App-Sperre bleibt unabhängig davon aktiv."));
  const current=s.recovery?field("Bisheriges Masterpasswort oder S201-Schlüssel"):null;
  const mode=input(p,"Beim Start entsperren mit","select");
  mode.add(new Option("Windows-Konto","windows"));mode.add(new Option("Masterpasswort","master"));mode.value=s.master?"master":"windows";
  const send=async(b,a,done)=>{b.disabled=true;msg.textContent="Schlüssel wird geprüft …";try{const r=await api("protection20",a);p.querySelectorAll("input").forEach(i=>i.value="");await done(r)}catch(e){msg.textContent=String(e)}finally{b.disabled=false}};
  if(s.recovery){
   const b=button("Entsperrmethode speichern","lock",()=>send(b,{action:"mode",current:current.value,mode:mode.value},refresh201));p.append(b,el("strong","Masterpasswort und Schlüssel erneuern"),el("div","Nach Bestätigung gilt der neue Schlüssel für dieses Profil. Alte Profilkopien behalten ihre bisherigen Zugangsdaten."));
  }
  const pass=field("Neues Masterpasswort · mindestens 12 Zeichen"),repeat=field("Masterpasswort wiederholen");
  pass.autocomplete=repeat.autocomplete="new-password";
  const msg=el("div");msg.setAttribute("role","status");
  const next=button("Wiederherstellungsschlüssel erstellen","shield",()=>send(next,{action:"begin",current:current?.value||"",mode:mode.value,pass:pass.value,repeat:repeat.value},confirmKey201));
  p.append(next,msg);modal("Datenbank entsperren",p)
 }
 async function refresh201(){
  await protection();if(document.querySelector(".data-security"))await draw201()
 }
 function confirmKey201(r){
  const p=box(),code=el("pre",r.code,"key201");
  p.append(el("strong","Schlüssel getrennt vom Profil aufbewahren"),el("div","Speichere ihn außerhalb des Rechners oder drucke die gespeicherte Textdatei aus. Wer Schlüssel und Profilkopie besitzt, kann die Datenbank öffnen."),code);
  const msg=el("div");msg.setAttribute("role","status");
  const save=button("Als Textdatei speichern","download",async()=>{save.disabled=true;try{await api("protection20",{action:"saveCode",code:r.code});msg.textContent="Textdatei gespeichert. Bitte sicher aufbewahren."}catch(e){msg.textContent=String(e)}finally{save.disabled=false}});
  p.append(save,el("div","Die Profilkopie muss die Datei .dbkey201.json enthalten. Für Kontozugänge und EFS-Dateien eine vollständige Kennwortsicherung verwenden."));
  const check=input(p,"Zur Kontrolle den gespeicherten Schlüssel eingeben","password");check.autocomplete="off";
  const b=button("Schutz jetzt übernehmen","check",async()=>{b.disabled=true;try{await api("protection20",{action:"commit",code:check.value.trim()});check.value="";code.textContent="";await refresh201()}catch(e){msg.textContent=String(e);b.disabled=false}});
  b.disabled=true;check.oninput=()=>b.disabled=check.value.trim()!==r.code;
  p.append(b,msg);modal("Wiederherstellungsschlüssel",p)
 }
 function facts201(s){
  return [["Datenbank",s.active?"Verschlüsselt":s.pending?"Neustart erforderlich":"Unverschlüsselt"],
   ["Entsperrung",!s.active?"–":s.master?"Masterpasswort":s.local?"Windows-Konto":"Windows neu verbinden"],
   ["Wiederherstellung",!s.active?"–":s.recovery?"Schlüssel eingerichtet":"Schlüssel fehlt"]]
 }
 async function draw201(){
  const area=document.querySelector(".data-security .facts201");if(!area)return;
  try{
   const s=await api("protection20");
   area.replaceChildren();for(const [k,v] of facts201(s)){area.append(el("dt",k),el("dd",v))}
   if(!s.active||!s.recovery||s.stale||(!s.local&&!s.master))area.lastChild.classList.add("warn201")
  }catch(e){area.textContent="Status nicht verfügbar"}
 }
 async function scan201(){
  const p=box(),msg=el("div","Dateiattribute werden geprüft …");p.append(msg);modal("Schutz der Profildateien",p);
  const names={raw:"Originalmails",attachments:"Anhänge",Jahresarchiv:"Jahresarchiv",openpgp:"OpenPGP-Ordner",pending_restore:"Import",cache:"Profilcache"};
  try{
   const rows=await api("protection20",{action:"scan"}),dl=el("dl","","facts201");msg.textContent="Windows-Dateiverschlüsselung (EFS)";
   for(const r of rows)dl.append(el("dt",names[r.name]||r.name),el("dd",r.absent?"Nicht vorhanden":(r.total?r.encrypted+" von "+r.total+" verschlüsselt":"Leer")+(r.errors?" · "+r.errors+" ungeprüft":"")));
   p.append(dl,el("div","Momentaufnahme der aufgeführten Profilordner. Eigener Dateischutz, BitLocker, externe Sicherungen und WebView-Daten außerhalb dieser Ordner werden nicht erfasst."),button("Erneut prüfen","refresh",scan201))
  }catch(e){msg.textContent=String(e)}
 }
 async function protection(){
  const s=await api("protection20"),p=box();
  const dl=el("dl","","facts201");for(const [k,v] of facts201(s))dl.append(el("dt",k),el("dd",v));p.append(dl);
  if(s.active){
   if(!s.recovery)p.append(el("strong","Wiederherstellungsschlüssel fehlt. Bei Verlust des Windows-Profils brauchst du eine vollständige Kennwortsicherung.","warn201"));
   if(s.stale)p.append(el("strong","Windows-Schlüssel noch vorhanden. Bitte Mastermodus erneut speichern.","warn201"));
   if(!s.master&&!s.local)p.append(el("strong","Windows-Konto am neuen Gerät erneut verbinden oder Mastermodus wählen.","warn201"));
   p.append(button(s.recovery?"Entsperrung und Schlüssel verwalten":"Masterpasswort und Wiederherstellung einrichten","lock",()=>keyDialog201(s)));
  }
  p.append(el("div","Für den Gerätewechsel eine vollständige Kennwortsicherung verwenden. Die Datenbankentsperrung ersetzt weder das Sicherungskennwort noch das EFS-Zertifikat."));
  if(!s.active&&!s.pending&&s.windows){
   const ok=input(p,"Ich habe eine vollständige Kennwortsicherung angelegt und geprüft.","checkbox",false);
   const b=button("Datenbank beim nächsten Start verschlüsseln","lock",async()=>{b.disabled=true;try{await api("protection20",{activate:true,confirmed:ok.checked});await refresh201()}finally{b.disabled=!ok.checked}});
   b.disabled=true;ok.onchange=()=>b.disabled=!ok.checked;p.append(b)
  }
  p.append(el("strong","Originalmails und Anhänge"),el("div","Die Datenbankverschlüsselung erfasst diese Dateien nicht. Windows EFS kann die beiden Ordner raw und attachments auf unterstützten NTFS-Laufwerken schützen. Archive, Exporte, temporäre Dateien und frühere Kopien separat schützen. Für das ganze Laufwerk BitLocker verwenden."));
  if(s.windows){
   p.append(button("Dateischutz prüfen","shield",scan201));
   const ok=input(p,"Ich habe eine Datensicherung und mein EFS-Zertifikat mit privatem Schlüssel gesichert (cipher /x).","checkbox",false);
   const msg=el("div"),b=button("EFS für beide Ordner anwenden","shield",async()=>{b.disabled=true;msg.textContent="Windows prüft die Dateien …";try{await api("protection20",{efs:true,confirmed:ok.checked});msg.textContent="EFS für die geprüften Ordner und Dateien bestätigt."}catch(e){msg.textContent="EFS nicht vollständig bestätigt. "+String(e)}finally{b.disabled=!ok.checked}});
   b.disabled=true;ok.onchange=()=>b.disabled=!ok.checked;p.append(b,msg)
  }
  modal("Datenschutz und Verschlüsselung",p)
 }
 return {home24,usage24,replace24,draw201,scan201,protection,first,groups,extras,aside,reading,choices,remember:t=>save("last",Math.max(1,Math.round((t-Date.now()/1000)/60)))}
})();
