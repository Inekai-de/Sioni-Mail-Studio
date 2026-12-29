"use strict";
const ReaderTools = (() => {
  const highlightStyle = "@media screen{::highlight(sioni-found){background:#ffdf80;color:#251b00}::highlight(sioni-current){background:#a54100;color:#fff}}";
  let active, refreshList;
  function node(tag, name, text) {
    const el=document.createElement(tag);
    if (name) el.className=name;
    if (text !== undefined) el.textContent=text;
    return el;
  }
  function isFind(e) {
    return (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && !e.isComposing && e.key.toLowerCase()==="f";
  }
  function shortcut(e) {
    if (!isFind(e) || !active?.toggle.isConnected || AppLock.locked || document.querySelector("dialog[open]")) return false;
    if (e.target.closest?.(".replyfoot,input,textarea,[contenteditable=true]") && e.target!==active.input) return false;
    if (mode!=="reader" && !active.root.contains(e.target)) return false;
    e.preventDefault();active.open();return true;
  }

  // Inline styling can split a word into several text nodes. Paragraphs, table cells and
  // hidden material form real boundaries and must never produce a synthetic match.
  function textBlocks(body) {
    const win=body.ownerDocument.defaultView, blocks=[];
    let block;
    function visit(el) {
      if (el.nodeType===3) {
        if (!el.length) return;
        if (!block) {block={text:"",parts:[]};blocks.push(block);}
        block.parts.push({at:block.text.length,node:el});block.text+=el.data;
        return;
      }
      if (el.nodeType!==1 || el.matches("script,style,noscript,template,[hidden]")) return;
      const style=win.getComputedStyle(el);
      if (style.display==="none" || style.visibility==="hidden") return;
      const boundary=el.tagName==="BR" || !["inline","contents"].includes(style.display);
      if (boundary) block=null;
      for (const child of el.childNodes) visit(child);
      if (boundary) block=null;
    }
    visit(body);
    return blocks;
  }
  let pendingZoom;
  function refreshZoom() {active?.scale();}
  function zoomTools(content) {
    const zoom=node("span","mail-zoom");
    zoom.setAttribute("role","group");
    zoom.setAttribute("aria-label",tr("Zoomstufe"));
    function control(label,sign,change) {
      const b=button(label,null,()=>save(change));
      b.textContent=sign;
      zoom.append(b);
      return b;
    }
    const minus=control(tr("Nachrichtentext verkleinern"),"−",-10);
    const reset=control(tr("Nachrichtentext auf 100 % zurücksetzen"),"100 %",0);
    const plus=control(tr("Nachrichtentext vergrößern"),"+",10);
    const level=()=>pendingZoom ?? Math.max(60, Math.min(200,Number(state.prefs.reading_zoom)||100));
    function scale() {
      const value=level(), body=content();
      minus.disabled=value<=60;
      plus.disabled=value>=200;
      reset.textContent=value+" %";
      if(!body)return;
      if(body.ownerDocument===document)body.style.fontSize=value===100?"":value+"%";
      else body.style.setProperty("zoom",String(value/100),"important");
    }
    async function save(change) {
      const busy=pendingZoom!==undefined;
      pendingZoom=change?Math.max(60, Math.min(200,level()+change)):100;
      scale();
      if(busy)return;
      // Coalesce rapid clicks without writing an earlier value over the latest one.
      try {
        for (;;) {
          const value=pendingZoom;
          await call("setting",{key:"reading_zoom",value});
          state.prefs.reading_zoom=value;
          if(value===pendingZoom)break;
        }
      } finally {
        pendingZoom=undefined;
        refreshZoom();
      }
    }
    scale();
    return {zoom,scale};
  }
  function finder(root) {
    stop();
    let body,blocks,found=[],firstRanges=[],pattern,count=0,index=0,timer=0,generation=0;
    const {zoom,scale}=zoomTools(()=>body);
    let stopAids;
    const panel=node("div","mail-find");
    panel.hidden=true;panel.setAttribute("role","search");panel.setAttribute("aria-label",tr("In dieser Mail suchen"));
    const input=node("input");input.type="search";input.maxLength=256;input.placeholder=tr("In dieser Mail suchen");
    input.setAttribute("aria-label",input.placeholder);
    const status=node("small");status.setAttribute("role","status");
    const toggle=ib(input.placeholder,"search",open);
    toggle.setAttribute("aria-expanded","false");
    const previous=ib(tr("Vorheriger Treffer"),"chevron_left",()=>step(-1));
    const next=ib(tr("Nächster Treffer"),"chevron_right",()=>step(1));
    const closeBtn=ib(tr("Suche schließen"),"close",()=>close(true));
    panel.append(input,status,previous,next,closeBtn);
    function clearMarks() {
      const win=body?.ownerDocument.defaultView;
      win?.CSS?.highlights?.delete("sioni-found");win?.CSS?.highlights?.delete("sioni-current");
      if (win && !win.CSS?.highlights && count) win.getSelection()?.removeAllRanges();
    }
    function close(focus=false) {
      clearTimeout(timer);generation++;clearMarks();blocks=null;found=[];firstRanges=[];count=0;panel.hidden=true;
      input.value="";toggle.setAttribute("aria-expanded","false");if (focus) toggle.focus();
    }
    function open() {
      if (!toggle.isConnected || AppLock.locked) return;
      panel.hidden=false;toggle.setAttribute("aria-expanded","true");
      input.focus();input.select();if(!input.value)search();
    }
    function lastAtOrBefore(items,value,key) {
      let lo=0,hi=items.length;
      while(lo+1<hi){const mid=(lo+hi)>>>1;if(items[mid][key]<=value)lo=mid;else hi=mid;}
      return items[lo];
    }
    function makeRange(block,start,end) {
      const from=lastAtOrBefore(block.parts,start,"at"),to=lastAtOrBefore(block.parts,end-1,"at");
      const range=body.ownerDocument.createRange();
      range.setStart(from.node,start-from.at);range.setEnd(to.node,end-to.at);
      return range;
    }
    function rangeAt(number) {
      if (number<firstRanges.length) return firstRanges[number];
      const {block,checkpoints,first}=lastAtOrBefore(found,number,"first");
      const index=number-first;
      pattern.lastIndex=checkpoints[Math.floor(index/256)];
      let match;
      for(let i=0;i<=index%256;i++) match=pattern.exec(block.text);
      return makeRange(block,match.index,pattern.lastIndex);
    }
    function draw() {
      const range=count ? rangeAt(index) : null;previous.disabled=next.disabled=count<2;
      status.textContent=!input.value ? "" : !count ? tr("Keine Treffer.") :
        tr("{current} von {total}",{current:I18n.number(index+1),total:I18n.number(count)});
      if (!range) return;
      const doc=body.ownerDocument,win=doc.defaultView;
      if (win.CSS?.highlights && win.Highlight) win.CSS.highlights.set("sioni-current",new win.Highlight(range));
      else {const selection=win.getSelection();selection.removeAllRanges();selection.addRange(range);}
      const rect=range.getBoundingClientRect(),inside=doc===document;
      const bounds=inside ? body.getBoundingClientRect() : {top:0,bottom:win.innerHeight};
      if(rect.top<bounds.top || rect.bottom>bounds.bottom) {
        const scroller=inside ? body : doc.scrollingElement;
        if(scroller) scroller.scrollTop+=rect.top-bounds.top-(bounds.bottom-bounds.top)/3;
      }
    }
    function search() {
      clearTimeout(timer);timer=0;clearMarks();found=[];firstRanges=[];count=0;index=0;
      if (body && input.value && !panel.hidden) {
        blocks ||= textBlocks(body);
        const escaped=input.value.replace(/[.*+?^$(){}|[\]\\]/g,"\\$&");
        pattern=new RegExp(escaped,"giu");
        const win=body.ownerDocument.defaultView;
        for (const block of blocks) {
          const first=count,checkpoints=[];
          pattern.lastIndex=0;
          let match;
          // Store only a sparse index for very large logs. Navigating to any result
          // then needs at most 256 local matches, independent of the message size.
          while((match=pattern.exec(block.text))!==null) {
            if ((count-first)%256===0) checkpoints.push(match.index);
            if (count<1200) firstRanges.push(makeRange(block,match.index,pattern.lastIndex));
            count++;
          }
          if(checkpoints.length) found.push({block,checkpoints,first});
        }
        if (win.CSS?.highlights && win.Highlight && count) {
          const marked=new win.Highlight();
          // Keep drawing bounded on huge logs while retaining an accurate count and all navigation.
          for(const range of firstRanges) marked.add(range);
          win.CSS.highlights.set("sioni-found",marked);
        }
      }
      draw();
    }
    function step(delta) {
      if(timer){clearTimeout(timer);timer=0;search();return;}
      if(count){index=(index+delta+count)%count;draw();}
    }
    input.oninput=()=>{clearTimeout(timer);const rev=++generation;timer=setTimeout(()=>{
      timer=0;if(rev===generation && root.isConnected)search();
    },100);};
    panel.onkeydown=e=>{
      if(e.key==="Escape"){e.preventDefault();e.stopPropagation();close(true);}
      if(e.key==="Enter"){e.preventDefault();step(e.shiftKey?-1:1);}
    };
    function attach(content) {
      body=content;blocks=null;scale();
      stopAids?.();
      if(typeof ReadingAids!=="undefined")stopAids=ReadingAids.install(root,body,zoom,panel,textBlocks);
      if(body.ownerDocument===document) body.tabIndex=0;
      else body.ownerDocument.addEventListener("keydown",e=>{
        if(isFind(e) && !AppLock.locked && !document.querySelector("dialog[open]")){e.preventDefault();open();}
        else if(e.key==="Escape" && !panel.hidden){e.preventDefault();close(true);}
      });
      if (!panel.hidden) search();
    }
    active={root,toggle,input,open,close,scale,dispose:()=>stopAids?.()};
    return {toggle,panel,attach,zoom};
  }
  function stop() {active?.close();active?.dispose();active=null;}
  const openMail=id=>call("window",{mode:"reader",seed:{id}});
  function paint(button,text) {
    button.querySelector(".txt").textContent=text ? String(text).replace(/\s+/g," ").slice(0,160) : tr("Private Notiz");
    button.title=tr(text ? "Private Notiz bearbeiten" : "Private Notiz");
    button.setAttribute("aria-label",button.title);
    button.classList.toggle("has-note",!!text);
  }
  function noteButton(m) {
    const el=button(tr("Private Notiz"),"notes",()=>editNote(m),"mail-note");
    el.dataset.noteMessage=m.id;paint(el,m.private_note);return el;
  }
  async function changed(id) {
    const buttons=Array.from(document.querySelectorAll("[data-note-message]")).filter(el=>Number(el.dataset.noteMessage)===id);
    if(buttons.length){
      const stamp=Symbol();for(const el of buttons)el.noteStamp=stamp;
      const text=await call("messageNote",{id});
      for(const el of buttons) if(el.isConnected && el.noteStamp===stamp)paint(el,text);
    }
    if(refreshList?.active())await refreshList.load();
  }
  async function editNote(m) {
    const before=await call("messageNote",{id:m.id});
    const form=node("div","mail-note-form"),label=node("label",null,m.subject || tr("(Ohne Betreff)"));
    const field=node("textarea");field.rows=6;field.maxLength=16000;field.value=before;
    field.setAttribute("aria-label",tr("Private Notiz"));label.append(field);
    form.append(label,node("small",null,tr("Nur in deinem Sioni-Profil sichtbar. Beim Antworten und Weiterleiten bleibt die Notiz privat.")));
    async function save(text){
      await call("saveMessageNote",{id:m.id,before,body:text});
      await changed(m.id);
    }
    modal(tr("Private Notiz"),form,()=>save(field.value));field.focus();
    if(before) {
      const remove=button(tr("Notiz löschen"),"trash",async()=>{
        await save("");formDone();
      });
      form.append(remove);
    }
  }
  async function noteList() {
    const box=node("div","mail-note-list"),input=node("input"),results=node("div"),nav=node("div","mail-note-pages");
    input.type="search";input.maxLength=256;input.placeholder=tr("Mailnotizen durchsuchen");input.setAttribute("aria-label",input.placeholder);
    const previous=button(tr("Zurück"),"chevron_left",()=>{offset=Math.max(0,offset-25);return load();});
    const next=button(tr("Weiter"),"chevron_right",()=>{offset+=25;return load();});
    nav.append(previous,next);box.append(input,results,nav);
    modal(tr("Mailnotizen"),box);input.focus();
    let offset=0,generation=0,timer;
    const visible=()=>box.isConnected && box.closest("dialog")?.open;
    async function load(){
      const version=++generation;
      const rows=await call("messageNotes",{query:input.value,offset});
      if(!visible() || version!==generation)return;
      if(!rows.length && offset){offset-=25;return load();}
      results.replaceChildren();
      for(const row of rows.slice(0,25)){
        const open=button(row.title || tr("(Ohne Betreff)"),"mail",()=>openMail(row.id),"mail-note-item");
        open.append(node("small",null,row.hint),node("small",null,[row.account,row.folder].filter(Boolean).join(" · ")));results.append(open);
      }
      if(!rows.length)results.append(node("p",null,input.value?tr("Keine Treffer."):tr("Du kannst an einer geöffneten Mail eine private Notiz hinterlegen.")));
      previous.disabled=!offset;next.disabled=rows.length<=25;nav.hidden=!offset && next.disabled;
    }
    refreshList={active:visible,load};
    box.closest("dialog").addEventListener("close",()=>{if(!visible() && refreshList?.active===visible)refreshList=null;},{once:true});
    input.oninput=()=>{++generation;clearTimeout(timer);offset=0;timer=setTimeout(wrap(load),150);};
    await load();
  }
  // Untrusted sender text stays text, including link labels, URLs and filenames.
  const readable=value=>String(value??"").replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u061c\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/g,"�");
  const visible=box=>box.isConnected && box.closest("dialog")?.open && !AppLock.locked;
  function pair(list,label,value,style) {
    list.append(node("dt",null,label),node("dd",style,readable(value)||"—"));
  }
  function host(target) {
    try {
      const url=new URL(target.startsWith("//")?"https:"+target:target);
      if(["http:","https:","ftp:"].includes(url.protocol))return url.hostname;
      if(url.protocol==="mailto:" && /^[^@,]+@[^@,/\\]+$/.test(url.pathname))
        return new URL("https://"+url.pathname.split("@")[1]).hostname;
    } catch { /* Relative, malformed or unsupported addresses have no reliable host. */ }
    return "";
  }
  function warnings(parent,reasons) {
    if(!reasons?.length)return;
    const ul=node("ul","inspection-warnings");
    for(const text of new Set(reasons))ul.append(node("li",null,tr(text)));
    parent.append(ul);
  }
  function linkRow({label,url,long},scan) {
    const row=node("article","inspected-link"),list=node("dl");
    pair(list,tr("Linktext"),label);
    pair(list,tr("Domain"),(!long && host(url)) || tr("Nicht ermittelbar"),"inspection-domain");
    pair(list,tr("Zieladresse"),url+(long?"…":""));
    for(const target of scan?.destinations||[]){
      if(target===url)continue;
      pair(list,tr("Weiterleitung"),target);
      pair(list,tr("Domain"),host(target)||tr("Nicht ermittelbar"),"inspection-domain");
    }
    row.append(list);
    warnings(row,scan?.reasons);
    return row;
  }
  async function showLinks(box,links) {
    const list=node("div","inspected-links");
    const status=node("p",null,tr("Wird geladen …"));
    let shown=0,loaded=0;
    const more=button(tr("Weitere anzeigen"),"chevron_down",append);
    more.hidden=true;
    box.append(list,status,more);
    function append() {
      const batch=document.createDocumentFragment();
      const last=Math.min(loaded,shown+40);
      while(shown<last) {
        const item=links[shown++];
        batch.append(linkRow(item,item.scan));
      }
      list.append(batch);
      more.hidden=shown>=loaded;
    }
    let complete=true;
    while(visible(box) && loaded<links.length){
      const batch=links.slice(loaded,loaded+256);
      try {
        const result=await call("inspectLinks",{links:batch.map(({label,url,long})=>({label,url:long?"":url}))});
        if(!visible(box))return;
        if(!Array.isArray(result) || result.length!==batch.length)throw Error();
        batch.forEach((v,i)=>{v.scan=result[i];});
      } catch {
        if(!visible(box))return;
        complete=false;
      }
      loaded+=batch.length;
      if(!shown)append();
      else more.hidden=shown>=loaded;
    }
    if(complete)status.remove();
    else status.textContent=tr("Die Linkprüfung ist unvollständig.");
  }
  async function inspect(id,path) {
    const local=!!path, box=node("div","mail-inspection");
    modal(local?tr("EML-Vorschau"):tr("Mail prüfen"),box);
    const dialog=box.closest("dialog");
    function clear() {
      // A close event from the previous menu can still be queued.
      if(visible(box))return;
      box.replaceChildren();
      dialog.removeEventListener("close",clear);
    }
    dialog.addEventListener("close",clear);
    async function render(load=false) {
      box.replaceChildren(node("p",null,tr("Nachrichteninhalt wird geladen …")));
      try {
        if(load)await call("body",{id});
        if(!visible(box))return;
        const m=local?await call("previewEml",{path}):await call("inspectMail",{id});
        if(!visible(box))return;
        const sender=m.from || [m.sender_name,m.sender].filter(Boolean).join(" · ");
        const meta=node("dl","inspection-meta");
        pair(meta,tr("Absender"),sender);
        const reply=m.reply_to===undefined?tr("Nicht ermittelbar"):(m.reply_to||tr("Wie Absender"));
        pair(meta,tr("Antwortadresse"),reply);
        if(local && m.recipient)pair(meta,tr("An"),m.recipient);
        if(local && m.date)pair(meta,tr("Datum"),m.date);
        box.replaceChildren(node("h3",null,readable(m.subject||tr("(Ohne Betreff)"))),meta);
        warnings(box,m.assessment?.reasons);
        const hints=[local?tr("Nur Vorschau. Die E-Mail wird nicht importiert."):"",tr("Links und Bilder bleiben geschlossen.")];
        box.append(node("p","inspection-hint",hints.filter(Boolean).join(" ")));
        if(m.body_state==="headers"){
          box.append(node("p",null,tr("Zum Prüfen der Links zuerst den Nachrichteninhalt laden.")),
            button(tr("Nachrichteninhalt laden"),"download",()=>render(true)));
          return;
        }
        const {links,text,truncated}=Reader.inspectContent(m.body_text,m.body_html);
        if(m.truncated || truncated)box.append(node("p","inspection-warnings",tr("Bei dieser langen Nachricht ist die Anzeige unvollständig.")));
        if(local){
          const details=node("details");
          details.append(node("summary",null,tr("Original-Header")),node("pre",null,readable(m.headers)));
          box.append(details);
          if(m.attachments?.length) {
            const names=node("ul");
            for(const attachment of m.attachments)names.append(node("li",null,readable(attachment.filename)));
            box.append(node("h4",null,tr("Anhänge")),names);
          }
          box.append(node("div","inspection-text",readable(text)||tr("(Kein Nachrichtentext)")));
        }
        box.append(node("h4",null,tr("Linkziele")+" · "+links.length));
        if(links.length)await showLinks(box,links);
        else box.append(node("p",null,text?tr("Im Nachrichtentext wurden keine Links erkannt."):tr("(Kein Nachrichtentext)")));
      } catch (e) {
        if(visible(box))box.replaceChildren(node("p","inspection-warnings",e.message));
      }
    }
    await render();
  }
  async function openEml() {
    const path=await pick("file",tr("EML-Datei öffnen …"),["eml"]);
    if(path && !AppLock.locked)await inspect(null,path);
  }
  const inspectMail=id=>inspect(id,null);

  window.sioniMailNoteChanged=id=>{if(!AppLock.locked)changed(id).catch(showError);};
  return {inspectMail,openEml,finder,refreshZoom,stop,shortcut,highlightStyle,noteButton,noteList,editNote,openMail};
})();
