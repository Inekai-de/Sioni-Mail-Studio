"use strict";
const AttachmentPreview = (() => {
  let current;
  let finishMailboxDrag;
  function mailboxTarget(file) {
    finishMailboxDrag?.();
    const events = new AbortController();
    const opts = {capture:true,signal:events.signal};
    let hovered;
    function clear() { hovered?.classList.remove("mail-drop-target"); hovered=null; }
    function finish() {
      events.abort();
      clear();
      if (finishMailboxDrag === finish) finishMailboxDrag=null;
    }
    finishMailboxDrag=finish;
    function target(e) {
      if (!e.isTrusted || AppLock.locked || !e.dataTransfer?.types.includes("Files")) return;
      const row=e.target.closest?.('.mailbox-head,[data-folder-kind="drafts"]');
      const account=Number(row?.closest("[data-mailbox-id]")?.dataset.mailboxId);
      if (account && state.accounts.some(a=>a.id===account && a.enabled)) return {row,account};
    }
    document.addEventListener("dragover", e=>{
      const dest=target(e);
      if (hovered !== dest?.row) clear();
      if (!dest) return;
      e.preventDefault();
      e.dataTransfer.dropEffect="copy";
      hovered=dest.row;
      hovered.classList.add("mail-drop-target");
    },opts);
    document.addEventListener("dragleave",e=>{
      if (hovered && !hovered.contains(e.relatedTarget)) clear();
    },opts);
    document.addEventListener("drop",e=>{
      const dest=target(e);
      finish();
      if (!dest) return;
      e.preventDefault();
      const files=e.dataTransfer.files;
      if (files.length!==1 || files[0].name.normalize()!==file.filename.normalize()) return;
      // Use the verified attachment id, never a path claimed by an HTML drop.
      MailDocuments.verified(file.id,a=>call("window",{mode:"compose",
        seed:{type:"new",mailAttachment:a.id,dropAccount:dest.account}})).catch(showError);
    },opts);
    return finish;
  }
  // External drops require native file objects. Keep a normal click (preview,
  // save or remove) unless the user actually drags with the left mouse button.
  function bindDrag(el, file) {
    if (!el || !file || file.secure_message || (!file.id && !file.path)) return;
    let down = null, dragged = false;
    el.title = [el.title, I18n.translate("Zum Kopieren in ein Schreibfenster, auf den Desktop oder in ein anderes Programm ziehen.")].filter(Boolean).join(" · ");
    el.style.userSelect = "none";
    el.addEventListener("dragstart", e => e.preventDefault());
    el.addEventListener("pointerdown", e => {
      down = null;
      dragged = false;
      if (!e.isTrusted || !e.isPrimary || e.button !== 0 || e.pointerType !== "mouse" || AppLock.locked) return;
      down = {id:e.pointerId,x:e.clientX,y:e.clientY};
      el.setPointerCapture(e.pointerId);
    });
    for (const type of ["pointerup","pointercancel","lostpointercapture"]) {
      el.addEventListener(type, () => { down = null; });
    }
    el.addEventListener("pointermove", e => {
      if (!down || e.pointerId !== down.id || !(e.buttons & 1) || !e.isTrusted) return;
      if (Math.hypot(e.clientX - down.x, e.clientY - down.y) < 6) return;
      down = null;
      dragged = true;
      if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
      if (AppLock.locked || file.secure_message) return;
      // Autosaving replaces file.path with a fresh id. Read at gesture time.
      const source = file.id ? {id:file.id} : file.path ? {path:file.path} : null;
      if (!source) return;
      const finish=source.id && file.filename && document.querySelector("[data-mailbox-id]") ? mailboxTarget(file) : null;
      call("dragAttachment",source).then(ok=>{
        if (!finish) return;
        // A WebView drop can reach the renderer just after OLE returns.
        if (ok) setTimeout(finish,350);
        else finish();
      },error=>{finish?.();showError(error);});
    });
    el.addEventListener("click", e => {
      if (dragged && e.detail) {
        e.preventDefault();
        e.stopImmediatePropagation();
        dragged = false;
      }
    }, true);
  }
  function supports(file) {
    const type = (file.content_type || "").split(";")[0].trim().toLowerCase();
    return /\.(docx|xlsx|pptx|jpe?g|jfif|png|gif|webp|pdf|txt|log|csv|md|json|xml|html?|ics|vcf)$/i.test(file.filename || "") ||
      /^(image\/(jpeg|png|gif|webp)|application\/(pdf|json|xml)|text\/(plain|csv|markdown|html))$/.test(type);
  }
  function ref(file) {
    return file.secure_message ? {id:file.secure_message,part:file.secure_part} : {id:file.id};
  }
  async function save(file) {
    const path = await pick("save",I18n.translate("Anhang speichern"),[],file.filename);
    if (!path) return;
    await call(file.secure_message ? "saveProtectedAttachment" : "saveAttachment",{...ref(file),path});
    notify(I18n.translate("Anhang gespeichert."));
  }
  function saveAllButton(files, message) {
    const action = button(tr("Alle Anhänge speichern"),"download",() =>
      saveFiles(files.map(file => ({...file,message_id:message})),action),"save-all-attachments");
    return action;
  }
  const mailIssues = {
    protected: () => tr("Öffne diese geschützte Mail, um ihre Anhänge zu speichern."),
    blocked: () => tr("Vom Virenschutz gesperrt"),
    fetch: () => tr("Der Inhalt dieser Mail konnte nicht geladen werden."),
    unavailable: () => tr("Der Inhalt dieser Mail konnte nicht geladen werden."),
    missing: () => tr("Diese Nachricht ist nicht mehr vorhanden."),
  };
  let saving = false;
  async function withSave(action, run) {
    if (saving || AppLock.locked) return;
    saving = true;
    const label = action?.querySelector(".txt"), original = label?.textContent;
    if (action) action.disabled = true;
    try {
      await run(text => {if (label) label.textContent = text;});
    } finally {
      saving = false;
      if (action) action.disabled = false;
      if (label) label.textContent = original;
    }
  }
  function saveFiles(files, action) {
    return withSave(action,progress => choose({files,pending:[]},action,progress));
  }
  function saveMessages(ids, action) {
    const selected = [...new Set(ids)];
    return withSave(action,async progress => {
      const plan = {files:[],pending:[]};
      progress(tr("Suche Anhänge …"));
      for (let start=0;start<selected.length;start+=256) {
        if (AppLock.locked) return;
        const chunk = await call("selectionAttachments",{ids:selected.slice(start,start+256)});
        for (const file of chunk.files) plan.files.push(file);
        for (const item of chunk.pending) plan.pending.push(item);
      }
      await choose(plan,action,progress);
    });
  }
  async function choose(plan,action,progress) {
    if (AppLock.locked) return;
    const canSave = plan.files.length || plan.pending.some(item => item.reason === "fetch");
    if (!canSave && !plan.pending.length) {notify(tr("Keine Anhänge in den ausgewählten Mails."));return;}
    const folder = canSave ? await pick("directory",tr("Zielordner für alle Anhänge wählen")) : "";
    if (canSave && !folder) return;
    await copy(plan,folder,0,action,progress);
  }
  async function copy(plan, folder, saved, action, progress) {
    const files = [...plan.files], issues = [], failed = [];
    for (const item of plan.pending) {
      if (AppLock.locked) return;
      if (item.reason !== "fetch") {issues.push(item);continue;}
      progress(tr("Lade Anhänge vom Mailserver …"));
      try {
        const loaded = await call("loadSelectionAttachments",{id:item.message_id});
        for (const file of loaded.files) files.push(file);
        issues.push(...loaded.pending);
      } catch (error) {issues.push({...item,error:error.message});}
    }
    const total = saved+files.length;
    for (const file of files) {
      if (AppLock.locked) return;
      progress(tr("Speichere {current} von {total} …",{current:saved+failed.length+1,total}));
      try {
        await call("saveMailFileCopy",{...ref(file),message:file.message_id,path:folder,prefix24:file.named24?file.prefix24:""});
        saved++;
      } catch (error) {failed.push({file,error:error.message});}
    }
    if (AppLock.locked) return;
    let summary;
    if (total===1) summary = saved ? tr("Anhang gespeichert.") : tr("Der Anhang konnte nicht gespeichert werden.");
    else if (total) summary = tr("{saved} von {total} Anhängen gespeichert.",{saved,total});
    else summary = issues.length ? tr("Keine Anhänge gespeichert.") : tr("Keine Anhänge in den ausgewählten Mails.");
    if (!failed.length && !issues.length) {notify(summary);return;}
    const details = node("div","attachment-results"), list = node("ul","");
    details.append(node("p","",summary));
    if (folder) details.append(node("p","",folder));
    if (issues.length) details.append(node("p","",tr("Mails mit Hinweis: {count}",{count:issues.length})));
    details.append(list);
    let shown = 0;
    const more = button(tr("Weitere anzeigen"),"chevron_down",showNext);
    function showNext() {
      const end = Math.min(shown+30,failed.length+issues.length);
      for (;shown<end;shown++) {
        if (shown<failed.length) {
          const {file,error} = failed[shown];
          list.append(node("li","",file.filename+" · "+error));
        } else {
          const item = issues[shown-failed.length];
          const row = node("li","",(item.subject || tr("Ohne Betreff"))+" · "+(item.error || mailIssues[item.reason]()));
          if (item.reason==="protected" || item.reason==="unavailable")
            row.append(button(tr("Zugehörige Mail öffnen"),"mail",()=>openMessage({id:item.message_id})));
          list.append(row);
        }
      }
      more.hidden = shown>=failed.length+issues.length;
    }
    details.append(more);showNext();
    const retry = failed.length || issues.some(item=>item.reason==="fetch") ? () => {
      formDone();
      return withSave(action,update=>copy({files:failed.map(item=>item.file),pending:issues},folder,saved,action,update));
    } : null;
    modal(tr("Anhänge speichern"),details,retry,tr("Fehlgeschlagene erneut versuchen"));
  }
  function node(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text !== undefined) el.textContent = text;
    return el;
  }
  function close() { if (current?.open) current.close(); }
  async function open(file,reviewed=false,dock=null) {
    close();
    const dlg = node("dialog","file-preview");
    current = dlg;
    const title = node("h2","",file.filename || I18n.translate("Dateivorschau"));
    title.id = "file-preview-title";
    dlg.setAttribute("aria-labelledby",title.id);
    const head = node("header","file-preview-head");
    const name = node("div","file-preview-name");
    name.append(node("small","",I18n.translate("Dateivorschau")),title);
    head.append(name,ib(I18n.translate("Vorschau schließen"),"close",() => dlg.close()));
    const toolbar = node("div","file-preview-tools"), stage = node("div","file-preview-stage");
    const footer = node("footer","file-preview-footer"), status = node("span","file-preview-status",I18n.translate("Vorschau wird geladen …"));
    status.setAttribute("role","status");
    footer.append(status,button(I18n.translate("Speichern unter …"),"download",() => save(file)));
    dlg.append(head,toolbar,stage,footer);
    if(dock){
      dlg.classList.add("dock15");
      dock.replaceChildren(dlg);dlg.show();
      const escape=e=>{if(e.key==="Escape"&&dlg.open&&!document.querySelector("dialog:modal")){e.preventDefault();e.stopPropagation();dlg.close()}};
      document.addEventListener("keydown",escape,true);dlg.addEventListener("close",()=>document.removeEventListener("keydown",escape,true),{once:true});
      footer.append(button(tr("Zur E-Mail"),"mail",()=>openMessage({id:file.message_id})),ib(tr("Öffnen"),"eye",()=>open(file,reviewed)));
    }else{document.body.append(dlg);dlg.showModal();}

    const alive=()=>dlg.isConnected && dlg.open && current===dlg;
    let loading, rendering, pdf, image, version = 0, pageNo = 1, previous, next, pageField, resize;
    let lastWidth = 0, lastHeight = 0;
    const zoom = node("select","");
    zoom.setAttribute("aria-label",I18n.translate("Zoomstufe"));
    for (const [v,l] of [["fit",I18n.translate("Einpassen")],["0.5","50 %"],["1","100 %"],["1.5","150 %"],["2","200 %"]]) zoom.add(new Option(l,v));
    const stageNote = (message) => {stage.replaceChildren(node("p","preview-note",message));};
    function failure(error) {
      if (!alive()) return;
      toolbar.hidden = true;
      stageNote(error || I18n.translate("Für diese Datei ist keine Vorschau verfügbar."));
      status.textContent = I18n.translate("Vorschau nicht verfügbar");
    }
    async function draw() {
      if (!alive() || (!pdf && !image)) return;
      const revision = ++version;
      rendering?.cancel(); rendering = null;
      const width = Math.max(1,stage.clientWidth - 32), height = Math.max(1,stage.clientHeight - 32);
      lastWidth = stage.clientWidth; lastHeight = stage.clientHeight;
      if (image) {
        const factor = zoom.value === "fit" ? Math.min(1,width/image.naturalWidth,height/image.naturalHeight) : +zoom.value;
        image.style.width = Math.max(1,Math.round(image.naturalWidth*factor)) + "px";
        return;
      }
      previous.disabled = pageNo === 1;
      next.disabled = pageNo === pdf.numPages;
      pageField.value = pageNo;
      try {
        const number = pageNo, page = await pdf.getPage(number);
        if (!alive() || revision !== version) return;
        const base = page.getViewport({scale:1});
        const factor = zoom.value === "fit" ? Math.min(width/base.width,height/base.height) : +zoom.value;
        const dims = page.getViewport({scale:factor});
        const density = Math.min(devicePixelRatio || 1,Math.sqrt(8000000/(dims.width*dims.height)),8192/dims.width,8192/dims.height);
        const canvas = node("canvas","preview-sheet");
        canvas.width = Math.max(1,Math.floor(dims.width*density));
        canvas.height = Math.max(1,Math.floor(dims.height*density));
        canvas.style.width = Math.round(dims.width) + "px";
        canvas.style.height = Math.round(dims.height) + "px";
        canvas.setAttribute("role","img");
        canvas.setAttribute("aria-label",tr("PDF-Seite {page} von {pages}", {page:number, pages:pdf.numPages}));
        const task = page.render({canvas,viewport:dims,transform:[density,0,0,density,0,0]});
        rendering = task;
        await task.promise;
        if (alive() && revision === version) {
          stage.replaceChildren(canvas);
          stage.scrollTo(0,0);
          status.textContent = tr("PDF · Seite {page} von {pages}", {page:number, pages:pdf.numPages});
          rendering = null;
          page.cleanup();
        }
      } catch (e) {
        if (revision === version && e.name !== "RenderingCancelledException") failure(I18n.translate("Diese PDF-Seite konnte nicht dargestellt werden."));
      }
    }
    function goto(value) {
      if (!pdf) return;
      const number = Math.min(pdf.numPages,Math.max(1,Number(value) || 1));
      pageNo = Math.trunc(number);
      return draw();
    }
    function passwordPrompt(update, reason) {
      if (!alive()) return;
      const form = node("form","preview-password");
      const label = node("label","field",reason === 2 ? I18n.translate("Passwort erneut eingeben") : I18n.translate("PDF-Passwort"));
      const input = node("input","");
      input.type = "password"; input.autocomplete = "off"; input.required = true;
      const submit = node("button","primary",I18n.translate("PDF öffnen")); submit.type = "submit";
      label.append(input); form.append(label,submit); stage.replaceChildren(form);
      form.onsubmit = e => {e.preventDefault();const value = input.value;input.value = "";stageNote(I18n.translate("PDF wird geladen …"));update(value);};
      status.textContent = reason === 2 ? I18n.translate("Das Passwort war nicht richtig.") : I18n.translate("Dieses PDF ist passwortgeschützt.");
      input.focus();
    }
    zoom.onchange = () => draw();
    toolbar.hidden = true;
    const ro = new ResizeObserver(() => {
      if (zoom.value !== "fit" || (stage.clientWidth === lastWidth && stage.clientHeight === lastHeight)) return;
      cancelAnimationFrame(resize); resize = requestAnimationFrame(draw);
    });
    ro.observe(stage);
    dlg.addEventListener("close",() => {
      version++;ro.disconnect();cancelAnimationFrame(resize);rendering?.cancel();
      if (loading) loading.destroy().catch(()=>{});
      if (image) image.removeAttribute("src");
      dlg.replaceChildren(); dlg.remove();
      if (current === dlg) current = null;
    },{once:true});
    try {
      const data = await call("previewAttachment",{...ref(file),reviewed});
      if (!alive()) return;
      if (data.kind === "review") {
        stageNote(tr(data.reason));
        stage.append(button(tr("Vorschau trotzdem öffnen"),"eye",()=>open(file,true,dock)));
        status.textContent=tr("Prüfung offen");
        return;
      }
      if(file.id && !file.secure_message)footer.append(button(tr("In neuer E-Mail verwenden"),"compose",()=>MailDocuments.composeWith(file)));
      if(file.id&&!file.secure_message&&!data.truncated)footer.append(button("Drucken","print",()=>Studio16.printing([file])));
      if(data.kind==="office")return Studio16.showOffice(data,stage,status);
      if (data.kind === "text") {
        const text = node("pre","preview-text",data.text);
        text.tabIndex = 0; stage.replaceChildren(text);
        status.textContent = I18n.translate(data.label) + (data.truncated ? " " + tr("· Erste 512 KiB") : "");
        return;
      }
      if (data.kind === "image") {
        image = new Image(); image.className = "preview-picture"; image.alt = file.filename;
        image.src = "data:" + data.mime + ";base64," + data.data;
        await image.decode();
        if (!alive()) return;
        toolbar.append(zoom); toolbar.hidden = false;
        stage.replaceChildren(image);status.textContent = image.naturalWidth + " × " + image.naturalHeight + I18n.translate(" Pixel");
        await draw(); return;
      }
      loading=await MailDocuments.pdfDocument(data.data);
      if(!alive()){await loading.destroy();return;}
      loading.onPassword = passwordPrompt;
      pdf = await loading.promise;
      if (!alive()) return;
      previous = ib(I18n.translate("Vorherige Seite"),"chevron_left",() => goto(pageNo-1));
      next = ib(I18n.translate("Nächste Seite"),"chevron_right",() => goto(pageNo+1));
      pageField = node("input","preview-page-number");
      pageField.type = "number"; pageField.min = "1"; pageField.max = String(pdf.numPages);
      pageField.setAttribute("aria-label",I18n.translate("Seite"));pageField.onchange = () => goto(pageField.value);
      pageField.onkeydown = e => {if (e.key === "Enter") {e.preventDefault();goto(pageField.value);}};
      pageNo=Math.min(pdf.numPages,Math.max(1,Number(file.page)||1));
      toolbar.append(previous,pageField,node("span","",I18n.translate("von ") + pdf.numPages),next,zoom);
      toolbar.hidden = false;
      await draw();
    } catch (e) {
      failure(dataError(e));
    }
  }
  function dataError(error) {
    if (error?.name === "InvalidPDFException") return I18n.translate("Diese PDF-Datei ist beschädigt oder unvollständig.");
    if (error?.name === "EncodingError") return I18n.translate("Dieses Bild konnte nicht gelesen werden.");
    return error?.message || I18n.translate("Die Datei konnte nicht geöffnet werden.");
  }
  return {bindDrag,supports,save,saveAllButton,saveFiles,saveMessages,open,close};
})();
