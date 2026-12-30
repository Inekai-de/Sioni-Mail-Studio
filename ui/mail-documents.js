"use strict";
const MailDocuments = (() => {
  const element=(name,cls,text)=>{const el=document.createElement(name);if(cls)el.className=cls;if(text!=null)el.textContent=text;return el;};
  async function pdfDocument(encoded) {
    const api=await import("./pdfjs/pdf.min.mjs"), assets=new URL("./pdfjs/",document.baseURI).href;
    api.GlobalWorkerOptions.workerSrc=assets+"pdf.worker.min.mjs";
    const data=Uint8Array.fromBase64?Uint8Array.fromBase64(encoded):Uint8Array.from(atob(encoded),ch=>ch.charCodeAt(0));
    return api.getDocument({data,cMapUrl:assets+"cmaps/",cMapPacked:true,standardFontDataUrl:assets+"standard_fonts/",
      wasmUrl:assets+"wasm/",iccUrl:assets+"iccs/",useWorkerFetch:true,isEvalSupported:false,enableXfa:false,disableFontFace:true,
      maxImageSize:80000000,canvasMaxAreaInBytes:32000000});
  }

  let timer,notice,active=false;
  function announce() {
    if(!notice)notice=setTimeout(()=>{notice=0;document.dispatchEvent(new Event("sioni-pdf-index"));},700);
  }
  function start(delay=600) {
    if(mode!=="main" || active)return;
    clearTimeout(timer);timer=setTimeout(work,delay);
  }
  async function work() {
    if(active)return;
    active=true;
    let task,nextDelay=45000,fail26;
    try {
      if(AppLock.locked || !document.querySelector("#shell"))return;
      const job=await call("pdfIndexNext");
      if(!job)return;
      nextDelay=350;
      if(job.again)return;
      let cursor=job.page;
      const save=(pages,done,reason26="")=>call("pdfIndexPages",{id:job.id,token:job.token,page:cursor,pages,done,reason26});
      fail26=async reason=>{await save([],true,reason);announce()};
      task=await pdfDocument(job.data);
      job.data="";
      // An encrypted PDF never opens a password prompt during background indexing.
      const passwordRequested=new Promise(resolve=>{task.onPassword=()=>resolve(null);});
      let doc;
      try {doc=await Promise.race([task.promise,passwordRequested]);}catch(e){
        if(["PasswordException","InvalidPDFException","UnknownErrorException"].includes(e.name)){
          await fail26(e.name==="PasswordException"?"Kennwortschutz":"Beschädigte PDF");return;
        }
        throw e;
      }
      if(!doc){await fail26("Kennwortschutz");return;}
      while(cursor<=doc.numPages && !AppLock.locked){
        const pages=[];
        for(let i=cursor;i<=doc.numPages && pages.length<4;i++){
          const page=await doc.getPage(i);
          try {
            const content=await page.getTextContent();
            let text="";
            for(const part of content.items){
              if(typeof part.str!=="string")continue;
              text+=part.str+(part.hasEOL?"\n":"");
              if(text.length>=240000)break;
            }
            pages.push(text.slice(0,240000).trim());
          }catch(e){
            if(e.name!=="InvalidPDFException" && e.name!=="UnknownErrorException")throw e;
            await fail26("Seite nicht lesbar");return;
          }finally{page.cleanup();}
        }
        if(AppLock.locked || !(await save(pages,cursor+pages.length>doc.numPages)))return;
        cursor+=pages.length;announce();
        if(cursor<=doc.numPages)await new Promise(resolve=>setTimeout(resolve,100));
      }
      if(!doc.numPages)await save([],true);
      announce();
    }catch(e){if(fail26&&!AppLock.locked)await fail26("Lesefehler").catch(()=>{});nextDelay=15000;}
    finally{if(task)await task.destroy().catch(()=>{});active=false;start(nextDelay);}
  }
  function excerpt(row){
    const line=element("small","pdf-excerpt");
    line.append(document.createTextNode(tr("Seite {page}",{page:row.page})+" · "));
    for(const [i,part] of String(row.excerpt||"").split("\u0001").entries()){
      if(!i){line.append(document.createTextNode(part));continue;}
      const end=part.indexOf("\u0002");
      if(end<0){line.append(document.createTextNode(part));continue;}
      line.append(element("mark","",part.slice(0,end)),document.createTextNode(part.slice(end+1)));
    }
    return line;
  }

  async function verified(id,accept,reviewed=false){
    const file=await call("reuseAttachment",{id,reviewed});
    if(file.review){
      confirmBox(tr("Anhang prüfen"),tr(file.review),()=>verified(id,accept,true),tr("Anhang verwenden"));return;
    }
    return accept({id:file.id,filename:file.filename});
  }
  function composeWith(file){
    return verified(file.id,attachment=>call("window",{mode:"compose",seed:{type:"new",mailAttachment:attachment.id}}));
  }
  async function composeSelection(files) {
    const ids = files.map(file => file.id);
    const checked = await call("reuseAttachments",{ids});
    const review = checked.filter(file => file.review);
    const compose = () => call("window",{mode:"compose",seed:{type:"new",mailAttachments:ids,
      reviewedAttachments:review.map(file=>file.id)}});
    if (!review.length) return compose();
    const panel=element("div","attachment-results"),list=element("ul");
    for (const file of review) list.append(element("li","",file.filename+" · "+tr(file.review)));
    panel.append(list);
    modal(tr("Anhänge prüfen"),panel,compose,tr("Anhänge verwenden"));
  }
  let preparingForward = false;
  async function forwardMessages(selection, reviewed = {}, fetchIds = []) {
    const ids = [...new Set(selection)];
    if (!ids.length || preparingForward) return false;
    preparingForward = true;
    const priorReview = document.querySelector("#dialog[open] .forward-review");
    const failures = new Map();
    const notice = setTimeout(() => notify(tr("Entwurf wird vorbereitet …")), 650);
    try {
      for (const id of fetchIds) {
        try { await call("loadSelectionAttachments", {id}); }
        catch (error) { failures.set(id, error.message); }
      }
      const result = await call("forwardMessages", {ids, reviewed});
      if (result.draft) {
        if (priorReview?.isConnected && $("#dialog").open) formDone();
        const open = () => openComposer("draft", {id: result.draft, account_id: result.account_id});
        try { await open(); }
        catch (error) {
          confirmBox(tr("Entwurf gespeichert"), tr("Du findest die vorbereitete E-Mail unter Entwürfe.") + " " + error.message, open, tr("Entwurf öffnen"));
        }
        return;
      }
      const panel = element("div", "attachment-results forward-review");
      panel.append(element("p", "", tr("Für diesen Entwurf sind {ready} von {total} E-Mails verfügbar.",
        {ready:result.eligible.length, total:ids.length})));
      const list = element("ul"), pending = [], approvals = {...reviewed};
      const reasons = {fetch:"Bisher wurde nur der Nachrichtenkopf geladen.", missing:"Der Nachrichteninhalt ist nicht verfügbar.", blocked:"Vom Virenschutz gesperrt"};
      let needsReview = false;
      for (const issue of result.issues) {
        if (issue.reason === "fetch") pending.push(issue.id);
        if (issue.reason === "review") {
          approvals[issue.id] = issue.token;
          needsReview = true;
        }
        const detail = failures.get(issue.id) || tr(issue.detail || reasons[issue.reason]);
        list.append(element("li", "", (issue.subject || tr("Ohne Betreff")) + " · " + detail));
      }
      panel.append(list);
      if (needsReview) panel.append(element("p", "", tr("Mindestens eine Mail konnte nicht vollständig geprüft werden. Hänge sie nur an, wenn du der Quelle vertraust.")));
      if (pending.length) {
        const load = button(tr("Fehlende E-Mails laden"), "download", async () => {
          load.disabled = true;
          try { await forwardMessages(ids, reviewed, pending); }
          finally { load.disabled = false; }
        });
        panel.append(load);
      }
      modal(tr("Ausgewählte E-Mails prüfen"), panel, result.eligible.length
        ? () => forwardMessages(result.eligible, approvals) : null,
        tr("Zum Entwurf hinzufügen ({count})", {count:result.eligible.length}));
      return false;
    } finally {
      preparingForward = false;
      clearTimeout(notice);
    }
  }
  let savingOriginal = false;
  function emlName(subject) {
    // Sender-controlled text is only a suggested leaf name for the Windows picker.
    const safe = String(subject || "").replace(/[<>:"/\\|?*\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, "_");
    let stem = [...safe].slice(0, 100).join("").trim().replace(/\.eml$/i, "").replace(/^[. ]+|[. ]+$/g, "");
    if (!stem) stem = tr("Nachricht");
    if (/^(?:con|prn|aux|nul|lpt[0-9¹²³]|com[0-9¹²³]) *(?:\.|$)/i.test(stem)) stem = "_" + stem;
    return stem + ".eml";
  }

  async function saveOriginal(message) {
    if (savingOriginal) return;
    savingOriginal = true;
    let timer;
    try {
      const path = await pick("save", tr("E-Mail als EML speichern"), ["eml"], emlName(message.subject));
      if (!path) return;
      timer = setTimeout(() => notify(tr("E-Mail wird gespeichert …")), 400);
      await call("saveOriginalEml", {id: message.id, path});
      if (AppLock.locked) return;
      notify(tr("EML-Datei gespeichert."));
      $("#toast").append(button(tr("Im Ordner zeigen"), "folder", async () => {
        $("#toast").hidden = true;
        await call("revealOriginalEml", {path});
      }));
    } finally {
      clearTimeout(timer);
      savingOriginal = false;
    }
  }

  function pickAttachment(accept,excludedMessage=0){
    const panel=element("div","mail-file-picker"),query=element("input"),list=element("div","mail-file-results");
    query.type="search";query.maxLength=256;query.placeholder=tr("Dateiname, Absender, Betreff oder PDF-Text");query.ariaLabel=query.placeholder;
    const more=button(tr("Weitere Anhänge laden"),"chevron_down",()=>load(true));
    const type=element("select"),account=element("select"),filters=element("div","toolrow");
    type.ariaLabel="Dateityp";account.ariaLabel="Postfach";
    type.add(new Option(tr("Alle Dateitypen"),""));account.add(new Option(tr("Alle Postfächer"),"0"));
    for(const [k,v] of MailComfort.attachmentTypes())type.add(new Option(v,k));
    for(const a of state.accounts)account.add(new Option(a.email,a.id));
    filters.append(account,type);account.onchange=type.onchange=wrap(()=>{clearTimeout(timer);return load()});
    panel.append(query,filters,list,more);modal(tr("Aus meinen Mails"),panel);
    let offset=0,generation=0,timer;
    async function load(append=false){
      const version=++generation;
      if(!append)offset=0;
      more.disabled=true;
      const rows=await call("attachmentList",{query:query.value.trim(),offset,excludedMessage,account:+account.value,fileType:type.value});
      if(!panel.isConnected || version!==generation)return;
      if(!append)list.replaceChildren();
      for(const file of rows){
        const choice=button(file.filename,"attachment",()=>verified(file.id,async selected=>{
          await accept(selected);formDone();
        }));
        const info=element("span","file-choice-detail",[file.subject,file.sender].filter(Boolean).join(" · "));
        choice.append(info);if(file.page)choice.append(excerpt(file));list.append(choice);
      }
      if(!offset && !rows.length)list.append(element("p","muted",tr("Keine passenden Anhänge.")));
      offset+=rows.length;more.hidden=rows.length<100;more.disabled=false;
    }
    query.oninput=()=>{++generation;clearTimeout(timer);timer=setTimeout(wrap(()=>load()),180);};
    query.focus();return load();
  }
  function bindReminder(getDate,setDate,compact=false){
    const action=button(tr("Antworterinnerung"),"bell",choose,compact?"icon":"");
    function refresh(){
      const value=getDate();
      const label=value?tr("Erinnerung am {date}",{date:new Intl.DateTimeFormat(I18n.locale,{dateStyle:"short"}).format(new Date(value.slice(0,10)+"T12:00:00"))+(value.includes("T")?" · "+value.slice(11,16):"")}):tr("Antworterinnerung");
      action.title=action.ariaLabel=label;action.querySelector(".txt").textContent=label;
      action.querySelector(".txt").hidden=compact && !value;
      action.classList.toggle("reply-watch-active",!!value);
    }
    function localDate(offset){
      const day=new Date();day.setDate(day.getDate()+offset);
      return [day.getFullYear(),String(day.getMonth()+1).padStart(2,"0"),String(day.getDate()).padStart(2,"0")].join("-");
    }
    function choose(){
      const panel=element("div","reply-watch-options"),input=element("input");input.type="date";input.min=localDate(0);input.value=getDate()?.slice(0,10)||localDate(3);const clock=element("input");clock.type="time";clock.value=getDate()?.slice(11,16)||"09:00";clock.setAttribute("aria-label","Uhrzeit");panel.append(clock);
      input.ariaLabel=tr("Erinnern am");input.required=true;
      const apply=async value=>{await setDate(value);refresh();};
      const hint24=element("p"),update24=()=>{hint24.textContent="Falls die Antwort fehlt, erinnert dich Sioni am "+input.value.split("-").reverse().join(".")+" um "+clock.value+" Uhr."};
      panel.append(hint24);clock.oninput=input.oninput=update24;update24();
      const quick=element("div","toolrow");
      for(const [label,days] of [[tr("Morgen"),1],[tr("Am Freitag"),(5-new Date().getDay()+7)%7||7],[tr("In einer Woche"),7]]){
        quick.append(button(label,"clock",async()=>{await apply(localDate(days)+"T"+clock.value);formDone();}));
      }
      const field=element("label","field",tr("Erinnern am"));field.append(input);panel.append(quick,field);
      if(getDate())panel.append(button(tr("Antworterinnerung entfernen"),"delete",async()=>{await apply("");formDone();}));
      modal(tr("An ausstehende Antwort erinnern"),panel,()=>apply(input.value+"T"+clock.value),tr("Übernehmen"));
    }
    refresh();return action;
  }
  function filing(info){
    if(!info)return null;
    const row=element("div","rule-filing-reason");
    row.append(element("span","",tr("Durch die Regel „{rule}“ nach „{folder}“ verschoben.",{rule:info.rule_name,folder:info.folder})));
    if(info.rule)row.append(button(tr("Regel bearbeiten"),"edit",async()=>{
      const rules=await call("organizer",{table:"rules"}),rule=rules.find(r=>r.id===info.rule);
      if(!rule){notify(tr("Diese Regel wurde inzwischen entfernt."));return;}
      Forms.rule(rule);
    }));
    return row;
  }
  return {pdfDocument,start,excerpt,saveOriginal,pickAttachment,verified,composeWith,composeSelection,forwardMessages,bindReminder,filing};
})();
