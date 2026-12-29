"use strict";
const CalendarShare = (() => {
  let data={shares:[],group:"Privat",revision:0}, running=false, nextFetch=0, rerun=false, forceAgain=false, fetchAgain=false;
  let transportIssue="", viewGroup="Alle";
  const colors=["#54c4aa","#c29cef","#efb571","#80c4e7","#e792ad","#a4c47b"];
  const ink=id=>colors[(id-1)%colors.length];
  const elem=(tag,cls,text)=>{const e=document.createElement(tag);if(cls)e.className=cls;if(text!==undefined)e.textContent=text;return e;};
  const incoming=()=>data.shares.filter(x=>x.side==="reader" && x.phase==="active");
  const shown=()=>incoming().filter(x=>viewGroup==="Alle" || x.spec.group===viewGroup);
  const color=id=>id<0?ink(-id):"#72aafb";
  const localDate=d=>d.toLocaleDateString(I18n.locale,{day:"2-digit",month:"2-digit",year:"numeric"});
  const startDay=s=>new Date(s+"T00:00:00");
  function daysAfter(d,n){const x=new Date(d);x.setDate(x.getDate()+n);return x;}
  function period(kind,date) {
    const d=startDay(date); let a=d,b=daysAfter(d,1);
    if (kind==="Woche"){a=daysAfter(d,-((d.getDay()+6)%7));b=daysAfter(a,7);}
    if (kind==="Monat"){a=new Date(d.getFullYear(),d.getMonth(),1);b=new Date(d.getFullYear(),d.getMonth()+1,1);}
    return kind==="laufend"?{period:kind,from:"",until:""}:{period:kind,from:Planner.iso(a),until:Planner.iso(b)};
  }
  function scopeText(spec){
    if(spec.period==="laufend")return I18n.translate("Fortlaufend");
    const a=startDay(spec.from),b=daysAfter(startDay(spec.until),-1);
    return spec.period==="Tag"?localDate(a):localDate(a)+" – "+localDate(b);
  }
  function label(x) {
    const c=x.spec.calendar==="Mein Kalender"?"":(" · "+x.spec.calendar);
    const name=x.contact_name || x.peer;
    const ambiguous=data.shares.some(o=>o.peer!==x.peer && o.contact_name===name);
    return name+(ambiguous?" ("+x.peer+")":"")+c;
  }
  async function load(){
    const result=await call("shareStatus");
    if(result.revision<data.revision)return false;
    const changed=result.revision!==data.revision;
    data=result;
    if(!incoming().some(x=>x.spec.group===viewGroup))viewGroup="Alle";
    return changed;
  }
  function repaint(){if(mode==="main" && state.page==="events")return Forms.section("events");}
  async function exportWork(work=null){
    work ||= await call("shareWork");if(!work.jobs.length)return false;
    let prepared=false;
    const records=await call("organizer",{table:"events"});
    const cache=new Map();
    for(const job of work.jobs) {
      const k=JSON.stringify([job.source,job.spec.period,job.spec.from,job.spec.until]);
      try{
        if(!cache.has(k)) cache.set(k,Planner.project(records.filter(r=>job.source<0 ? r.local_calendar===-job.source && !r.dav_source : (r.dav_source || 0)===job.source && !r.local_calendar),job.spec));
        const wire=await cache.get(k);
        prepared=await call("sharePublish",{id:job.id,revision:work.revision,records:wire.records,extent:wire.extent}) || prepared;
      }catch(e){await call("shareProblem",{id:job.id,message:String(e.message || e)});}
    }
    return prepared;
  }
  function tick(force=false,fetchNow=false) {
    if (AppLock.locked) return Promise.resolve();
    if(mode!=="main")return Promise.resolve();
    if(running){
      if(force || fetchNow){rerun=true;forceAgain ||= force;fetchAgain ||= fetchNow;}
      return running;
    }
    running=(async()=>{
      let send=force,fetch=fetchNow;
      do {
        rerun=forceAgain=fetchAgain=false;
        await pump(send,fetch);
        send=forceAgain;fetch=fetchAgain;
      } while(rerun);
    })().finally(()=>{running=null;});
    return running;
  }
  async function pump(force,fetchNow) {
      const before=data.revision, oldIssue=transportIssue;
      await load();
      const enabled=state.prefs.sync_enabled!==false, open=state.page==="events";
      if(!state.prefs.demo_mode && (force || enabled) && (open || data.shares.length)) {
        const fetch=(fetchNow || Date.now()>=nextFetch) && (!state.busy || force);
        if(fetch)nextFetch=Date.now()+30000;
        const prepared=data.shares.some(x=>x.side==="owner" && x.phase==="active") && await exportWork();
        if(fetch || force || prepared || data.shares.some(x=>x.queued)) {
          const result=await call("shareTick",{force,fetch,open});
          if(fetch)transportIssue=(result.issues || []).join(" · ");
          // An acceptance can have arrived during this fetch; publish on the same pass.
          const more=await call("shareWork");
          if(more.jobs.length){await exportWork(more);await call("shareTick",{force:false,fetch:false});}
          await load();
        }
      }
      if(data.revision!==before || oldIssue!==transportIssue)await repaint();
      if(force && transportIssue && open)notify(transportIssue);
  }
  function start(){
    setTimeout(()=>tick().catch(showError),2600);
    setInterval(()=>tick().catch(showError),8000);
    window.addEventListener("online",()=>tick(false,true).catch(showError));
  }
  let changeTimer;
  function localChanged() {
    if(mode!=="main" || state.prefs.sync_enabled===false || !data.shares.some(x=>x.side==="owner" && x.phase==="active"))return;
    clearTimeout(changeTimer);
    changeTimer=setTimeout(()=>tick().catch(showError),150);
  }
  function openCalendar(){nextFetch=0;tick(false,true).catch(showError);}
  async function changed(sync=true) {
    await load();await repaint();
    if(sync && mode==="main")tick(true,false).catch(showError);
    else if(sync)await call("shareTick",{force:true,fetch:false});
  }
  async function act(id,op,value=false) {
    await call("shareChange",{id,op,visible:value});await changed(op!=="visibility");
    if(op==="accept")notify(I18n.translate("Kalender verbunden. Die ersten Termine werden angefordert."));
  }
  async function invite(prefill=null){
    await load();const accounts=state.accounts.filter(a=>a.enabled);
    if(!accounts.length){
      const body=modal(I18n.translate("Kalender freigeben"),I18n.html("<p>Für die Einladung brauchst du ein aktives E-Mail-Postfach in Sioni.</p>"));
      body.append(button(I18n.translate("Postfach einrichten"),"mail",()=>{formDone();return Forms.account();}));return;
    }
    const today=Planner.selectedDate();
    const form=elem("div","share-form");
    function field(title,node){node.setAttribute("aria-label",title);const l=elem("label","field",title);l.append(node);form.append(l);return node;}
    function select(title,options,value){const el=elem("select");
      options.forEach(([v,t])=>el.add(new Option(t,v)));el.value=String(value);return field(title,el);}
    const peer=field(I18n.translate("Person"),elem("input"));peer.type="email";peer.required=true;peer.placeholder=I18n.translate("Name oder E-Mail-Adresse");peer.autocomplete="off";peer.setAttribute("list","share-contacts");
    const options=elem("datalist");options.id="share-contacts";form.append(options);
    const contacts=await call("contactDirectory");for(const c of contacts)options.append(new Option(c.name || c.email,c.email));
    if(prefill?.peer)peer.value=prefill.peer;
    const group=select(I18n.translate("Gruppe"),[["Privat",I18n.translate("Privat")],["Arbeit",I18n.translate("Arbeit")]],prefill?.spec?.group || data.group);
    await CalendarBooks.load();
    const sources=[...CalendarBooks.local().map(c=>({id:-c.id,name:c.name})),...(state.davSources || []).filter(x=>x.kind==="events" && !x.ms_calendar)];
    const source=sources.length?select(I18n.translate("Welchen Kalender möchtest du teilen?"),[[0,I18n.translate("Mein Kalender")],...sources.map(x=>[x.id,x.name])],0):null;
    const duration=select(I18n.translate("Zeitraum"),Object.keys({laufend:0,Tag:0,Woche:0,Monat:0}).map(k=>[k,k==="laufend"?I18n.translate("Fortlaufend · auch künftige Termine"):I18n.translate(k)+" · "+scopeText(period(k,today))]),"laufend");
    const selected=accounts.find(a=>a.id===(prefill?.account || state.account)) || accounts[0];
    const sender=accounts.length>1?select(I18n.translate("Einladung senden über"),accounts.map(a=>[a.id,a.email]),selected.id):null;
    const info=elem("p","share-rights");info.innerHTML=icon("lock");info.append(document.createTextNode(I18n.translate("Nur lesen · Die Person sieht Titel, Uhrzeit und Ort. Als privat gekennzeichnete Termine erscheinen als „Gebucht“.")));
    form.append(info);
    modal(I18n.translate("Kalender freigeben"),form,async()=>{
      const spec={...period(duration.value,today),group:group.value,calendar:"Mein Kalender"};
      await call("shareInvite",{account:sender?+sender.value:selected.id,peer:peer.value.trim(),source:source?+source.value:0,spec});
      await changed();notify(I18n.translate("Einladung zum Versand vorgemerkt."));
    },I18n.translate("Einladung senden"));
    peer.focus();
  }
  function statusText(x){
    if(x.problem)return x.problem;
    if(x.phase==="ended")return I18n.translate("Beendet · Benachrichtigung wird zugestellt");
    if(x.phase==="offered")return x.queued?I18n.translate("Einladung wartet auf Versand"):I18n.translate("Eingeladen · Antwort steht aus");
    if(x.phase==="pending")return I18n.translate("Einladung erhalten");
    if(x.phase==="joining")return I18n.translate("Verbunden · erster Abgleich steht aus");
    if(x.queued)return I18n.translate("Änderungen warten auf Versand");
    return x.stamp?I18n.translate("Letzter Abgleich ")+dateTime(x.stamp*1000):I18n.translate("Verbunden");
  }
  async function manage(){
    await load();
    const body=elem("div","share-management");
    for(const [side,title] of [["reader",I18n.translate("Mit mir geteilt")],["owner",I18n.translate("Von mir freigegeben")]]){
      const shares=data.shares.filter(s=>s.side===side);
      if(!shares.length)continue;
      body.append(elem("h3","",title));
      for(const x of shares){
        const row=elem("div","share-person");const text=elem("div");
        text.append(elem("strong","",label(x)),elem("small","",(x.contact_name?x.peer+" · ":"")+x.spec.group+" · "+scopeText(x.spec)+I18n.translate(" · Nur lesen")),elem("small",x.problem?"calendar-issue":"",statusText(x)));row.append(text);
        if(x.phase==="pending")row.append(button(I18n.translate("Verbinden"),"link",async()=>{await act(x.id,"accept");await manage();},"primary"));
        if(side==="reader" && x.phase==="active" && !data.shares.some(o=>o.side==="owner" && o.peer===x.peer && o.phase!=="ended"))
          row.append(button(I18n.translate("Meinen Kalender teilen"),"share_calendar",()=>invite(x)));
        if(x.phase!=="ended"){
          const verb=x.phase==="pending"?I18n.translate("Ablehnen"):side==="owner"?I18n.translate("Widerrufen"):I18n.translate("Trennen");
          row.append(button(verb,"close",()=>confirmBox(verb,side==="owner"?tr("Die Freigabe für {person} beenden? Beim nächsten Abgleich entfernt Sioni die Termine aus dem Kalender der Person.", {person:x.peer}):tr("Die Kalenderverbindung zu {person} entfernen?", {person:x.peer}),async()=>{await act(x.id,"end");},verb)));
        }
        body.append(row);
      }
    }
    if(!data.shares.length)body.append(elem("p","",I18n.translate("Du hast noch keine Kalenderfreigaben.")));
    modal(I18n.translate("Kalenderfreigaben"),body);
  }
  async function header(head) {
    const first=head.querySelector("button");
    const share=button(I18n.translate("Kalender freigeben"),"share_calendar",invite);
    const manageButton=button(I18n.translate("Freigaben"),"contacts",manage);
    manageButton.hidden=!data.shares.length;
    head.insertBefore(share,first);head.insertBefore(manageButton,first);
    const sync=ib(I18n.translate("Kalender jetzt abgleichen"),"refresh",async()=>{
      sync.disabled=true;sync.setAttribute("aria-busy","true");
      try {
        await tick(true,true);
        if((state.davSources||[]).some(c=>c.kind==="events")){
          await Forms.syncCollections(0,"events");
          if(state.page==="events")await Forms.section("events");
        }
      } finally {sync.disabled=false;sync.removeAttribute("aria-busy");}
    });head.insertBefore(sync,first);
    await load();
    if(head.isConnected)manageButton.hidden=!data.shares.length;
  }
  function picker(view,render) {
    for(const x of data.shares.filter(x=>x.side==="reader" && x.phase==="pending")) {
      const box=elem("div","calendar-invite");
      box.append(elem("span","",x.peer+I18n.translate(" teilt einen Kalender mit dir · ")+x.spec.group+" · "+scopeText(x.spec)),button(I18n.translate("Verbinden"),"link",()=>act(x.id,"accept"),"primary"),button(I18n.translate("Details"),"info",manage));view.append(box);
    }
    const waiting=data.shares.find(x=>x.problem || x.phase==="joining");
    if(transportIssue || waiting) {
      const p=elem("div","share-connection-note");
      p.append(elem("span","",transportIssue || label(waiting)+" · "+statusText(waiting)),button(I18n.translate("Details"),"info",manage));view.append(p);
    }
    if(new Set(incoming().map(x=>x.spec.group)).size>1){
      const groups=elem("select","calendar-group-filter");groups.ariaLabel=I18n.translate("Freigabegruppe anzeigen");
      for(const [v,title] of [["Alle",I18n.translate("Alle Freigabegruppen")],["Privat",I18n.translate("Privat")],["Arbeit",I18n.translate("Arbeit")]])groups.add(new Option(title,v));
      groups.value=viewGroup;groups.onchange=wrap(()=>{viewGroup=groups.value;return render();});view.append(groups);
    }
  }
  function markConflicts(items){
    const busy=items.filter(x=>x.busy && x.end>x.begin).sort((a,b)=>a.begin-b.begin);
    // In each pass the two best bounds belong to different calendars.
    function sweep(ordered,backwards) {
      let first=null,second=null;
      for(const row of ordered){
        const owner=row.calendarKey??(row.shared?row.sourceId:0);
        const other=first?.owner===owner?second:first;
        if(other && (backwards?other.bound<row.end:other.bound>row.begin))row.conflict=true;
        const bound=backwards?row.begin:row.end;
        const better=(a,b)=>!b || (backwards?a<b.bound:a>b.bound);
        if(first?.owner===owner){if(better(bound,first))first={owner,bound};}
        else if(better(bound,first)){second=first;first={owner,bound};}
        else if(better(bound,second)){second={owner,bound};}
      }
    }
    sweep(busy,false);sweep(busy.reverse(),true);
  }
  function checkEditor(box,id){
    if(!shown().some(x=>x.visible))return;
    const hint=elem("p","share-conflict");hint.hidden=true;hint.setAttribute("role","status");
    const end=box.querySelector("#i-end");
    end.closest(".fields2").after(hint);
    let seq=0;
    async function check(){
      const request=++seq,all=box.querySelector("#i-all_day").checked;
      const first=box.querySelector("#i-start").value,finish=end.value;
      hint.hidden=true;if(!first)return;
      const a=all?startDay(first.slice(0,10)):new Date(first);
      let b=finish?(all?startDay(finish.slice(0,10)):new Date(finish)):new Date(+a);
      if(all && b<=a)b=daysAfter(a,1);
      if(b<=a)return;
      const {items}=await Planner.occurrences(Planner.iso(a),Planner.iso(daysAfter(b,1)),true);
      if(request!==seq || !hint.isConnected)return;
      const visible=new Set(shown().filter(x=>x.visible).map(x=>-x.id));
      const owners=[...new Set(items.filter(x=>x.shared && visible.has(x.sourceId) && x.busy && x.end>x.begin && x.begin<+b && x.end>+a).map(x=>x.source))];
      if(owners.length){hint.textContent=I18n.translate("Überschneidung · ")+owners.join(", ");hint.hidden=false;}
    }
    box.addEventListener("change",wrap(check));check().catch(showError);
  }
  function compare(mode,days,byDay,selected,eventButton,choose,people){
    const board=elem("div","calendar-comparison");
    const layout=elem("div","calendar-comparison-grid");board.append(layout);
    const displayDays=days.filter(d=>mode!=="Monat" || d.getMonth()===selected.getMonth());
    layout.style.setProperty("--people",people.length);
    function draw(compact){
      layout.classList.toggle("compact",compact);layout.replaceChildren();
      if(!compact){layout.append(elem("span","comparison-head",I18n.translate("Datum")));
        for(const p of people){const h=elem("strong","comparison-head person-name",p.name);h.style.setProperty("--person-color",p.color);layout.append(h);}}
      let shown=0;
      for(const d of displayDays){
        const key=Planner.iso(d),rows=byDay.get(key) || [];
        if(compact && !rows.length && key!==Planner.iso(selected))continue;
        shown++;
        const title=d.toLocaleDateString(I18n.locale,{weekday:mode==="Tag"?"long":"short",day:"numeric",month:"short"});
        const date=button(title,"",()=>choose(d),"comparison-date");date.setAttribute("aria-pressed",String(key===Planner.iso(selected)));layout.append(date);
        if(compact) {
          const block=elem("div","comparison-entries");layout.append(block);
          for(const row of rows){const b=eventButton(row,d,"agenda-event");b.prepend(elem("small","comparison-owner",row.source));block.append(b);}
          if(!rows.length)block.append(elem("small","comparison-empty",I18n.translate("Keine Termine")));
        } else for(const p of people){
          const block=elem("div","comparison-entries");layout.append(block);
          const events=rows.filter(x=>x.calendarKey===p.key);
          for(const row of events)block.append(eventButton(row,d,"agenda-event"));
          if(!events.length) {
            const limits=Availability.coverage(p.share);
            const text=limits[0]<=+d && limits[1]>=+daysAfter(d,1) ? I18n.translate("Frei") :
              limits[0]<+daysAfter(d,1) && limits[1]>+d ? I18n.translate("Teilweise freigegeben") : I18n.translate("Keine Freigabe für diesen Tag");
            block.append(elem("small","comparison-empty",text));
          }
        }
      }
      if(!shown)layout.append(elem("p","",I18n.translate("Keine Termine im gewählten Zeitraum.")));
    }
    let last=null;
    const resize=()=>{const compact=board.clientWidth < Math.max(680,100+people.length*172);
      if(compact!==last){last=compact;draw(compact);}};
    resize();
    const observer=new ResizeObserver(()=>{if(board.isConnected)resize();else observer.disconnect();});observer.observe(board);
    return board;
  }
  function read(row,date){
    const box=elem("div","shared-detail");const from=new Date(row.begin),until=new Date(row.end);
    const period=row.allDay?localDate(from)+(until-from>86400000?" – "+localDate(daysAfter(until,-1)):"")+I18n.translate(" · Ganztägig"):dateTime(from)+" – "+dateTime(until);
    for(const [name,val] of [[I18n.translate("Kalender"),row.source],[I18n.translate("Zeitraum"),period],[I18n.translate("Ort"),row.location],["Verfügbarkeit",row.busy?I18n.translate("Gebucht"):I18n.translate("Frei")]]){
      if(val){const line=elem("p");line.append(elem("strong","",name),elem("span","",val));box.append(line);}
    }
    if(row.conflict)box.append(elem("p","conflict-label",I18n.translate("Zeitüberschneidung mit einem weiteren sichtbaren Kalender")));
    box.append(elem("small","",I18n.translate("Geteilter Termin · Nur lesen")));modal(row.title,box);
  }
  return {start,tick,load,header,invite,localChanged,checkEditor,picker,compare,markConflicts,read,openCalendar,act,color,incoming:shown,allIncoming:incoming,scopeText,label,period,
    get revision(){return data.revision;}};
})();
