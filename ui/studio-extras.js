"use strict";
const StudioExtras = (() => {
  function node(tag, text, cls) {
    const element = document.createElement(tag);
    if (text !== undefined) element.textContent = text;
    if (cls) element.className = cls;
    return element;
  }
  const pad = n => String(n).padStart(2,"0");
  function dates(text, reference = new Date()) {
    const found = new Map(), hits = [];
    const numeric = /(?<![\d./-])(?:(\d{4})-(\d{1,2})-(\d{1,2})|(\d{1,2})([./])(\d{1,2})(?:\5(\d{4}|\d{2})(?!\d)|\.)?)(?![\d./-])/gu;
    for (const match of text.matchAll(numeric)) {
      let day = Number(match[3] || match[4]), month = Number(match[2] || match[6]);
      if (I18n.locale === "en-US" && match[5] === "/") [day,month] = [month,day];
      hits.push({index:match.index, end:match.index+match[0].length, day,month,year:Number(match[1] || match[7] || 0)});
    }
    // Recognise written months in the selected language and the common German school-mail format.
    const names = new Map();
    for (const locale of new Set([I18n.locale,"de-DE"])) {
      const fmt = new Intl.DateTimeFormat(locale,{month:"long"});
      for (let index=0;index<12;index++) names.set(fmt.format(new Date(2020,index,1)).toLowerCase(),index+1);
    }
    const words = [...names.keys()].join("|");
    for (const pattern of [new RegExp("(\\d{1,2})\\.?\\s+(?:de\\s+)?("+words+")(?:\\s+(?:de\\s+)?(\\d{4}))?","giu"),new RegExp("("+words+")\\s+(\\d{1,2})(?:st|nd|rd|th)?(?:,?\\s+(\\d{4}))?","giu")]) {
      for (const m of text.matchAll(pattern)) {
        const first = names.get(m[1].toLowerCase());
        hits.push({index:m.index,end:m.index+m[0].length,day:Number(first?m[2]:m[1]),month:first||names.get(m[2].toLowerCase()),year:Number(m[3]||0)});
      }
    }
    hits.sort((a,b)=>a.index-b.index);
    for (const h of hits) {
      let year = h.year || hits.find(n=>n.index>h.index && n.index-h.index<40 && n.year)?.year || reference.getFullYear();
      if (year<100) year+=2000;
      if (year<1900 || year>2199) continue;
      const d = new Date(year,h.month-1,h.day,12);
      if (d.getMonth()+1!==h.month || d.getDate()!==h.day) continue;
      const t = text.slice(h.end,h.end+45).match(/^[ \t,]*(?:(?:um|at|à|alle|a las|às|ore)\s+)?([01]?\d|2[0-3]):([0-5]\d)(?!\d)/iu);
      const value = year+"-"+pad(h.month)+"-"+pad(h.day)+(t?"T"+pad(t[1])+":"+t[2]:"");
      found.set(value,value);
      if(found.size===12) break;
    }
    const values=[...found.values()];
    return values.filter(v=>v.includes("T")||!values.some(other=>other.startsWith(v+"T")));
  }
  async function eventFromMail(summary) {
    let m = await call("message",{id:summary.id});
    if (!m) return;
    if (m.body_state==="headers") {
      try {m=await call("body",{id:m.id}) || m;} catch (e) {notify(e.message);}
    }
    const reference = new Date(m.date), text = (m.body_text || "").split(/\n(?:>|-----Original Message-----)/)[0];
    const choices = dates((m.subject || "")+"\n"+text.slice(0,16000),isNaN(reference)?new Date():reference);
    const start = choices.length===1 ? choices[0] : "";
    return Forms.item("events",0,{title:m.subject || "",source_message:m.id,mailDates:choices,
      ...(start?{start,all_day:!start.includes("T")}:{})});
  }
  function eventLinks(body, item) {
    if(typeof PlannerExtras!=="undefined") PlannerExtras.context(body,item);
    if (!item.source_message) return;
    const tools = node("div",undefined,"event-source");
    tools.append(button(tr("Originalmail öffnen"),"mail",()=>call("window",{mode:"reader",seed:{id:item.source_message}})));
    const choices=item.mailDates||[];
    if (choices.length>1) {
      const select=node("select");
      select.setAttribute("aria-label",tr("Welches Datum aus der Mail übernehmen?"));
      select.add(new Option(tr("Datum aus der Mail wählen …"),""));
      select.add(new Option(tr("Datum selbst eingeben"),"manual"));
      select.required=true;
      for (const date of choices) select.add(new Option(new Intl.DateTimeFormat(I18n.locale,date.includes("T")?{dateStyle:"long",timeStyle:"short"}:{dateStyle:"long"}).format(new Date(date.includes("T")?date:date+"T12:00")),date));
      select.onchange=()=>{
        if(!select.value || select.value==="manual") return;
        const all=body.querySelector("#i-all_day"),start=body.querySelector("#i-start");
        if (all.checked===select.value.includes("T")) {all.checked=!all.checked;all.dispatchEvent(new Event("change"));}
        start.value=select.value;start.dispatchEvent(new Event("input"));start.dispatchEvent(new Event("change"));
      };
      const label=node("label",tr("Welches Datum aus der Mail übernehmen?"),"field");label.append(select);tools.append(label);
    }
    body.querySelector("#i-start").closest(".fields2").before(tools);
  }

  function installSearch(input) {
    const search=input.parentElement, scope=node("select");
    scope.setAttribute("aria-label",tr("Suchbereich"));
    for (const [value,label] of [["mail",tr("E-Mails")],["all",tr("Überall")],["pdf",tr("PDF-Anhänge")],["files",tr("Dateinamen")]]) scope.add(new Option(label,value));
    search.insertBefore(scope,input);
    const popup=node("div",undefined,"workspace-results");popup.hidden=true;
    popup.setAttribute("role","region");popup.setAttribute("aria-label",tr("Suchergebnisse"));search.append(popup);
    const mailInput=input.oninput, mailKey=input.onkeydown, mailPlaceholder=input.placeholder;
    const filter=search.querySelector("button");let timer=0,generation=0;
    const close=()=>{++generation;clearTimeout(timer);popup.hidden=true;popup.replaceChildren();};
    const groups={top:[tr("Top-Treffer"),"star"],mail:[tr("E-Mails"),"mail"],events:[tr("Kalender"),"calendar"],tasks:[tr("Aufgaben"),"tasks"],contacts:[tr("Kontakte"),"contacts"],notes:[tr("Notizen"),"notes"],mailnotes:[tr("Mailnotizen"),"notes"],pdf:[tr("PDF-Anhänge"),"attachment"],files:[tr("Dateinamen"),"attachment"]};
    const normalFilter=filter.onclick;
    scope.pdfSelection={};scope.fileSelection={};
    const scopeLimits=()=>scope.value==="pdf"?scope.pdfSelection:scope.value==="files"?scope.fileSelection:{};
    const areaTitle=()=>scope.value==="pdf"?tr("PDF-Suchbereich"):tr("Datei-Suchbereich");
    const folderName=row=>[row.account||tr("Lokale Ordner"),row.folder_path].join(" · ");
    function refreshFilter(){
      const files=["pdf","files"].includes(scope.value),selection=scopeLimits();
      const count=selection.archive_folders?.length;
      const text=files?areaTitle()+" · "+(selection.search_profile?SearchProfiles.label(selection.search_profile):
        count?tr("{count} Archivordner",{count}):selection.archive_scope?ArchiveTools.scopeName(selection.archive_scope):tr("Alle Ordner")):tr("Suchfilter");
      filter.hidden=scope.value!=="mail" && !files;
      filter.title=text;filter.setAttribute("aria-label",text);
      filter.onclick=files?wrap(fileFilter):normalFilter;
      filter.classList.toggle("pdf-limited",files && !!(selection.archive_scope||count||selection.search_profile));
    }
    async function fileFilter(){
      close();
      const target=scope.value,pdf=target==="pdf",initial=scopeLimits();
      const folders=await call("workspaceSearch",{group:"archiveFolders"});
      if(!input.isConnected||scope.value!==target||AppLock.locked)return;
      const box=node("div",undefined,"recipient-book"),field=node("label",tr("Suchbereich"),"field");
      const mode=node("select"),list=node("div",undefined,"recipient-book-options");
      const selected=new Set(initial.archive_folders||[]);
      mode.id=pdf?"pdf-location":"file-location";
      for(const value of (pdf?["all","only","exclude","choose"]:["all"])){
        const title=value==="choose"?tr("Archivordner auswählen"):value==="all"?tr("Alle Ordner"):ArchiveTools.scopeName(value);
        mode.add(new Option(title,value));
      }
      mode.add(new Option(SearchProfiles.title(),"profile"));
      mode.value=initial.search_profile?"profile":selected.size?"choose":initial.archive_scope||"all";
      const editor=SearchProfiles.editor(initial.search_profile,folders),holder=node("div");
      const name=node("label",tr("Name für einen Suchordner (optional)"),"field"),save=node("input");
      save.id="profile-save-name";name.append(save);
      field.append(mode);box.append(field,holder,name);
      if(!folders.length)list.append(node("small",tr("Keine Archivordner verfügbar.")));
      for(const f of folders){
        const check=node("input"),label=node("label",undefined,"check");
        check.type="checkbox";check.value=f.id;check.checked=selected.has(f.id);
        label.append(check,node("span",folderName(f)));
        list.append(label);
      }
      mode.onchange=()=>{
        holder.replaceChildren();name.hidden=mode.value!=="profile";name.style.display=name.hidden?"none":"";
        if(mode.value==="choose")holder.append(list);
        if(mode.value==="profile")holder.append(editor.body);
      };
      mode.onchange();
      modal(areaTitle(),box,async()=>{
        let filters={};
        if(mode.value==="profile"){
          filters={search_profile:editor.read()};
          await SearchProfiles.saveFiles(target,input.value.trim(),save.value.trim(),filters);
        }else if(mode.value==="choose"){
          const ids=Array.from(list.querySelectorAll(":checked"),cb=>Number(cb.value));
          if(!ids.length)throw Error(tr("Bitte mindestens einen Archivordner auswählen."));
          filters={archive_folders:ids};
        }else if(mode.value!=="all")filters={archive_scope:mode.value};
        if(!input.isConnected||scope.value!==target||AppLock.locked)return;
        scope[pdf?"pdfSelection":"fileSelection"]=filters;
        refreshFilter();
        requestAnimationFrame(()=>{input.focus();show();});
      },tr("Übernehmen"));
    }
    async function open(kind,row){
      MailNavigation.rememberSearch(scope.value,input.value,scopeLimits());
      close();
      if(kind==="mailnotes")return ReaderTools.openMail(row.id);
      if(kind==="pdf")return AttachmentPreview.open(row);
      if(kind==="preview")return SearchOptions.preview(row);
      if(["mail","top","files"].includes(kind))return openMessage(row);
      if(kind==="contacts"){ContactBook.saved(row.id);await navigate("contacts");document.querySelector('.contact-row[aria-pressed="true"]')?.click();return;}
      if(kind==="notes"){
        Notes15.select(row.id);await navigate("notes");
      }else await Forms.item(kind,row.id);
    }
    async function show(){
      close();const version=generation,query=input.value.trim().slice(0,256);
      if(!query || scope.value==="mail") return;
      try{
        const limits=scopeLimits();
        const result=await call("workspaceSearch",{query,group:scope.value==="all"?"":scope.value,...SearchOptions.flags(),...limits,coverage:true});
        if(generation!==version || !input.isConnected || AppLock.locked)return;
        const notes=scope.value==="all"?(await call("desk15",{op:"list",query})).filter(x=>!x.trash):[];
        if(generation!==version || !input.isConnected || AppLock.locked)return;
        if(scope.value==="all")result.notes=notes;
        for(const [kind,[label,ico]] of Object.entries(groups)){
          if(!result[kind]?.length || (kind==="top" && result[kind].length<2))continue;
          const section=node("section");section.append(node("h3",label));popup.append(section);
          const render=(items,offset)=>{
            for(const row of items.slice(0,8)){
              const buttonEl=button(row.filename || row.title || row.hint || tr("(ohne Betreff)"),ico,()=>open(kind,row));
              if(kind==="pdf"){
                const path=folderName(row);
                buttonEl.append(node("small",path,"pdf-location"));
                buttonEl.title=[row.filename,path,row.subject,tr("Seite {page}",{page:row.page})].filter(Boolean).join(" · ");
                buttonEl.setAttribute("aria-label",buttonEl.title);
              }
              if(row.page)buttonEl.append(MailDocuments.excerpt(row));
              if(row.hint)buttonEl.append(node("small",row.hint));
              if(kind==="top")SearchOptions.emphasize(buttonEl,query);
              section.append(kind==="files"?SearchOptions.fileChoice(buttonEl,row,()=>open("preview",row)):buttonEl);
            }
            if(items.length>8){
              const more=button(tr("Weitere Ergebnisse"),"chevron_down",async()=>{
                more.disabled=true;
                try{
                  const next=kind==="notes"?notes.slice(offset+8):(await call("workspaceSearch",{query,group:kind,offset:offset+8,...SearchOptions.flags(),...limits}))[kind];
                  if(version===generation){more.remove();render(next,offset+8);}
                }finally{more.disabled=false;}
              });section.append(more);
            }
          };
          render(result[kind],0);
        }
        if(!popup.children.length)for(const variant of result.spelling||[]){
          popup.append(button(tr("Meintest du „{text}“?",{text:variant}),"search",async()=>{
            if(version!==generation || AppLock.locked)return;
            input.value=variant;input.focus();await show();
          }));
        }
        if(result.pdf_pending)popup.append(node("p",tr("Weitere PDFs werden im Hintergrund durchsuchbar gemacht.")));
        else if(!popup.children.length)popup.append(node("p",tr("Keine Treffer.")));
        if(result.incomplete>0){
          const group=scope.value;
          const selection={kind:"all",query,pdf:group==="pdf",include_trash:SearchOptions.flags().include_trash,...limits};
          popup.prepend(SearchOptions.coverage(result.incomplete,false,selection,async()=>{
            if(input.isConnected && scope.value===group && input.value.trim().slice(0,256)===query)await show();
          }));
        }
        popup.hidden=false;
      }catch(e){if(generation===version){popup.replaceChildren(node("p",e.message));popup.hidden=false;}}
    }
    const indexed=()=>{if(!input.isConnected){document.removeEventListener("sioni-pdf-index",indexed);return;}
      if(!popup.hidden && input===document.activeElement && ["all","pdf"].includes(scope.value))show();};
    document.addEventListener("sioni-pdf-index",indexed);
    input.oninput=()=>{
      close();if(scope.value==="mail")return mailInput();
      timer=setTimeout(show,220);
    };
    scope.onchange=()=>{
      clearTimeout(searchTimer);close();refreshFilter();
      input.placeholder=scope.value==="files"?tr("Dateinamen von Anhängen suchen …"):scope.value==="pdf"?tr("Im Text von PDF-Anhängen suchen …"):scope.value==="all"?tr("In allen Bereichen suchen …"):mailPlaceholder;input.ariaLabel=input.placeholder;
      if(scope.value==="mail")input.value=state.query;else {if(scope.value!=="files")MailDocuments.start();show();}input.focus();
    };
    input.onkeydown=e=>{
      if(scope.value==="mail")return mailKey(e);
      if(e.key==="Escape"){e.preventDefault();close();}
      else if(e.key==="ArrowDown"){e.preventDefault();popup.querySelector("button")?.focus();}
      else if(e.key==="Enter"){e.preventDefault();if(!popup.hidden && popup.querySelector("button:not(.offline-search-download)"))popup.querySelector("button:not(.offline-search-download)").click();else show();}
    };
    popup.onkeydown=e=>{const buttons=[...popup.querySelectorAll("button")],i=buttons.indexOf(document.activeElement);
      if(e.key==="Escape"){close();input.focus();}else if(["ArrowDown","ArrowUp"].includes(e.key)){e.preventDefault();buttons[Math.max(0,Math.min(buttons.length-1,i+(e.key==="ArrowDown"?1:-1)))]?.focus();}};
    document.addEventListener("pointerdown",e=>{if(!search.contains(e.target))close();});
  }
  return {dates,eventFromMail,eventLinks,installSearch,node};
})();

