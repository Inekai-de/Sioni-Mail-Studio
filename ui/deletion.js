"use strict";
const Deletion = (() => {
  let selecting = false, explicitMode = false, anchor = 0, revision = 0, scopeKey = "", working = false;
  const owner = () => state.account || (state.localScope ? 0 : -1);
  const scope = () => ({owner: owner(), folder: state.folder || 0});
  const ownerName = (id) => id < 0 ? I18n.translate("Alle Postfächer und lokale Ordner") :
    (id === 0 ? I18n.translate("Lokale Ordner") : state.accounts.find((a) => a.id === id)?.email || I18n.translate("Postfach"));
  const quantity = (n) => n.toLocaleString(I18n.locale) + (n === 1 ? I18n.translate(" Nachricht") : I18n.translate(" Nachrichten"));

  function syncScope() {
    const key = JSON.stringify(args());
    if (key === scopeKey) return;
    scopeKey = key;
    revision++;
    selecting = explicitMode = false;
    anchor = 0;
    state.checked.clear();
  }
  function reset() {
    revision++;
    selecting = explicitMode = false;
    anchor = 0;
    state.checked.clear();
  }
  function setMode(on) {
    Reader.cancelAutoRead();
    clearTimeout(compactOpenTimer);
    reset();
    selecting = explicitMode = on;
    if (!on && state.selected) state.checked.add(state.selected);
    drawRows();
    $(".delete-tools .select-mode")?.focus();
  }
  function paintSelection(id) {
    const rows = id == null ? document.querySelectorAll(".rows .mailrow.picking") :
      document.querySelectorAll('.rows .mailrow.picking[data-mid="' + id + '"]');
    for (const row of rows) {
      const marked = state.checked.has(Number(row.dataset.mid));
      if (row.getAttribute("aria-selected") === String(marked)) continue;
      row.setAttribute("aria-selected", String(marked));
      const box = row.querySelector(".row-check");
      if (box) {
        box.classList.toggle("checked", marked);
        box.innerHTML = marked ? icon("check") : "";
      }
      row._markup = null;
    }
    MailList.refresh26();bar();
  }
  function single(id) {
    revision++;
    anchor = state.selected = id;
    state.checked = new Set([id]);
  }
  function toggle(id, range = false, additive = false) {
    Reader.cancelAutoRead();
    clearTimeout(compactOpenTimer);
    revision++;
    const wasSelecting = selecting;
    selecting = true;
    if (range) {
      // Work on the ordered mail list, including virtualized rows outside the viewport.
      const list = state.list;
      const start = anchor || state.selected;
      const a = list.findIndex(m => m.id === start);
      const b = list.findIndex(m => m.id === id);
      if (b < 0) return;
      const groups=MailList.visible26();
      if(a>=0&&groups.some(g=>g.rows.length<g.total)){
        const pos=i=>groups.findIndex(g=>g.rows.includes(list[i]));
        const left=pos(Math.min(a,b)),right=pos(Math.max(a,b)),token=revision;
        const gaps=left>=0&&right>left?groups.slice(left,right).filter(g=>g.rows.length<g.total):[];
        if(gaps.length)confirmBox("Auswahl ergänzen",gaps.reduce((n,g)=>n+g.total-g.rows.length,0)+" weitere Nachrichten im Bereich laden und auswählen?",async()=>{
          if(token===revision&&await MailList.complete26(gaps)&&token===revision)toggle(id,true,additive)
        },"Nachladen");
      }
      if (!additive) state.checked.clear();
      anchor = a < 0 ? id : start;
      const first = a < 0 ? b : Math.min(a,b);
      for (let i = first; i <= Math.max(a,b); i++) state.checked.add(list[i].id);
    } else {
      anchor = id;
      if (state.checked.has(id)) state.checked.delete(id);
      else state.checked.add(id);
    }
    if (wasSelecting) paintSelection(range ? null : id);
    else drawRows();
  }
  async function day26(key){
    const group=MailList.visible26().find(g=>g.key===key);if(!group)return;
    const token=++revision;
    const remove=group.rows.length===group.total&&group.rows.every(m=>state.checked.has(m.id));
    if(!await MailList.complete26([group])||token!==revision){MailList.refresh26();return}
    anchor=0;for(const m of group.rows)if(remove)state.checked.delete(m.id);else state.checked.add(m.id);
    paintSelection()
  }
  async function all(pick26="") {
    if(typeof pick26!=="string")pick26="";

    Reader.cancelAutoRead();
    const token = ++revision, target = $(".rows");
    const ids = pick26==="loaded"?state.list.map(m=>m.id):await call("selectionIds", {...args(),pick26});
    if (token !== revision || target !== $(".rows")) return;
    const wasSelecting = selecting;
    selecting = true;
    anchor = 0;
    state.checked = new Set(ids);
    if (wasSelecting) paintSelection();
    else drawRows();
  }
  function check(m) {
    const marked = state.checked.has(m.id);
    return '<span class="row-check' + (marked ? ' checked' : '') + '" aria-hidden="true">' +
      (marked ? icon("check") : "") + '</span>';
  }
  function bar() {
    const root = $(".delete-tools");
    if (!root) return;
    const kind = state.kind;
    if (kind === "outbox") { root.hidden = true; return; }
    const physical = state.folder ? state.folders.find(f => f.id === state.folder) : null;
    const isSpam = physical ? physical.kind === "junk" && !physical.trash_root : kind === "junk";
    const permanent = kind === "trash";
    if (!root.firstChild) {
      const modeBtn = button(I18n.translate("Auswählen"), "check", () => setMode(!selecting), "select-mode");
      const allBtn = button(I18n.translate("Alle auswählen"), "", all, "select-all");
      const count = document.createElement("span");
      count.className = "selection-count";
      count.setAttribute("role", "status");
      const remove = button(permanent ? I18n.translate("Endgültig löschen") : I18n.translate("Löschen"), "trash",
        () => selected(permanent), "delete-choice");
      const select=document.createElement("select");select.className="selection26";select.ariaLabel="Auswahl nach Status";
      select.onfocus=()=>select.options[1].text=state.list.length+" geladene Nachrichten";
      for(const [key,name] of [["","▾"],["loaded","Geladene Nachrichten"],["all","Alle Treffer (auch eingeklappte)"],["unread","Nur ungelesene"],["read","Nur gelesene"],["marked","Nur zur Nachverfolgung"]])select.add(new Option(name,key));
      select.onchange=wrap(()=>{const v=select.value;select.value="";if(v)return all(v)});
      const arrow=document.createElement("span");
      arrow.className="selection-arrow";
      arrow.append(select);
      root.append(modeBtn, allBtn,arrow,count);
      if (isSpam) root.append(button(I18n.translate("Kein Spam"), "check", () => spamAction([...state.checked], false), "spam-restore"));
      root.append(button(tr("Auswahl als gelesen markieren"),"mail",()=>markSelectionRead(),"selection-read"));
      const attachments = button(tr("Anhänge speichern"),"download",
        () => AttachmentPreview.saveMessages([...state.checked],attachments),"selection-attachments");
      const forward = button(tr("Weiterleiten"), "forward",
        () => MailDocuments.forwardMessages([...state.checked]), "selection-forward");
      forward.title = forward.ariaLabel = tr("Als E-Mail-Anhang weiterleiten");
      root.append(forward, attachments);
      if (permanent) root.append(button(tr("Wiederherstellen"),"undo",()=>restore([...state.checked]),"restore-trash"));
      root.append(button(I18n.translate("Schnellablage"),"folder",()=>Forms.move([...state.checked]),"quick-file"),remove);
      if ((kind === "junk" && state.tab !== "spam") || permanent) {
        const label = permanent ? I18n.translate("Papierkorb leeren") : I18n.translate("Spamordner leeren");
        root.append(button(label, "trash", () => whole(kind, scope(), state.title), "empty-folder"));
      }
    }
    const modeBtn = root.querySelector(".select-mode");
    modeBtn.setAttribute("aria-pressed", String(selecting));
    root.querySelector(".selection26").hidden=root.querySelector(".select-all").hidden = !selecting;
    root.querySelector(".select-all").title="Alle Treffer einschließlich eingeklappter Gruppen";
    root.querySelector(".selection26").options[1].text=state.list.length+" geladene Nachrichten";
    const count = root.querySelector(".selection-count");
    count.hidden = !selecting;
    root.querySelector(".selection-read").hidden=!selecting || !state.checked.size;
    root.querySelector(".selection-attachments").hidden = !selecting || !state.checked.size;
    root.querySelector(".selection-forward").hidden = !selecting || !state.checked.size;
    count.textContent = selecting ? state.checked.size.toLocaleString(I18n.locale) + I18n.translate(" ausgewählt") : "";
    root.querySelector(".quick-file").disabled=working || !state.checked.size;
    root.querySelector(".delete-choice").disabled = working || !state.checked.size;
    const restoreButton = root.querySelector(".restore-trash");
    if(restoreButton) restoreButton.disabled = working || !state.checked.size;
    const correction = root.querySelector(".spam-restore");
    if (correction) correction.disabled = working || !state.checked.size;
    const empty = root.querySelector(".empty-folder");
    if (empty) empty.disabled = working;
  }
  function followingMail(order, anchorId, removed) {
    const visible = new Set(state.list.filter(m => !removed.has(m.id)).map(m => m.id));
    const index = order.indexOf(anchorId);
    for (let i = index + 1; i < order.length; i++) {
      if (visible.has(order[i])) return order[i];
    }
    // A grouped or paged list can reveal another message while refilling the deleted row.
    for (let i = index - 1; i >= 0; i--) {
      if (!visible.has(order[i])) continue;
      const previous = state.list.findIndex(m => m.id === order[i]);
      return state.list.slice(previous + 1).find(m => visible.has(m.id))?.id || order[i];
    }
    return state.list.find(m => visible.has(m.id))?.id || 0;
  }
  async function apply(request) {
    if (working) return;
    working = true;
    bar();
    const container = mode === "main" && state.page === "mail" ? $(".rows") : null;
    const order = container ? state.list.map(m => m.id) : [];
    const original = state.selected, token = revision;
    const focusBefore = document.activeElement;
    try {
      const result = await call("applyDeletion", request);
      const removed = new Set(result.ids);
      const anchorId = original && removed.has(original) ? original :
        selecting && request.source === "selected" && !original ? order.find(id => removed.has(id)) : 0;
      for (const id of removed) state.checked.delete(id);
      if (mode === "main" && state.page === "mail") {
        MailList.removeSearchHits(result.ids,request.op);
        clearTimeout(compactOpenTimer);
        await snap();
        folders();
        status();
        await loadList(false);
        if (anchorId && container === $(".rows") && revision === token &&
            (!state.selected || state.selected === original) && order.includes(anchorId)) {
          state.selected = followingMail(order,anchorId,removed);
          if (!state.checked.size) {
            selecting = explicitMode = false;
            anchor = state.selected;
            if (state.selected) state.checked.add(state.selected);
          }
          drawRows();
          const currentRow = container.querySelector(".mailrow.active");
          if (currentRow && !$("#dialog").open && (document.activeElement === focusBefore || document.activeElement === document.body))
            currentRow.focus({preventScroll:true});
          if ($("#reader") && state.prefs.reading_pane_enabled !== false)
            Reader.show($("#reader"),state.selected,{mark:false}).catch(showError);
        } else if (container && container === $(".rows") && removed.has(state.selected)) {
          state.selected = 0;
          if ($("#reader")) await Reader.show($("#reader"),0);
        }
      }
      const msg = result.count ? (request.op === "purge"
        ? I18n.counted(result.count,"{count} Nachricht endgültig gelöscht.","{count} Nachrichten endgültig gelöscht.")
        : I18n.counted(result.count,"{count} Nachricht in den Papierkorb verschoben.","{count} Nachrichten in den Papierkorb verschoben.")) : I18n.translate("Keine passenden Nachrichten mehr vorhanden.");
      MailComfort.filingNotice(result,msg + (result.cleanup ? I18n.translate(" Dateibereinigung ausstehend. ") + result.cleanup : ""));
      if (result.queued && !state.busy && !state.prefs.demo_mode)
        job("syncMarked", {ids: result.ids}, I18n.translate("Papierkorbabgleich")).catch((err) => {
          if (err.message !== tr("Eine Hintergrundaufgabe läuft bereits.")) showError(err);
        });
      if (mode === "reader" && result.count) call("close").catch(showError);
    } finally { working = false; bar(); }
  }
  async function ask(request, folderName) {
    const plan = await call("deletionPlan", request);
    if (!plan.count) { notify(I18n.translate("Keine passenden Nachrichten vorhanden.")); return; }
    const permanent = request.op === "purge", full = request.source === "folder";
    const title = full ? (permanent ? I18n.translate("Papierkorb leeren") : I18n.translate("Spamordner leeren")) :
      (plan.count === 1 ? I18n.translate("Nachricht endgültig löschen") : I18n.translate("Auswahl endgültig löschen"));
    const text = [ownerName(request.owner), folderName].filter(Boolean).join(" · ") + " — " +
      (permanent ? I18n.counted(plan.count,"{count} Nachricht endgültig löschen? Dieser Schritt lässt sich nicht rückgängig machen.","{count} Nachrichten endgültig löschen? Dieser Schritt lässt sich nicht rückgängig machen.")
         : I18n.counted(plan.count,"{count} Nachricht in den Papierkorb verschieben?","{count} Nachrichten in den jeweiligen Papierkorb verschieben?"));
    confirmBox(title, text, () => apply({...request, ids: plan.ids}), permanent ? I18n.translate("Endgültig löschen") : I18n.translate("In den Papierkorb"));
    $("#dialog .cancel").textContent = I18n.translate("Abbrechen");
    $("#dialog .cancel").focus();
  }
  function selected(permanent, ids = [...state.checked], area = scope()) {
    if (!ids.length || working) return;
    const request = {...area, source:"selected", op:permanent ? "purge" : "trash", ids};
    return permanent ? ask(request, "") : apply(request);
  }
  async function restore(ids,reviewed=null) {
    if(working || !ids.length)return;
    working=true;bar();
    try {
      const result=await call("restoreTrash",{ids,reviewed});
      if(result.needsConfirmation){
        const explanation=I18n.counted(result.fallback,
          "Für {count} Mail fehlt der ursprüngliche Ordner. Diese Mail in den Posteingang ihres Postfachs legen?",
          "Für {count} Mails fehlt der ursprüngliche Ordner. Diese Mails in den Posteingang ihres jeweiligen Postfachs legen?");
        const other=result.reviewed.length>result.fallback ? " "+tr("Die übrigen Mails kehren in ihre ursprünglichen Ordner zurück.") : "";
        confirmBox(tr("Mails wiederherstellen"),explanation+other,()=>restore(ids,result.reviewed),tr("Wiederherstellen"));
        $("#dialog .cancel").textContent=tr("Abbrechen");$("#dialog .cancel").focus();
        return;
      }
      const total=result.ids.length;
      const message=total?I18n.counted(total,"{count} Mail wiederhergestellt.","{count} Mails wiederhergestellt."):tr("Keine passenden Nachrichten mehr vorhanden.");
      await MailComfort.finishFiling(result,message);
      if(mode==="reader" && total)await call("close");
    } finally {working=false;bar();}
  }
  function readerActions(toolbar,mail) {
    const back=button(tr("Wiederherstellen"),"undo",()=>restore([mail.id]),"reader-restore");
    const remove=button(tr("Löschen"),"trash",()=>selected(remove.dataset.permanent==="true",[mail.id],{
      owner:Number(remove.dataset.owner),folder:Number(remove.dataset.folder)
    }),"reader-delete");
    toolbar.append(back,remove);
    updateReaderActions(toolbar,mail);
  }
  function updateReaderActions(toolbar,mail) {
    const back=toolbar.querySelector(".reader-restore"),remove=toolbar.querySelector(".reader-delete");
    if(!remove)return;
    const permanent=mail?.folder_kind==="trash";
    back.hidden=!permanent;
    remove.disabled=!mail || mail.folder_kind==="outbox";
    if(!mail)return;
    const label=permanent?tr("Endgültig löschen"):tr("Löschen");
    remove.dataset.permanent=String(permanent);
    remove.dataset.owner=String(mail.account_id||0);
    remove.dataset.folder=String(mail.folder_id);
    remove.title=label;remove.setAttribute("aria-label",label);remove.querySelector(".txt").textContent=label;
  }
  function whole(kind, area, name) {
    if (working || !["trash","junk"].includes(kind)) return;
    return ask({...area, source:"folder", op:kind === "trash" ? "purge" : "trash"}, name);
  }
  function folderChoice(f) {
    const owner = f.account_id || 0, kind = f.trash_root ? "trash" : f.kind;
    if (!["junk", "trash"].includes(kind)) return [];
    const aggregate = !f.trash_root && kind === "trash" && FolderNav.primary(kind, owner) === f.id;
    return [[kind === "junk" ? I18n.translate("Spamordner leeren") : I18n.translate("Papierkorb leeren"), "trash",
      () => whole(kind, {owner, folder:aggregate ? 0 : f.id}, f.name)]];
  }
  return {day26,syncScope, reset, setMode, single, toggle, all, check, bar, selected, restore, readerActions, updateReaderActions, whole, folderChoice,
    get explicit() { return explicitMode; }, get active() { return selecting; }};
})();
