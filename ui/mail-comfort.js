"use strict";
const MailComfort = (() => {
  const node=(tag,cls,label)=>{
    const el=document.createElement(tag);
    if(cls)el.className=cls;
    if(label!==undefined)el.textContent=label;
    return el;
  };
  const owner=id=>state.accounts.find(a=>a.id===Number(id));
  const palette=I18n.table(() => ([[I18n.translate("Petrol"),"#69c5bf"],[I18n.translate("Flieder"),"#b8a0e6"],[I18n.translate("Sand"),"#dfbb7b"],[I18n.translate("Himmelblau"),"#78b3e9"],[I18n.translate("Koralle"),"#ed9e94"],[I18n.translate("Salbei"),"#9ac599"]]));
  const validColor=value=>typeof value==="string" && /^#[0-9a-f]{6}$/i.test(value);
  function envelope(id){
    const color=owner(id)?.mail_color;
    return validColor(color)?'<span class="account-envelope" aria-hidden="true" style="color:'+color+'">'+icon("mail")+'</span>':"";
  }
  function composeColor(){
    const mark=$("#compose-mail-color"),select=$("#c-account");
    if(mark && select){mark.innerHTML=envelope(select.value);mark.hidden=!mark.firstChild;}
  }
  function accountHeading(group,id){
    const label=group.querySelector(".account-fold .cut");
    if(!label || !id)return;
    label.insertAdjacentHTML("beforebegin",envelope(id));
    if(owner(id)?.enabled && Number(state.prefs.default_sender)===id){
      const check=node("span","default-sender-mark");check.title=I18n.translate("Standardpostfach für neue E-Mails");
      check.setAttribute("role","img");check.setAttribute("aria-label",check.title);check.innerHTML=icon("check");label.after(check);
    }
  }
  function chooseColor(id){
    const account=owner(id);if(!account)return;
    let chosen=account.mail_color||"";
    const panel=node("div","color-editor"),example=node("div","color-preview"),options=node("div","color-options");
    const label=node("label","custom-color",I18n.translate("Eigene Farbe")),picker=node("input");picker.type="color";picker.value=chosen||palette[0][1];
    label.append(picker);panel.append(example,options,label);
    function draw(){
      const marker=node("span","account-envelope");marker.innerHTML=icon("mail");
      marker.style.color=chosen||"var(--muted)";example.replaceChildren(marker,document.createTextNode(account.email));
      options.querySelectorAll("button").forEach(b=>b.setAttribute("aria-pressed",String(b.dataset.color===chosen)));
    }
    for(const [name,color] of [[I18n.translate("Neutral"),""],...palette]){
      const b=button(name,"",()=>{chosen=color;if(color)picker.value=color;draw();});
      b.dataset.color=color;
      const dot=node("i","color-swatch");dot.style.background=color||"transparent";b.prepend(dot);options.append(b);
    }
    picker.oninput=()=>{chosen=picker.value;draw();};
    draw();
    modal(I18n.translate("Postfachfarbe"),panel,async()=>{
      const color=await call("mailboxColor",{id,color:chosen});account.mail_color=color;
      await snap();
      if(state.page==="settings") await Forms.section("settings");
      if(state.page==="mail"){folders();drawRows();}
      composeColor();
    },I18n.translate("Speichern"));
  }

  function destinationPicker(destinations,source,select,input,update){
    const recent=source.recent, shortcuts=$("#move-favorites");
    const favoriteRank=new Map((state.favoriteFolders||[]).map((id,i)=>[id,i]));
    const initial=Number(select.value);
    const rank=new Map((recent||[]).map((r,i)=>[r.folder,i]));
    const path=f=>f.path||f.name;
    const sorted=destinations.slice().sort((a,b)=>path(a).localeCompare(path(b),I18n.locale,{numeric:true,sensitivity:"base"}));
    const fold=v=>String(v).normalize("NFKD").replace(/\p{M}/gu,"").toLocaleLowerCase(I18n.locale);
    function draw(prefer){
      const term=fold(input.value).trim();
      const hits=sorted.filter(f=>fold(path(f)).includes(term));
      const favorites=hits.filter(f=>favoriteRank.has(f.id)).sort((a,b)=>favoriteRank.get(a.id)-favoriteRank.get(b.id));
      const others=hits.filter(f=>!favoriteRank.has(f.id));
      const latest=others.filter(f=>rank.has(f.id)).sort((a,b)=>rank.get(a.id)-rank.get(b.id));
      shortcuts.replaceChildren();
      const direct=favorites.filter(f=>(!source.sameFolder || f.id!==source.source) && ["custom","inbox","archive","sent","drafts"].includes(f.kind)).slice(0,4);
      if(direct.length){
        shortcuts.append(node("span","move-favorites-label",tr("Direkt in einen Ordnerfavoriten verschieben")));
        for(const folder of direct){
          const label=path(folder),name=tr("Nach {folder} verschieben",{folder:label});
          const b=button(label,"folder",()=>{
            $("#move-rule").checked=false;
            select.value=String(folder.id);
            update();
            $("#dialog-form").requestSubmit();
          });
          b.title=name;b.setAttribute("aria-label",name);
          shortcuts.append(b);
        }
      }
      select.replaceChildren();
      for(const [title,items] of [[tr("Ordnerfavoriten"),favorites],[tr("Zuletzt verwendet"),latest],[tr("Ordner"),others.filter(f=>!rank.has(f.id))]]){
        if(!items.length)continue;
        const group=node("optgroup");group.label=title;
        for(const f of items)group.append(new Option(path(f),String(f.id)));select.append(group);
      }
      if(hits.some(f=>f.id===prefer))select.value=String(prefer);
      else if(!hits.length)select.append(new Option(I18n.translate("Kein passender Ordner"),""));
      select.disabled=!hits.length;
      update();
    }
    input.oninput=()=>draw(Number(select.value));
    draw(recent?.find(r=>destinations.some(f=>f.id===r.folder))?.folder || initial);
  }
  async function refreshFiling(result){
    for(const id of result.ids)state.checked.delete(id);
    if(mode==="main" && state.page==="mail"){await snap();await loadList(false);folders();Workflows.reconcileSelection();}
    await Workflows.refreshReader();
    if(result.queued && !state.busy && !state.prefs.demo_mode)job("syncMarked",{ids:result.ids},I18n.translate("Ordner abgleichen")).catch(showError);
  }
  async function moveTo(ids,folder) {
    const result=await call("fileMail",{ids,folder});
    const label=result.ids.length===0 ? tr("Schon im Zielordner.") : result.ids.length===1
      ? tr("1 Mail verschoben.") : I18n.number(result.ids.length)+I18n.translate(" Mails verschoben.");
    await finishFiling(result,label);
  }
  async function finishFiling(result,label){
    await refreshFiling(result);
    filingNotice(result,label);
  }
  function filingNotice(result,label){
    if(result.token)state.lastFiling=result.token;
    notify(label);
    if(result.token){
      $("#toast").append(button(I18n.translate("Rückgängig"),"undo",()=>undoFiling(result.token),"filing-undo"));
      status();
    }
  }
  let undoing=false;
  async function undoFiling(token){
    if(!token || undoing)return;
    undoing=true;
    try {await performUndo(token);} finally {undoing=false;}
  }
  async function performUndo(token){
    const result=await call("undoFiling",{token});
    if(state.lastFiling===token)state.lastFiling=null;
    await refreshFiling(result);
    notify(result.ids.length+(result.ids.length===1?I18n.translate(" Mail zurückverschoben."):I18n.translate(" Mails zurückverschoben."))+(result.skipped?" "+result.skipped+I18n.translate(" inzwischen geändert."):""));
    status();
  }
  function shortcut(event){
    if(mode!=="main" || state.page!=="mail" || AppLock.locked || $("#dialog").open ||
       event.defaultPrevented || event.isComposing || event.repeat || !state.lastFiling ||
       !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.key.toLowerCase()!=="z")return false;
    const target=event.target;
    if(target.closest("input,textarea,select,[contenteditable]:not([contenteditable=false]),[role=textbox]") ||
       (target!==document.body && !target.closest(".messages")))return false;
    event.preventDefault();
    undoFiling(state.lastFiling).catch(showError);
    return true;
  }
  function undoButton(){const token=state.lastFiling;return token?button(I18n.translate("Letzte Ablage rückgängig"),"undo",()=>undoFiling(token),"compact-status-action"):null;}

  const live=new Map();
  let activityView=null;
  function progress(event){
    if(!event.account || !event.activity)return;
    if(event.activity==="finished")live.delete(event.account);
    else live.set(event.account,event);
    activityView?.update();
  }
  function activities(){
    const panel=node("div","activity-list");
    modal(I18n.translate("Aktivitäten pro Postfach"),panel);
    const cards=new Map();
    let generation=0,timer=0,pending=0;
    async function update(){
      if(!panel.isConnected || !$("#dialog").open){stop();return;}
      const serial=++generation,result=await call("activityStatus");
      if(serial!==generation || !panel.isConnected)return;
      const uploads=new Map(result.uploads.map(u=>[u.id,u]));
      for(const account of result.accounts){
        let card=cards.get(account.id);
        if(!card){
          const section=node("section","activity-account"),head=node("h3"),receive=node("div","activity-line"),receiveText=node("span"),receiveMeter=node("progress");
          receive.append(node("strong","",I18n.translate("Mailabruf")),receiveText,receiveMeter);section.append(head,receive);
          const upload=node("div","activity-line"),uploadText=node("span"),uploadMeter=node("progress"),buttons=node("div","activity-actions");
          const pause=button(I18n.translate("Anhalten"),"pause",()=>change("pause")),resume=button(I18n.translate("Fortsetzen"),"refresh",()=>change("resume"));
          const cancel=button(I18n.translate("Dauerhaft abbrechen"),"close",()=>ImportRouting.cancelUpload(account.id));
          async function change(action){await call("changeImportUpload",{account:account.id,action});await snap();status();await update();}
          buttons.append(pause,resume,cancel);upload.append(node("strong","",I18n.translate("IMAP-Import")),uploadText,uploadMeter,buttons);
          if(account.protocol==="imap")section.append(upload);
          card={section,head,receiveText,receiveMeter,uploadText,uploadMeter,pause,resume,cancel};cards.set(account.id,card);panel.append(section);
        }
        const p=live.get(account.id),u=uploads.get(account.id)||{};
        card.head.innerHTML=envelope(account.id)+esc(account.email);
        const fetching=p?.activity==="receive",publishing=p?.activity==="upload";
        card.receiveText.textContent=fetching?stepLabel(p):publishing?I18n.translate("Postfach verbunden"):account.started?I18n.translate("Abruf läuft"):account.finished
          ? (account.cancelled?I18n.translate("Abgebrochen"):account.detail?I18n.translate("Mit Hinweis"):I18n.translate("Abgeschlossen"))+" · "+dateTime(account.finished)+(account.cancelled?"":" · "+account.received+" neue Mails")+(account.detail?" · "+account.detail:"")
          : account.enabled?I18n.translate("Bereit"):I18n.translate("Postfach deaktiviert");
        meter(card.receiveMeter,fetching?p:null);
        const held=Number(u.held||0)+Number(u.heldFolders||0),active=Number(u.active||0)+Number(u.folders||0);
        const paused=!!account.paused || !!held && !active;
        const sending=publishing && !!active;
        card.uploadText.classList.toggle("activity-held",paused);
        card.uploadText.textContent=(paused?I18n.translate("Ⅱ  Angehalten"):sending?stepLabel(p):active?I18n.translate("Wartet auf Übertragung"):account.last_upload_action==="cancel"?I18n.translate("Dauerhaft abgebrochen"):I18n.translate("Keine Übertragung ausstehend"))+
          (held||active?" · "+((u.active||0)+(u.held||0))+I18n.translate(" Mails · ")+((u.folders||0)+(u.heldFolders||0))+I18n.translate(" Ordner"):"")+(active && !sending && account.upload_detail?" · "+account.upload_detail:"");
        meter(card.uploadMeter,sending?p:null);
        card.pause.hidden=!active;card.resume.hidden=!held&&!account.paused;card.cancel.hidden=!held&&!active&&!account.paused;
      }
      for(const [id,card] of cards)if(!result.accounts.some(a=>a.id===id)){card.section.remove();cards.delete(id);}
      if(!cards.size && !panel.firstChild)panel.append(node("p","dialog-detail",I18n.translate("Noch kein Postfach eingerichtet.")));
    }
    function stepLabel(p){return (I18n.progress(p.label, p)||I18n.translate("Läuft"))+(p.total?" · "+(p.current||0)+" / "+p.total:"");}
    function meter(el,p){el.hidden=!p;if(p?.total){el.max=p.total;el.value=p.current||0;}else el.removeAttribute("value");}
    function stop(){clearInterval(timer);clearTimeout(pending);if(activityView?.panel===panel)activityView=null;}
    activityView={panel,update:()=>{
      if(!panel.isConnected || !$("#dialog").open){stop();return;}
      if(!pending)pending=setTimeout(()=>{pending=0;update().catch(showError);},200);
    }};
    timer=setInterval(activityView.update,1800);return update();
  }

  function historyRow(item){
    const label=item.subject||I18n.translate("(Ohne Betreff)");
    const row=button(label,item.outgoing?"send":"inbox",()=>call("window",{mode:"reader",seed:{id:item.id}}),"history-row");
    const dir=item.outgoing?I18n.translate("Gesendet"):I18n.translate("Empfangen");
    row.title=[dir,label,item.mailbox,dateTime(item.date)].filter(Boolean).join(" · ");
    row.setAttribute("aria-label",row.title);
    if(item.unread)row.classList.add("history-unread");
    if(item.attachment){const paper=node("span","history-attachment");paper.innerHTML=icon("attachment");paper.title=I18n.translate("Mit Anhang");row.append(paper);}
    row.append(node("small","history-date",dateTime(item.date)));
    return row;
  }
  function contactHistory(detail,contact){
    const panel=node("section","contact-history"),top=node("div","history-heading"),rows=node("div","history-preview");
    top.append(node("h3","",I18n.translate("Letzte Korrespondenz")),button(I18n.translate("Verlauf öffnen"),"chevron_right",()=>fullHistory(contact)));
    panel.append(top,rows);detail.append(panel);
    call("contactHistory",{id:contact.id,limit:2}).then(result=>{
      if(!panel.isConnected)return;
      rows.replaceChildren(...result.items.map(historyRow));
      if(!result.items.length)rows.append(node("small","dialog-detail",I18n.translate("Keine Korrespondenz gefunden.")));
    }).catch(e=>{if(panel.isConnected)rows.textContent=e.message;});
  }
  function fullHistory(contact){
    const panel=node("div","history-panel"),tools=node("label","history-filter"),filter=node("input");
    filter.type="checkbox";tools.append(filter,document.createTextNode(I18n.translate("Nur mit Anhang")));
    const list=node("div","history-list"),more=button(I18n.translate("Weitere Nachrichten"),"chevron_down",()=>load(true)),message=node("small","dialog-detail");
    panel.append(tools,list,message,more);modal(I18n.translate("Korrespondenz · ")+(contact.name||contact.email),panel);
    let before=null,generation=0;
    async function load(append){
      const sequence=++generation;
      more.disabled=true;
      if(!append){before=null;list.replaceChildren();more.hidden=true;}
      message.textContent=I18n.translate("Nachrichten werden gesucht …");
      const result=await call("contactHistory",{id:contact.id,attachments:filter.checked,before,limit:25});
      if(sequence!==generation || !panel.isConnected)return;
      list.append(...result.items.map(historyRow));before=result.items.at(-1)||null;
      message.textContent=list.childElementCount?"":I18n.translate("Keine passende Korrespondenz gefunden.");
      more.hidden=!result.more;more.disabled=false;
    }
    filter.onchange=wrap(()=>load(false));return load(false);
  }

  function rememberSearchOrigin() {
    clearTimeout(searchTimer);
    if (state.searchActive || state.quickSearchOrigin) return;
    const {account,localScope,kind,folder,category,tab,title,filters,arrivalIds} = state;
    state.quickSearchOrigin = {account,localScope,kind,folder,category,tab,title,filters:{...filters},arrivalIds};
  }
  function restoreQuickSearch(force = false) {
    if (!state.searchActive) return false;
    const origin = state.quickSearchOrigin;
    if (!force) {
      if (!origin || state.query || state.tab || (state.searchFolderScope && !origin.automaticFolder)) return false;
      const inherited = MailFavorites.searchFilters(origin.kind, origin.filters);
      if (Object.entries(state.filters || {}).some(([key,value]) => value && value !== inherited[key])) return false;
    }
    const valid = origin && (!origin.account || state.accounts.some(x => x.id === origin.account)) &&
      (!origin.folder || state.folders.some(x => x.id === origin.folder));
    Object.assign(state, valid ? origin : {kind:"inbox",account:0,localScope:false,folder:0,category:"",tab:"",filters:{},title:tr("Alle Posteingänge")});
    Object.assign(state,{query:"",quickSearchOrigin:null,searchActive:false,searchFolderScope:false});
    return true;
  }
  function endSearch() {
    clearTimeout(searchTimer);
    $("#search").value = "";
    if (restoreQuickSearch(true)) {
      Deletion.reset();
      state.selected = 0;
      if (state.page === "mail") mail();
    }
    $("#search").focus({preventScroll:true});
  }
  function custom24(){
    try{return JSON.parse(localStorage.getItem("types24:"+state.root)||"[]").filter(v=>Array.isArray(v)&&/^ext:[a-z0-9+]+$/.test(v[0])).slice(0,12)}catch{return []}
  }
  function typeNames24(value){
    const labels=new Map(attachmentTypes());
    return value.split(",").map(k=>labels.get(k)||k).join(", ");
  }
  async function editTypes24(done){
    const p=document.createElement("div"),name=document.createElement("input"),ext=document.createElement("input"),key="types24:"+state.root,all=custom24();
    p.className="work19";name.placeholder=name.ariaLabel="Gruppenname";name.maxLength=40;
    ext.placeholder=ext.ariaLabel="Dateiendungen, z. B. STL, 3MF, STEP";ext.maxLength=220;
    let old="";
    const targets=document.createElement("div"),update=document.createElement("input"),label=document.createElement("label");
    update.type="checkbox";update.checked=true;label.append(update," Betroffene Filter anpassen");
    const prefs=await call("studio16",{op:"load21",key:"files22"})||{};
    const searches=structuredClone(state.prefs.saved_searches||[]);
    const files=[...(prefs.favorites||[]),prefs.last].filter(Boolean);
    for(const [id,title] of all)p.append(button("Bearbeiten · "+title,"edit",()=>{
      old=id;name.value=title;ext.value=id.slice(4).split("+").join(", ");
      const affected=[...files.filter(f=>f.types?.includes(old)),...searches.filter(f=>String(f.filters?.attachment_type||"").split(",").includes(old))];
      targets.textContent=affected.map(f=>f.name||"Letzte Ansicht").join(" · ");
      if(affected.length)targets.prepend(label);
      name.focus()
    }),button("Entfernen · "+title,"delete",async()=>{
      localStorage.setItem(key,JSON.stringify(all.filter(v=>v[0]!==id)));formDone();await done()
    }));
    p.append(targets,name,ext);modal("Eigene Dateigruppen",p,async()=>{
      const values=[...new Set(ext.value.toLowerCase().trim().split(/[,; ]+/).map(v=>v.replace(/^\./,"")))];
      const id="ext:"+values.sort().join("+");
      if(!name.value.trim()||values.length>16||values.some(v=>!(/^[a-z0-9]{1,12}$/).test(v)))throw Error("Name und bis zu 16 Dateiendungen angeben.");
      if((!old&&all.length>=12)||attachmentTypes().some(([k,t])=>k!==old&&(k===id||t.toLowerCase()===name.value.trim().toLowerCase())))throw Error("Gruppe bereits vorhanden oder 12 Gruppen erreicht.");
      if(old&&old!==id&&update.checked){
        const swap=v=>v===old?id:v;
        for(const f of files)if(f.types)f.types=f.types.map(swap);
        for(const f of searches)if(f.filters?.attachment_type)f.filters.attachment_type=f.filters.attachment_type.split(",").map(swap).join(",");
        if(files.length)await call("studio16",{op:"save21",key:"files22",data:prefs});
        if(searches.length){await call("setting",{key:"saved_searches",value:searches});state.prefs.saved_searches=searches}
      }
      localStorage.setItem(key,JSON.stringify([...all.filter(v=>v[0]!==old),[id,name.value.trim()]]));await done()
    })
  }
  function attachmentTypes() {
    return [["pdf","PDF"],["image",tr("Bilder")],["document",tr("Dokumente")],
      ["archive",tr("Archive")],["other",tr("Sonstige Dateien")],...[["word","Word"],["zip","ZIP"],["excel","Excel"],["power","PowerPoint"],["jpg","JPEG"],["png","PNG"],["webp","WebP"],["gif","GIF"],["heic","HEIC / HEIF"],["7z","7-Zip"],["rar","RAR"],["csv","CSV"],["txt","Text"],["rtf","RTF"],["odt","OpenDocument"],["mail","E-Mail"],["audio","Audio"],["video","Video"],["ics","Kalender"],...custom24(),["sheet",tr("Tabellen")]]];
  }
  // Match the MB unit shown in the mail list. Keep the saved threshold in bytes.
  const mailMB = 1024 * 1024;
  function searchSize(bytes) {
    return bytes > 0 ? (bytes / mailMB).toLocaleString(I18n.locale, {useGrouping:false}) : "";
  }
  function renderChips(){
    const bar=$("#search-chips");if(!bar)return;
    const focused=bar.contains(document.activeElement)?document.activeElement?.dataset?.chip:null;
    bar.replaceChildren();bar.hidden=true;
    if(state.page!=="mail" || !state.searchActive)return;
    const f=state.filters||{};
    function chip(key,label,remove){
      const b=button(label,"",()=>{
        remove();state.selected=0;state.checked.clear();
        if(!restoreQuickSearch())state.title=I18n.translate("Suchergebnisse");mail();
        const remaining=$("#search-chips")?.querySelector("button");
        (remaining||$("#search"))?.focus({preventScroll:true});
      },"search-chip");
      b.title=tr("{filter} entfernen",{filter:label});b.setAttribute("aria-label",b.title);b.dataset.chip=key;
      b.insertAdjacentHTML("beforeend",icon("close"));bar.append(b);
    }
    if(state.query)chip("query",I18n.translate("Suche · ")+state.query,()=>{state.query="";$("#search").value="";delete f.query;});
    if(state.localScope || state.account){
      chip("scope",state.localScope?I18n.translate("Lokale Ordner"):owner(state.account)?.email||I18n.translate("Postfach"),()=>{state.account=0;state.localScope=false;});
    }
    if(state.folder || !["all","inbox"].includes(state.kind) || state.searchFolderScope && state.kind==="inbox"){
      const name=state.folders.find(x=>x.id===state.folder)?.path||state.folders.find(x=>x.id===state.folder)?.name||builtins.find(x=>x[1]===state.kind)?.[0]||I18n.translate("Ordner");
      chip("folder",name,()=>{state.folder=0;state.kind="all";state.searchFolderScope=false;});
    }
    for(const [key,label] of [["from",I18n.translate("Von")],["to",I18n.translate("An")],["subject",I18n.translate("Betreff")],["body",I18n.translate("Nachrichtentext")],["since",I18n.translate("Ab")],["until",I18n.translate("Bis")]]){
      if(f[key])chip(key,label+" · "+f[key],()=>{delete f[key];if(key==="from")delete f.sender;if(key==="to")delete f.recipient;});
    }
    if(f.sender_domain)chip("sender_domain",tr("Absenderdomain")+" · "+f.sender_domain,()=>delete f.sender_domain);
    if(f.period_days)chip("period",I18n.translate("Letzte ")+f.period_days+I18n.translate(" Tage"),()=>delete f.period_days);
    if(f.attachments)chip("attachments",I18n.translate("Mit Anhang"),()=>delete f.attachments);
    for(const [key,text] of [["msgid27","Message-ID"],["delivery27","Zugestellt an"]])if(f[key])chip(key,text+" · "+f[key],()=>delete f[key]);
    if(f.list_id22)chip("list_id22","List-ID · "+f.list_id22,()=>delete f.list_id22);
    if(f.attachment_type){
      const type = typeNames24(f.attachment_type);
      chip("attachment_type",tr("Anhang")+" · "+(type || tr("Dateityp"))+" · nur lokal geladene Mails",()=>delete f.attachment_type);
    }
    if(f.larger_than_bytes>0)chip("larger_than_bytes",tr("E-Mail über {size} MB",{size:searchSize(f.larger_than_bytes)}),()=>delete f.larger_than_bytes);
    if(f.search_profile)chip("search_profile",SearchProfiles.label(f.search_profile),()=>delete f.search_profile);
    if(f.full_only)chip("full_only",tr("Nur vollständig lokal verfügbare E-Mails"),()=>delete f.full_only);
    if(f.archive_scope)chip("archive_scope",ArchiveTools.scopeName(f.archive_scope),()=>delete f.archive_scope);
    if(f.archive_group)chip("archive_group",tr("Identische E-Mails")+" · "+tr("Zusammenfassen"),()=>delete f.archive_group);
    if(f.unread || state.tab==="unread")chip("unread",I18n.translate("Ungelesen"),()=>{delete f.unread;if(state.tab==="unread")state.tab="";});
    if(f.starred || state.tab==="starred")chip("starred",I18n.translate("Markiert"),()=>{delete f.starred;if(state.tab==="starred")state.tab="";});
    if(f.favorite_label)chip("favorite",I18n.translate("Favorit · ")+(state.favoriteLabels?.find(x=>x.id===f.favorite_label)?.name||I18n.translate("Gruppe")),()=>delete f.favorite_label);
    if(f.category || state.category)chip("category",I18n.translate("Kategorie · ")+(state.category||f.category),()=>{delete f.category;state.category="";});
    const leave = button(tr("Suche beenden"),"chevron_left",endSearch,"search-end");
    leave.dataset.chip="end";
    bar.append(leave);
    bar.hidden=false;
    if(focused)bar.querySelector('[data-chip="'+focused+'"]')?.focus({preventScroll:true});
  }
  return {typeNames24,editTypes24,envelope,chooseColor,composeColor,accountHeading,destinationPicker,moveTo,finishFiling,filingNotice,shortcut,undoButton,activities,progress,contactHistory,renderChips,rememberSearchOrigin,restoreQuickSearch,endSearch,attachmentTypes,mailMB,searchSize};
})();