const MailSplitters = (() => {
  function handle(container, pane, vertical, key, limits, apply) {
    const grip=StudioExtras.node("div",undefined,vertical?"reader-width-handle":"reply-size-handle");
    const name=vertical?tr("Breite des Lesebereichs ändern"):tr("Höhe der Direktantwort ändern");
    grip.tabIndex=0;
    grip.setAttribute("role","separator");
    grip.setAttribute("aria-orientation",vertical?"vertical":"horizontal");
    grip.setAttribute("aria-label",name);
    grip.title=vertical?tr("Zwischen Mailliste und Lesebereich ziehen. Auch mit den Pfeiltasten verstellbar.")
      :tr("Zum Vergrößern nach oben ziehen. Auch mit den Pfeiltasten verstellbar.");
    if(state.prefs[key])apply(state.prefs[key]);
    const size=()=>Math.round(pane.getBoundingClientRect()[vertical?"width":"height"]);
    const axis=e=>vertical?e.clientX:e.clientY;
    function values(){
      const {min,max}=limits();
      grip.setAttribute("aria-valuemin",String(min));
      grip.setAttribute("aria-valuemax",String(max));
      grip.setAttribute("aria-valuenow",String(size()));
    }
    function resize(requested){
      const {min,max}=limits();
      apply(Math.round(Math.max(min,Math.min(max,requested))));values();
    }
    function save(){
      const value=size();
      if(value<=0)return;
      state.prefs[key]=value;
      call("setting",{key,value}).catch(showError);
    }
    let drag=null;
    grip.onpointerdown=e=>{
      if(e.button!==0 || drag)return;
      e.preventDefault();grip.focus({preventScroll:true});
      drag={id:e.pointerId,origin:axis(e),size:size()};
      grip.setPointerCapture(e.pointerId);container.classList.add("pane-resizing");
    };
    grip.onpointermove=e=>{
      if(drag?.id===e.pointerId)resize(drag.size+(axis(e)-drag.origin)*(vertical?1:-1));
    };
    function finish(e,commit){
      if(drag?.id!==e.pointerId)return;
      if(!commit)apply(drag.size);
      const changed=commit && size()!==drag.size;
      drag=null;container.classList.remove("pane-resizing");
      if(grip.hasPointerCapture(e.pointerId))grip.releasePointerCapture(e.pointerId);
      values();if(changed)save();
    }
    grip.onpointerup=e=>finish(e,true);
    grip.onpointercancel=grip.onlostpointercapture=e=>finish(e,false);
    grip.onfocus=values;
    grip.onkeydown=e=>{
      const {min,max}=limits();
      const requested={Home:min,End:max,
        [vertical?"ArrowLeft":"ArrowDown"]:size()-24,[vertical?"ArrowRight":"ArrowUp"]:size()+24}[e.key];
      if(requested===undefined)return;
      e.preventDefault();resize(requested);save();
    };
    requestAnimationFrame(values);
    return grip;
  }
  function replyHeight(foot,editorId){
    const reader=foot.parentElement;
    const limits=()=>{
      const max=Math.max(1,Math.floor(reader.clientHeight*.76));
      return {min:Math.min(176,max),max};
    };
    const grip=handle(reader,foot,false,"inline_reply_height",limits,
      value=>foot.style.setProperty("--reply-height",value+"px"));
    grip.setAttribute("aria-controls",editorId);return grip;
  }
  function readerWidth(grid){
    const list=grid.querySelector(".messages"),reader=grid.querySelector("#reader");
    const limits=()=>({min:200,max:Math.max(200,Math.floor(list.getBoundingClientRect().width+reader.getBoundingClientRect().width)-260)});
    const grip=handle(grid,list,true,"reading_pane_list_width",limits,
      value=>grid.style.setProperty("--saved-list-width",value+"px"));
    grip.setAttribute("aria-controls",reader.id);
    grid.append(grip);
  }
  return {replyHeight,readerWidth};
})();


