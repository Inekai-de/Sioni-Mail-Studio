"use strict";
const MailTools = (() => {
  const now = () => Math.floor(Date.now() / 1000);
  const stamp = (seconds) =>
    new Date(seconds * 1000).toLocaleString(I18n.locale, {
      dateStyle: "medium",
      timeStyle: "short",
    });
  const labels = I18n.table(() => ({
    ready: I18n.translate("Geplant"),
    sending: I18n.translate("Wird gesendet"),
    error: I18n.translate("Versand fehlgeschlagen"),
    uncertain: I18n.translate("Versandstatus unklar"),
  }));
  let timer,
    indexing,
    running = false,
    indexingNow = false;
  function timeDialog(title, submit, initial, apply) {
    const d = new Date((initial || now() + 3600) * 1000);
    const local = new Date(d.getTime() - d.getTimezoneOffset() * 60000)
      .toISOString()
      .slice(0, 16);
    const panel = modal(
      title,
      I18n.html('<label class="field">Datum und Uhrzeit<input required type="datetime-local" id="mt-time" value="') +
        esc(local) +
        '"></label>',
      async () => {
        const due = Math.floor(
          new Date($("#mt-time", panel).value).getTime() / 1000,
        );
        if (!Number.isFinite(due) || due <= now())
          throw Error(I18n.translate("Bitte einen zukünftigen Zeitpunkt wählen."));
        await apply(due);
      },
      submit,
    );
  }
  async function refreshList() {
    await snap();
    if (mode === "main" && state.page === "mail") {
      folders();
      await loadList(false);
      Workflows.reconcileSelection();
      status();
    }
  }
  function arm() {
    if (mode !== "main") return;
    InboxCleanup.arm();
    clearTimeout(timer);
    const paused = typeof MailFocus!=="undefined" && MailFocus.offline();
    const events = [paused ? null : state.dispatch?.next, state.dispatch?.wake].filter(
      (t) => Number(t) > 0,
    );
    if (events.length && !running)
      timer = setTimeout(
        wrap(tick),
        Math.max(
          100,
          Math.min(86400000, Math.min(...events) * 1000 - Date.now() + 80),
        ),
      );
    if (state.needsIndex && !indexing && !indexingNow)
      indexing = setTimeout(wrap(index), 1200);
  }
  async function index() {
    indexing = 0;
    indexingNow = true;
    try {
      const count = await call("indexPage");
      state.needsIndex = count === 32;
      if (state.page === "mail" && (state.prefs.conversation_view || state.needsAttachmentReview))
        await loadList(false);
      if (!state.needsIndex) state.needsAttachmentReview = false;
    } finally {
      indexingNow = false;
      arm();
    }
  }
  async function tick() {
    if (running) return;
    running = true;
    try {
      if (state.dispatch?.next && state.dispatch.next <= now() && !(typeof MailFocus!=="undefined" && MailFocus.offline())) {
        const result = await call("dispatchMail");
        if (result?.error || result?.warning) {
          state.issues = [result.error || result.warning];
          notify(state.issues[0]);
        } else if (result?.sent) notify(I18n.translate("Nachricht gesendet.") + (result.mime_bytes ? " · "+I18n.number(result.mime_bytes)+" Bytes" : ""));
      }
      await refreshList();
    } finally {
      running = false;
      arm();
    }
  }
  function sortMenu() {
    const set = async (key, value) => {
      await call("setting", { key, value });
      state.prefs[key] = value;
      mail();
    };
    menu(I18n.translate("Nachrichtenansicht"), [
      ...Views139.menuItems(),
      [tr("Tastenkürzel"),"settings",()=>Mail14.shortcuts()],
      [tr("Regelprotokoll"),"rules",()=>Mail14.rules()],
      [tr("Letzte reversible Sammelaktion zurücknehmen"),"restore",()=>Mail14.undo()],
      [tr("Suchordner erstellen"),"search",()=>Search139.templates()],
      ...(WorkGraph.hasAccounts()?[[tr("OneNote als Entwurf"),"notes",Planning133.note]]:[]),
      [tr("Zähler und Autokorrektur"),"settings",Daily132.options],
      [tr("Nachrichtenliste und Offline-Speicher"),"settings",Daily132.settings],
      [
        state.prefs.conversation_view
          ? I18n.translate("Unterhaltungen ausschalten")
          : I18n.translate("Als Unterhaltungen anzeigen"),
        "conversation",
        () => set("conversation_view", !state.prefs.conversation_view),
      ],
      ...(["newest","oldest"].includes(MailList.currentSort()) && !["followup","snoozed","outbox"].includes(state.kind) ? [[
        (Views139.current()?Views139.group()!=="date":state.prefs.mail_date_groups === false) ? I18n.translate("Nach Datum gruppieren") : I18n.translate("Datumsgruppen ausblenden"),
        "calendar", () => Views139.current()?Views139.local({group:Views139.group()==="date"?"none":"date"}):set("mail_date_groups", state.prefs.mail_date_groups === false),
      ]] : []),
      [state.prefs.auto_page_mail === false ? tr("Beim Scrollen automatisch nachladen") : tr("Nur per Klick nachladen"),
        "chevron_down", () => set("auto_page_mail", state.prefs.auto_page_mail === false)],
      [I18n.translate("Sortierung auswählen …"),"sort",MailList.compactSort],
      [tr("Postfachkomfort …"),"settings",Comfort18.menu],
      [tr("Aufräumregeln verwalten"),"rules",()=>InboxCleanup.manage()],
      [tr("Spalten zurücksetzen"),"restore",MailColumns.reset],
    ]);
  }
  async function watchReply(m) {
    const who=await call("people18",{id:m.id});
    const date = new Date();
    date.setDate(date.getDate() + 7);
    const value =
      m.followup_due ||
      new Date(date.getTime() - date.getTimezoneOffset() * 60000)
        .toISOString()
        .slice(0, 10);
    const panel = modal(
      I18n.translate("Auf Antwort warten"),
      I18n.html('<label class="field">Erinnern am<input id="reply-date" type="date" required value="') +
        esc(value) +
        '"></label><input id="time18" aria-label="Uhrzeit" type="time" required value="'+(who.due?new Date(who.due*1000).toTimeString().slice(0,5):'09:00')+'"><p>Ohne Auswahl genügt eine Antwort. Sonst auf alle ausgewählten Personen warten.</p>'+who.all.map((x,i)=>'<label class="check"><input type="checkbox" class="wait18" value="'+i+'" '+(who.picked.some(p=>p.email===x)?'checked':'')+'>'+esc(x)+(who.picked.some(p=>p.email===x&&p.done)?' ✓':'')+'</label>').join(''),
      async () => {
        await call("watchReply", { id: m.id, due: $("#reply-date").value+"T"+$("#time18").value,people:Array.from(document.querySelectorAll(".wait18:checked"),x=>who.all[+x.value]) });
        await refreshList();
        notify(I18n.translate("Antworterinnerung gespeichert."));
      },
    );
    const pending=who.picked.filter(v=>!v.done);
    if(pending.length)panel.append(button("Bei offenen Personen nachfragen ("+pending.length+")","mail",async()=>{
      const current=await call("people18",{id:m.id});
      for(const v of pending){
        if(state.locked||!current.picked.some(p=>p.email===v.email&&!p.done))continue;
        await call("window",{mode:"compose",seed:{type:"new",account:m.account_id,to:v.email,subject:"Re: "+m.subject,text:"Hallo,\n\nich wollte kurz nachfragen, ob meine Nachricht vom "+String(m.date).slice(0,10)+" angekommen ist.\n"}})
      }
    }));
    if (m.watch_answered != null)
      panel.append(
        button(I18n.translate("Antworterinnerung entfernen"), "close", async () => {
          await call("watchReply", { id: m.id, due: "" });
          formDone();
          await refreshList();
        }),
      );
  }
  async function conversation(id) {
    const panel = modal(I18n.translate("Unterhaltung"), '<div class="thread-items"></div>');
    const target = $(".thread-items", panel);
    let offset = 0;
    async function more() {
      const batch = await call("conversation", { id, offset });
      if (!target.isConnected) return;
      target.querySelector(".load")?.remove();
      for (const row of batch) {
        const b = button(
          row.subject || I18n.translate("(Ohne Betreff)"),
          "mail",
          () => openMessage(row),
          "menu-item thread-item",
        );
        const detail = document.createElement("small");
        detail.textContent = [
          row.sender_name || row.sender,
          new Date(row.date).toLocaleString(I18n.locale, {
            dateStyle: "short",
            timeStyle: "short",
          }),
          row.folder,
        ].join(" · ");
        b.querySelector(".txt").append(detail);
        b.classList.toggle("here", row.id === id);
        target.append(b);
      }
      offset += batch.length;
      if (batch.length === 100)
        target.append(
          button(I18n.translate("Weitere Nachrichten"), "chevron_down", more, "load"),
        );
    }
    await more();
  }
  function snooze(ids, current) {
    const next = new Date();
    next.setDate(next.getDate() + 1);
    next.setHours(9, 0, 0, 0);
    const apply = async (value) => {
      await call("action", { ids, op: "snooze", value });
      await refreshList();
      notify(
        value
          ? I18n.translate("Zurückgestellt bis ") + stamp(value)
          : I18n.translate("Die Nachricht ist wieder im ursprünglichen Ordner sichtbar."),
      );
    };
    const choices = [
      ...Work19.choices(apply),[I18n.translate("In einer Stunde"), "clock", () => apply(now() + 3600)],
      [
        I18n.translate("Morgen um 9 Uhr"),
        "calendar",
        () => apply(Math.floor(next.getTime() / 1000)),
      ],
      [
        "Datum und Uhrzeit wählen …",
        "calendar",
        () =>
          timeDialog(I18n.translate("E-Mails zurückstellen"), I18n.translate("Zurückstellen"), current, async t=>{await apply(t);Work19.remember(t)}),
      ],
    ];
    if (current > now() || ids.length > 1)
      choices.push(["Zurückstellen aufheben", "restore", () => apply(0)]);
    menu(I18n.translate("Zurückstellen"), choices);
  }
  async function withdraw(id) {
    await call("changeDispatch", { id, op: "cancel" });
    await refreshList();
    notify(I18n.translate("Versand zurückgenommen. Die Nachricht liegt in den Entwürfen."));
  }
  function outboxMenu(m) {
    if(m.send_state==="imported"){
      menu(I18n.translate("Importierte Nachricht im Postausgang"),[["In Entwürfe übernehmen","drafts",async()=>{
        const drafts=FolderNav.primary("drafts",m.account_id);
        if(!drafts)throw Error(I18n.translate("Der Entwurfsordner ist nicht verfügbar."));
        await call("action",{ids:[m.id],op:"move",value:drafts});
        await refreshList();notify(I18n.translate("Die Nachricht liegt jetzt in den Entwürfen."));
      }], [I18n.translate("Postfach und Lesestatus"), "info", () => showReadStatus(m)]]);
      return;
    }
    const choices = [["Geplanter Versand …","clock",Comfort28.plans]];
    if (m.send_state !== "sending") {
      const schedule = (due) =>
        call("changeDispatch", { id: m.id, op: "schedule", due }).then(
          refreshList,
        );
      const change = () =>
        timeDialog(
          I18n.translate("Versand planen"),
          I18n.translate("Übernehmen"),
          Math.max(m.send_due, now() + 3600),
          schedule,
        );
      choices.push(
        ["Zurück in Entwürfe", "drafts", () => withdraw(m.id)],
        [
          "Zeitpunkt ändern …",
          "clock",
          () =>
            m.send_state === "uncertain"
              ? confirmBox(
                  I18n.translate("Unklarer Versandstatus"),
                  I18n.translate("Die Nachricht könnte bereits zugestellt sein. Hast du den Gesendet-Ordner geprüft?"),
                  change,
                  I18n.translate("Neu planen"),
                )
              : change(),
        ],
        [
          I18n.translate("Jetzt senden"),
          "send",
          () =>
            m.send_state === "uncertain"
              ? confirmBox(
                  I18n.translate("Erneut senden"),
                  I18n.translate("Die Nachricht könnte bereits zugestellt sein. Nach Prüfung erneut senden?"),
                  () => schedule(now()),
                  I18n.translate("Erneut senden"),
                )
              : schedule(now()),
        ],
      );
    }
    choices.push([I18n.translate("Postfach und Lesestatus"), "info", () => showReadStatus(m)]);
    menu(I18n.translate("Postausgang"), choices);
    const p = document.createElement("p");
    p.textContent =
      m.send_error || labels[m.send_state] + " · " + stamp(m.send_due);
    $("#dialog-body").prepend(p);
  }
  function summary(m) {
    if(m.send_state==="imported")return I18n.translate("Importiert · kein Versand geplant");
    return (
      m.send_error ||
      (labels[m.send_state] || I18n.translate("Geplant")) + " · " + stamp(m.send_due)
    );
  }
  async function attachmentPage(view, header) {
    const filters = document.createElement("div");
    filters.className = "toolrow file-filters";
    const query = document.createElement("input");
    query.type = "search";
    query.maxLength=256;
    query.placeholder=tr("Dateiname, Absender, Betreff oder PDF-Text");
    query.ariaLabel = I18n.translate("Anhänge durchsuchen");
    const account = document.createElement("select");
    account.ariaLabel = I18n.translate("Postfach für Anhänge");
    account.add(new Option(I18n.translate("Alle Postfächer"), "0"));
    for (const a of state.accounts)
      account.add(new Option(a.email, String(a.id)));
    account.value = String(state.account);
    const type = document.createElement("select");
    type.ariaLabel = tr("Dateityp");
    for (const [value,label] of [["",tr("Alle Dateitypen")],["pdf","PDF"],["image",tr("Bilder")],
      ["document",tr("Dokumente")],["archive",tr("Archive")],["other",tr("Sonstige Dateien")]])
      type.add(new Option(label,value));
    const profile22=state.root;
    const selected=new Map(),api22=(op,args={})=>call("studio16",{op,key:"files22",...args});
    const prefs=await api22("load21")||{favorites:[]};
    let types=[],range={},review=false,start=0,restoring=prefs.last,writeTimer;
    const commit=()=>state.root===profile22&&!state.locked?api22("save21",{data:prefs}):Promise.resolve();
    async function save22(){
      const files=[...selected.values()];
      if(!dedup.checked||files.length<2)return AttachmentPreview.saveFiles(files,save);
      save.disabled=true;
      try{
        const groups=new Map(),sizes=new Set(),repeat=new Set();
        for(const a of files){if(sizes.has(a.size))repeat.add(a.size);sizes.add(a.size)}
        for(const a of files){
          if(!view.isConnected||state.locked)return;
          const key=repeat.has(a.size)?await call("studio16",{op:"hash",id:a.id}):"id:"+a.id;
          if(!groups.has(key))groups.set(key,[]);
          groups.get(key).push(a)
        }
        if(!view.isConnected||state.locked)return;
        const p=el("div","work19");
        p.append(el("strong","",groups.size+" von "+files.length+" Dateien speichern"));
        for(const group of groups.values())if(group.length>1){
          p.append(el("strong","",group[0].filename));
          for(const a of group)p.append(el("small","",a.filename+" · "+a.sender+" · "+a.subject+" · #"+a.message_id));
        }
        modal("Identische Inhalte · Quellmails",p,()=>AttachmentPreview.saveFiles([...groups.values()].map(g=>g[0]),save),"Speichern")
      }finally{save.disabled=false}
    }
    const dedup=document.createElement("input"),dl=document.createElement("label");dedup.type="checkbox";dl.className="check";dl.append(dedup,"Identische nur einmal speichern");
    const inspect=button("Auswahl prüfen","",()=>{review=!review;return load(false,true)});
    const controls = document.createElement("div"), count = document.createElement("span");
    controls.className = "toolrow attachment-selection";
    count.setAttribute("role","status");
    const save = button(tr("Auswahl speichern"),"download",save22);
    const compose = button(tr("Auswahl an neue E-Mail anhängen"),"edit",async()=>{
      compose.disabled=true;
      try {await MailDocuments.composeSelection([...selected.values()]);}
      finally {compose.disabled=false;}
    });
    async function find25(id,offset=0){
      const files=await call("studio16",{op:"versions25",id,offset});
      if(!view.isConnected||state.locked)return;
      const p=el("div","work19"),batch=files.slice(0,100);
      p.append(el("strong","",batch[0]?.filename||"Keine Treffer"));
      if(batch.length>1)p.append(button("Inhalte dieser Seite vergleichen","search",()=>versions24(batch)));
      for(const f of batch)p.append(button(f.date+" · "+f.sender+" · "+f.size+" B","mail",()=>call("window",{mode:"reader",seed:{id:f.message_id}})));
      if(offset)p.append(button("Zurück","back",()=>find25(id,offset-100)));
      if(files.length>100)p.append(button("Weiter","next",()=>find25(id,offset+100)));
      modal("Weitere Versionen finden",p)
    }
    async function versions24(batch){
      if(!Array.isArray(batch)&&selected.size===1)return find25([...selected.values()][0].id);
      const groups=new Map(),p=el("div","work19");
      for(const f of Array.isArray(batch)?batch:selected.values()){const key=f.filename.toLowerCase();if(!groups.has(key))groups.set(key,[]);groups.get(key).push(f)}
      for(const group of groups.values())if(group.length>1){
        const hashes=new Map();p.append(el("strong","",group[0].filename));
        for(const f of group){
          if(!view.isConnected||state.locked)return;
          const hash=await call("studio16",{op:"hash",id:f.id});
          if(!hashes.has(hash))hashes.set(hash,hashes.size+1);
          p.append(button("Inhalt "+hashes.get(hash)+" · "+f.date+" · "+f.size+" B · "+f.sender+" · "+f.subject,"mail",()=>call("window",{mode:"reader",seed:{id:f.message_id}})))
        }
      }
      if(!p.children.length)return notify("Bitte mindestens zwei gleichnamige Dateien auswählen.");
      if(view.isConnected&&!state.locked)modal("Versionen · gleiche Nummer bedeutet gleicher Inhalt",p)
    }
    function pattern24(){
      const p=el("div","work19"),list=el("div"),format=el("select"),files=[...selected.values()];
      format.ariaLabel="Namensmuster";["Datum – Absender – Originalname","Datum – Originalname","Absender – Originalname"].forEach((t,i)=>format.add(new Option(t,i)));
      const key="prefix25:"+state.root,patterns=JSON.parse(localStorage.getItem(key)||"[]"),custom=el("input");
      custom.placeholder=custom.ariaLabel="Präfix vor Originalname";custom.maxLength=80;
      for(const pattern of patterns)format.add(new Option(pattern+" – Originalname","p"+pattern));
      format.add(new Option("Eigenes Muster …","new"));
      const store=button("Muster speichern","save",()=>{
        const v=custom.value.trim();if(!v)return;
        localStorage.setItem(key,JSON.stringify([v,...patterns.filter(x=>x!==v)].slice(0,20)));pattern24()
      });
      const hint=el("small","","Platzhalter vor dem Originalnamen · {Jahr} {Monat} {Datum} {Absender} {Firma} {Betreff}");
      custom.value="{Jahr}-{Monat} - {Firma}";
      p.append(format,custom,hint,store,list,el("small","","Vorhandene Dateien bleiben erhalten. Bei Namenskonflikten wird eine Nummer ergänzt."));
      const draw=()=>{custom.hidden=hint.hidden=store.hidden=format.value!=="new";list.replaceChildren();const used=new Set();for(const f of files){
        const date=String(f.date||"").slice(0,10);
        const tokens={Jahr:date.slice(0,4),Monat:date.slice(5,7),Datum:date,Absender:f.sender,Firma:String(f.sender).split("@").pop().split(".")[0],Betreff:f.subject};
        const prefix=(format.value==="new"?custom.value:format.value.slice(1)).replace(/[{](\w+)[}]/g,(m,k)=>Object.hasOwn(tokens,k)?tokens[k]||"":m);
        f.prefix24=(format.value.length>1?prefix:[format.value!=="2"?date:"",format.value!=="1"?f.sender:""].filter(Boolean).join(" - ")).replace(/[^a-zA-Z0-9@._ -]/g,"_").trim().slice(0,80);
        const name=f.prefix24+" - "+f.filename;
        list.append(el("p","",name+(used.has(name.toLowerCase())?" · mehrfach":"")));used.add(name.toLowerCase())
      }};
      custom.oninput=format.onchange=draw;draw();
      modal("Namensmuster",p,()=>AttachmentPreview.saveFiles(files.map(f=>({...f,named24:true})),save),"Zielordner wählen")
    }
    const versionsButton=button("Versionen anzeigen","search",versions24);
    controls.append(count,inspect,dl,save,compose,button("Namensmuster","download",pattern24),versionsButton,button("Drucken","print",()=>Studio16.printing([...selected.values()])),button(tr("Auswahl aufheben"),"close",()=>{
      selected.clear();if(review){review=false;wrap(()=>load())()}
      for (const box of rows.querySelectorAll(".attachment-check")) box.checked=false;
      updateSelection();
    }));
    function updateSelection() {
      controls.hidden = !selected.size;
      versionsButton.ariaLabel=versionsButton.title=versionsButton.lastChild.textContent=selected.size===1?"Weitere Versionen finden":"Versionen anzeigen";
      count.textContent = tr("Ausgewählte Dateien: {count}",{count:selected.size.toLocaleString(I18n.locale)});
      const visible=loaded22;
      const hidden=[...selected.keys()].filter(id=>!visible.has(id)).length;
      if(hidden)count.textContent+=" · "+hidden+" ausgeblendet";
      inspect.querySelector(".txt").textContent=review?"Zurück zur Ansicht":"Auswahl prüfen";
    }
    const rows = document.createElement("div"),loaded22=new Set();
    updateSelection();
    const note = document.createElement("p");
    note.className = "muted";
    note.textContent =
      I18n.translate("Anhänge aus bereits geladenen Mails. Über „Mails mit Anhang“ findest du auch Nachrichten, deren Inhalt noch auf dem Server liegt.");
    const next = button(I18n.translate("Weitere Anhänge laden"), "chevron_down", () =>
      load(true),
    );
    next.hidden = true;
    header.append(
      button(I18n.translate("Mails mit Anhang"), "filter", async () => {
        MailComfort.rememberSearchOrigin();
        Deletion.reset();
        Object.assign(state,{account:+account.value,localScope:false,kind:"all",folder:0,query:"",tab:"",
          selected:0,category:"",title:tr("Mails mit Anhang"),searchActive:true,searchFolderScope:false,filters:{attachments:true}});
        await navigate("mail");
      }),
    );
    const {el,choice,link}=Desk15,{side,mid,right}=Desk15.frame(view,"files15");
    type.add(new Option(tr("Tabellen"),"sheet"));
    const formats=document.createElement("optgroup");formats.label="Dateiformate";
    for(const [id,title] of MailComfort.attachmentTypes().slice(5,-1))formats.append(new Option(title,id));
    type.append(formats);
    let stars=false,stats=[],lastGroup="";
    const days=choice("Zeitraum",[[0,"Alle Zeiträume"],[1,"24 Stunden"],[7,"7 Tage"],[30,"30 Tage"],[90,"90 Tage"],[365,"365 Tage"]],0,()=>load());
    const sizes=choice("Größe",[["","Alle Größen"],["small","< 1 MB"],["medium","1 – 5 MB"],["big","≥ 5 MB"]],"",()=>load());
    const order=choice("Sortieren",[["date","Neueste zuerst"],["old","Älteste zuerst"],["name","Dateiname"],["size","Größe"],["from","Absender"]],"date",()=>load());
    const sender=el("input");sender.type="search";sender.placeholder=sender.ariaLabel=tr("Absender");
    const groups=el("div"),primary=button(tr("Dateien speichern"),"download",()=>{
      if(selected.size)return save.click();
      const f=rows.querySelector(".picked15 .save15");if(f)return f.click();
      notify(tr("Bitte zuerst Dateien auswählen."));
    },"primary");
    const name=el("h2","",tr("Alle Anhänge")),head=el("div","head15");
    head.append(name,ib(tr("Listenansicht"),"list",()=>{rows.classList.remove("tiles15");remember()}),ib(tr("Kachelansicht"),"folder",()=>{rows.classList.add("tiles15");remember()}));
    const advanced=button("Filter und Ansichten …","filter",options22);
    const snapshot=()=>({query:query.value,sender:sender.value,account:account.value,day:days.value,size:sizes.value,order:order.value,tiles:rows.classList.contains("tiles15"),stars,types:types.length?types:[type.value].filter(Boolean),range});
    function apply(v){
      query.value=v.query;sender.value=v.sender;account.value=v.account;if(!account.value)account.value="0";
      days.value=v.day;sizes.value=v.size;order.value=v.order;stars=v.stars;types=v.types||[];type.value=types.length===1?types[0]:"";range=v.range||{};rows.classList.toggle("tiles15",v.tiles)
    }
    function remember(){
      if(!prefs.enabled||review||!view.isConnected||state.locked)return;
      const top=scroller.getBoundingClientRect().top+cols.offsetHeight;
      const items=rows.getElementsByClassName("attachment-entry");let lo=0,hi=items.length;
      while(lo<hi){const mid=(lo+hi)>>1;if(items[mid].getBoundingClientRect().bottom>top)hi=mid;else lo=mid+1}
      const target=items[lo];
      prefs.last={...snapshot(),id:target?.querySelector("input").dataset.file,index:+target?.dataset.index||0};
      commit().catch(showError)
    }
    function options22(){
      const p=el("div","work19"),grid=el("div"),checks=[];
      grid.style.cssText="display:grid;grid-template-columns:repeat(auto-fit,minmax(9rem,1fr));gap:4px";
      const field=(root,t,k,v)=>{const l=el("label",k==="checkbox"?"check":""),i=el("input");i.type=k;if(k==="checkbox"){i.checked=!!v;l.append(i,t)}else{i.value=v??"";l.append(t,i)}root.append(l);return i};
      const current=snapshot(),target=document.createElement("select");
      target.ariaLabel="Gespeicherte Ansicht ändern";target.add(new Option("Neue Ansicht / als Kopie speichern",""));
      prefs.favorites.forEach((v,i)=>target.add(new Option("Änderungen speichern · "+v.name,i)));
      p.append(button("Eigene Dateigruppen","plus",()=>MailComfort.editTypes24(()=>navigate("attachments"))));
      for(const v of prefs.favorites)p.append(button(v.name,"star",()=>{apply(v);formDone();return load()}),button("Entfernen · "+v.name,"delete",async()=>{prefs.favorites=prefs.favorites.filter(x=>x!==v);await commit();options22()}));
      p.append(el("strong","","Dateitypen · mindestens einer passt"),grid);
      for(const o of [...type.options].slice(1))checks.push([o.value,field(grid,o.text,"checkbox",current.types.includes(o.value))]);
      p.append(button("Alle Formate zulassen","",()=>checks.forEach(([,c])=>c.checked=false)));
      const a=field(p,"Von","date",range.a),b=field(p,"Bis einschließlich","date",range.b),min=field(p,"Mindestens KB","number",range.min),max=field(p,"Höchstens KB","number",range.max);
      min.min=max.min=0;min.step=max.step="any";
      const sticky=field(p,"Letzte Ansicht wiederherstellen","checkbox",prefs.enabled),name=field(p,"Als Favorit speichern (optional)","text","");name.maxLength=80;
      if(prefs.favorites.length)p.append(target);
      target.onchange=()=>{name.value=target.value?prefs.favorites[+target.value].name:""};
      modal("Filter und Ansichten",p,async()=>{
        if((a.value&&b.value&&a.value>b.value)||(min.value&&max.value&&+min.value>+max.value))throw Error("Grenzen prüfen.");
        const label=name.value.trim();if(target.value&&!label)throw Error("Name fehlt.");if(label&&prefs.favorites.some((v,i)=>v.name===label&&String(i)!==target.value))throw Error("Name bereits vergeben.");
        range={a:a.value,b:b.value,min:min.value,max:max.value};
        types=checks.filter(([,c])=>c.checked).map(([v])=>v);type.value=types.length===1?types[0]:"";
        if(range.a||range.b)days.value="0";if(range.min||range.max)sizes.value="";
        prefs.enabled=sticky.checked;if(!prefs.enabled)delete prefs.last;
        if(target.value)prefs.favorites[+target.value]={...snapshot(),name:label};else if(label)prefs.favorites.push({...snapshot(),name:label});
        await commit();await load()
      },"Übernehmen")
    }
    side.append(primary,groups,account,type,advanced,header.querySelector("button"),button("Suche und Duplikate","search",Studio16.files),note);
    filters.append(Desk15.search(query),days,sender,sizes,order);
    const cols=el("div","fileCols15");
    for(const [key,title] of [["name","Dateiname"],["from","Absender"],["date","Datum"],["size","Größe"]])cols.append(button(tr(title),"",()=>{order.value=key==="date"&&order.value==="date"?"old":key;return load()}));
    const scroller=el("div","fileScroll15");scroller.append(cols,rows,next);mid.append(head,filters,controls,scroller);
    function placeholder(){
      right.replaceChildren(el("h3","",tr("Vorschau")),emptyState("attachment",tr("Datei für die Vorschau auswählen.")));
    }
    placeholder();
    function nav(){
      groups.replaceChildren();
      const total=(k="",owner=+account.value)=>stats.reduce((n,r)=>n+((!owner||r.owner===owner)&&(!k||k==="star"||r.kind===k)?r[k==="star"?"stars":"total"]:0),0);
      function filter(k,star=false,recent=false){types=[];range={};type.value=k;stars=star;days.value=recent?"7":"0";return load()}
      groups.append(link(tr("Alle Anhänge"),"attachment",total(),!stars&&!type.value&&days.value==="0",()=>filter("")),
        link(tr("Favoriten"),"star",total("star"),stars,()=>filter("",true)),
        link(tr("Zuletzt erhalten"),"clock",null,days.value==="7",()=>filter("",false,true)),el("h3","",tr("Dateitypen")));
      let index=0;
      for(const opt of [...type.options].slice(1,7))groups.append(link(opt.text,"",total(opt.value),type.value===opt.value,()=>filter(opt.value),index++));
      groups.append(el("h3","",tr("Postfächer")));
      for(const opt of account.options)groups.append(link(opt.text,"mail",total("",+opt.value),opt.selected,()=>{account.value=opt.value;return load()}));
    }
    async function totals(){const result=await call("desk15",{op:"stats"});if(view.isConnected){stats=result;nav()}}
    requestAnimationFrame(()=>{if(view.isConnected)wrap(totals)()});
    let generation = 0,
      offset = 0,
      delay;
    const prev=button("Frühere Treffer","",()=>{restoring={index:Math.max(0,start-100)};return load()});prev.hidden=true;rows.before(prev);
    scroller.onscroll=()=>{clearTimeout(writeTimer);writeTimer=setTimeout(remember,220)};
    async function load(more = false,keep=false) {
      if(!more&&!keep)review=false;clearTimeout(writeTimer);
      const restore=more?null:restoring;restoring=null;
      const midnight=(str,plus)=>{if(!str)return null;const date=new Date(str+"T00:00:00");date.setDate(date.getDate()+plus);return date.getTime()/1000};
      const caption=advanced.querySelector(".txt");caption.textContent=(types.length>1?types.map(v=>[...type.options].find(o=>o.value===v)?.text).join(" + "):"Filter und Ansichten …")+(Object.values(range).some(Boolean)?" · Grenzen aktiv":"");
      advanced.title=caption.textContent;
      const version = ++generation;
      if(!more)offset=start=Math.floor((restore?.index||0)/100)*100;prev.hidden=!start;
      next.disabled = true;
      const batch = review?[...selected.values()]:await call("attachmentList", {
        account: +account.value,
        query: query.value.trim(),
        fileType:types.length?types.join(","):type.value,from22:midnight(range.a,0),to22:midnight(range.b,1),min22:range.min?Math.ceil(range.min*1024):null,max22:range.max?Math.floor(range.max*1024):null,desk15:true,days:+days.value,stars,sender15:sender.value,size15:sizes.value,sort15:order.value,
        offset,
      });
      if (version !== generation || !query.isConnected) return;
      if (!more){loaded22.clear();rows.replaceChildren();scroller.scrollTop=0;lastGroup="";if(!keep){AttachmentPreview.close();placeholder()}nav();}
      if(!batch.length&&start&&!more)return load();
      let idx=offset;
      for (const a of batch) {
        const r = document.createElement("div");r.dataset.index=idx++;loaded22.add(a.id);
        r.className = "entry attachment-entry";
        const box = document.createElement("input");
        box.type="checkbox";box.className="attachment-check";box.dataset.file=String(a.id);
        box.ariaLabel=tr("{name} auswählen",{name:a.filename});
        box.checked=selected.has(a.id);
        box.onchange=()=>{
          if(box.checked)selected.set(a.id,a);else {selected.delete(a.id);if(review){r.remove();if(!selected.size){review=false;wrap(()=>load())()}}}
          for(const other of rows.querySelectorAll('.attachment-check[data-file="'+a.id+'"]')) other.checked=box.checked;
          updateSelection();
        };
        const desc = document.createElement("div");
        const preview = AttachmentPreview.supports(a);
        const title = preview
          ? button(a.filename,"",() => AttachmentPreview.open(a),"attachment-file-name")
          : document.createElement("strong");
        if (preview) {
          title.title = I18n.translate("Vorschau öffnen · ") + a.filename;
          title.setAttribute("aria-label",title.title);
        } else title.textContent = a.filename;
        AttachmentPreview.bindDrag(title, a);
        const sub = document.createElement("small");
        sub.textContent = [
          Math.max(1, Math.round(a.size / 1024)) + " KB",
          a.subject,
          a.sender,
          a.account,
        ]
          .filter(Boolean)
          .join(" · ");
        desc.append(title,sub);
        if(a.page)desc.append(MailDocuments.excerpt(a));
        r.append(
          box, desc,
          spacer(),
          ...(preview ? [ib(I18n.translate("Dateivorschau · ") + a.filename,"eye",() => AttachmentPreview.open(a))] : []),
          ib(tr("In neuer E-Mail verwenden"),"edit",()=>MailDocuments.composeWith(a)),
          ib(I18n.translate("Zugehörige Mail öffnen"), "mail", () =>
            openMessage({ id: a.message_id }),
          ),
          ib(I18n.translate("Anhang speichern"),"download",() => AttachmentPreview.save(a)),
        );
        const date=new Date(a.date),now=new Date(),yesterday=new Date();yesterday.setDate(now.getDate()-1);
        const key=date.toDateString(),day=key===now.toDateString()?tr("Heute"):key===yesterday.toDateString()?tr("Gestern"):Number.isNaN(+date)?"–":date.toLocaleDateString(I18n.locale);
        if(["date","old"].includes(order.value)&&day!==lastGroup){lastGroup=day;rows.append(el("h3","day15",day))}
        const ext=a.filename.split(".").pop().toLowerCase().slice(0,4);
        const symbol=el("span","ext15",ext.toUpperCase());symbol.dataset.ext=ext;
        const star=ib(tr("Favoriten"),"star",async()=>{
          await call("desk15",{op:"starFile",id:a.id,on:!a.star15});a.star15=+!a.star15;star.setAttribute("aria-pressed",String(!!a.star15));await totals();if(stars)await load();
        });
        star.setAttribute("aria-pressed",String(!!a.star15));
        const tools=el("div","fops15");r.lastElementChild.classList.add("save15");
        tools.append(...[...r.children].slice(3),star);
        r.replaceChildren(box,symbol,desc,el("span","fsender15",a.sender),el("time","",day===tr("Heute")?date.toLocaleTimeString(I18n.locale,{hour:"2-digit",minute:"2-digit"}):day),el("span","fsize15",Math.max(1,Math.round(a.size/1024))+" KB"),tools);
        r.title=sub.textContent;desc.className="fname15";
        const choose=()=>{
          rows.querySelector(".picked15")?.classList.remove("picked15");r.classList.add("picked15");
          if(!right.clientWidth){if(preview)return AttachmentPreview.open(a);return menu(a.filename,[[tr("Speichern unter …"),"download",()=>AttachmentPreview.save(a)],[tr("Zur E-Mail"),"mail",()=>openMessage({id:a.message_id})]])}
          AttachmentPreview.close();
          if(preview)return AttachmentPreview.open(a,false,right);
          right.replaceChildren(el("h3","",a.filename),el("p","",sub.textContent),el("p","",tr("Keine Vorschau verfügbar.")),button(tr("Speichern unter …"),"download",()=>AttachmentPreview.save(a)),button(tr("Zur E-Mail"),"mail",()=>openMessage({id:a.message_id})));
        };
        r.onclick=wrap(e=>{if(!e.target.closest("button,input,.fops15"))return choose()});
        if(preview)title.onclick=wrap(choose);else {title.tabIndex=0;title.onkeydown=e=>{if(e.key==="Enter")wrap(choose)()}};
        r.oncontextmenu=e=>{e.preventDefault();menu(a.filename,[...tools.children].map(b=>[b.title,"",()=>b.click()]))};
        rows.append(r);
      }
      if (!more && !batch.length)
        rows.append(emptyState("attachment", I18n.translate("Keine passenden Anhänge.")));
      offset += batch.length;
      next.hidden = review||batch.length !== 100;
      updateSelection();
      if(restore){
        const entries=rows.querySelectorAll(".attachment-entry");
        const item=[...entries].find(r=>r.querySelector("input").dataset.file===restore.id)||entries[Math.min(batch.length-1,restore.index-start)];
        if(item){
          // The width container and its row height settle once the desk is visible.
          const align=()=>{scroller.scrollTop+=item.getBoundingClientRect().top-scroller.getBoundingClientRect().top-cols.offsetHeight};
          align();
          await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          if(!view.isConnected||generation!==version)return;
          align()
        }
      }
      if(!more)remember();
      next.disabled = false;
    }
    query.oninput = () => {
      ++generation;
      next.disabled=true;
      clearTimeout(delay);
      delay = setTimeout(
        wrap(() => load()),
        180,
      );
    };
    sender.oninput=query.oninput;
    const status26=button("PDF-Suche","search",()=>issues26());status26.hidden=true;
    filters.after(status26);
    let statusTicket=0;
    async function progress26(){
      const ticket=++statusTicket;
      const r=await call("pdfIndexNext",{status26:true});
      if(ticket!==statusTicket||!query.isConnected)return;
      status26.hidden=!r?.count&&!r?.issues?.length;
      status26.textContent=[r?.count?"Suche noch unvollständig · "+r.count+" PDFs offen":"",r?.issues?.length?r.issues.length+" nicht durchsuchbar":""].filter(Boolean).join(" · ");
    }
    async function issues26(){
      const r=await call("pdfIndexNext",{status26:true}),body=document.createElement("div");
      body.className="poll-panel";body.textContent=r.count+" PDFs noch offen";
      for(const file of r.issues){
        const b=button(file.filename+" · "+file.reason+" · Erneut prüfen","sync",async()=>{
          b.disabled=true;await call("pdfIndexNext",{status26:true,retry26:file.id});
          b.remove();MailDocuments.start(0);await progress26()
        });body.append(b)
      }
      modal("PDF-Suche",body)
    }
    progress26().catch(showError);
    const indexed=()=>{
      if(!query.isConnected){document.removeEventListener("sioni-pdf-index",indexed);return;}
      progress26().catch(showError);
      if(query.value&&!review&&offset<=100&&!rows.contains(document.activeElement)){
        clearTimeout(delay);delay=setTimeout(wrap(()=>load(false,true)),250);
      }
    };
    document.addEventListener("sioni-pdf-index",indexed);
    MailDocuments.start();
    account.onchange = wrap(() => {clearTimeout(delay);stars=false;return load();});
    type.onchange=wrap(()=>{types=[];clearTimeout(delay);return load()});
    days.addEventListener("change",()=>{delete range.a;delete range.b},true);
    sizes.addEventListener("change",()=>{delete range.min;delete range.max},true);
    if(restoring)apply(restoring);
    await load();
  }
  // Linked addresses are explicit selections. Pasting an address keeps it
  // independent even when an existing contact happens to use that address.
  const listTool=(op,args={})=>call("contactListTools",{op,...args});
  function listCheck(text,checked=false) {
    const row=document.createElement("label"), box=document.createElement("input"), caption=document.createElement("span");
    row.className="check";box.type="checkbox";box.checked=checked;
    caption.textContent=text;row.append(box,caption);
    return {row,box};
  }
  async function reviewLists() {
    const {changes}=await listTool("review");
    if(AppLock.locked)return;
    const body=document.createElement("div"), rows=document.createElement("div");
    rows.className="recipient-book-options";
    const choices=changes.map(change=>{
      const {row,box}=listCheck([change.list_name,change.name,change.old+" → "+change.email].filter(Boolean).join(" · "));
      rows.append(row);
      return {box,change};
    });
    if(changes.length) {
      body.className="recipient-book";
      const all=listCheck(tr("Alle auswählen"));
      all.box.onchange=()=>choices.forEach(item=>item.box.checked=all.box.checked);
      rows.onchange=()=>all.box.checked=choices.every(item=>item.box.checked);
      body.append(all.row,rows);
    }else body.textContent=tr("Keine geänderten Kontaktadressen gefunden.");
    modal(tr("Kontaktadressen prüfen"),body,!changes.length?null:async()=>{
      const selected=choices.filter(c=>c.box.checked).map(c=>c.change);
      if(!selected.length)throw Error(tr("Bitte mindestens einen Eintrag auswählen."));
      const result=await listTool("apply",{confirmed:true,changes:selected});
      RecipientPicker.refreshLists();
      await snap();if(state.page==="mail")folders();
      notify(tr("Aktualisierte Einträge · {count}",result));
    },tr("Übernehmen"));
  }
  async function lists() {
    const all = await call("contactLists");
    if(AppLock.locked)return;
    menu(I18n.translate("Kontaktlisten"), [
      [I18n.translate("Neue Kontaktliste"), "plus", () => editList()],
      [tr("Kontaktadressen prüfen"), "contacts", reviewLists],
      ...all.map((l) => [
        l.name + " (" + l.members.length + ")",
        "contacts",
        () => editList(l),
      ]),
    ]);
  }
  async function editList(list = {}, afterSave) {
    const [{contacts,categories},all]=await Promise.all([listTool("options"),call("contactLists")]);
    if(AppLock.locked)return;
    if(list.id) {
      list=all.find(g=>g.id===list.id);
      if(!list)throw Error(tr("Kontaktliste fehlt."));
    }
    const pin=listCheck(tr("In den Ordnerfavoriten anzeigen"),
      list.id ? !!state.favoriteContactLists?.some(v=>v.id===list.id) : !!list.favorite);
    const links=new Map((list.links||[]).map(l=>[l.email.toLowerCase(),l]));
    const childChoices=[];
    const panel = modal(
      list.id ? I18n.translate("Kontaktliste bearbeiten") : I18n.translate("Neue Kontaktliste"),
      I18n.html('<label class="field">Name<input id="list-name" required maxlength="100"></label><label class="field">E-Mail-Adressen (eine pro Zeile)<textarea id="list-addresses" rows="4"></textarea></label><label class="field">Aus dem Adressbuch hinzufügen<select id="list-contact"><option value="">Kontakt wählen</option></select></label>'),
      async () => {
        await call("saveContactList",{data:payload()});
        RecipientPicker.refreshLists();
        await snap();
        if(state.page==="mail")folders();
        notify(I18n.translate("Kontaktliste gespeichert."));
        if (afterSave) await afterSave();
      },
    );
    const name=$("#list-name",panel),addresses=$("#list-addresses",panel),select=$("#list-contact",panel);
    name.value=list.name || "";name.placeholder=tr("z. B. Familie");
    addresses.value=(list.direct || list.members || []).join("\n");
    const addressRows=()=>addresses.value.split(/\r?\n/).flatMap(line=>
      RecipientPicker.spans(line).map(p=>p.raw.trim()).filter(Boolean));
    const existing=()=>new Set(addressRows().map(RecipientPicker.normalized));
    function appendAddresses(values) {
      const have=existing(),rows=addressRows();
      for(const value of values) {
        const key=RecipientPicker.normalized(value);
        if(!have.has(key)){rows.push(value);have.add(key);}
      }
      addresses.value=rows.join("\n");
      addresses.dispatchEvent(new Event("input",{bubbles:true}));
    }
    const linked=document.createElement("small");
    linked.className="dialog-detail";linked.id="list-links";
    function describeLinks(){
      const have=existing();
      for(const key of links.keys())if(!have.has(key))links.delete(key);
      linked.textContent=links.size?tr("Mit Kontakten verknüpft · {count}",{count:links.size}):"";
    }
    addresses.addEventListener("input",describeLinks);describeLinks();
    panel.append(linked);
    for(const c of contacts){
      const o=new Option([c.name,c.email].filter(Boolean).join(" · "),c.email);
      select.add(o);
    }
    select.onchange=()=>{
      const c=contacts[select.selectedIndex-1];
      if(c){
        links.set(c.email.toLowerCase(),{contact:c.id,email:c.email,field:c.field});
        appendAddresses([c.email]);
      }
      select.value="";
    };
    const fields=document.createElement("div");fields.className="fields2";
    function choice(id,text,values,selected){
      const label=document.createElement("label"),control=document.createElement("select");
      label.className="field";control.id=id;
      for(const [caption,value] of values)control.add(new Option(caption,value));
      control.value=selected;
      label.append(text,control);fields.append(label);return control;
    }
    const kind=choice("list-kind",tr("Typ"),[[tr("Neutral"),"neutral"],[tr("Privat"),"private"],[tr("Geschäftlich"),"business"]],list.kind||"neutral");
    const category=choice("list-category",tr("Dynamische Kategorie"),[[tr("Keine"),""],
      ...[...new Set([...categories,list.category].filter(Boolean))].map(s=>[s,s])],list.category||"");
    const categoryInfo=document.createElement("p");categoryInfo.className="dialog-detail";
    categoryInfo.textContent=tr("Pro Kontakt wird die Hauptadresse beim Einfügen der Liste ermittelt.");
    category.onchange=()=>categoryInfo.hidden=!category.value;category.onchange();
    panel.append(fields,categoryInfo);
    const children=all.filter(g=>g.id!==list.id);
    if(children.length){
      const details=document.createElement("details"),summary=document.createElement("summary"),rows=document.createElement("div");
      rows.className="recipient-book-options";
      function count(){summary.textContent=tr("Weitere Kontaktlisten · {count}",{count:childChoices.filter(c=>c.box.checked).length});}
      for(const g of children){
        const {row,box}=listCheck(g.name+" ("+g.members.length+")",!!list.children?.includes(g.id));
        box.value=g.id;row.dataset.listChild=g.id;
        box.onchange=count;childChoices.push({box,id:g.id});rows.append(row);
      }
      count();details.id="list-children";details.append(summary,rows);panel.append(details);
    }
    function payload(){
      return {id:list.id||0,name:name.value.trim(),members:addressRows(),favorite:pin.box.checked,
        kind:kind.value,category:category.value,links:[...links.values()],
        children:childChoices.filter(c=>c.box.checked).map(c=>c.id)};
    }
    const actions=document.createElement("div"),info=document.createElement("p");
    info.id="list-info";info.className="dialog-detail";info.setAttribute("role","status");info.style.overflowWrap="anywhere";
    function reset(){info.replaceChildren();$("#dialog-error").textContent="";}
    const current=()=>name.isConnected && $("#dialog").open && !AppLock.locked;
    function action(text,ico,fn){
      const btn=button(text,ico,async()=>{
        btn.disabled=true;reset();
        try {await fn();}
        catch(e){if(current())$("#dialog-error").textContent=e.message;}
        finally {btn.disabled=false;}
      });
      return btn;
    }
    const importText=tr("CSV importieren"),exportText=tr("CSV exportieren");
    const preview=async()=>listTool("preview",{data:payload()});
    const countText=members=>tr("Empfänger")+" · "+members.length;
    actions.append(action(tr("Vorschau"),"contacts",async()=>{
      const {members}=await preview();
      if(current())info.textContent=[countText(members),members.join(", ")].filter(Boolean).join(" · ");
    }),action(importText,"folder",async()=>{
      const path=await pick("file",importText,["csv"]);
      if(!path || !current())return;
      const {members}=await listTool("import",{path});
      if(!current())return;
      const before=existing().size;
      appendAddresses(members);
      info.textContent=tr("Neue Adressen · {count}",{count:existing().size-before});
    }),action(exportText,"download",async()=>{
      const {members}=await preview();
      if(!current())return;
      const filename=name.value.trim().replace(/[\\/:*?"<>|\x00-\x1f]/g,"_")||tr("Kontaktliste");
      const path=await pick("save",exportText,["csv"],filename+".csv");
      if(!path || !current())return;
      const result=await listTool("export",{path,members});
      if(current())info.textContent=tr("Exportierte Adressen · {count}",result);
    }));
    actions.lastChild.title=tr("Die CSV-Datei enthält die aktuellen Adressen ohne Verknüpfungen.");
    panel.append(pin.row,actions,info);
    // The modal body is reused. Keep event handlers attached to the editor controls.
    for(const el of [addresses,name,kind,category,...childChoices.map(c=>c.box)])
      el.addEventListener("input",reset);
    if(list.id)panel.append(button(I18n.translate("Kontaktliste löschen"),"trash",()=>
      confirmBox(I18n.translate("Kontaktliste löschen"),list.name,async()=>{
        await call("deleteContactList",{id:list.id});
        RecipientPicker.refreshLists();
        await snap();if(state.page==="mail")folders();
      },I18n.translate("Löschen"))));
  }
  function composeMeeting(event, method, recipients, account) {
    // The availability assistant supplies addresses. Updates carry tracked roles.
    const required = [], optional = [];
    for (const person of recipients) {
      if (typeof person === "string") required.push(person);
      else (person.optional ? optional : required).push(person.address);
    }
    return call("window", {
      mode: "compose",
      seed: {
        type: "new",
        account,
        to: required.join(", "),
        cc: optional.join(", "),
        subject:
          method === "CANCEL" ? I18n.translate("Abgesagt · ") + event.title : event.title,
        text: [event.title, dateTime(event.start), event.location,
          method==="REQUEST" && typeof MeetingExtras!=="undefined" && MeetingExtras.line(event.description),
          method==="REQUEST" && EventEditor.meetingLabel(event)]
          .filter(Boolean)
          .join("\n"),
        calendar: { method, event: event.id,room19:event.room19 },
      },
    });
  }
  function changeAudience(event,info) {
    const panel=document.createElement("div");
    const note=document.createElement("p");
    note.className="dialog-detail";
    note.textContent=tr("Eine Adresse pro Zeile. Prüfe vor dem Versand, wer eine Einladung oder Absage erhält.");
    panel.append(note);
    let confirmation=null, revision=0;
    const review=tr("Empfänger prüfen");
    const participants=(label,optional)=>{
      const field=document.createElement("label");
      field.className="field";
      const input=document.createElement("textarea");
      input.id=optional?"meeting-optional":"meeting-required";
      input.rows=3;
      input.spellcheck=false;
      input.value=info.members.filter(p=>!!p.optional===optional).map(p=>p.address).join("\n");
      field.append(document.createTextNode(label),input);
      panel.append(field);
      return input;
    };
    const required=participants(tr("Erforderlich"),false);
    const optional=participants(tr("Optional"),true);
    const preview=document.createElement("div");
    preview.id="meeting-audience-preview";
    preview.setAttribute("role","status");
    panel.append(preview);
    function summary(text,addresses) {
      const row=document.createElement("p");
      row.className="dialog-detail";
      row.textContent=addresses ? text+" · "+addresses.join(", ") : text;
      preview.append(row);
    }
    function list(input) {
      return input.value.split(/[;\n]+/).map(x=>x.trim()).filter(Boolean).join(", ");
    }
    panel.addEventListener("input",()=>{
      revision++;
      confirmation=null;
      preview.replaceChildren();
      $("#dialog-error").textContent="";
      $("#dialog .submit").textContent=review;
    });
    modal(tr("Teilnehmer ändern …"),panel,async()=>{
      const data={id:event.id,stamp:info.stamp,sequence:info.host.sequence,to:list(required),cc:list(optional)};
      if (!confirmation) {
        const version=revision;
        const plan=await call("meetingAudience",data);
        if (!panel.isConnected || version!==revision) return false;
        preview.replaceChildren();
        const updates=Object.keys(plan.updates), removed=Object.keys(plan.removed);
        if (plan.full) summary(plan.unknown
          ? tr("Der frühere Versandstand fehlt. Alle verbleibenden Teilnehmer erhalten den aktuellen Termin.")
          : tr("Der Termin hat sich geändert. Alle verbleibenden Teilnehmer erhalten die Aktualisierung."));
        const missing=typeof MeetingExtras!=="undefined"&&MeetingExtras.warning(event);
        if(updates.length && missing)summary(missing);
        if (updates.length) summary(tr("Einladung oder Aktualisierung"),updates);
        if (removed.length) summary(tr("Absage nur an entfernte Teilnehmer"),removed);
        if (plan.unchanged) summary(tr("Unveränderte Teilnehmer ohne Nachricht · {count}",{count:plan.unchanged}));
        confirmation=plan.confirmation;
        $("#dialog .submit").textContent=tr("In den Postausgang legen");
        return false;
      }
      required.readOnly=optional.readOnly=true;
      try {
        await call("queueMeetingAudience",{...data,confirmation});
        notify(tr("Die Änderungen liegen im Postausgang."));
      } finally { required.readOnly=optional.readOnly=false; }
    },review);
  }

  async function meetingControls(body, event) {
    const info = await call("meetingDetails", { id: event.id });
    if (!body.isConnected) return;
    const h = info.host,
      list = h ? info.members || [] : info.drafts221 || [],
      names = {
        ACCEPTED: I18n.translate("Zugesagt"),
        TENTATIVE: I18n.translate("Unter Vorbehalt"),
        DECLINED: I18n.translate("Abgesagt"),
        "NEEDS-ACTION": I18n.translate("Antwort ausstehend"),
      };
    if (event.invitation_organizer) {
      const line = document.createElement("p");
      line.className = "dialog-detail";
      line.textContent = I18n.translate("Organisiert von ") + event.invitation_organizer;
      if (event.invitation_declined) line.textContent += " · " + tr("Abgelehnt · Frei");
      if (event.invitation_following) line.textContent += " · " + tr("Verfolgt · Frei");
      body.append(line);
      return;
    }
    if(!h && list.length){
      const hint=document.createElement("p");hint.className="dialog-detail";
      hint.textContent=tr("Für die Einladung vorgemerkt")+" · "+list.map(p=>p.address).join(", ");
      hint.style.overflowWrap="anywhere";body.append(hint);
    }
    if (h || info.pending) {
      const title = document.createElement("h3");
      title.textContent = I18n.translate("Teilnahmestand");
      body.append(title);
    }
    if (h) {
      const note = document.createElement("small");
      note.textContent = h.cancelled
        ? I18n.translate("Besprechung abgesagt")
        : I18n.translate("Organisiert von ") + h.organizer + I18n.translate(" · Stand ") + (h.sequence + 1);
      body.append(note);
      for (const p of list) {
        const item = document.createElement("div");
        item.className = "meeting-person";
        const email = document.createElement("span");
        email.textContent = p.address + " · " + (p.optional ? tr("Optional") : tr("Erforderlich"));
        const status = document.createElement("span");
        status.textContent = names[p.status] || p.status;
        status.dataset.reply = p.status;
        item.append(email, status);
        body.append(item);
      }
    }
    if (info.pending) {
      const pending = document.createElement("p");
      pending.textContent =
        I18n.translate("Eine Nachricht zu diesem Termin liegt im Postausgang.");
      body.append(pending);
      return;
    }
    if (h?.cancelled) return;
    let eventChanged=false;
    body.addEventListener("input",e=>{if(e.target.id?.startsWith("i-")) eventChanged=true;});
    const compose = method => {
      const location=body.querySelector("#i-location");
      if(method==="REQUEST" && location && location.value!==(event.location||""))
        throw Error(tr("Speichere zuerst die Änderungen am Termin und öffne ihn erneut für die Einladung."));
      const description=body.querySelector("#i-description");
      if(method==="REQUEST" && description && description.value!==(event.description||"").replace(/\r\n?/g,"\n"))
        throw Error(tr("Speichere zuerst die Änderungen am Termin und öffne ihn erneut für die Einladung."));
      const presence=body.querySelector("#i-in_person"), availability=body.querySelector("#i-show_as");
      if(method==="REQUEST" && (EventEditor.changedPresentation(body,event) ||
          (presence && presence.checked!==EventEditor.inPerson(event)) ||
          (availability && availability.value!==EventEditor.availability(event)))) {
        throw Error(tr("Speichere zuerst die Änderungen am Termin und öffne ihn erneut für die Einladung."));
      }
      if(method==="REQUEST" && !h && !event.dav_source)body._invitationOpened=true;
      return composeMeeting(event, method, list, h?.account || state.account);
    };
    const bar = document.createElement("div");
    bar.className = "toolrow";
    bar.append(
      button(
        h ? I18n.translate("Aktualisierung senden …") : I18n.translate("Teilnehmer einladen …"),
        "send",
        () => compose("REQUEST"),
      ),
    );
    if (h)
      bar.append(
        button(tr("Teilnehmer ändern …"), "contacts", () => {
          if (eventChanged) throw Error(tr("Speichere zuerst die Änderungen am Termin und öffne ihn erneut für die Einladung."));
          changeAudience(event,info);
        }),
        button(I18n.translate("Besprechung absagen …"), "calendar", () => compose("CANCEL")),
      );
    body.append(bar);
  }
  const inviteRef = file => file.secure_message
    ? { secure_message: file.secure_message, secure_part: file.secure_part }
    : { id:file.id };

  // Expand invitations separately so that an already imported UID cannot
  // merge with its update. Only compare against the user's own calendars.
  async function inviteConflict(target, info, days=90) {
    const unsure = tr("Terminkonflikte konnten nicht zuverlässig geprüft werden.");
    const active=()=>target.isConnected && !AppLock.locked;
    const onDay=async stamp=>{
      const date=Planner.iso(new Date(stamp));
      if(!active())return;
      if(target.closest("#dialog"))formDone();
      if(mode==="main")await Planner.openDay(date);
      else await call("openCalendarDay",{date});
    };
    const wasOpen=target.querySelector("details")?.open;
    if(days===90)target.textContent=tr("Kalender wird geprüft …");
    try {
      if (!info.proposal?.length) throw Error();
      const first=new Date(info.start.slice(0,10)+"T12:00:00");
      if(!Number.isFinite(+first))throw Error();
      const recurring=info.proposal.some(e=>e.recurrence || /(?:^|\n)(?:RDATE|RRULE)[;:]/i.test(e.ical_raw));
      const begin=new Date(first),end=new Date(first);
      begin.setDate(begin.getDate()-2);
      if(recurring)end.setDate(end.getDate()+days);
      else{
        const last=new Date((info.proposal[0].end||info.start).slice(0,10)+"T12:00:00");
        if(!(last>=first)||last-first>366*86400000)throw Error();
        end.setTime(last.getTime());end.setDate(end.getDate()+3);
      }
      if(!Number.isFinite(+end)||end.getFullYear()>9999)throw Error();
      const from=Planner.iso(begin), to=Planner.iso(end);
      const existing=new Set((info.existing||[]).map(e=>e.event));
      const mine=await call("organizer",{table:"events"});
      if(!active())return;
      const [proposal,calendar]=await Promise.all([
        Planner.expandForPlanning(info.proposal,from,to),
        Planner.expandForPlanning(mine.filter(e=>!existing.has(e.id)),from,to)
      ]);
      if(!active())return;
      // The worker sorts by start. Sweep every occurrence, even if a single
      // absence spans several meetings. Adjacent slots do not overlap.
      const slots=proposal.items.filter(e=>e.end>e.begin);
      const busy=calendar.items.filter(e=>e.busy && e.end>e.begin);
      const hits=[];
      let firstPossible=0,total=0;
      for(const slot of slots){
        while(firstPossible<busy.length && busy[firstPossible].end<=slot.begin)firstPossible++;
        let overlaps=0,firstHit;
        for(let i=firstPossible;i<busy.length && busy[i].begin<slot.end;i++){
          if(busy[i].end<=slot.begin)continue;
          firstHit??=i;overlaps++;
        }
        if(overlaps){hits.push({slot,firstHit});total+=overlaps;}
      }
      target.replaceChildren();
      target.classList.toggle("share-conflict",total>0);
      if(total){
        const top=busy[hits[0].firstHit],details=document.createElement("details");
        const summary=document.createElement("summary");
        summary.textContent=tr("Überschneidung mit {event}",{event:top.title})+" · "+
          dateTime(new Date(Math.max(hits[0].slot.begin,top.begin)).toISOString())+
          (total>1?" (+"+(total-1)+")":"");
        const list=document.createElement("div");list.className="invite-hit-list";
        details.append(summary,list);
        function* pairs(){
          for(const {slot,firstHit} of hits){
            for(let i=firstHit;i<busy.length && busy[i].begin<slot.end;i++)
              if(busy[i].end>slot.begin)yield [slot,busy[i]];
          }
        }
        const items=pairs();
        let shown=0;
        function append(){
          more.remove();
          for(let n=0;n<100 && shown<total;n++,shown++){
            const [slot,event]=items.next().value;
            const stamp=Math.max(slot.begin,event.begin);
            const label=dateTime(new Date(stamp).toISOString())+" · "+event.title;
            const action=button(label,"calendar",()=>onDay(stamp),"invite-day");
            action.title=tr("Tagesansicht öffnen")+" · "+label;
            list.append(action);
          }
          if(shown<total)list.append(more);
        }
        const more=button(tr("Weitere anzeigen"),"chevron_down",append);
        details.ontoggle=()=>{if(details.open && !shown)append();};
        details.open=!!wasOpen;
        target.append(details);
      }
      if(proposal.issues.length||calendar.issues.length||!slots.length){
        target.append(document.createTextNode((total?" · ":"")+unsure));
      }else if(!total)target.textContent=tr("Keine Überschneidung im Kalender.");
      if(recurring){
        const last=new Date(end);last.setDate(last.getDate()-1);
        const date=document.createElement("span");
        date.textContent=" · "+tr("Geprüft bis {day}",{day:last.toLocaleDateString(I18n.locale)});
        const extend=button(tr("Weitere 90 Tage prüfen"),"calendar",async()=>{
          extend.disabled=true;
          try{await inviteConflict(target,info,days+90);}
          finally{extend.disabled=false;}
        },"invite-more");
        target.append(date,extend);
      }
    } catch {
      if(active()){
        if(days===90)target.textContent=unsure;
        else notify(unsure);
      }
    }
  }

  async function invitationHint(file,message,container,valid) {
    if (["sent","drafts","junk","trash"].includes(message.folder_kind)) return;
    try {
      const info=await call("invitation",inviteRef(file));
      if (!valid() || AppLock.locked || info.method!=="REQUEST") return;
      const hint=document.createElement("small");
      hint.className="invite-conflict";
      hint.setAttribute("role","status");
      container.append(hint);
      const note=policyNote(info);
      if (note) container.append(note);
      await inviteConflict(hint,info);
    } catch { /* Non-meeting calendar files keep their normal open action. */ }
  }

  function policyNote(info) {
    const text=info.policy?.following ? tr("Verfolgt · Frei") : info.policy?.reason ? tr(info.policy.reason) : "";
    if (!text) return null;
    const note=document.createElement("small");
    note.className="dialog-detail invite-policy";
    note.textContent=text;
    return note;
  }
  function followMeeting(info,ref,message) {
    const enabled=!info.policy.following;
    const panel=document.createElement("div");
    const explain=document.createElement("p");
    explain.textContent=enabled
      ? tr("Der Termin bleibt als frei im Kalender. Bestätigte Änderungen und Absagen des Organisators werden übernommen. Du sendest keine Teilnahmeantwort.")
      : tr("Der Termin bleibt im Kalender. Sioni stellt die bisherige Verfügbarkeit wieder her und verfolgt keine Änderungen mehr.");
    panel.append(explain);
    const checkbox=document.createElement("input");
    checkbox.type="checkbox";
    checkbox.id="follow-note";
    if(enabled) {
      const label=document.createElement("label");
      label.className="checkline";
      label.append(checkbox,tr("Nachricht an den Organisator zum Prüfen öffnen"));
      panel.append(label);
    }
    const title=enabled?tr("Besprechung verfolgen"):tr("Nicht mehr verfolgen");
    modal(title,panel,async()=>{
      const record=await call("followInvitation",{...ref,enabled});
      formDone();
      notify(record.following?tr("Verfolgt · Frei"):tr("Verfolgung beendet."));
      if(enabled && checkbox.checked && !AppLock.locked) {
        await call("window",{mode:"compose",seed:{
          type:"new",account:record.account,to:record.organizer,
          subject:tr("Ich verfolge die Besprechung")+" · "+info.title,
          text:tr("Ich verfolge die Besprechung und freue mich über Änderungen und Unterlagen. Dies ist keine Zusage."),
          pgp:message.pgp_kind==="encrypt"?"encrypt":""
        }});
      }
    },title);
  }
  async function invitation(file, message) {
    const ref = inviteRef(file);
    const info = await call("invitation", ref);
    const mailbox = state.accounts.find(a => a.id === message.account_id)?.email?.toLowerCase();
    const optional = mailbox && info.participants?.[mailbox];
    const details = [
      info.title,
      info.start ? dateTime(info.start) : "",
      info.location,
      info.organizer,
      info.onsite ? tr("Teilnahme vor Ort erforderlich") : "",
      info.method === "REQUEST" && typeof optional === "boolean"
        ? (optional ? tr("Teilnahme optional") : tr("Teilnahme erforderlich")) : "",
      info.method === "REPLY" && info.response
        ? [
            info.response[0],
            {
              ACCEPTED: I18n.translate("Zugesagt"),
              TENTATIVE: I18n.translate("Unter Vorbehalt"),
              DECLINED: I18n.translate("Abgesagt"),
            }[info.response[1]],
          ]
            .filter(Boolean)
            .join(" · ")
        : "",
    ]
      .filter(Boolean)
      .join(" · ");
    const choices = [];
    if(info.method==="COUNTER"){
      choices.push(["Vorschlag übernehmen und Update vorbereiten","calendar",async()=>{
        if(!await Planning133.confirmText("Termin verschieben",info.title+" · "+dateTime(info.start)+" · "+message.sender,"Übernehmen"))return;
        const id=await call("applyMeeting",{...ref,op:"counter17"});
        const event=await call("eventById",{id:id});
        const current=await call("meetingDetails",{id});
        if(event)await composeMeeting(event,"REQUEST",current.members,current.host.account);
      }],["Als Kalenderantwort ablehnen …","calendar",()=>call("window",{mode:"compose",seed:{type:"new",account:message.account_id,to:message.sender,subject:"Alternativtermin abgelehnt · "+info.title,text:"Der ursprüngliche Termin bleibt bestehen.",calendar:{...ref,method:"DECLINECOUNTER"}}})],["Vorschlag ablehnen …","reply",()=>call("window",{mode:"compose",seed:{type:"new",account:message.account_id,to:message.sender,subject:"Alternativtermin abgelehnt · "+info.title,text:"Der ursprüngliche Termin bleibt bestehen."}})]);
    }
    if (
      ["", "PUBLISH", "REQUEST"].includes(info.method) &&
      !(info.method === "REQUEST" && message.folder_kind === "sent")
    )
      choices.push([
        "In Kalender übernehmen",
        "calendar",
        async () => {
          const count = await call("importInvitation", ref);
          notify(
            count ? I18n.translate("Termin übernommen.") : I18n.translate("Der Termin ist bereits vorhanden."),
          );
        },
      ]);
    if (
      info.method === "REPLY" ||
      info.method === "CANCEL" ||
      (info.method === "REQUEST" && message.folder_kind === "sent")
    ) {
      const op =
        info.method === "REPLY"
          ? "reply"
          : info.method === "CANCEL"
            ? "cancel"
            : "sent";
      choices.push([
        op === "reply"
          ? I18n.translate("Teilnehmerstatus übernehmen")
          : op === "cancel"
            ? I18n.translate("Absage im Kalender übernehmen")
            : I18n.translate("Teilnahmeübersicht übernehmen"),
        "calendar",
        async () => {
          const changes = await call("applyMeeting", { ...ref, op });
          notify(
            changes
              ? I18n.translate("Kalender aktualisiert.")
              : I18n.translate("Der gespeicherte Stand ist bereits aktuell."),
          );
        },
      ]);
    }
    if (
      info.method === "REQUEST" &&
      info.organizer &&
      message.folder_kind !== "sent"
    ) {
      choices.push(["Alternativtermin vorschlagen","calendar",()=>Studio16.counter(info,message,{attachment:file.id,...ref})]);
      if (info.policy?.canFollow || info.policy?.following) {
        choices.push([info.policy.following?tr("Nicht mehr verfolgen"):tr("Besprechung verfolgen"),
          "calendar",()=>followMeeting(info,ref,message)]);
      }
      for (const [title, status] of [
        [I18n.translate("Zusagen"), "ACCEPTED"],
        ["Mit Vorbehalt", "TENTATIVE"],
        ["Absagen", "DECLINED"],
      ]) {
        choices.push([
          title + " …",
          "reply",
          () =>
            call("window", {
              mode: "compose",
              seed: {
                type: "new",
                account: message.account_id,
                to: info.organizer,
                subject: title + " · " + info.title,
                text: title + " · " + info.title,
                pgp: message.pgp_kind === "encrypt" ? "encrypt" : "",
                calendar: {
                  method: "REPLY",
                  attachment: file.id,
                  ...ref,
                  status,
                },
              },
            }),
        ]);
      }
    }
    menu(I18n.translate("Kalendereinladung"), choices);
    const p = document.createElement("p");
    p.textContent = details;
    $("#dialog-body").prepend(p);
    if (info.method==="REQUEST" && message.folder_kind!=="sent") {
      const hint = document.createElement("p");
      hint.className="invite-conflict dialog-detail";
      hint.setAttribute("role","status");
      p.after(hint);
      const note=policyNote(info);
      if (note) hint.after(note);
      await inviteConflict(hint,info);
    }
  }
  async function headers(id) {
    modal(I18n.translate("Original-Kopfzeilen"), Reader.headerPanel({id, open:true, text:null, pending:null}, true));
  }
  async function pages26(file,visit,include=null,seen=null){
    const data=await call("previewAttachment",{id:file.id});
    if(data.kind!=="pdf"||data.truncated)throw Error("Keine vollständige PDF");
    if(seen){
      const hash=Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",new TextEncoder().encode(data.data))),x=>x.toString(16).padStart(2,"0")).join("");
      file.hash29=hash;if(seen.has(hash))file.duplicate28=seen.get(hash);else seen.set(hash,file.filename)
    }
    const task=await MailDocuments.pdfDocument(data.data);
    try{
      const no=new Promise((_,reject)=>{task.onPassword=()=>reject(Error("Kennwortschutz"))});
      const doc=await Promise.race([task.promise,no]);
      if(visit)for(let i=1;i<=doc.numPages;i++){
        if(include&&!include.has(i))continue;
        const page=await doc.getPage(i);try{await visit(page,i)}finally{page.cleanup()}
      }
      return doc.numPages
    }finally{await task.destroy()}
  }
  function pageSet27(input,total){
    if(!input.trim())return null;
    const set=new Set();
    for(const part of input.split(",")){
      const match=part.trim().match(/^(\d+)(?:\s*[-–]\s*(\d+))?$/);
      if(!match)throw Error("Seiten als 1, 3–5 angeben.");
      const start=+match[1],end=+(match[2]||match[1]);
      if(start<1||end<start||end>total)throw Error("Seitenbereich außerhalb von 1 bis "+total);
      for(let n=start;n<=end;n++)set.add(n);
    }
    return set;
  }
  async function bundle26(id,kind,ids=[id]){
    const seen=new Map(),owners28={};let anchor=null;
    if(ids.length>100)throw Error("Bitte höchstens 100 Mails pro Druckauftrag wählen.");
    const box=document.createElement("div"),options=[];box.className="poll-panel";
    const note=t=>{const p=document.createElement("small");p.textContent=t;box.append(p)};
    const add=(id,t)=>{
      const label=document.createElement("label"),c=document.createElement("input");c.type="checkbox";c.checked=true;
      label.className="check";label.append(c,t);box.append(label);options.push({c,id})
    };
    const mail27=document.createElement("input");mail27.type="checkbox";mail27.checked=true;
    if(kind==="thread"){
      const list=[];let batch;
      do{batch=await call("conversation",{id,offset:list.length});list.push(...batch)}while(batch.length===100);
      note("Chronologisch als Text · nur lokal verfügbare Beiträge");
      for(const r of list.sort((a,b)=>Date.parse(a.date)-Date.parse(b.date)||a.id-b.id)){
        const title=dateTime(r.date)+" · "+r.sender+" · "+r.subject;
        if(r.body_state&&r.body_state!=="full")note("Ausgelassen · "+title);else add(r.id,title)
      }
    }else{
      for(const mid of ids){
      if(AppLock.locked)return;
      const m=await call("message",{id:mid});
      if(ids.length>1){
        mail27.checked=false;
        if(m.body_state!=="full"||m.pgp_kind==="encrypt"||m.smime_kind){note("Einzeln prüfen · "+m.subject);continue}
      }else{const l=document.createElement("label");l.className="check";l.append(mail27,"Begleitmail · "+m.subject);box.append(l)}
      for(const f of m.attachments||[]){
        if(!/\.pdf$/i.test(f.filename)&&f.content_type!=="application/pdf"){note("Ausgelassen · "+f.filename);continue}
        try{
          const n=await pages26(f,null,null,ids.length>1?seen:null);anchor??=mid;owners28[f.id]=mid;
          add(f.id,(ids.length>1?m.subject+" · ":"")+f.filename+" · "+n+" Seiten"+(f.duplicate28?" · Inhalt wie "+f.duplicate28:""));
          const item=options.at(-1),line=document.createElement("div"),input=document.createElement("input");
          line.className="toolrow";input.placeholder="Alle Seiten oder 1, 3–5";input.ariaLabel="Seiten · "+f.filename;input.maxLength=256;input.style.minWidth="0";
          const entry=document.createElement("div");entry.append(item.c.closest("label"),line);box.append(entry);
          Object.assign(item,{input,n,entry,hash:f.hash29});
          const move=delta=>{
            const i=options.indexOf(item),other=options[i+delta];if(!other)return;
            if(delta<0)other.entry.before(entry);else other.entry.after(entry);
            options[i]=other;options[i+delta]=item;
            line.querySelectorAll("button")[delta<0?0:1].focus();
          };
          line.append(input,button("↑","",()=>move(-1)),button("↓","",()=>move(1)));
          line.querySelectorAll("button").forEach((b,i)=>b.ariaLabel=i?"Nach unten":"Nach oben")
        }
        catch(e){note("Ausgelassen · "+f.filename+" · "+e.message)}
      }
    }
    }
    if(kind==="pdf"){
      const total=document.createElement("strong");
      function sum(){
        let pages=0,count=0,invalid=false;
        for(const o of options)if(o.input){
          o.input.setCustomValidity("");
          if(!o.c.checked)continue;
          try{pages+=pageSet27(o.input.value,o.n)?.size??o.n;count++}
          catch(e){invalid=true;o.input.setCustomValidity(e.message)}
        }
        total.textContent=invalid?"Bitte Seitenbereiche prüfen.":count+" PDF · "+pages+" Druckseiten ohne Begleitmail";
      }
      box.addEventListener("input",sum);sum();box.prepend(total);
      if(ids.length>1)box.prepend(button("Je Inhalt nur eine Kopie","",()=>{
        const hashes=new Set();for(const o of options)if(o.c.checked&&o.hash){o.c.checked=!hashes.has(o.hash);hashes.add(o.hash)}sum()
      }))
    }
    modal(ids.length>1?"PDF-Anlagen gesammelt drucken":kind==="pdf"?"E-Mail und PDF-Anlagen":"Unterhaltung drucken",box,async()=>{
      const parts26=options.filter(x=>x.c.checked).map(x=>x.id);
      if(!parts26.length)throw Error("Bitte mindestens einen Eintrag wählen.");
      const pages27={};
      for(const o of options)if(o.c.checked&&o.input){
        const pages=pageSet27(o.input.value,o.n);if(pages)pages27[o.id]=[...pages];
      }
      await call("window",{mode:"print",seed:{id:anchor||id,owners28,bundle26:kind,parts26,pages27,mail27:mail27.checked}})
    },"Druckvorschau")
  }
  async function printView(id) {
    const bundle=seed.bundle26;

    let message = await call("message", { id });
    if (message.body_state === "headers") message = await call("body", { id });
    if (!message || message.body_state !== "full")
      throw Error(
        I18n.translate("Für die Druckansicht muss der Nachrichteninhalt verfügbar sein."),
      );
    if (message.smime_kind) message={...message,...await call("smimeRead",{id})};
    if (message.pgp_kind === "encrypt")
      message = { ...message, ...(await call("pgpRead", { id })) };
    const clean = message.body_html
      ? Reader.sanitize(message.body_html, message.cids, null, true)
      : { markup: "<pre>" + esc(message.body_text) + "</pre>", css: "", urls: [] };
    clean.markup =
      "<h1>" +
      esc(message.subject) +
      I18n.html("</h1><p><strong>Von</strong> ") +
      esc(message.sender) +
      I18n.html("<br><strong>An</strong> ") +
      esc(message.recipient) +
      (message.cc ? I18n.html("<br><strong>Cc</strong> ") + esc(message.cc) : "") +
      "<br>" +
      esc(dateTime(message.date)) +
      "</p><hr>" +
      clean.markup;
    if(seed.selection27){
      clean.markup=(seed.headers27?"<h1>"+esc(message.subject)+"</h1><p>"+esc(message.sender)+" · "+esc(dateTime(message.date))+"</p>":"")+"<pre style='white-space:pre-wrap'>"+esc(seed.selection27)+"</pre>";
      clean.urls=[];clean.css="";
    }
    if(bundle==="thread"){
      const pieces=[];
      for(const mid of seed.parts26){
        const item=mid===id?message:await call("message",{id:mid});
        if(item.body_state!=="full"||item.smime_kind||item.pgp_kind==="encrypt")throw Error("Bitte nur lokal lesbare, unverschlüsselte Beiträge auswählen.");
        const plain=item.body_text||new DOMParser().parseFromString(Reader.sanitize(item.body_html||"",{},null,true).markup,"text/html").body.textContent;
        pieces.push("<section><h2>"+esc(item.subject)+"</h2><p>"+esc(item.sender)+" · "+esc(dateTime(item.date))+"</p><pre style='white-space:pre-wrap'>"+esc(plain)+"</pre></section>");
      }
      Object.assign(clean,{markup:pieces.join("<hr>"),css:"",urls:[]});
    }else if(bundle==="pdf"){
      if(seed.mail27===false)Object.assign(clean,{markup:"",css:"",urls:[]});
      let pixels=0;
      for(const aid of seed.parts26){
        const owner=seed.owners28?.[aid],source=owner&&owner!==id?await call("message",{id:owner}):message;
        const file=source.attachments.find(a=>a.id===aid);if(!file)throw Error("Anlage fehlt.");
        await MailTools.pages26(file,async(page,n)=>{
          const viewport=page.getViewport({scale:1.5}),canvas=document.createElement("canvas");
          pixels+=viewport.width*viewport.height;if(pixels>40000000)throw Error("Druckauftrag zu groß. Bitte weniger Anlagen wählen.");
          canvas.width=viewport.width;canvas.height=viewport.height;
          await page.render({canvasContext:canvas.getContext("2d"),viewport}).promise;
          clean.markup+="<section style='"+(clean.markup?"break-before:page":"")+"'><p>"+esc(file.filename)+" · "+n+"</p><img style='max-width:100%;max-height:90vh' src='"+canvas.toDataURL("image/png")+"'></section>";
          canvas.width=canvas.height=0;
        },seed.pages27?.[aid]?new Set(seed.pages27[aid]):null);
      }
    }
    let frame = null, html = "", loaded = {};
    let pending = clean.urls || [];
    const allowed = MailPictures.permitted(message);
    const container = document.createElement("div");
    container.className = "print-preview";
    const tools = document.createElement("div");
    tools.className = "toolbar";
    const status = document.createElement("div");
    status.setAttribute("role","status");
    const print = button(I18n.translate("Drucken …"), "print", () => {
      if (AppLock.locked || print.disabled || !frame?.isConnected) return;
      frame.contentWindow.focus();
      frame.contentWindow.print();
    }, "primary");
    const pdf = button(I18n.translate("Als PDF speichern …"), "download", async () => {
      if (AppLock.locked || pdf.disabled || !frame?.isConnected) return;
      const name=(message.subject || I18n.translate("Nachricht")).replace(/[<>:"/\\|?*\x00-\x1f]/g,"_").slice(0,100).trim() || I18n.translate("Nachricht");
      pdf.disabled = load.disabled = true;
      try {
        const path=await pick("save",I18n.translate("Nachricht als PDF speichern"),["pdf"],name+".pdf");
        if (!path || !frame.isConnected || AppLock.locked) return;
        await call("pdfExport",{path,html});
        notify(I18n.translate("PDF gespeichert."));
      } finally { pdf.disabled = load.disabled = false; }
    });
    const load = button(I18n.translate("Bilder laden"),"download",() => prepare(true));
    load.hidden = true;
    tools.append(print,pdf,load,button(I18n.translate("Schließen"), "close", () => call("close")));
    container.append(tools,status);
    $("#app").replaceChildren(container);
    function shortcut(event) {
      if (event.ctrlKey && event.key.toLowerCase() === "p") {
        event.preventDefault();
        if (!AppLock.locked) print.click();
      }
    }
    document.addEventListener("keydown",shortcut);
    const active = () => container.isConnected && !AppLock.locked;
    async function prepare(once) {
      const printTicket = crypto.randomUUID();
      if (!active()) return;
      print.disabled = pdf.disabled = load.disabled = true;
      status.hidden = false;
      status.textContent = I18n.translate("Bilder werden vorbereitet …");
      if (allowed && pending.length) {
        try {
          if (!once) loaded = await MailPictures.shown(message,seed);
          if (once || message.auto_images) {
            const missing = pending.filter(url => !Object.hasOwn(loaded,url));

            for (let i = 0; i < missing.length; i += 4) {
              if (!active()) return;
              const urls = missing.slice(i,i+4);
              const reply = await call("images",{id,urls,once,detailed:true,stream:true,pictureTicket:printTicket});
              if (!active()) return;
              const pictures = reply?.pictures ?? reply ?? {};
              for (const url of urls) {
                try {
                  const data = await MailPictures.materialize(id,printTicket,url,pictures[url],active,true);
                  if (data) loaded[url]=data;
                } catch {
                  // A failed resource must not skip the following ticket codes.
                  if (!active()) return;
                }
              }
            }
          }
        } catch (error) { if (active()) showError(error); }
      }
      if (!active()) return;
      const filled = MailPictures.fill(clean,loaded);
      pending = filled.retry;
      html = Reader.doc({...clean,markup:filled.markup,
        // Keep adjacent symbols separate in preview and on paper. Use real
        // print units so a tiny thumbnail remains readable without resampling
        // the embedded raster. Limit placement to the printable column.
        css:clean.css + "\nimg[data-sioni-symbol]{display:block!important;margin:2mm auto!important;" +
          "max-width:100%!important;height:auto!important;image-rendering:pixelated!important;break-inside:avoid}" +
          "img[data-sioni-symbol='matrix']{min-width:min(100%,36mm)!important}" +
          "img[data-sioni-symbol='linear']{width:85mm;min-width:min(100%,85mm)!important}" +
          "@media print{body,body *{print-color-adjust:exact!important;-webkit-print-color-adjust:exact!important}" +
          "img{max-width:100%!important;height:auto!important;break-inside:avoid;page-break-inside:avoid}}"});
      const next = document.createElement("iframe");
      next.className = "print-frame";
      next.title = I18n.translate("Druckfassung der Nachricht");
      next.setAttribute("sandbox", "allow-same-origin allow-modals");
      next.referrerPolicy = "no-referrer";
      next.onload = async () => {
        const doc = next.contentDocument;
        if (!doc || doc.URL === "about:blank" || next !== frame) return;
        next.onload = null;
        doc.addEventListener("keydown",shortcut);
        const missing = await MailPictures.missingImages(doc) + filled.backgrounds + (clean.omitted || 0);
        if (!next.isConnected || frame !== next) return;
        status.hidden = !missing;
        status.textContent = missing ? I18n.translate("Bilder fehlen. Prüfe QR-Codes und Barcodes vor der Ausgabe.") : "";
        load.hidden = !allowed || !pending.length;
        print.disabled = pdf.disabled = load.disabled = false;
        const action = seed.action;
        seed.action = "";
        if (missing || AppLock.locked) return;
        if (action === "pdf") pdf.click();
        else if (action === "print") print.click();
      };
      next.srcdoc = html;
      frame?.remove();
      frame = next;
      container.append(next);
    }
    await prepare(false);
    if (active()) await call("title", { title: "Druckansicht · " + message.subject });
  }
  return {bundle26,pages26,
    meetingControls,
    composeMeeting,
    watchReply,
    invitation,
    invitationHint,
    headers,
    printView,
    arm,
    sortMenu,
    conversation,
    snooze,
    withdraw,
    outboxMenu,
    summary,
    attachmentPage,
    timeDialog,
    lists,
    editList,
    stamp,
  };
})();
