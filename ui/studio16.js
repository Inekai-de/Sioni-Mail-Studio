"use strict";
const Studio16 = (() => {
  const api = (op, args = {}) => call("studio16", { ...args, op });
  const el = (tag, text = "", cls = "") => {
    const x = document.createElement(tag);
    x.textContent = text;
    x.className = cls;
    return x;
  };
  const box = () => el("div", "", "s16"),
    bar = () => el("div", "", "toolrow"),
    btn = (text, fn) => button(text, "", fn);
  const size = (n) =>
    new Intl.NumberFormat("de-DE", { maximumFractionDigits: 2 }).format(
      n / 1048576,
    ) + " MiB";
  function field(parent, title, type, value = "") {
    const l = el("label", title),
      x = el(
        Array.isArray(type)
          ? "select"
          : type === "textarea"
            ? "textarea"
            : "input",
      );
    if (Array.isArray(type)) for (const [v, k] of type) x.add(new Option(k, v));
    else if (type !== "textarea") x.type = type;
    x.value = value;
    if (type === "number") x.min = 0;
    l.append(x);
    parent.append(l);
    return x;
  }
  const accounts = () => [
    [-1, "Alle Postfächer"],
    [0, "Lokal"],
    ...state.accounts.map((a) => [a.id, a.email]),
  ];
  function range(p) {
    const a = field(p, "Postfach", accounts(), -1),
      m = field(p, "Mindestens MiB", "number", 0),
      f = field(p, "Von", "date"),
      t = field(p, "Bis", "date");
    return () => ({
      account: +a.value,
      min: Math.round(+m.value * 1048576),
      from: f.value,
      to: t.value,
    });
  }
  function volume(p, name, n, max) {
    const v = el("progress");
    v.max = Math.max(max, 1);
    v.value = n;
    p.append(el("span", name + " · " + size(n)), v);
  }
  function simpleRule(item){
    const populated=o=>Object.keys(o||{}).filter(k=>Array.isArray(o[k])?o[k].length:!!o[k]);
    return !item.isReadOnly&&!item.hasError&&populated(item.exceptions).every(k=>(k==="fromAddresses"||k==="subjectContains")&&item.exceptions[k].length<=50&&item.exceptions[k].every(x=>k==="fromAddresses"?x?.emailAddress?.address:typeof x==="string"&&!x.includes(";")))&&populated(item.conditions).every(k=>["subjectContains","fromAddresses"].includes(k)&&item.conditions[k].length<=1)&&populated(item.actions).every(k=>["moveToFolder","stopProcessingRules"].includes(k))&&!!item.actions?.moveToFolder
  }
  async function rule18(account,item,toggle=false){
    if(item&&!simpleRule(item))throw Error("Komplexe Regel bleibt schreibgeschützt.");
    const auth=await WorkGraph.args("edit18",account);if(!auth||auth.account!==account)return;
    const p=box(),name=field(p,"Name","text",item?.displayName||""),sender=field(p,"Absender","email",item?.conditions?.fromAddresses?.[0]?.emailAddress?.address||""),subject=field(p,"Betreff enthält","text",item?.conditions?.subjectContains?.[0]||"");
    const except=field(p,"Ausnahmen · Absender mit Semikolon trennen","text",(item?.exceptions?.fromAddresses||[]).map(x=>x.emailAddress.address).join("; "));
    const exceptSubject=field(p,"Ausnahmen · Betreffbegriffe mit Semikolon trennen","text",(item?.exceptions?.subjectContains||[]).join("; "));
    const dest=field(p,"Neues Ziel",[["","Bitte wählen"],["inbox","Posteingang"],["archive","Archiv"],["drafts","Entwürfe"]],"");
    const enabled=field(p,"Aktiv","checkbox");enabled.checked=item?item.isEnabled:false;
    async function save(){
      const config={...auth,op:"edit18",remote:item?.id||"",before:item,enabled:toggle?!item.isEnabled:enabled.checked,toggle,except:except.value.trim(),exceptSubject:exceptSubject.value.trim(),name:name.value,sender:sender.value,subject:subject.value,dest:dest.value,confirmed:true};
      if(!toggle&&!config.dest)throw Error("Zielordner wählen.");
      const text=toggle?JSON.stringify([item.displayName,item.conditions,item.exceptions,item.actions,item.sequence])+" · "+(config.enabled?"Einschalten":"Ausschalten"):(item?"Bisher: "+JSON.stringify([item.displayName,item.conditions,item.actions]):"Neue Regel an erster Stelle")+" → "+["Position "+(item?.sequence||1),config.name,config.sender,"Ausnahme Absender "+(config.except||"keine"),"Ausnahme Betreff "+(config.exceptSubject||"keine"),config.subject,dest.selectedOptions[0].textContent,config.enabled?"aktiv":"aus"].join(" · ")+" · Weitere Regeln stoppen";
      if(!await Planning133.confirmText("Regel auf dem Server",text,"Bestätigen"))return false;
      const r=await call("planning133",config);notify(r.displayName+(r.isEnabled?" · aktiv":" · aus"));providers()
    }
    if(toggle)return save();modal("Serverregel",p,save,"Änderung prüfen")
  }
  async function rooms18(){
    const auth=await WorkGraph.args("rooms18");if(!auth)return;
    const p=box(),building=field(p,"Gebäude","text"),cap=field(p,"Mindestens Plätze","number",1),start=field(p,"Beginn","datetime-local"),end=field(p,"Ende","datetime-local"),out=box();
    const local22=date=>new Date(+date-date.getTimezoneOffset()*60000).toISOString().slice(0,19);
    async function alternatives(v){
      if(v.recurrence)throw Error("Serientermine bitte einzeln im Kalender prüfen.");
      const duration=Date.parse(v.end)-Date.parse(v.start);
      if(!(duration>0&&duration<=86400000))throw Error("Dauer prüfen.");
      const addresses=[...new Set([v.address,v.organizer,...v.members.split(",")].map(x=>x.toLowerCase()))];
      if(addresses.length>20)throw Error("Maximal 20 Kalender pro Verfügbarkeitsprüfung.");
      const marker=el("small","Kalender werden geprüft …");out.replaceChildren(marker);
      const live=()=>marker.isConnected&&!state.locked&&$("#dialog").open;
      async function slots(begin,end){
        const result=await call("planning133",{...auth,op:"rooms18",addresses,start:begin.toISOString(),end:end.toISOString()});
        return addresses.map(addr=>{
          const x=result.value.find(x=>x.scheduleId?.toLowerCase()===addr);
          if(!x||x.error||!x.availabilityView)throw Error("Verfügbarkeit nicht für alle Beteiligten abrufbar.");
          return x.availabilityView
        })
      }
      const free=(views,i)=>views.every(view=>{const n=Math.ceil(duration/300000),part=view.slice(i,i+n);return part.length===n&&/^0+$/.test(part)});
      let count=0;
      const day=new Date(Math.max(Date.now(),Date.parse(v.start)));
      for(let d=0;d<14&&count<3&&live();d++,day.setDate(day.getDate()+1)){
        const hours=CalendarActions.hours(day);if(!hours.active)continue;
        const begin=new Date(day),end=new Date(day);
        begin.setHours(...hours.start.split(":").map(Number),0,0);end.setHours(...hours.end.split(":").map(Number),0,0);
        if(end-begin<duration||end<=new Date())continue;
        const views=await slots(begin,end);
        for(let i=0;+begin+i*300000+duration<=+end&&count<3&&live();i+=3){
          const from=new Date(+begin+i*300000),until=new Date(+from+duration);
          if(from<=new Date()||(+from<Date.parse(v.end)&&+until>Date.parse(v.start))||!free(views,i)||CalendarActions.conflict(+from,+until))continue;
          count++;
          const verify=async()=>{
            const latest=(await api("bookings21",{id:auth.account})).find(x=>x.id===v.id);
            if(JSON.stringify(latest)!==JSON.stringify(v)||from<=new Date()||!free(await slots(from,until),0)||CalendarActions.conflict(+from,+until))throw Error("Termin oder Belegung geändert. Bitte erneut suchen.")
          };
          out.append(btn(from.toLocaleString()+" – "+until.toLocaleTimeString()+" · prüfen",async()=>{
            await verify();
            if(live())await Forms.item("events",v.id,{alternative22:{start:local22(from),end:local22(until),verify}})
          }));
          i+=(Math.ceil(duration/900000)-1)*3
        }
      }
      marker.textContent=count+" freie Vorschläge · "+v.address+" · kein automatischer Versand."
    }
    const booked=box();p.append(btn("Antworten der Räume",async()=>{booked.replaceChildren();
      for(const v of await api("bookings21",{id:auth.account})){
       const state21=({ACCEPTED:"Bestätigt",DECLINED:"Abgelehnt",TENTATIVE:"Vorläufig"})[String(v.status).toUpperCase()]||"Offen";
       booked.append(el("p",v.start+" · "+v.title+" · "+v.address+" · "+state21));
       if(state21==="Abgelehnt")booked.append(btn("Drei Ausweichzeiten suchen",()=>alternatives(v)),btn("Andere Räume suchen",()=>{start.value=v.start.slice(0,16);end.value=v.end.slice(0,16);search.click()}))
      }if(!booked.childNodes.length)booked.textContent="Keine erfasste Raumeinladung."
    }),booked);
    const search=btn("Verfügbarkeit prüfen",async()=>{
      const from=new Date(start.value),until=new Date(end.value);if(!(from<until))throw Error("Zeitraum prüfen");
      search.disabled=true;out.replaceChildren();
      try{
       const ask=args=>call("planning133",{...auth,op:"rooms18",...args});
       let next="",total=0;
       do{
        const page=await ask({next});next=page["@odata.nextLink"];
        const rooms=page.value.filter(r=>r.emailAddress&&r.capacity>=+cap.value&&String(r.building||"").toLowerCase().includes(building.value.toLowerCase()));
        for(let i=0;i<rooms.length&&p.isConnected;i+=20){
         const group=rooms.slice(i,i+20),v=await ask({addresses:group.map(r=>r.emailAddress),start:from.toISOString(),end:until.toISOString()});
         for(const room of group){
          const s=v.value.find(x=>x.scheduleId?.toLowerCase()===room.emailAddress.toLowerCase());
          const status=!s||s.error||!s.availabilityView?"Unbekannt":/^0+$/.test(s.availabilityView)&&!s.scheduleItems?.some(x=>x.status!=="free")?"Frei":"Belegt";
          out.append(el("p",[status,room.building,room.displayName,room.capacity+" Plätze",room.emailAddress].join(" · ")));total++
          if(status==="Frei")out.append(btn("In Einladung übernehmen · "+room.displayName,async()=>{
           if(+new Date(start.value)!==+from||+new Date(end.value)!==+until)throw Error("Zeiten geändert. Erneut suchen.");
           const email=room.emailAddress;
           await Forms.item("events",0,{...CalendarBooks.target(),title:"Besprechung",location:room.displayName,start:start.value,end:end.value,invite16:email,room19:{email,account:auth.account}})
          }))
         }
        }
       }while(next&&p.isConnected&&!state.locked);
       if(!total)out.append(el("p","Keine passenden Räume."))
      }finally{search.disabled=false}
    });p.append(search,out);modal("Besprechungsräume",p)
  }
  function providers(){
    const p=box();p.append(el("small","Für unterstützte Microsoft-365-Konten. Bei anderen Konten verwaltest du Abwesenheit und Serverregeln im Webmail deines Anbieters."));
    const providers={"freenet.de":"https://webmail.freenet.de/","arcor.de":"https://login.vodafonemail.de/","strato.de":"https://webmail.strato.de/","gmail.com":"https://mail.google.com/","gmx.de":"https://www.gmx.net/","web.de":"https://web.de/"};
    for(const account of state.accounts){
      const domain=String(account.email).split("@").pop().toLowerCase();
      const url=String(account.imap_host||"").endsWith(".strato.de")?providers["strato.de"]:Object.hasOwn(providers,domain)?providers[domain]:null;
      if(url)p.append(btn("Webmail · "+account.email,()=>call("link",{url})));
    }
    p.append(btn("Besprechungsräume",rooms18));
    for(const [op,title] of [["away17","Abwesenheit"],["rules17","Serverregeln"],["recovery17","Gelöschte Nachrichten"]]){
      p.append(btn(title,async()=>{
        const auth=await WorkGraph.args(op);if(!auth)return;
        const request=args=>call("planning133",{op,...auth,...args});
        const v=await request({}),body=box(),account=state.accounts.find(x=>x.id===auth.account);
        body.append(el("strong",account.email));
        if(op==="away17"){
          body.append(el("p","Serverstatus · "+v.status),el("small","Die neue Antwort ersetzt den bisherigen Zeitplan. Zeiten gelten in Ortszeit."));
          const enabled=field(body,"Zeitplan aktivieren","checkbox"),start=field(body,"Von","datetime-local"),end=field(body,"Bis","datetime-local"),internal=field(body,"Intern","textarea"),external=field(body,"Extern · leer lassen für keine externe Antwort","textarea");
          enabled.checked=v.status!=="disabled";
          for(const [node,value] of [[start,v.scheduledStartDateTime],[end,v.scheduledEndDateTime]]){
            if(value?.timeZone==="UTC"){const d=new Date(value.dateTime+"Z");if(Number.isFinite(+d))node.value=new Date(+d-d.getTimezoneOffset()*60000).toISOString().slice(0,16)}
          }
          for(const [node,value] of [[internal,v.internalReplyMessage],[external,v.externalReplyMessage]])node.value=String(value||"").replace(/<br *\/?>/gi,"\n").replace(/<[^>]*>/g,"").replaceAll("&lt;","<").replaceAll("&gt;",">").replaceAll("&amp;","&");
          modal(title,body,async()=>{
            const change=enabled.checked?{enabled:true,start:new Date(start.value).toISOString(),end:new Date(end.value).toISOString(),internal:internal.value,external:external.value}:{enabled:false};
            if(!await Planning133.confirmText(title,account.email+" · "+(change.enabled?"Zeitplan ersetzen"+(external.value.trim()?" · externe Antwort an alle":""):"Deaktivieren"),"Speichern"))return false;
            const result=await request({...change,confirmed:true});notify("Serverstatus · "+result.status);
          },"Übernehmen");return;
        }
        const selected=new Map(),list=box(),more=btn("Weitere laden",async()=>{more.disabled=true;try{draw(await request({next:more.next}))}finally{more.disabled=false}});
        let dest;
        if(v.local){
          body.append(el("strong","Nur bei laufendem Sioni"));
          for(const r of v.local)body.append(el("span",r.name+(r.enabled?"":" · aus")));
          body.append(el("strong","Auf dem Server"),btn("Neue Serverregel",()=>rule18(auth.account)));
        }else {body.append(el("small","Zuerst eine Nachricht zur Probe wiederherstellen. Danach Ziel wählen."));dest=field(body,"Zielordner",[["inbox","Posteingang"],["archive","Archiv"],["sentitems","Gesendet"],["drafts","Entwürfe"]],"inbox");dest.disabled=!sessionStorage.getItem("probe17:"+state.root+":"+auth.account)}
        function draw(data){
          const page=data.remote||data;
          for(const item of page.value){
            if(data.local){
              const d=el("details"),values=JSON.stringify(item.conditions||{}).toLowerCase();
              const similar=data.local.filter(r=>r.enabled&&(r.name.toLowerCase()===item.displayName.toLowerCase()||JSON.parse(r.conditions).some(c=>typeof c.value==="string"&&c.value.length>=3&&values.includes(c.value.toLowerCase()))));
              d.append(el("summary",item.displayName+(item.isEnabled?"":" · aus")+(similar.length?" · mögliche Überschneidung mit "+similar.map(r=>r.name).join(", "):"")),el("p",JSON.stringify({Bedingungen:item.conditions,Aktionen:item.actions})));list.append(d);
              if(simpleRule(item)&&!page["@odata.nextLink"]&&page.value[0]?.sequence===1){
               for(const delta of [-1,1]){
                const other=page.value.find(x=>x.sequence===item.sequence+delta);
                if(other&&simpleRule(other))d.append(btn(delta<0?"Nach oben":"Nach unten",async()=>{
                 const grant=await WorkGraph.args("edit18",auth.account);if(!grant||grant.account!==auth.account)return;
                 const explain=x=>x.displayName+(x.actions.stopProcessingRules?" (stoppt weitere Regeln)":"");
                 const order=[...page.value].sort((a,b)=>a.sequence-b.sequence),i=order.indexOf(item);
                 [order[i],order[i+delta]]=[order[i+delta],order[i]];
                 if(!await Planning133.confirmText("Reihenfolge prüfen",order.map((x,j)=>(j+1)+". "+explain(x)).join(" · "),"Verschieben"))return;
                 await call("planning133",{...grant,op:"edit18",remote:item.id,before:item,sequence:other.sequence,snapshot:page.value,confirmed:true});
                 formDone();notify("Position bestätigt. Regeln für weitere Änderungen neu öffnen.")
                }))
               }
              }
              if(simpleRule(item))d.append(btn(item.isEnabled?"Deaktivieren":"Aktivieren",()=>rule18(auth.account,item,true)),btn("Bearbeiten",()=>rule18(auth.account,item)));
              else d.append(el("small","Schreibgeschützt"))
            }else{
              const check=field(list,(item.receivedDateTime||"").slice(0,10)+" · "+(item.subject||"Ohne Betreff"),"checkbox");
              check.onchange=()=>check.checked?selected.set(item.id,{item,check}):selected.delete(item.id)
            }
          }
          more.next=page["@odata.nextLink"];more.hidden=!more.next;if(!list.children.length)list.append(el("span","Keine Einträge"))
        }
        draw(v);body.append(list,more);
        const guard="probe17:"+state.root+":"+auth.account;
        modal(title,body,v.local?null:async()=>{
          if(!selected.size||selected.size>1&&!sessionStorage.getItem(guard))throw Error("Eine Nachricht zur Probe auswählen.");
          if(!await Planning133.confirmText(title,selected.size+" Nachrichten verschieben · "+dest.selectedOptions[0].textContent+"?","Zurückholen"))return false;
          for(const [remote,{item,check}] of [...selected]){
            await request({remote,confirmed:true,version:item.changeKey,dest:dest.value});dest.disabled=false;selected.delete(remote);check.closest("label").remove();sessionStorage.setItem(guard,"1");
          }
          notify("Wiederherstellung bestätigt.");return false
        },"Wiederherstellen")
      }))
    }
    modal("Serverfunktionen",p)
  }
  async function storage() {
    const p = box(),
      links = bar(),
      all = await api("summary"),
      groups = new Map();
    for (const f of all.folders) {
      const id = f.account_id || 0;
      if (!groups.has(id)) groups.set(id, []);
      groups.get(id).push(f);
    }
    const sum = (fs) => fs.reduce((a, f) => a + f.bytes, 0),
      total = sum(all.folders);
    links.append(
      btn("Größte / älteste Mails", top),
      btn("Archivierung", () => policies(all)),
      btn("Protokoll", () => history(all)),
      btn("Anhänge prüfen", files),btn("Serverfunktionen",providers),
    );
    p.append(
      links,
      el("strong", "Erfasste Nachrichtengröße · " + size(total)),
      el(
        "small",
        "Nachrichtengrößen einschließlich Anhängen. Serverbelegung separat abrufen. Verlauf je Öffnung, ein Wert pro Tag.",
      ),
    );
    const watch = field(
      p,
      "Servergrenzen stündlich bei laufender App prüfen",
      "checkbox",
    );
    watch.checked = localStorage.watch16 === "yes";
    watch.onchange = () =>
      (localStorage.watch16 = watch.checked ? "yes" : "no");
    const threshold = field(
      p,
      "Warnung ab Serverauslastung in %",
      "number",
      localStorage.limit16 || 90,
    );
    threshold.min = 1;
    threshold.max = 100;
    threshold.onchange = () => {
      if (threshold.checkValidity()) localStorage.limit16 = threshold.value;
    };
    for (const [id, fs] of groups) {
      const d = el("details"),
        list = box(),
        v = sum(fs);
      d.append(el("summary", fs[0].email + " · " + size(v)), list);
      p.append(d);
      volume(list, "Anteil", v, total);
      if (id && fs[0].protocol !== "pop3") {
        const result = el("span");
        list.append(
          btn("Serverspeicher abrufen", async () => {
            result.textContent = "Abruf läuft …";
            try {
              const q = await api("quota", { id });
              if (!q.limit) throw Error("Keine feste Grenze verfügbar.");
              const key="quota17:"+state.root+":"+id,old=JSON.parse(localStorage.getItem(key)||"null");
              localStorage.setItem(key,JSON.stringify({used:q.used,limit:q.limit,time:Date.now()}));
              const percent = Math.round((q.used * 100) / q.limit);
              result.replaceChildren();
              volume(
                result,
                (percent >= +threshold.value ? "⚠ " : "") +
                  percent +
                  " % · frei " +
                  size(Math.max(0, q.limit - q.used)) +
                  " · belegt",
                q.used,
                q.limit,
              );
              result.append(el("small",old&&old.limit===q.limit&&old.used!==q.used?"Seit "+new Date(old.time).toLocaleString()+" · "+(old.used>q.used?"weniger belegt ":"mehr belegt ")+size(Math.abs(old.used-q.used))+" (alle Änderungen)":"Speichergewinn unbekannt · Meldung kann verzögert sein."));
            } catch (e) {
              result.textContent = e.message;
            }
          }),
          result,
        );
      }
      const h = el("details");
      h.append(el("summary", "Verlauf"));
      const series = all.history.filter((x) => x.owner === id);
      for (const x of series)
        volume(h, x.day, x.bytes, Math.max(...series.map((x) => x.bytes)));
      list.append(h);
      const sizes = new Map(fs.map((f) => [f.path, 0]));
      for (const f of fs) {
        let key = f.path;
        while (key) {
          if (sizes.has(key)) sizes.set(key, sizes.get(key) + f.bytes);
          const i = f.sep ? key.lastIndexOf(f.sep) : -1;
          if (i < 1) break;
          key = key.slice(0, i);
        }
      }
      for (const f of fs)
        list.append(
          el(
            "div",
            f.path +
              " · " +
              f.total +
              " Mails · " +
              size(f.bytes) +
              (sizes.get(f.path) > f.bytes
                ? " · mit Unterordnern " + size(sizes.get(f.path))
                : ""),
          ),
        );
    }
    modal("Speicher und Archivierung", p);
  }
  function top(scope=null,back=null) {
    if(!scope?.id)scope=null;
    const p = box(),
      b = bar(),
      get = range(b),
      list = el("div", "", "entries16");
    const children=scope?field(b,"Mit Unterordnern","checkbox"):null;
    if(scope){const account=b.querySelector("select");account.value=String(scope.account_id||0);account.disabled=true;p.append(el("strong",scope.path||scope.name))}
    const status=el("small"),more=btn("Weitere 100",()=>show(last,true));
    const all=btn("Alle Treffer in der Mailansicht",async()=>{
      const v=get(),filters={since:v.from,until:v.to,larger_than_bytes:Math.max(0,v.min-1),volume27:true};
      if(scope)filters.search_profile={accounts:[],archives:[],[children.checked?"trees":"folders"]:[scope.id],trash:"yes"};
      MailComfort.rememberSearchOrigin();
      Object.assign(state,{account:Math.max(0,v.account),localScope:v.account===0,kind:"all",folder:0,tab:"",category:"",query:"",filters,selected:0,title:"Speichertreffer",searchActive:true,searchFolderScope:false});
      state.checked.clear();$("#search").value="";$("#dialog").close();MailNavigation.rememberSearch();await navigate("mail")
    });
    let generation=0,last=false,offset=0,cursor29=null;
    p.append(b,status,list,more,all);
    if(scope&&back)p.append(btn("Zurück zur Speicherübersicht",back));
    b.oninput=()=>{generation++;more.hidden=true;list.replaceChildren();status.textContent="Größte oder Älteste wählen"};
    const show = async (old,append=false) => {
      const v=get(),ticket=++generation;
      last=old;if(!append){offset=0;cursor29=null}
      more.hidden=true;
      const {items:result,more:hasMore}=await api("top",{...v,id:v.account,old,page27:true,cursor29,offset:0,folder:scope?.id||0,children:!!children?.checked});
      if(ticket!==generation)return;
      if(!append)list.replaceChildren();
      cursor29=result.at(-1)||cursor29;offset+=result.length;more.hidden=!hasMore;status.textContent=offset+" Treffer angezeigt";
      for (const m of result)
        list.append(
          btn(
            size(m.size) +
              " · " +
              m.date.slice(0, 10) +
              " · " +
              m.name +
              " · " +
              m.subject,
            () => call("window", { mode: "reader", seed: { id: m.id } }),
          ),
        );
    };
    b.append(
      btn("Größte", () => show(false)),
      btn("Älteste", () => show(true)),
    );
    modal("Nachrichten finden", p);
    return show(false);
  }
  function history(all) {
    const p = box();
    p.append(
      el(
        "small",
        "Letzte 200 Verschiebungen. Nach einer weiteren Änderung bleibt die Mail an ihrem aktuellen Ort.",
      ),
    );
    const batches=new Set();
    for (const x of all.log) {
      if(x.batch&&!x.restored&&!batches.has(x.batch)){
        batches.add(x.batch);
        const count=all.log.filter(v=>v.batch===x.batch&&!v.restored).length;
        p.append(btn("Lauf zurücknehmen · "+count+" Mails",async()=>{
          if(await Planning133.confirmText("Lauf zurücknehmen",count+" Mails in die Ursprungsordner verschieben?","Zurücknehmen")){
            await api("undo17",{batch:x.batch,count});history(await api("summary"));
          }
        }));
      }
      const line = bar();
      line.append(
        el(
          "span",
          x.stamp +
            " UTC · " +
            x.subject +
            " · " +
            [x.source, x.target]
              .map((id) => all.folders.find((f) => f.id === id)?.path || id)
              .join(" → "),
        ),
      );
      if (!x.restored)
        line.append(
          btn("Rückgängig", async () => {
            await api("undo", { id: x.id });
            line.replaceChildren(el("span", "Zurückverschoben · " + x.subject));
          }),
        );
      else line.append("Zurückverschoben");
      p.append(line);
    }
    modal("Archivierungsprotokoll", p);
  }
  function policies(all) {
    const p = box(),
      b = bar(),
      fs = all.folders.filter((f) =>
        ["custom", "sent", "inbox"].includes(f.kind),
      ),
      preview = box();
    if (!fs.length) throw Error("Kein geeigneter Ordner.");
    const folder = field(
      p,
      "Ordner",
      fs.map((f) => [f.id, f.email + " · " + f.path]),
      fs[0].id,
    );
    const days = field(b, "Älter als Tage", "number", 365),
      min = field(b, "Mindestens MiB", "number", 0),
      mode = field(
        b,
        "Ablage",
        [
          ["archive", "Archiv"],
          ["year", "Jahr"],["month","Jahr / Monat"],
          ["sender", "Absender"],
          ["domain", "Domain"],
        ],
        "archive",
      );
    days.min = 1;
    days.max = 36500;
    const auto = field(b, "Stündlich bei laufender App", "checkbox");
    const allowed=field(p,"Kategorien zur Archivierung freigeben · durch Semikolon trennen","text");
    p.append(btn("Dieses Gerät im gemeinsamen Ordner eintragen",async()=>{
      const dir=await pick("directory","Auf beiden PCs denselben Netzwerkordner wählen");
      if(dir)notify("Archivgerät · "+await api("guard17",{folder:+folder.value,dir}));
    }));
    p.append(btn("Auf Zielgerät · Freigabe prüfen",async()=>{
      const dir=await pick("directory","Gemeinsame Archivfreigabe wählen");if(!dir)return;
      const code=await api("probe17",{folder:+folder.value,dir});const q=box();field(q,"Prüfcode · 15 Minuten gültig","text",code);modal("Code am bisherigen Gerät eingeben",q)
    }));
    const proof=field(p,"Prüfcode vom Zielgerät","text");
    const machine=field(p,"Archivgerät an diesen Rechner übergeben · exakter Windows-Name","text");
    p.append(btn("Zuständigkeit übergeben",async()=>{
      const name=machine.value.trim().toUpperCase(),id=+folder.value;
      if(name&&await Planning133.confirmText("Archivgerät wechseln","Automatik hier stoppen und an "+name+" übergeben? Auf dem Zielgerät denselben Netzwerkordner eintragen.","Übergeben")){
       await api("transfer17",{folder:id,code:proof.value.trim(),name,confirmed:true});notify("Zuständig · "+name);
      }
    }));
    const deviceKey = () => "archive16:" + state.root + ":" + folder.value;
    function load() {
      const r = all.rules.find((x) => x.folder === +folder.value);
      allowed.value=(JSON.parse(r?.cats||"null")||[]).join("; ");
      days.value = r?.days || 365;
      min.value = (r?.min || 0) / 1048576;
      mode.value = r?.mode || "archive";
      auto.checked = !!r && localStorage.getItem(deviceKey()) === "yes";
      preview.replaceChildren();
    }
    const custom27=el("details"),panel27=bar();
    custom27.append(el("summary","Vergleichsfristen ändern"),panel27);
    const periods=[90,180,365].map((x,i)=>{const f=field(panel27,"Tage "+(i+1),"number",x);f.min=1;f.max=36500;return f});
    custom27.oninput=()=>preview.replaceChildren();
    folder.onchange = load;
    load();
    b.oninput = () => preview.replaceChildren();
    const read = () => ({
      folder: +folder.value,
      mode: mode.value,
      days: +days.value,
      min: Math.round(+min.value * 1048576),
      auto: auto.checked,allowed:allowed.value.split(";").map(x=>x.trim()).filter(Boolean),
    });
    p.append(
      b,
      el(
        "small",
        "Ungelesene, markierte und angeheftete Mails sowie offene Wiedervorlagen bleiben geschützt. Automatik erfordert denselben UNC-Ordner auf beiden Geräten. Das lokale Jahresarchiv kopiert vollständige Mails ins Profil. Fehlende Originale zuerst offline laden.",
      ),
      custom27,btn("Fristen vergleichen",async()=>{
        const days27=periods.map(f=>+f.value);
        if(new Set(days27).size!==3||!days27.every(x=>Number.isInteger(x)&&x>=1&&x<=36500))throw Error("Drei verschiedene Fristen von 1 bis 36500 Tagen angeben.");
        const args=read(),result=await api("compare26",{...args,days27}),grid=el("div");
        grid.style.cssText="display:grid;grid-template-columns:repeat(auto-fit,minmax(125px,1fr));gap:10px";
        for(const x of result){const col=el("div");col.append(el("strong",x.days+" Tage"),el("p",x.total+" Mails"),el("p","Lokal ≈ "+size(x.local)),el("p","Nachrichten mit Serverbezug ≈ "+size(x.server)),el("p","Servergewinn bei interner Ablage · 0 MiB"));grid.append(col)}
        preview.replaceChildren(grid,el("small","Volumen nach Schutzregeln. Archivieren im selben Postfach gibt keinen Serverplatz frei."))
      }),
      btn("Vorschau", async () => {
        const v = read(),
          plan = await api("plan", v);
        preview.replaceChildren(
          el(
            "strong",
            plan.length +
              " Mails · " +
              size(plan.reduce((a, x) => a + x.size, 0)),
          ),
        );
        if (plan.length)
          preview.append(
            btn("Diese Mails archivieren", async () => {
              await api("apply", { ...v, plan });
              await storage();
            }),
          );
        for (const m of plan)
          preview.append(
            el(
              "span",
              (v.mode==="month"?"Archiv / "+m.date.slice(0,7).replace("-"," / ")+" · ":"")+m.date.slice(0, 10) + " · " + m.sender + " · " + m.subject,
            ),
          );
      }),
      btn("Lokales Jahresarchiv …",()=>vault(read())),preview,
    );
    modal(
      "Archivierung je Ordner",
      p,
      async () => {
        const rule = read(),
          key = deviceKey();
        await api("policy", rule);
        localStorage.setItem(key, rule.auto ? "yes" : "no");
        notify("Regel gespeichert.");
      },
      "Regel speichern",
    );
  }
  async function vault(rule){
    const p=box(),info=el("small","Nur vollständige Originale. Originale bleiben im Postfach. Speicherort im Profil · Jahresarchiv/Jahr. Archiv separat sichern."),out=box();
    const resume="resume18:"+state.root;
    let running=false,paused=false;
    const valid=()=>p.isConnected&&$("#dialog").open&&!state.locked;
    async function run(){
      if(running)return;
      localStorage.setItem(resume,JSON.stringify(rule));running=true;paused=false;let count=0,total=0;
      try{
        while(valid()&&!paused){
          const list=await api("plan",{...rule,local:true});
          if(!list.length)break;
          for(const m of list){
            if(!valid()||paused)break;
            total+=await api("copy17",{...rule,id:m.id,rev:m.filing_revision});
            info.textContent=++count+" geprüft · "+size(total)+" kopiert · Quelle unverändert";
          }
          await new Promise(r=>setTimeout(r,25));
        }
        if(!paused&&valid())localStorage.removeItem(resume);
        info.textContent=(paused?"Pausiert":"Durchlauf beendet")+" · "+count+" geprüft · "+size(total);
        if(valid())await page(0);
      }finally{running=false}
    }
    async function page(id){
      const list=await api("vault17",{...rule,id});
      out.replaceChildren();
      for(const v of list){
        const line=bar();line.append(el("span",v.yr+" · "+v.subject),
          btn("Testweise zurückholen",async()=>{
            const mid=await api("restore17",{id:v.mid});await page(id);
            await call("window",{mode:"reader",seed:{id:mid}});
          }));
        if(v.restored)line.append(btn("Quelle in Papierkorb",async()=>{
          if(await Planning133.confirmText("Quelle verschieben",v.subject+" · Das Original im Postfach wird in den Papierkorb verschoben. Der Server kann weiterhin Speicher berechnen.","Verschieben")){
            await api("clean17",{id:v.mid,confirmed:true,digest:v.digest});await page(id)
          }
        }));
        out.append(line);
      }
      if(id)out.append(btn("Zum Anfang",()=>page(0)));
      if(list.length===50)out.append(btn("Weitere",()=>page(list.at(-1).mid)));
    }
    p.append(info,btn("Kopieren / fortsetzen",run),btn("Pause",()=>paused=true),out);
    const year=field(p,"Jahresarchiv prüfen","number",new Date().getFullYear());
    p.append(btn("Manifest für Gerätewechsel erstellen",async()=>{const file=await api("manifest17",{year:+year.value});info.textContent="Jahresordner mit dieser Datei ins wiederhergestellte Profil kopieren · "+file}),
    btn("Übernommenes Jahresarchiv prüfen",async()=>{
     const y=+year.value;info.textContent="Kopien werden geprüft …";
     const before=await api("migrate17",{year:y});out.replaceChildren();
     info.textContent="Geprüft "+before.ok+" · fehlend "+before.missing+" · beschädigt "+before.bad+" · ohne Zuordnung "+before.mismatch;
     if(before.ok&&!before.missing&&!before.bad&&!before.mismatch)out.append(btn("Geprüftes Jahr "+y+" registrieren",async()=>{await api("migrate17",{year:y,before,confirmed:true});info.textContent="Jahresarchiv registriert."}))
    }));
    p.append(btn("Kopien prüfen",async()=>{
      if(running)return;running=true;paused=false;out.replaceChildren();
      let id=0,count=0,errors=0;const y=+year.value,report=[];
      try{while(valid()&&!paused){
       const batch=await api("audit17",{id,year:y});
       for(const item of batch){id=item.mid;count++;report.push({Pfad:item.path,Status:item.status});if(!item.ok){
        errors++;const restore=btn("Kopie "+id+" aus dem Original erneuern",async()=>{
         await api("repair17",{id:item.mid,confirmed:true});restore.disabled=true;restore.textContent="Erneuert · "+item.mid
        });out.append(restore)
       }}
       info.textContent=y+" · "+count+" geprüft · "+errors+" fehlend oder beschädigt";
       if(batch.length<8){out.append(btn("Prüfbericht im Jahresarchiv speichern",async()=>{const file=await api("report17",{year:y,items:report});info.textContent="Gespeichert · "+file}));break}
      }}finally{running=false}
    }));
    modal("Lokales Jahresarchiv",p);await page(0)
  }
  let offered=false;
  async function resumeArchive(){
    if(offered||state.locked||$("#dialog").open||state.prefs.demo_mode)return;
    const k="resume18:"+state.root, raw=localStorage.getItem(k);
    if(!raw)return;offered=true;
    const rule=JSON.parse(raw),batch=await api("plan",{...rule,local:true});
    if(!batch.length){localStorage.removeItem(k);return}
    if(await Planning133.confirmText("Jahresarchiv fortsetzen",batch.length+(batch.length===50?"+":"")+" ausstehend · Jahresarchiv im Profil öffnen?","Öffnen"))await vault(rule)
  }
  let active = false;
  async function tick() {
    await resumeArchive().catch(console.warn);
    if (active || state.prefs.demo_mode || state.locked || MailFocus.offline())
      return;
    active = true;
    try {
      if (
        localStorage.watch16 === "yes" &&
        state.prefs.sync_enabled !== false &&
        !MailFocus.offline()
      ) {
        for (const a of state.accounts.filter(
          (a) => a.enabled && a.protocol !== "pop3",
        )) {
          try {
            const q = await api("quota", { id: a.id });
            if (
              q.limit &&
              (q.used / q.limit) * 100 >= Number(localStorage.limit16 || 90)
            )
              notify(
                a.email +
                  " · " +
                  Math.round((q.used / q.limit) * 100) +
                  " % Serverspeicher belegt.",
              );
          } catch (e) {
            console.warn("QUOTA", e.message);
          }
        }
      }
      for (const r of await api("rules")) {
        try{
        if (
          localStorage.getItem("archive16:" + state.root + ":" + r.folder) !==
          "yes"
        )
          continue;
        const rule={...r,allowed:JSON.parse(r.cats||"null")||[]};const plan = await api("plan",rule);
        if (plan.length) {
          const latest = await api("rules");
          if (latest.some((x) => JSON.stringify(x) === JSON.stringify(r))) {
            await api("apply", { ...rule, plan, scheduled: true });
            notify(plan.length + " Mails archiviert.");
          }
        }
        }catch(e){if(!state.locked)notify("Automatik angehalten · "+e.message)}
      }
    } catch (e) {
      if (!/gesperrt/i.test(e.message)) notify(e.message);
    } finally {
      active = false;
    }
  }
  function office(parts) {
    const tags = (node, name) =>
      Array.from(node?.getElementsByTagNameNS("*", name) || []);
    const parse = (k) => {
      if (!parts[k]) return null;
      const doc = new DOMParser().parseFromString(parts[k], "application/xml");
      if (doc.doctype || tags(doc, "parsererror").length)
        throw Error("Ungültiges XML");
      return doc;
    };
    const paras = (doc) =>
      tags(doc, "p")
        .map((p) =>
          tags(p, "t")
            .map((x) => x.textContent)
            .join(""),
        )
        .join("\n");
    if (parts["word/document.xml"])
      {
        const doc=parse("word/document.xml"),nodes=tags(doc,"body")[0]?.children||[];
        const blocks=Array.from(nodes,x=>{
          if(x.localName==="tbl")return {table:tags(x,"tr").map(r=>tags(r,"tc").map(paras))};
          return {heading:/heading|überschrift|title/i.test(tags(x,"pStyle")[0]?.getAttribute("w:val")||""),text:tags(x,"t").map(t=>t.textContent).join("")};
        });
        return [{name:"Dokument",blocks,text:paras(doc)}]
      }
    const keys = Object.keys(parts).sort((a, b) =>
      a.localeCompare(b, "en", { numeric: true }),
    );
    const slides = keys.filter((k) => /^ppt\/slides\/slide\d+\.xml$/.test(k));
    const order=(list,rels)=>{const map=new Map(tags(parse(rels),"Relationship").filter(x=>x.getAttribute("TargetMode")!=="External").map(x=>[x.getAttribute("Id"),x.getAttribute("Target")?.split("/").pop()]));
      return list.map(x=>map.get(x.getAttribute("r:id")))};
    const sortFiles=(files,order)=>{const ranks=new Map(order.map((v,i)=>[v,i]));const rank=x=>ranks.get(x.split("/").pop())??Infinity;return files.sort((a,b)=>rank(a)-rank(b))};
    sortFiles(slides,order(tags(parse("ppt/presentation.xml"),"sldId"),"ppt/_rels/presentation.xml.rels"));
    if (slides.length)
      return slides.map((k, i) => ({
        name: "Folie " + (i + 1),
        text: paras(parse(k)),
      }));
    const strings = tags(parse("xl/sharedStrings.xml"), "si").map(
      (x) => x.textContent,
    );
    const rels = tags(parse("xl/_rels/workbook.xml.rels"), "Relationship");
    const names = new Map(
      tags(parse("xl/workbook.xml"), "sheet").map((x) => [
        rels
          .find((r) => r.getAttribute("Id") === x.getAttribute("r:id"))
          ?.getAttribute("Target")
          ?.split("/")
          .pop(),
        x.getAttribute("name"),
      ]),
    );
    const style=parse("xl/styles.xml"),formats=new Map(tags(style,"numFmt").map(x=>[+x.getAttribute("numFmtId"),x.getAttribute("formatCode")||""]));
    const dates=tags(tags(style,"cellXfs")[0],"xf").map(x=>{
      const id=+x.getAttribute("numFmtId");return (id>=14&&id<=17)||id===22||/[dy]/i.test((formats.get(id)||"").replace(/"[^"]*"|\\./g,""))
    });
    const old=/^(1|true)$/.test(tags(parse("xl/workbook.xml"),"workbookPr")[0]?.getAttribute("date1904"));
    function date(v){
      if(!v||!Number.isFinite(+v)||+v<0||+v>2957000)return v;
      const d=new Date(Date.UTC(old?1904:1899,old?0:11,old?1:+v<60?31:30)+Math.round(+v*86400000));
      return d.toLocaleDateString("de-DE",{timeZone:"UTC"})+(+v%1?" "+d.toISOString().slice(11,19):"")
    }
    let cells = 0;
    const result = sortFiles(keys
      .filter((k) => /^xl\/worksheets\/sheet\d+\.xml$/.test(k)),[...names.keys()])
      .map((k, i) => {
        const rows = tags(parse(k), "row").map((row) => {
          const data = [];
          for (const c of tags(row, "c")) {
            const ref = c.getAttribute("r")?.match(/^[A-Z]+/)?.[0],
              col = ref
                ? [...ref].reduce(
                    (n, ch) => n * 26 + ch.charCodeAt(0) - 64,
                    0,
                  ) - 1
                : data.length;
            if (col > 1023) throw Error("Zu viele Spalten");
            const v = tags(c, "v")[0]?.textContent || "",
              t = c.getAttribute("t");
            data[col] =
              t === "s"
                ? strings[+v] || ""
                : t === "inlineStr"
                  ? tags(c, "is")[0]?.textContent || ""
                  : (!t||t==="n")&&dates[+c.getAttribute("s")]?date(v):v;
          }
          cells += data.length;
          if (cells > 300000) throw Error("Zu viele Zellen");
          const values=Array.from(data,x=>x||"");values.number=+row.getAttribute("r");return values;
        });
        return {
          name: names.get(k.split("/").pop()) || "Blatt " + (i + 1),
          rows,
          text: rows.map((r) => r.join("\t")).join("\n"),
        };
      });
    if (!result.length) throw Error("Keine lesbaren Tabellenblätter.");
    return result;
  }
  function showOffice(data, stage, status) {
    const pages = office(data.xml),
      div = el("div", "", "office16"),
      nav = bar(),
      body = el("div");
    const page = field(
      nav,
      "Textvorschau",
      pages.map((x, i) => [i, x.name]),
      0,
    );
    const term=data.query||"",match=v=>term&&String(v).toLocaleLowerCase().includes(term);
    if(term)page.selectedIndex=Math.max(0,pages.findIndex(x=>match(x.text)));
    let target=-1,position=-1;
    const hits=[];
    function strings(p){return p.rows||p.blocks?.flatMap(x=>x.table||[[x.text||""]])||p.text.split("\n").map(v=>[v])}
    const counter=el("small");
    if(term){
      pages.forEach((p,i)=>strings(p).forEach((row,r)=>row.forEach((v,c)=>{
        const str=String(v).toLocaleLowerCase();
        for(let n=str.indexOf(term);n>=0;n=str.indexOf(term,n+term.length))hits.push([i,r,c,n])
      })));
      const go=step=>{if(!hits.length)return;position=(position+step+hits.length)%hits.length;const [i,r]=hits[position];page.selectedIndex=i;target=r;render()};
      nav.append(btn("Voriger Treffer",()=>go(-1)),counter,btn("Nächster Treffer",()=>go(1)));
      if(hits.length){position=0;page.selectedIndex=hits[0][0];target=hits[0][1];
       if(pages.some(x=>x.rows)){
        const jump=el("select");jump.ariaLabel="Excel-Fundstelle";
        for(const [i,r,c] of hits.slice(0,500)){let col="";for(let n=c+1;n;n=Math.floor((n-1)/26))col=String.fromCharCode(65+(n-1)%26)+col;jump.add(new Option(pages[i].name+" · "+col+(pages[i].rows?.[r]?.number||r+1)))}
        jump.onchange=()=>{position=jump.selectedIndex;go(0)};nav.append(jump);nav.sync21=()=>jump.selectedIndex=position<500?position:-1
       }
      }
    }
    function render() {
      const p = pages[page.selectedIndex];
      body.replaceChildren();
      let rowIndex=0,focus=null;
      function address(c,r){let name="";for(c++;c;c=Math.floor((c-1)/26))name=String.fromCharCode(65+(c-1)%26)+name;return name+(p.rows?.[r]?.number||r+1)}
      const mark=(node,v,r=rowIndex++,c=0)=>{
        if(p.rows)node.title=address(c,r);
        if(!match(v))return;
        const text=v.toLocaleLowerCase();node.replaceChildren();let pos=0;
        for(let i=text.indexOf(term);i>=0;i=text.indexOf(term,pos)){
          const m=el("mark",v.slice(i,i+term.length));node.append(v.slice(pos,i),m);pos=i+term.length;
          const hit=hits[position];if(hit&&hit[0]===page.selectedIndex&&hit[1]===r&&hit[2]===c&&hit[3]===i){focus=m;if(p.rows)node.style.boxShadow="inset 0 0 0 2px currentColor";m.style.outline="2px solid currentColor"}
        }node.append(v.slice(pos));
      };
      const table=(rows,offset=0)=>{
        const t=el("table");if(p.rows)rowIndex=offset;
        function add(row,index,head){const r=t.insertRow();row.forEach((v,c)=>{const cell=r.insertCell();cell.textContent=v;
          if(head)Object.assign(cell.style,{position:"sticky",top:"0",background:"Canvas",color:"CanvasText",fontWeight:"600",zIndex:1});
          if(!head||!offset)mark(cell,v,index,c)
        })}
        if(offset)add(p.rows[0],0,true);
        for(const row of rows){add(row,rowIndex,!!p.rows&&!rowIndex);rowIndex++}return t
      };
      if (!p.rows){
        for(const x of p.blocks||p.text.split("\n").map(text=>({text}))){
          if(x.table)body.append(table(x.table));else if(x.text){const line=el(x.heading?"h3":"p",x.text);mark(line,x.text);body.append(line)}
        }
      }
      else {
        let start=target>=0?Math.floor(target/500)*500:term?Math.floor(Math.max(0,p.rows.findIndex(row=>row.some(match)))/500)*500:0;
        function chunk(){
          const nav=bar();nav.append(el("span","Zeilen "+(start+1)+"–"+Math.min(start+500,p.rows.length)+" / "+p.rows.length));
          if(start)nav.append(btn("Vorige Zeilen",()=>{start-=500;chunk()}));
          if(start+500<p.rows.length)nav.append(btn("Weitere Zeilen",()=>{start+=500;chunk()}));
          body.replaceChildren(nav,table(p.rows.slice(start,start+500),start));
        }chunk();
      }
      nav.sync21?.();counter.textContent=hits.length?(position+1)+" / "+hits.length+(p.rows&&position>=0?" · "+address(hits[position][2],hits[position][1]):""):"";
      requestAnimationFrame(()=>focus?.scrollIntoView({block:"center",inline:"center"}));
      status.textContent =
        p.name + " · " + (page.selectedIndex + 1) + " / " + pages.length;
    }
    page.onchange = ()=>{target=-1;position=-1;render()};
    for (const [title, inc] of [
      ["Zurück", -1],
      ["Weiter", 1],
    ])
      nav.append(
        btn(title, () => {
          page.selectedIndex = Math.min(
            pages.length - 1,
            Math.max(0, page.selectedIndex + inc),
          );
          page.onchange();
        }),
      );
    div.append(nav, body);
    stage.replaceChildren(div);
    render();
  }
  let last=Date.now(),cursor=0,busy18=false,next=0;
  for(const name of ["pointerdown","keydown","wheel","pointermove"])window.addEventListener(name,()=>last=Date.now(),{passive:true});
  async function idleIndex(){
    const pref="index17:"+state.root;
    const ready=()=>!state.locked&&!state.busy&&!$("#dialog").open&&Date.now()-last>60000&&localStorage.getItem(pref)==="yes"&&localStorage.getItem(pref+":idle")==="yes";
    if(busy18||Date.now()<next||!ready())return;busy18=true;
    try{
      const batch=await api("files",{account:-1,id:cursor});
      if(!batch.length){cursor=0;next=Date.now()+900000;return}
      const ids=batch.filter(f=>/\.(docx|xlsx|pptx)$/i.test(f.filename)).map(f=>f.id);
      const cached=ids.length?await api("batch17",{ids,query:""}):{};
      for(const f of batch){
        if(!ready())break;
        if(!ids.includes(f.id)||Object.hasOwn(cached,f.id)){cursor=f.id;continue}
        try{
         const item=await api("index17",{id:f.id,query:""});
         if(item.xml&&ready()){
          const content=office(item.xml).map(x=>x.text).join("\n").toLocaleLowerCase();
          if(ready())await api("put17",{id:f.id,digest:item.digest,query:"",content});
         }
        }finally{if(ready())cursor=f.id}
        break
      }
    }finally{busy18=false}
  }
  setInterval(()=>{if(typeof mode!=="undefined"&&mode==="main")idleIndex().catch(()=>next=Date.now()+30000)},10000);
  async function printing(files) {
    if (!files.length || files.length > 30)
      throw Error("Bitte 1 bis 30 Dateien auswählen.");
    const paper = el("article");
    paper.id = "paper16";
    let pixels = 0;
    for (const f of files) {
      const data = await call("previewAttachment", { id: f.id });
      if (data.kind === "review" || data.truncated)
        throw Error("Keine vollständige Druckfreigabe für " + f.filename);
      const add = (node) => {
        const sec = el("section");
        sec.append(el("h3", f.filename), node);
        paper.append(sec);
      };
      if (data.kind === "text") add(el("pre", data.text));
      else if (data.kind === "office")
        for (const page of office(data.xml))
          add(el("pre", page.name + "\n" + page.text));
      else if (data.kind === "image") {
        const img = new Image();
        img.src = "data:" + data.mime + ";base64," + data.data;
        await img.decode();
        pixels += img.naturalWidth * img.naturalHeight;
        if (pixels > 40000000) throw Error("Druckauftrag zu groß.");
        add(img);
      } else if (data.kind === "pdf") {
        const task = await MailDocuments.pdfDocument(data.data);
        task.onPassword = () => task.destroy();
        try {
          const doc = await task.promise;
          for (let i = 1; i <= doc.numPages; i++) {
            const page = await doc.getPage(i),
              viewport = page.getViewport({ scale: 1.5 }),
              canvas = el("canvas");
            pixels += viewport.width * viewport.height;
            if (pixels > 40000000) throw Error("Druckauftrag zu groß.");
            canvas.width = viewport.width;
            canvas.height = viewport.height;
            canvas.style.maxWidth = "100%";
            canvas.style.maxHeight = "95vh";
            await page.render({
              canvasContext: canvas.getContext("2d"),
              viewport,
            }).promise;
            add(canvas);
          }
        } finally {
          await task.destroy();
        }
      } else throw Error("Druckformat nicht unterstützt.");
    }
    document.body.append(paper);
    try {
      window.print();
    } finally {
      paper.remove();
    }
  }
  function files() {
    const p = box(),
      b = bar(),
      get = range(b),
      sender = field(b, "Absender", "search"),
      ext = field(b, "Endung", "text"),
      q = field(p, "Office-Inhalt", "search"),
      status = el("small"),
      out = el("div", "", "entries16");
    const idx=field(p,"Lokalen Office-Index verwenden und aktualisieren","checkbox"),stats=el("small");
    const pref="index17:"+state.root;idx.checked=localStorage.getItem(pref)==="yes";
    const refresh=async()=>{const v=await api("stats17");stats.textContent=v.files+" Inhalte · "+v.refs+" Dateien · "+size(v.bytes)+" Text"};
    idx.onchange=()=>{job++;if(!idx.checked){localStorage.removeItem(pref+":idle");idle.checked=false}localStorage.setItem(pref,idx.checked?"yes":"no")};
    const idle=field(p,"Office-Index bei Inaktivität aktualisieren","checkbox");
    idle.checked=localStorage.getItem(pref+":idle")==="yes";
    idle.onchange=()=>{localStorage.setItem(pref+":idle",idle.checked?"yes":"no");if(idle.checked){idx.checked=true;idx.onchange()}};
    p.append(stats);refresh().catch(console.warn);
    let job = 0;
    async function scan(duplicates,build=false) {
      const own = ++job,
        query = build?"":q.value.trim().toLocaleLowerCase(),
        args = build?{account:-1}:{ ...get(), sender: sender.value, ext: ext.value },
        hashes = new Map();
      let id = 0,
        checked = 0,
        errors = 0,
        hits = 0;
      out.replaceChildren();
      const alive = () => own === job && p.isConnected && $("#dialog").open;
      function row(f) {
        if (++hits <= 300&&query)out.append(btn("Fundstelle · "+f.filename,async()=>{
          const data=await call("previewAttachment",{id:f.id});if(data.kind!=="office")throw Error("Vorschau nicht freigegeben.");
          const wrap=box(),stage=box(),line=el("small");wrap.append(btn("Zur Mail",()=>call("window",{mode:"reader",seed:{id:f.message_id}})),line,stage);
          modal(f.filename,wrap);showOffice({...data,query},stage,line)
        }));
        if (hits <= 300)
          out.append(
            btn(f.filename + " · " + f.sender + " · " + f.subject, () =>
              call("window", { mode: "reader", seed: { id: f.message_id } }),
            ),
          );
      }
      while (alive()) {
        const batch = await api("files", { ...args, id });
        if (!batch.length) break;
        const ids=batch.filter(f=>/\.(docx|xlsx|pptx)$/i.test(f.filename)).map(f=>f.id);
        const cached=!duplicates&&idx.checked&&(query||build)&&ids.length?await api("batch17",{ids,query}):{};
        for (const f of batch) {
          if (!alive()) return;
          id = f.id;
          checked++;
          try {
            if (duplicates) {
              const hash = await api("hash", { id });
              if (!alive()) return;
              const old = hashes.get(hash);
              if (!old) hashes.set(hash, { f });
              else {
                if (!old.group) {
                  old.group = el("details");
                  old.group.append(
                    el("summary", old.f.filename + " · " + size(f.size)),
                  );
                  out.append(old.group);
                  old.group.append(
                    btn(old.f.subject + " · " + old.f.sender, () =>
                      call("window", {
                        mode: "reader",
                        seed: { id: old.f.message_id },
                      }),
                    ),
                  );
                  hits++;
                }
                old.group.append(
                  btn(f.subject + " · " + f.sender, () =>
                    call("window", {
                      mode: "reader",
                      seed: { id: f.message_id },
                    }),
                  ),
                );
              }
            } else if (!query&&!build) row(f);
            else if (/\.(docx|xlsx|pptx)$/i.test(f.filename)) {
              if(idx.checked){
                let item=Object.hasOwn(cached,id)?{hit:cached[id]}:await api("index17",{id,query});
                if(!alive())return;
                if(item.xml){
                  const content=office(item.xml).map(x=>x.text).join("\n").toLocaleLowerCase();
                  item=await api("put17",{id,query,digest:item.digest,content});
                }
                if(!build&&item.hit&&alive())row(f);
                if(build)hits++;
                continue;
              }
              const data = await call("previewAttachment", { id });
              if (data.kind !== "office") errors++;
              else if (
                office(data.xml).some((x) =>
                  x.text.toLocaleLowerCase().includes(query),
                )
              )
                row(f);
            }
          } catch {
            errors++;
          }
          if (own === job && (checked%20===0||errors>0))
            status.textContent =
              checked +
              " geprüft · " +
              hits +
              " Treffer · " +
              errors +
              " übersprungen";
        }
        if(alive()&&idx.checked){status.textContent=checked+" geprüft · "+hits+" Treffer · "+errors+" übersprungen";await refresh()}
        if (batch.length < 200) break;
        await new Promise((r) => setTimeout(r, 10));
      }
      if (alive())
        status.textContent =
          "Fertig · " +
          checked +
          " geprüft · " +
          hits +
          " Treffer · " +
          errors +
          " übersprungen";
    }
    b.append(
      btn("Suchen", () => scan(false)),
      btn("Index fortsetzen",()=>{idx.checked=true;idx.onchange();return scan(false,true)}),
      btn("Index neu aufbauen",async()=>{job++;await api("clear17");idx.checked=true;idx.onchange();return scan(false,true)}),
      btn("Index löschen",async()=>{idx.checked=false;idx.onchange();await api("clear17");out.replaceChildren();await refresh();status.textContent="Index gelöscht"}),
      btn("Identische Dateien", () => scan(true)),
      btn("Stopp", () => {
        job++;
        status.textContent = "Angehalten";
      }),
    );
    p.append(
      b,
      el(
        "small",
        "Lokal verfügbare Dateien. Suche zeigt bis zu 300 Treffer. Duplikate nach Dateiinhalt, unabhängig vom Suchtext.",
      ),
      status,
      out,
    );
    modal("Erweiterte Anhangssuche", p);
  }
  async function sheet(file,choose) {
    if (file.size > 8000000) throw Error("Maximal 8 MB");
    const bytes = new Uint8Array(await file.arrayBuffer());
    let raw = "";
    for (let i = 0; i < bytes.length; i += 8192)
      raw += String.fromCharCode(...bytes.slice(i, i + 8192));
    const csv = /\.csv$/i.test(file.name),
      res = await api("sheet", {
        data: btoa(raw),
        csv,
        semicolon: raw.split(/\r?\n/)[0].includes(";"),
      });
    const sheets=csv?[{name:file.name,rows:res}]:office(res);
    if(choose){
      const p=box(),page=field(p,"Tabelle",sheets.map((v,i)=>[i,v.name]),0),header=field(p,"Kopfzeile","number",1),columns=box(),sample=el("pre");
      header.min=1;sample.style.overflow="auto";
      function draw(){
        const rows=sheets[+page.value].rows,h=rows[+header.value-1]||[];
        columns.replaceChildren();for(const [i,name] of h.entries())field(columns,"Spalte "+(i+1),"text",name);
        sample.textContent=rows.slice(+header.value,+header.value+5).map(r=>r.join(" · ")).join("\n");
      }
      p.append(columns,sample,el("small","Eine Spalte E-Mail nennen. Weitere Namen entsprechen den Platzhaltern. Leere Spaltennamen überspringen die Spalte."));
      const line=field(p,"Zeile korrigieren","number",2),cells=box();line.min=1;let changed=false;
      const history=[],status=el("small"),undo=btn("Rückgängig",()=>{
        const h=history.pop();if(!h)return;
        if(page.value!==h.page){page.value=h.page;draw()}
        line.value=h.line;h.row[h.i]=h.value;editLine();validate()
      });
      function validate(){
        const data=sheets[+page.value].rows;
        sample.textContent=data.slice(+header.value,+header.value+5).map(row=>row.join(" · ")).join("\n");
        const h=history.at(-1);undo.disabled=!h;undo.querySelector(".txt").textContent=h?"Rückgängig · Zeile "+h.line+" · "+(h.value||"(leer)"):"Rückgängig";
        try{
          const fields=[...columns.querySelectorAll("input")].map(x=>x.value.trim());
          const used=fields.filter(Boolean).map(x=>x.toLowerCase());
          if(new Set(used).size!==used.length)throw Error("Doppelte Platzhalter prüfen");
          const list=parseSheet([fields,...data.slice(+header.value)].map(r=>fields.flatMap((f,i)=>f?[r[i]||""]:[])),+header.value);
          status.textContent=list.length+" Adressen geprüft · "+used.join(", ")
        }catch(e){status.textContent=e.message.slice(0,400)}
      }
      columns.onchange=validate;
      function editLine(){
       cells.replaceChildren();const data=sheets[+page.value].rows,r=data[+line.value-1],head=data[+header.value-1];
       if(!r||!head||+line.value<=+header.value)return;
       head.forEach((v,i)=>{const cell=field(cells,v||"Spalte "+(i+1),"text",r[i]||"");cell.onchange=()=>{
        if((r[i]??"")===cell.value)return;
        history.push({page:page.value,line:line.value,row:r,i,value:r[i]??""});if(history.length>10)history.shift();
        r[i]=cell.value;changed=true;validate()
       }})
      }
      p.append(cells,undo,status,btn("Arbeitskopie als CSV speichern",async()=>{
        const quote=v=>{let x=String(v??"");if(/^[\s]*[=+@-]/.test(x))x="'"+x;return '"'+x.replaceAll('"','""')+'"'};
        const data=sheets[+page.value].rows.map(r=>Array.from(r,quote).join(";")).join("\r\n");
        await api("export21",{kind:"csv",text:data})
      }));
      line.oninput=editLine;page.onchange=header.oninput=()=>{draw();line.value=+header.value+1;editLine();validate()};draw();editLine();validate();
      modal("Serienmail · Datenquelle",p,()=>{
        const fields=[...columns.querySelectorAll("input")].map(x=>x.value.trim());
        const rows=sheets[+page.value].rows.slice(+header.value);
        choose(parseSheet([fields,...rows].map(r=>fields.flatMap((f,i)=>f?[r[i]||""]:[])),+header.value));
      },"Vorschau");return
    }
    return parseSheet(sheets[0].rows,1);
  }
  function parseSheet(source,offset){
    const [head,...rows]=source;
    if (!head || rows.length > 5000)
      throw Error("Erstes Blatt mit maximal 5000 Adressen erforderlich.");
    const fields = head.map((v) => v.trim().toLowerCase());
    const index = fields.findIndex((x) =>
      ["email", "e-mail", "mail"].includes(x),
    );
    if (
      index < 0 ||
      fields.includes("") ||
      new Set(fields).size !== fields.length
    )
      throw Error(
        "Eindeutige Spaltennamen einschließlich E-Mail erforderlich.",
      );
    const byAddress=new Map(),errors=[];
    rows.forEach((r,i)=>{
     if(!r.some(Boolean))return;
     const email=(r[index]||"").trim().toLowerCase(),line=i+offset+1;
     if(!/^[^\s,;<>@]+@[^\s,;<>@]+$/.test(email))errors.push("Ungültige Adresse in Zeile "+line);
     else{if(!byAddress.has(email))byAddress.set(email,[]);byAddress.get(email).push(line)}
    });
    for(const [email,lines] of byAddress)if(lines.length>1)errors.push(email+" doppelt in Zeilen "+lines.join(", "));
    if(errors.length)throw Error(errors.join(" · "));
    const seen = new Set();
    return rows
      .map((r, i) => {
        if(!r.some(Boolean))return null;
        const email = (r[index] || "").trim();
        if (
          !/^[^\s,;<>@]+@[^\s,;<>@]+$/.test(email) ||
          seen.has(email.toLowerCase())
        )
          throw Error("Adresse ungültig oder doppelt, Zeile " + (i + offset + 1));
        seen.add(email.toLowerCase());
        const values = Object.fromEntries(
          fields.map((k, j) => [k, (r[j] || "").replace(/[\r\n]/g, " ")]),
        );
        return { email, name: values.name || "", values,line:i+offset+1 };
      }).filter(Boolean);
  }
  const prefs = () => state.prefs.options134 || {};
  async function update(key, value) {
    const v = { ...prefs(), [key]: value };
    await call("setting", { key: "options134", value: v });
    state.prefs.options134 = v;
  }
  function options(data, editor, changed) {
    const p = box(),
      dsn = field(
        p,
        "Zustellbestätigung über SMTP anfordern, falls verfügbar",
        "checkbox",
      ),
      exp = field(p, "Ablauf (Ortszeit)", "datetime-local"),
      mark = field(p, "Abgelaufene Mails durchstreichen", "checkbox");
    dsn.checked = !!data.delivery16;
    mark.checked = localStorage.expired16 !== "off";
    if (data.expires16) {
      const d = new Date(data.expires16);
      exp.value = new Date(+d - d.getTimezoneOffset() * 60000)
        .toISOString()
        .slice(0, 16);
    }
    const papers = prefs().papers16 || [],
      which = field(p, "Briefpapier", [
        ["", "Neues Briefpapier"],
        ...papers.map((v, i) => [i, v.name]),
      ]),
      name = field(p, "Vorlagenname", "text"),
      head = field(p, "Kopfzeile", "textarea"),
      foot = field(p, "Fußzeile", "textarea"),
      logo = field(p, "Lokales Logo (PNG oder JPEG, bis 128 KiB)", "file");
    logo.accept = "image/png,image/jpeg";
    let image = "";
    which.onchange = () => {
      const v = papers[which.value];
      name.value = v?.name || "";
      head.value = v?.head || "";
      foot.value = v?.foot || "";
      image = v?.image || "";
      logo.value = "";
    };
    async function read() {
      if (logo.files.length) {
        const file = logo.files[0];
        if (!/^image\/(png|jpeg)$/.test(file.type) || file.size > 131072)
          throw Error("Logo zu groß oder ungültig.");
        image = await new Promise((ok, no) => {
          const reader = new FileReader();
          reader.onload = () => ok(reader.result);
          reader.onerror = no;
          reader.readAsDataURL(file);
        });
      }
      return {
        name: name.value.trim(),
        head: head.value,
        foot: foot.value,
        image,
      };
    }
    p.append(
      btn("Vorlage speichern", async () => {
        const item = await read();
        if (!item.name) throw Error("Name fehlt.");
        const saved = papers.filter((v) => v.name !== item.name);
        saved.push(item);
        await update("papers16", saved);
        notify("Vorlage gespeichert.");
      }),
    );
    const use = field(
      p,
      "Briefpapier in diese Nachricht einsetzen",
      "checkbox",
    );
    modal("Versandoptionen", p, async () => {
      const v = await read();
      data.delivery16 = dsn.checked;
      data.expires16 = exp.value ? new Date(exp.value).toISOString() : "";
      localStorage.expired16 = mark.checked ? "on" : "off";
      if (use.checked) {
        const header = el("div", v.head),
          footer = el("div", v.foot);
        if (/^data:image\/(png|jpeg);base64,/.test(v.image)) {
          const img = new Image();
          img.src = v.image;
          img.width = 120;
          header.prepend(img);
        }
        editor.prepend(header);
        editor.append(footer);
      }
      changed();
    });
  }
  async function contacts(c) {
    const people = await call("organizer", {
        table: "contacts",
        summary: true,
      }),
      p = box(),
      list = el("div", "", "entries16"),
      search = field(p, "Weitere Kontakte suchen", "search"),
      links = prefs().links16 || {},
      ids = new Set(links[c.id] || []);
    function draw() {
      list.replaceChildren();
      let count = 0;
      for (const x of people) {
        if (x.id === c.id) continue;
        const line = [x.name, x.email, x.work_email, x.home_email, x.phone]
          .filter(Boolean)
          .join(" · ");
        if (
          !ids.has(x.id) &&
          (!line.toLowerCase().includes(search.value.toLowerCase()) ||
            count++ >= 100)
        )
          continue;
        const check = field(list, line, "checkbox");
        check.checked = ids.has(x.id);
        check.onchange = () =>
          check.checked ? ids.add(x.id) : ids.delete(x.id);
      }
    }
    search.oninput = draw;
    draw();
    p.append(list);
    modal("Verknüpfungen · " + c.name, p, async () => {
      const next = { ...links, [c.id]: [...ids] };
      for (const id of new Set([...(links[c.id] || []), ...ids])) {
        const a = new Set(next[id]);
        if (ids.has(id)) a.add(c.id);
        else a.delete(c.id);
        next[id] = [...a];
      }
      await update("links16", next);
      await Forms.section("contacts");
    });
  }
  function mail(to, subject, text, account = state.account) {
    return call("window", {
      mode: "compose",
      seed: { type: "new", account, to, subject, text },
    });
  }
  function counter(info, m,ref) {
    const p = box(),
      start = field(p, "Alternativtermin (Ortszeit)", "datetime-local");
    start.required = true;
    const duration=field(p,"Dauer in Minuten","number",60),ics=field(p,"Als Kalenderantwort senden","checkbox");
    const original=info.rule18?field(p,"Nur dieses ursprüngliche Vorkommen · Datum laut Einladung","date"):null;
    if(original)original.required=true;
    duration.min=1;duration.max=10080;ics.checked=!!ref;ics.disabled=!ref;
    modal(
      "Neuen Zeitpunkt vorschlagen",
      p,
      () => {
        const d = new Date(start.value);
        if(ics.checked)return call("window",{mode:"compose",seed:{type:"new",account:m.account_id,to:info.organizer,pgp:m.pgp_kind==="encrypt"?"encrypt":"",subject:"Alternativtermin · "+info.title,text:info.title+" · "+d.toLocaleString()+" · "+Intl.DateTimeFormat().resolvedOptions().timeZone,calendar:{...ref,method:"COUNTER",slot18:original?original.value.replaceAll("-","")+info.start18.slice(8):"",status:"TENTATIVE",start:d.toISOString(),end:new Date(+d+60000*Number(duration.value)).toISOString()}}});
        return mail(
          info.organizer,
          "[Sioni Termin " + d.toISOString() + "] " + info.title,
          "Mein Vorschlag für " +
            info.title +
            " · " +
            d.toLocaleString() +
            " (" +
            Intl.DateTimeFormat().resolvedOptions().timeZone +
            ")",
          m.account_id,
        );
      },
      "Entwurf öffnen",
    );
  }
  function task(t, right) {
    const p = box(),
      x = field(
        p,
        "Fortschritt",
        "range",
        t.done ? 100 : prefs().percent16?.[t.id] || 0,
      ),
      v = el("span");
    x.min = 0;
    x.max = 100;
    x.disabled = !!(t.done || t.task_readonly);
    x.oninput = () => (v.textContent = x.value + " %");
    x.oninput();
    x.onchange = wrap(() =>
      update("percent16", { ...prefs().percent16, [t.id]: +x.value }),
    );
    p.append(v);
    right.append(p);
    const source = prefs().source16?.[t.id];
    if (source)
      p.append(
        btn("Status zurückmelden", () =>
          report(
            source.email,
            source.id,
            t.title,
            t.done ? "Erledigt" : "Übernommen",
            x.value,source.ref,
          ),
        ),
      );
  }
  function report(to, id, title, status, percent,ref="") {
    return mail(
      to,
      "[Sioni Status " + id + " " + status + " " + percent + (ref?" "+ref:"")+ "] " + title,
      status + " · " + percent + " % · " + title,
    );
  }
  function reply(meta, m) {
    const subject = m.subject || "",
      request = subject.match(/^\[Sioni Task (\d+)(?: ([a-f0-9-]{36}))?\] (.+)$/),
      response = subject.match(
        /^\[Sioni Status (\d+) (Übernommen|Erledigt|Abgelehnt) (\d{1,3})(?: ([a-f0-9-]{36}))?\]/,
      ),
      proposal = subject.match(/^\[Sioni Termin ([0-9T:Z.\-]+)\] (.+)$/);
    if (m.folder_kind === "sent") return;
    if (proposal && Number.isFinite(Date.parse(proposal[1]))) {
      const d = new Date(proposal[1]);
      meta.append(
        btn("Vorschlag prüfen · " + d.toLocaleString(), () =>
          Forms.item("events", 0, {
            title: proposal[2],
            start: new Date(+d - d.getTimezoneOffset() * 60000)
              .toISOString()
              .slice(0, 16),
            ...CalendarBooks.target(),
          }),
        ),
      );
    }
    if (request) {
      const [, id, ref, title] = request;
      meta.append(
        btn("Aufgabe übernehmen", async () => {
          const old = Object.entries(prefs().source16 || {}).find(
            ([, v]) => v.mid === m.id,
          );
          if (!old) {
            const tid = await call("saveItem", {
              table: "tasks",
              data: { title, source_message: m.id, priority: 1, done: 0 },
            });
            await update("source16", {
              ...prefs().source16,
              [tid]: { mid: m.id, id,ref, email: m.sender },
            });
          }
          await report(m.sender, id, title, "Übernommen", 0,ref);
        }),
        btn("Ablehnen", () => report(m.sender, id, title, "Abgelehnt", 0,ref)),
      );
    }
    if (response) {
      const [, id, status, percent,ref] = response,
        a = prefs().assignments?.[id];
      if(!a)return;
      const stamp=Date.parse(m.date)||0,key=m.message_id||String(m.id);
      const why=a.email.toLowerCase()!==m.sender.toLowerCase()?"Abweichender Absender":!a.ref||ref!==a.ref?"Nachrichtenbezug fehlt":a.seen?.includes(key)?"Bereits übernommen":!stamp||stamp<=a.last?"Veraltete Rückmeldung":+percent>100||status==="Erledigt"&&+percent!==100?"Ungültiger Fortschritt":"";
      if(why){meta.append(el("small",why+" · Status unverändert"));return}
      meta.append(
        btn(
          "Rückmeldung übernehmen · " + status + " " + percent + " %",
          async () => {
            if(!await Planning133.confirmText("Aufgabenstatus",m.sender+" · "+status+" · "+percent+" % · Absender nicht verifiziert","Übernehmen"))return;
            if(prefs().assignments?.[id]!==a)throw Error("Aufgabe inzwischen geändert.");
            await update("assignments", {
              ...prefs().assignments,
              [id]: { ...a, status,last:stamp,seen:[...(a.seen||[]).slice(-49),key] },
            });
            await update("percent16", { ...prefs().percent16, [id]: +percent });
            notify("Status gespeichert.");
          },
        ),
      );
    }
  }
  return {
    resumeArchive,
    top,storage,
    files,
    printing,
    showOffice,
    office,
    sheet,
    options,
    contacts,
    task,
    tick,
    counter,
    reply,
  };
})();