const InlineReply = (() => {
  const drafts = new Map();
  const same = (a,b) => a.text===b.text && a.html===b.html && JSON.stringify(a.options)===JSON.stringify(b.options);
  function target(m) {
    const own = state.accounts.some(a=>a.email.trim().toLowerCase()===String(m.sender).trim().toLowerCase());
    return own ? m.recipient : m.reply_to || m.sender;
  }
  function enabled(m) {
    return state.prefs.inline_reply!==false && !!m.account_id && !!target(m) &&
      !m.pgp_kind && !m.smime_kind && m.body_state!=="headers" && !["outbox","drafts"].includes(m.folder_kind);
  }
  function flush(draft) {
    clearTimeout(draft.timer);
    if (!draft.pending) {
      draft.pending=(async()=>{
        while (!same(draft.saved,draft.content)) {
          const next=draft.content;
          await call("inlineWrite",{id:draft.id,before:draft.saved.text,beforeHtml:draft.saved.html,beforeOptions:draft.saved.options,...next});
          draft.saved=next;
        }
      })().finally(()=>{draft.pending=null;});
    }
    return draft.pending;
  }
  function flushAll(){return Promise.all([...drafts.values()].map(flush));}

  async function expand(foot,m) {
    const focusOpen=()=>{
      const field=foot.querySelector(".inline-editor");if(field)field.focus();
      return !!field;
    };
    if(focusOpen())return;
    const [{Smileys},saved]=await Promise.all([import("./smileys.js"),
      drafts.has(m.id) ? null : call("inlineRead",{id:m.id,rich:true,options:true})]);
    if(!foot.isConnected || focusOpen())return;
    let draft=drafts.get(m.id);
    if(!draft){
      draft={id:m.id,saved,content:saved,token:crypto.randomUUID(),busy:false};
      drafts.set(m.id,draft);
    }
    const plain=!draft.content.html && state.prefs.compose_format==="plain";
    const recipient=StudioExtras.node("span",tr("Antwort an {address}",{address:target(m)}),"inline-recipient");
    const editor=StudioExtras.node("div",undefined,"inline-editor");
    editor.id="inline-reply-"+m.id;
    if(draft.content.options?.signatureInserted)editor.dataset.signatureInserted="true";
    editor.dataset.to=target(m);editor.dataset.subject=m.subject||"";editor.dataset.sender=m.account_id;
    editor.contentEditable=plain?"plaintext-only":"true";
    editor.setAttribute("role","textbox");
    editor.setAttribute("aria-multiline","true");
    editor.setAttribute("aria-label",recipient.textContent);
    if(draft.content.html) editor.innerHTML=RichMail.cleanMarkup(draft.content.html);
    else editor.innerText=draft.content.text;
    const bar=StudioExtras.node("div",undefined,"inline-format");
    const actions=StudioExtras.node("div",undefined,"inline-actions");
    const status=StudioExtras.node("small");status.setAttribute("role","status");
    const failure=e=>{status.textContent=e.message;};
    let selectedFiles=[...(draft.content.options?.files||[])],replyDate=draft.content.options?.date||"";
    function options(){return {...(editor.dataset.signatureInserted==="true"?{signatureInserted:true}:{}),...(replyDate?{date:replyDate}:{}),...(selectedFiles.length?{files:selectedFiles.slice()}:{})};}
    function changed(){
      const text=editor.innerText, hasContent=text.length>0 || !!editor.querySelector("img,hr,table");
      draft.content={text,html:plain || !hasContent ? "" : editor.innerHTML,options:options()};
      clearTimeout(draft.timer);draft.timer=setTimeout(()=>flush(draft).catch(failure),350);
    }
    const signatureValue=await ComposeTools.signatureFor(m.account_id);
    if(!foot.isConnected||focusOpen())return;
    const signature=()=>signatureValue;
    const full=button(tr("Im Schreibfenster fortsetzen"),"external",()=>act(true));
    const send=button(tr("Senden"),"send",()=>act(false),"primary");
    async function act(popout,confirmed=false) {
      if(draft.busy)return;
      if(!popout && !selectedFiles.length && !draft.content.text.trim() && !editor.querySelector("img,hr,table")){editor.focus();return;}
      if(!popout && !confirmed && !selectedFiles.length && state.prefs.attachment_reminder!==false && Forms.mentionsAttachment(draft.content.text)){
        confirmBox(tr("Anhang erwähnst du im Text"),tr("Die Nachricht enthält noch keine Datei. Trotzdem senden?"),()=>act(false,true),tr("Ohne Anhang senden"));return;
      }
      draft.busy=true;editor.inert=true;bar.inert=true;actions.inert=true;send.disabled=true;full.disabled=true;
      try {
        await flush(draft);
        if(popout){
          await call("window",{mode:"compose",seed:{type:"reply",id:m.id,account:m.account_id,inlineSource:m.id,inlineFormat:plain?"plain":"html"}});
        }else{
          const to=target(m);
          if(!await MailPolicy.inline(m.account_id,to,!!selectedFiles.length,()=>act(true)))return;
          const quoted=m.body_text||Forms.documentPlain(m.body_html),header=tr("Am {date} schrieb {sender}:",{date:dateTime(m.date),sender:m.sender_name||m.sender});
          const sig=editor.dataset.signatureInserted==="true"||editor.querySelector("[data-editor-signature]")?null:ComposeTools.current(signature(),false),tail=[];
          const quotedText=header+"\n"+quoted.split("\n").map(line=>"> "+line).join("\n");
          if(sig?.text)tail.push(sig.text);
          tail.push(quotedText);
          const outgoing=editor.cloneNode(true);
          if(sig&&!plain)outgoing.append(document.createElement("br"),ComposeTools.signatureNode(sig,false));
          const rich=plain?{html:"",inline_images:[]}:RichMail.output(outgoing);
          if(!plain)rich.html+="<div><br></div><div>"+esc(quotedText).replace(/\n/g,"<br>")+"</div>";
          const identity={account_id:m.account_id};
          if(!await SharedSend.review(identity,null))return;
          const delay=Number(state.prefs.undo_seconds??10);
          await call("queueSend",{...identity,to,subject:/^(re|aw):/i.test(m.subject||"")?m.subject:"Re: "+(m.subject||""),
            text:[draft.content.text,...tail].join("\n\n"),...rich,mail_format:plain?"plain":"html",files:selectedFiles,reply_due:replyDate,
            is_reply:true,reply_name_address:m.sender,reply_name:m.sender_name,in_reply_to:m.message_id,
            references:[m.references||m.in_reply_to,m.message_id].filter(Boolean).join(" "),token:draft.token,
            due:Math.floor(Date.now()/1000)+delay,inline_source:m.id,inline_text:draft.saved.text,inline_html:draft.saved.html,inline_options:draft.saved.options});
          notify(tr("Antwort im Postausgang."));
        }
        drafts.delete(m.id);mount(foot,m);
      }finally{draft.busy=false;editor.inert=false;bar.inert=false;actions.inert=false;send.disabled=false;full.disabled=false;}
    }
    const attachments=StudioExtras.node("span",undefined,"inline-file-chips");
    function drawFiles(){
      attachments.replaceChildren();
      for(const file of selectedFiles)attachments.append(button(file.filename+" ×","attachment",()=>{
        selectedFiles=selectedFiles.filter(x=>x.id!==file.id);changed();drawFiles();
      }));
    }
    const fromMail=ib(tr("Aus meinen Mails"),"attachment",()=>MailDocuments.pickAttachment(file=>{
      if(!selectedFiles.some(x=>x.id===file.id)){selectedFiles.push(file);changed();drawFiles();}
    }));
    const reminder=MailDocuments.bindReminder(()=>replyDate,date=>{replyDate=date;changed();},true);
    drawFiles();actions.append(status,attachments,fromMail,reminder,full,send);
    foot.classList.add("inline-reply");
    foot.replaceChildren(MailSplitters.replyHeight(foot,editor.id),recipient,bar,editor,actions);
    // The HTML editor reports typing and formatting, plain text only needs input events.
    if(plain)editor.addEventListener("input",changed);
    editor.addEventListener("blur",()=>flush(draft).catch(failure));
    RichMail.install(editor,bar,Forms.templateButton(editor,changed),signature,Smileys,plain,{dirty:changed,embedded:true});
    editor.focus({preventScroll:true});
  }
  function mount(foot,m){
    foot.classList.remove("inline-reply");
    const inline=enabled(m);
    const reply=button(inline?tr("Direkt antworten"):tr("Antwort schreiben"),"reply",()=>inline?expand(foot,m):regular(m),"primary");
    foot.replaceChildren(reply);
    if(drafts.has(m.id)&&inline&&foot.isConnected)expand(foot,m).catch(showError);
  }
  async function regular(m){
    const saved=await call("inlineRead",{id:m.id,rich:true,options:true});
    return call("window",{mode:"compose",seed:{type:"reply",id:m.id,account:m.account_id,...(saved.text||saved.html||Object.keys(saved.options||{}).length?{inlineSource:m.id}:{})}});
  }
  return {mount,expand,regular,enabled,flushAll};
})();

const BackupSchedule = (() => {
  let pending=null, report=null, nextTry=0, timer=0;
  const due=c=>c?.enabled && Date.now()-(c.last||0)*1000>=86400000;
  const hint="Ohne Sicherungskennwort kann jeder mit der Datei deine Mails lesen und deine gespeicherten Postfachanmeldungen verwenden. Private OpenPGP-Schlüssel bleiben an dein Windows-Konto gebunden.";
  function progress(p) {
    if(!report || report.state!=="running")report={state:"running"};
    Object.assign(report,p);refresh();
  }
  function statusButton(){
    if(!report)return null;
    const r=report, running=r.state==="running", failed=r.state==="error";
    const label=running ? tr("Sicherung läuft")+(r.total?" · "+Math.floor(100*r.current/r.total)+" %":" …") :
      failed ? tr("Sicherung fehlgeschlagen") : tr("Sicherung gespeichert");
    const path=displayPath(r.state==="running"?(r.partial||r.path||""):(r.path||""));
    const info=[running && r.label?I18n.progress(r.label,r):"",path,r.error||r.warning||""].filter(Boolean);
    const b=button(label,running?"clock":failed?"warning":"check",()=>{
      const panel=document.createElement("div");
      for(const line of info)panel.append(StudioExtras.node("p",line,"dialog-detail"));
      if(!info.length)panel.append(StudioExtras.node("p",label));
      modal(label,panel);
    },"status-detail backup-status");b.title=[label,...info].join("\n");return b;
  }
  function refresh(){
    const slot=document.getElementById("backup-status-slot");if(!slot || AppLock.locked)return;
    const b=statusButton();slot.replaceChildren(...(b?[b]:[]));
  }
  function launch(cmd,args,path){
    if(pending)return Promise.reject(Error(tr("Eine Sicherung läuft bereits.")));
    report={state:"running",path,label:"Sicherung wird geschrieben"};refresh();
    pending=(async()=>{
      try{
        const saved=await call(cmd,args);
        if(!saved?.path){report=null;return saved;}
        report={...saved,state:"done"};nextTry=0;
        if(saved.date && !AppLock.locked){state.prefs.last_backup=saved;const last=document.getElementById("last-backup-date");if(last){last.textContent=tr("Letzte Sicherung am {date}",{date:dateTime(saved.date)});last.hidden=!!document.getElementById("stamp201");}
        const stamp=document.getElementById("stamp201");if(stamp){stamp.textContent=dateTime(saved.date);document.getElementById("proof201").textContent=saved.verified201?"Bestanden":"Kein Prüfprotokoll";document.getElementById("backup-info201").textContent=(saved.full201?"Vollsicherung":"Nur Einstellungen")+(saved.device201?" · Mit Kennwort übertragbar":" · Kontozugänge prüfen");}}
        if(!AppLock.locked)notify(tr("Sicherung gespeichert")+(saved.warning?" · "+I18n.error(saved.warning):""));
        return saved;
      }catch(e){
        const reason=I18n.error(e.message||String(e));report={state:"error",path,error:reason};
        nextTry=Date.now()+300000;
        if(!AppLock.locked)notify(tr("Sicherung fehlgeschlagen")+" · "+reason);
        throw e;
      }finally{pending=null;refresh();}
    })();
    return pending;
  }
  const manualKey="manual_backup_password_protected";
  let protectionRevision=0;
  function manualProtected(){return state.prefs[manualKey]!==false;}
  function paintProtection(b,value,loading=false){
    const label=tr(typeof value==="boolean"?(value?"Passwortschutz an":"Passwortschutz aus"):(loading?"Wird geladen …":"Status nicht verfügbar"));
    const scope=tr(b.dataset.backupKind==="manual"?"Einrichtung sichern":"Automatische Sicherungen");
    b.dataset.state=typeof value==="boolean"?(value?"on":"off"):"unknown";
    const glyph=typeof value==="boolean"?(value?"lock":"unlock"):(loading?"clock":"info");
    b.innerHTML=icon(glyph)+'<span class="txt"></span>';
    b.querySelector(".txt").textContent=label;
    b.setAttribute("aria-label",[scope,label,tr("Passwortschutz ändern")].join(" · "));
    b.title=b.getAttribute("aria-label");
  }
  function reflectAutomatic(config){
    ++protectionRevision;
    const badge=document.querySelector('.backup-protection[data-backup-kind="automatic"]');
    if(badge)paintProtection(badge,config.passwordProtected);
    return config;
  }
  async function setManualProtection(value){
    if(value!==manualProtected())await call("setting",{key:manualKey,value});
    state.prefs[manualKey]=value;
    const badge=document.querySelector('.backup-protection[data-backup-kind="manual"]');
    if(badge)paintProtection(badge,value);
  }
  function protectionBadge(kind){
    const b=button("","",()=>protectionDialog(b),"backup-protection");
    b.dataset.backupKind=kind;b.setAttribute("aria-haspopup","dialog");
    if(kind==="manual")paintProtection(b,manualProtected());
    else {
      const revision=protectionRevision;
      paintProtection(b,null,true);
      call("automaticBackupStatus").then(c=>{if(revision===protectionRevision)paintProtection(b,c?.passwordProtected);})
        .catch(()=>{if(revision===protectionRevision)paintProtection(b,null);});
    }
    return b;
  }
  async function protectionDialog(b){
    const manual=b.dataset.backupKind==="manual";
    const current=manual?manualProtected():(await call("automaticBackupStatus"))?.passwordProtected;
    if(!b.isConnected || $("#dialog").open)return;
    if(typeof current!=="boolean")throw Error(tr("Status nicht verfügbar"));
    paintProtection(b,current);
    const enable=!current, box=StudioExtras.node("div",undefined,"backup-fields");
    const title=tr(manual?"Einrichtung sichern":"Automatische Sicherungen");
    const action=tr(enable?"Passwortschutz einschalten":"Passwortschutz ausschalten");
    const note=manual && enable?"Beim nächsten manuellen Sichern ist der Kennwortschutz vorausgewählt. Dein Kennwort gibst du beim Sichern ein.":
      enable?"Dieses Kennwort gilt für künftige automatische Sicherungen.":
      manual?"Die nächste manuelle Sicherung ist ohne Kennwort voreingestellt. Bereits geschützte Dateien behalten ihr Kennwort.":
      "Neue automatische Sicherungen werden ohne Kennwort erstellt. Bereits geschützte Dateien behalten ihr Kennwort.";
    box.append(StudioExtras.node("p",tr(note),"dialog-detail"));
    let pass,repeat;
    if(!manual && enable){
      pass=document.createElement("input");pass.type="password";pass.autocomplete="new-password";field(box,"Sicherungskennwort",pass);
      repeat=document.createElement("input");repeat.type="password";repeat.autocomplete="new-password";field(box,"Kennwort wiederholen",repeat);
    }
    modal(title,box,async()=>{
      if(manual)await setManualProtection(enable);
      else{
        if(enable && !pass.value)throw Error(tr("Bitte ein Kennwort eingeben."));
        if(enable && pass.value!==repeat.value)throw Error(tr("Die Kennwörter stimmen nicht überein."));
        const config=await call("configureAutomaticBackup",{protectionOnly:true,passwordProtected:enable,password:pass?.value||""});
        reflectAutomatic(config);
      }
    },action);
    if(pass)pass.focus();
  }
  const field=(box,title,control)=>{const label=StudioExtras.node("label",tr(title),"field");label.append(control);box.append(label);return control;};
  function configFields(box,current){
    let folder=current.folder || "";
    function check(title,initial,target){
      const input=document.createElement("input");input.type="checkbox";input.checked=initial;
      const label=StudioExtras.node("label",undefined,"check");label.append(input,document.createTextNode(tr(title)));target.append(label);return input;
    }
    const enabled=check("Einmal täglich bei laufender App sichern",!!current.enabled,box);
    const choose=button(folder?displayPath(folder):tr("Sicherungsordner wählen"),"folder",async()=>{
      const path=await pick("directory",tr("Sicherungsordner wählen"));
      if(path){folder=path;choose.querySelector(".txt").textContent=displayPath(path);choose.title=displayPath(path);}
    });box.append(choose);
    const keep=document.createElement("select");for(const count of [3,5,10])keep.add(new Option(String(count),String(count)));
    keep.value=String(current.keep||5);field(box,"Anzahl aufzubewahrender Sicherungen",keep);
    const protect=check("Sicherung mit Kennwort schützen",!!current.passwordProtected,box);
    const fields=StudioExtras.node("div",undefined,"backup-fields");box.append(fields);
    const pass=document.createElement("input");pass.type="password";pass.autocomplete="new-password";
    field(fields,current.passwordProtected?"Neues Kennwort (optional)":"Sicherungskennwort",pass);
    const repeat=document.createElement("input");repeat.type="password";repeat.autocomplete="new-password";field(fields,"Kennwort wiederholen",repeat);
    const note=StudioExtras.node("p",tr(hint),"dialog-detail");box.append(note);
    const draw=()=>{fields.hidden=!protect.checked;note.hidden=protect.checked;};protect.onchange=draw;draw();
    return async()=>{
      if(!enabled.checked && current.enabled && folder===current.folder && !pass.value && protect.checked===current.passwordProtected && Number(keep.value)===current.keep)return call("configureAutomaticBackup",{disable:true}).then(reflectAutomatic);
      if(!folder)throw Error(tr("Bitte einen Sicherungsordner wählen."));
      if(protect.checked){
        if(!pass.value && !current.passwordProtected)throw Error(tr("Bitte ein Kennwort eingeben oder den Kennwortschutz ausschalten."));
        if(pass.value!==repeat.value)throw Error(tr("Die Kennwörter stimmen nicht überein."));
      }
      const protection={passwordProtected:protect.checked,password:protect.checked?pass.value:""};
      const samePlan=current.configured && enabled.checked===current.enabled && folder===current.folder && Number(keep.value)===current.keep;
      if(samePlan && (protect.checked!==current.passwordProtected || protection.password))return call("configureAutomaticBackup",{protectionOnly:true,...protection}).then(reflectAutomatic);
      return call("configureAutomaticBackup",{enabled:enabled.checked,folder,keep:Number(keep.value),...protection}).then(reflectAutomatic);
    };
  }
  async function settings(){
    const current=await call("automaticBackupStatus")||{},panel=StudioExtras.node("div",undefined,"backup-fields");
    if(current.last)panel.append(StudioExtras.node("p",tr("Letzte Sicherung am {date}",{date:dateTime(new Date(current.last*1000))})));
    if(current.lastError)panel.append(StudioExtras.node("p",I18n.error(current.lastError)));
    const save=configFields(panel,current);let saving=false;
    const apply=async force=>{
      if(saving)return false;saving=true;
      try{
        const config=await save();
        if(!panel.isConnected || !$("#dialog").open)return false;
        formDone();
        const first=!current.configured || current.folder!==config.folder;
        if(force || first || due(config))launch("automaticBackup",{force:force||first},config.folder).catch(()=>{});
      }finally{saving=false;}
    };
    if(current.configured)panel.append(button(tr("Jetzt sichern"),"download",()=>apply(true)));
    modal(tr("Automatische Sicherungen"),panel,()=>apply(false),tr(current.configured?"Speichern":"Jetzt sichern"));
  }
  function importOption(parent){
    const box=StudioExtras.node("div",undefined,"before-import"),line=StudioExtras.node("label",undefined,"check"),choice=document.createElement("input");
    choice.type="checkbox";line.append(choice,document.createTextNode(tr("Jetzt sichern und danach importieren")));box.append(line);parent.append(box);
    const details=StudioExtras.node("div",undefined,"backup-fields");box.append(details);details.hidden=true;
    let setup,loaded,folder="";
    async function load(){
      const current=await call("automaticBackupStatus")||{};folder=current.folder||"";
      if(current.configured)details.append(StudioExtras.node("small",displayPath(folder)));else setup=configFields(details,current);
    }
    const ready=()=>loaded ||= load().catch(e=>{loaded=null;throw e;});
    choice.onchange=wrap(async()=>{details.hidden=!choice.checked;if(choice.checked)await ready();});
    return async()=>{
      if(!choice.checked)return false;
      await ready();if(setup)folder=(await setup()).folder;
      if(!box.isConnected || !$("#dialog").open)throw Error(tr("Abgebrochen."));
      if(pending)throw Error(tr("Eine Sicherung läuft bereits."));
      formDone();await launch("automaticBackup",{force:true},folder);
      while(state.busy)await new Promise(r=>window.addEventListener("sioni-job-idle",r,{once:true}));
      return true;
    };
  }
  async function tick(){
    if(pending || AppLock.locked || Date.now()<nextTry)return;
    try{const c=await call("automaticBackupStatus");if(!pending && due(c))await launch("automaticBackup",{force:false},c.folder);}
    catch(e){nextTry=Date.now()+300000;}
  }
  function start(){if(timer)return;tick();timer=setInterval(tick,300000);}
  return {settings,importOption,start,progress,statusButton,launch,hint,protectionBadge,manualProtected,setManualProtection};
})();
