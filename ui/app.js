"use strict";
const $ = (s, root = document) => root.querySelector(s);
const esc = (v) =>
  String(v ?? "").replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );
// Verbatim drive and UNC prefixes are for Windows file I/O. Keep other namespaces intact.
function displayPath(path) {
  const prefix = "\\\\?\\";
  if (typeof path !== "string") return "";
  if (!path.startsWith(prefix)) return path;
  const tail = path.slice(prefix.length);
  if (/^[A-Za-z]:\\/.test(tail)) return tail;
  if (/^UNC\\[^\\]+\\[^\\]+(?:\\|$)/i.test(tail)) return "\\\\" + tail.slice(4);
  return path;
}
const icon = (k) =>
  '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true">' +
  (ICONS[k] || ICONS.file).replaceAll("{bg}", "currentColor") +
  "</svg>";
const state = {
  accounts: [],
  folders: [],
  prefs: {},
  tasks: [],
  events: [],
  kind: "inbox",
  account: 0,
  folder: 0,
  category: "",
  tab: "",
  query: "",
  filters: {},
  selected: 0,
  checked: new Set(),
  list: [],
  arrivalIds: [],
  page: "mail",
  title: I18n.translate("Posteingang"),
  busy: false,
  job: "",
  issues: [],
  info: I18n.translate("Bereit"),
  settingsTab: "Allgemein",
  day: new Date(),
  composeDirty: false,
};
const mode = window.SIONI?.mode || "main",
  seed = window.SIONI?.seed || {};
let ticket = 0,
  seq = 0,
  refreshTimer = 0,
  searchTimer = 0,
  toastTimer = 0,
  progressRefresh = 0,
  closingDialog = null;
// Consume this when a visible row exists, including after an initially empty inbox syncs.
let firstMailPending = true;
const pend = new Map();
function call(cmd, args = {}) {
  if (AppLock.locked && !["appUnlock","appLockStatus","appLockScreenReady","close","desktopClosePrompt","desktopCancel","desktopMinimize","desktopDraftReady"].includes(cmd))
    return Promise.reject(new Error(I18n.translate("Die App ist gesperrt.")));
  if (typeof MailFocus!=="undefined" && MailFocus.offline()) {
    if (cmd==="images") args={...args,cache_only:true};
    if(args?.table==="events"){
      if(cmd==="saveItem")args={...args,data:{...args.data,offline_calendar:true}};
      if(cmd==="deleteItem")args={...args,offline_calendar:true};
    }
    const wait=MailFocus.defer(cmd);
    if(wait) return wait;
  }
  return new Promise((resolve, reject) => {
    const t = ++ticket;
    if((cmd==="mail14"&&["undo","tag","clean"].includes(args.op))||["applyQuickStep","action","followup","saveFollowup","undoAction","mailMove","applyRules","setMark135","deleteMessages","bulkAction","setCategory"].includes(cmd)){const done=resolve;resolve=v=>{Mail14.invalidate();Search139.invalidate(cmd,args);done(v);};}
    pend.set(t, { resolve, reject });
    try {
      if (cmd==="window") args=MailPictures.forWindow(args);
      const payload=JSON.stringify({ticket:t, cmd, args});
      const frame=192*1024;
      if(payload.length<=frame) window.ipc.postMessage(payload);
      else {
        for(let pos=0;pos<payload.length;){
          let end=Math.min(pos+frame,payload.length);
          // Keep the UTF-16 pair together when the WebView transcodes to UTF-8.
          if(end<payload.length && /[\uD800-\uDBFF]/.test(payload[end-1])) --end;
          const flag=pos===0?"+":end===payload.length?"-":".";
          window.ipc.postMessage("~"+flag+t+":"+payload.slice(pos,end));
          pos=end;
        }
      }
    } catch (e) {
      pend.delete(t);
      reject(e);
    }
  });
}
{
  let frames=[];
  window.sioniFrame=(first,last,part)=>{
    if(first)frames=[];
    frames.push(part);
    if(last){
      const raw=frames.join(""); frames=[];
      window.sioniResult(JSON.parse(raw));
    }
  };
}
window.sioniResult = ([id, r]) => {
  const p = pend.get(id);
  if (!p) return;
  pend.delete(id);
  if (r.error) p.reject(new Error(I18n.error(r.error)));
  else p.resolve(r.value);
};
function notify(msg) {
  if (AppLock.locked) return;
  const el = $("#toast");
  el.textContent = String(msg);
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), 5200);
}
function showError(e) {
  notify(e?.message || String(e));
}
function wrap(fn) {
  return (...a) =>
    Promise.resolve()
      .then(() => fn(...a))
      .catch(showError);
}
function button(label, ico, fn, cls = "") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = cls;
  b.title = label;
  b.setAttribute("aria-label", label);
  b.innerHTML =
    (ico ? icon(ico) : "") + '<span class="txt">' + esc(label) + "</span>";
  b.onclick = wrap(fn);
  return b;
}
function ib(label, ico, fn) {
  const b = button(label, ico, fn, "icon");
  b.querySelector(".txt").hidden = true;
  return b;
}
function spacer() {
  const e = document.createElement("span");
  e.className = "spacer";
  return e;
}
function emptyState(i, txt) {
  const e = document.createElement("div");
  e.className = "empty";
  e.innerHTML = icon(i) + "<p>" + esc(txt) + "</p>";
  return e;
}
// Ignore decorative symbols only in the badge. Keep the sender label and
// the contact's full name unchanged, including emoji and non-Latin scripts.
function initials(name, contact = false) {
  const words = String(name || "").normalize("NFC").split(contact ? /\s+/ : /[\s@._-]+/u);
  const letters = [];
  for (const word of words) {
    const first = word.match(/[\p{L}\p{Nd}](?!\uFE0F?\u20E3)\p{M}*/u)?.[0];
    if (!first) continue;
    const upper = contact ? first.toLocaleUpperCase(I18n.locale) : first.toUpperCase();
    letters.push(upper.match(/^\p{L}\p{M}*/u)?.[0] || first);
    if (!contact && letters.length === 2) break;
  }
  if (!letters.length) return "?";
  return letters.length === 1 ? letters[0] : letters[0] + letters.at(-1);
}
const senderPictures = ContactPictures.gallery();
function avatar(name) {
  let hash = 0;
  for (const c of String(name)) hash = (31 * hash + c.charCodeAt(0)) | 0;
  const color = [
    "#28669c",
    "#526a84",
    "#406f76",
    "#655a7a",
    "#4c7267",
    "#586b94",
  ][Math.abs(hash) % 6];
  return (
    '<span class="avatar" style="background:' +
    color +
    '">' +
    esc(initials(name)) +
    "</span>"
  );
}
const mailDateTime = I18n.formatter(Intl.DateTimeFormat,{dateStyle:"short",timeStyle:"short"});
const dateTime = (d) => {
  const v = new Date(d);
  return Number.isNaN(+v)
    ? String(d || "")
    : mailDateTime.format(v);
};
const modules = I18n.table(() => ([
  ["mail", I18n.translate("Mail"), "mail"],
  ["events", I18n.translate("Kalender"), "calendar"],
  ["contacts", I18n.translate("Kontakte"), "contacts"],
  ["attachments", I18n.translate("Anhänge"), "attachment"],
  ["tasks", I18n.translate("Aufgaben"), "tasks"],
  ["notes", I18n.translate("Notizen"), "notes"],
  ["data", I18n.translate("Daten"), "data"],
  ["settings", I18n.translate("Einstellungen"), "rules"],
]));
const builtins = I18n.table(() => ([
  [I18n.translate("Posteingang"), "inbox", "inbox"],
  [I18n.translate("Markierte E-Mails"), "fav", "marker"],
  [I18n.translate("Nachverfolgung"), "followup", "flag"],
  [I18n.translate("Entwürfe"), "drafts", "drafts"],
  [I18n.translate("Postausgang"), "outbox", "clock"],
  [I18n.translate("Gesendet"), "sent", "send"],
  [I18n.translate("Zurückgestellt"), "snoozed", "bell"],
  [I18n.translate("Archiv"), "archive", "archive"],
  [I18n.translate("Spam"), "junk", "spam"],
  [I18n.translate("Papierkorb"), "trash", "trash"],
]));
const marks = ["Geschäftlich", "Familie", "Rechnungen", "Projekte", "Privat"];
function cats() {
  const v = state.prefs.categories;
  return Array.isArray(v) && v.length
    ? v.map((x) => (typeof x === "string" ? x : x.name)).filter(Boolean)
    : marks;
}
function categoryColor(name) {
  const chosen=state.prefs.category_colors?.[name];
  if(typeof chosen==="string" && /^#[0-9a-f]{6}$/i.test(chosen))return chosen;
  const index=cats().indexOf(name);
  const colors=["#38add8","#efb347","#b291ef","#4bbd9a","#ed8e70","#80a4e1","#cc8cae"];
  return colors[(index<0 ? 0 : index)%colors.length];
}
let snapshotRequest = 0, appliedSnapshot = 0;
async function snap() {
  const stamp139=Views139.version();
  const request = ++snapshotRequest;
  const columnTicket = MailColumns.ticket();
  const data = await call("snapshot",{withoutSignatures:true});
  if (request < appliedSnapshot) return;
  appliedSnapshot = request;
  Views139.protect(stamp139,data.prefs);
  MailColumns.accept(Views139.current()?.layout||data.prefs?.mail_column_layout, columnTicket);
  Appearance.apply(window.SIONI?.theme ?? data.prefs?.ui_theme);
  const previousCalendar = state.calendarRevision;
  SidebarOrder.accept(data.prefs?.sidebar_order);
  Object.assign(state, {
    accounts: data.accounts,
    version: data.version,
    recoveryWarning201: data.recoveryWarning201,
    portableLocation:data.portable_location || "",
    lastFiling:data.last_filing||null,
    folders: data.folders,
    heldImportUploads: data.held_import_uploads,
    favoriteLabels: data.favorite_labels || [],
    favoriteContactLists: data.favorite_contact_lists || [],
    sortViews: Object.fromEntries((data.sort_views || []).map(x=>[x.scope,x.ordering])),
    favoriteFolders: (data.favorite_folders || []).map((x) => x.folder_id),
    prefs: data.prefs || {},
    tasks: data.tasks,
    events: data.events,
    root: data.root,
    dispatch: data.dispatch,
    feedIds: data.feed_ids || [],
    needsIndex: data.needs_index || data.needs_attachment_review,
    needsAttachmentReview: data.needs_attachment_review,
    specialCounts: data.special_counts || [],
    davSources: data.dav_sources || [],
    calendarRevision: data.calendar_revision,
  });
  if (state.account && !state.accounts.some((a) => a.id === state.account)) {
    state.account = 0;
    state.localScope = false;
  }
  if(typeof MailFocus!=="undefined") MailFocus.update();
  MailTools.arm();
  ReaderTools.refreshZoom();
  if(previousCalendar!=null && previousCalendar!==data.calendar_revision)CalendarShare.localChanged();
  return data;
}
function formDone() {
  const dlg = $("#dialog");
  if (dlg.open) dlg.close();
}
function modal(title, content, action = null, label = I18n.translate("Speichern")) {
  const dlg = $("#dialog");
  if (dlg.open) dlg.close();
  $("#dialog h2").textContent = title;
  const body = $("#dialog-body");
  body.replaceChildren();
  if (typeof content === "string") body.innerHTML = content;
  else body.append(content);
  const err = $("#dialog-error");
  err.textContent = "";
  const ok = $("#dialog .submit");
  ok.textContent = label;
  ok.hidden = !action;
  ok.disabled = false;
  $("#dialog .close").onclick = formDone;
  $("#dialog .cancel").textContent = I18n.translate("Schließen");
  $("#dialog .cancel").onclick = formDone;
  const form = $("#dialog-form");
  const current = Symbol();
  closingDialog = current;
  let submitting = false;
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (!action || submitting || ok.disabled || !dlg.open) return;
    submitting = true;
    ok.disabled = true;
    err.textContent = "";
    try {
      const ret = await action(body);
      if (ret !== false && closingDialog === current && dlg.open) dlg.close();
    } catch (e) {
      if (closingDialog === current) {
        err.textContent = e.message;
      } else showError(e);
    } finally {
      submitting = false;
      if (closingDialog === current) ok.disabled = false;
    }
  };
  dlg.showModal();
  return body;
}
function confirmBox(title, txt, fn, btn) {
  modal(title, "<p>" + esc(txt) + "</p>", fn, btn);
}
function menuItem([text, iconName, action, style]) {
  return button(text, iconName, async () => {
    formDone();
    await action();
  }, style ? "menu-item " + style : "menu-item");
}
function menu(title, items) {
  const group = document.createElement("div");
  for (const item of items) group.append(menuItem(item));
  modal(title, group);
}
function pick(mode, title, extensions = [], name = "", allowOther = false) {
  return call("pick", { mode, title, extensions, name, ...(allowOther ? {allFilesLabel:tr("Alle Dateien")} : {}) });
}
function importResultTitle(result) {
  if (result.cancelled) return "Import angehalten";
  if (result.issueCount) {
    return result.count || result.replaced || result.duplicates || result.folders
      ? "Teilweise importiert" : "Import nicht abgeschlossen";
  }
  return "Import abgeschlossen";
}
async function job(cmd, args, label) {
  if (state.busy && cmd === "account" && !args.initialImport) return call(cmd, args);
  if (state.busy) throw Error(I18n.translate("Eine Hintergrundaufgabe läuft bereits."));
  state.busy = true;
  ImportProgress.begin(cmd,args);
  state.job = label;
  status();
  const start = Date.now();
  state.jobStart = start;
  try {
    const result = await call(cmd, args);
    ImportProgress.finish(cmd,result);
    state.issues = result?.issues || [];
    if (result?.warning) state.issues = [result.warning];
    const isPstCopy=cmd==="exportMailboxes" && args.perMailbox;
    state.info = isPstCopy?tr(result?.issues?.length?"Postfachkopien mit Hinweisen":result?.cancelled?"Export angehalten":"Postfachkopien gespeichert"):cmd==="backupInfo"?tr("Sicherung geprüft"):cmd==="restore"?tr("Import vorbereitet"):cmd === "import" ? I18n.translate(importResultTitle(result)) : result?.fileReview ? I18n.translate("Nachrichtendatei prüfen") : result?.cancelled
      ? I18n.translate("Abgebrochen")
      : cmd === "sync"
        ? I18n.translate("Zuletzt synchronisiert um ") +
          new Date().toLocaleTimeString(I18n.locale, {
            hour: "2-digit",
            minute: "2-digit",
          })
        : label + I18n.translate(" abgeschlossen");
    if (typeof result?.count === "number" && !isPstCopy)
      state.info +=
        " · " +
        result.count +
        " " +
        (cmd === "sync" ? I18n.translate("neue Nachrichten") : I18n.translate("Einträge"));
    if(cmd==="sync" && result?.attempted>0 && result.failed===result.attempted) {
      state.info=tr("Mailabruf fehlgeschlagen") + (state.issues[0] ? " · " + state.issues[0] : "");
      if(!args.automatic) notify(state.info);
    }
    if(cmd === "sync" && result?.matched > 0) state.info += " · " + I18n.counted(result.matched,"{count} Importmail zugeordnet","{count} Importmails zugeordnet");
    return result;
  } catch (e) {
    ImportProgress.finish(cmd,null,e);
    state.issues = [e.message];
    state.info = e.message===tr("Abgebrochen.")?tr("Abgebrochen"):cmd==="backupInfo"?tr("Sicherungsprüfung fehlgeschlagen"):label + I18n.translate(" fehlgeschlagen");
    throw e;
  } finally {
    state.busy = false;
    state.job = "";
    state.progress = null;
    status();
    window.dispatchEvent(new Event("sioni-job-idle"));
  }
}
function status() {
  const box = $("#status");
  if (!box) return;
  box.replaceChildren();
  const dot = document.createElement("i");
  dot.className = "dot";
  const overview = document.createElement("div");
  overview.className = "status-overview";
  const label = button(I18n.translate("Aktivitäten pro Postfach"), "", MailComfort.activities, "cut status-detail");
  label.textContent = state.busy ? state.job : state.info;
  if (typeof MailFocus!=="undefined" && MailFocus.offline()) {
    label.textContent=tr("Offline")+" · "+label.textContent;
    dot.style.backgroundColor="var(--muted)";
  }
  label.title = [label.textContent, I18n.translate("Aktivitäten pro Postfach")].filter(Boolean).join(" · ");
  overview.append(dot, label, ib(I18n.translate("Aktivitäten pro Postfach"), "clock", MailComfort.activities));
  box.append(overview);
  const backupSlot=document.createElement("span");backupSlot.id="backup-status-slot";const backupButton=BackupSchedule.statusButton();if(backupButton)backupSlot.append(backupButton);box.append(backupSlot);
  const importButton=ImportProgress.statusButton();if(importButton)box.append(importButton);
  const undo=MailComfort.undoButton();if(undo)box.append(undo);
  if (state.busy) {
    const p = document.createElement("progress");
    if (state.progress?.total) {
      p.max = state.progress.total;
      p.value = state.progress.current || 0;
    }
    const transfer = document.createElement("div");
    transfer.className = "status-transfer";
    transfer.append(p);
    if (state.progress?.importUploadAccount) {
      const owner = state.progress.importUploadAccount;
      transfer.append(ib(I18n.translate("IMAP-Übertragung dauerhaft abbrechen"), "close", () => ImportRouting.cancelUpload(owner)));
    } else {
      transfer.append(ib(I18n.translate("Abbrechen"), "close", () => call("cancel")));
    }
    box.append(transfer);
  }
  if (state.heldImportUploads)box.append(button(I18n.translate("IMAP-Import angehalten"),"pause",MailComfort.activities,"status-paused"));
  if (state.issues.length)
    box.append(
      button(tr("Details ({count})",{count:I18n.number(state.issues.length)}), "info", () =>
        modal(
          I18n.translate("Hinweise"),
          "<p>" + state.issues.map(esc).join("</p><p>") + "</p>",
        ),
      ),
    );
  if (state.dispatch?.recent)
    box.append(
      button(I18n.translate("Versand zurücknehmen"), "restore", () =>
        MailTools.withdraw(state.dispatch.recent),
      ),
    );
  const total = state.folders.reduce((sum, f) => sum + f.total, 0);
  const unread = FolderNav.mailboxCounts().profileTotal;
  const countLabel = [tr("Alle Ordner"), I18n.counted(total,"{count} Nachricht","{count} Nachrichten"),
    tr("{count} ungelesen",{count:I18n.number(unread)})].join(" · ");
  const owner = state.page === "mail" && (state.account || state.localScope) ? state.account || 0 : null;
  const countButton = button(countLabel,"",() => FolderNav.unreadBreakdown(owner,true),"status-count");
  countButton.title = tr("Ungelesene Nachrichten nach Ordner anzeigen");
  countButton.setAttribute("aria-label",countLabel + ". " + countButton.title);
  box.append(countButton);
}
window.sioniProgress = (p) => {
  if(p.receiptNotices){MailReceipts.arrivals(p.receiptNotices);return;}
  if(p.activity==="appUpdate"){AppUpdates.progress(p);return;}
  if(p.backupOperation){BackupSchedule.progress(p);return;}
  MailComfort.progress(p);
  ProtocolWizard.progress(p);
  if(p.activity==="finished")return;
  ImportProgress.progress(p);
  state.job = I18n.progress(p.label, p) || state.job;
  state.progress = p;
  const importStatus = document.getElementById("account-import-progress");
  if (importStatus && state.busy) importStatus.textContent = state.job;
  const profileStep=p.phase?.startsWith("profile-");
  if(profileStep && p.total>0){
    const current=ImportProgress.position(p);
    state.progress={...p,current};
    state.job+=" · "+I18n.number(Math.floor(100*current/p.total))+" %";
  } else if (p.total) {
    state.job += " · " + p.current + " / " + p.total;
    if (p.current > 0 && p.current < p.total && state.jobStart) {
      const secs = Math.round(
        (((Date.now() - state.jobStart) / 1000) * (p.total - p.current)) /
          p.current,
      );
      if (secs > 1 && secs < 86400)
        state.job += " · " + (I18n.code==="de" ? "ca. "+Math.ceil(secs/60)+I18n.translate(" Min.") : I18n.translate("{time} Min. verbleibend",{time:Math.ceil(secs/60).toLocaleString(I18n.locale)}));
    }
  }
  status();
  if (
    mode === "main" && !profileStep &&
    state.page === "mail" &&
    Date.now() - progressRefresh > 2000
  ) {
    progressRefresh = Date.now();
    loadList(false).catch(showError);
  }
};
window.sioniOpenArrivals = wrap(async messageIds => {
  if (mode !== "main" || AppLock.locked || !Array.isArray(messageIds) || !$("#shell")) return;
  const ids = [...new Set(messageIds.filter(id => Number.isSafeInteger(id) && id > 0))];
  if (!ids.length) return;
  state.arrivalIds = ids;
  state.account = 0;
  state.localScope = false;
  await openFolder("arrivals", I18n.translate("Neu eingegangene E-Mails"));
  if (ids.length === 1) {
    const [message] = await call("list", {kind:"arrivals", arrival_ids:ids});
    if (AppLock.locked || state.page !== "mail" || state.kind !== "arrivals" || state.arrivalIds !== ids) return;
    if (message) await openMessage(message);
    else notify(I18n.translate("Die angekündigte E-Mail ist nicht mehr verfügbar."));
  }
});
window.sioniCalendarPopup = wrap(() => Reminders.refreshPopup());
window.sioniReminderError = showError;
window.sioniChanged = () => {
  if(mode==="import-progress")return;
  if (AppLock.locked) return;
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(
    wrap(async () => {
      if (mode==="reminders") {await Reminders.refreshPopup();return;}
      await snap();
      if(mode==="compose")MailComfort.composeColor();
      if (mode === "reader" || (mode === "main" && state.page === "mail"))
        await Workflows.refreshReader();
      if (mode === "main") {
        status();
        if (state.page === "mail") {
          if (state.folder) {
            const active = state.folders.find((x) => x.id === state.folder);
            if (!active || (active.trash_root && state.kind !== "trash")) {
              await openFolder("trash", I18n.translate("Papierkorb"));
              return;
            }
            if (active.name !== state.title) {
              state.title = active.name;
              const h = $(".listhead h2");
              if (h) {
                h.textContent = active.name;
                h.title = active.name;
              }
            }
          }
          folders();
          day();
          await loadList(false);
          if (state.kind === "followup") Workflows.reconcileSelection();
        } else if (state.page === "settings" && state.settingsTab === "Absender und Domains") {
          await SenderDirectory.refresh();
        } else if (["events", "contacts", "tasks"].includes(state.page)) {
          await Forms.section(state.page);
        }
      }
    }),
    140,
  );
};
window.sioniExitFailed = message => {
  if (AppLock.locked) { const error=$("#app-lock-screen .lock-error"); if (error) error.textContent=I18n.error(message); }
  else showError(I18n.error(message));
  ImportProgress.restartFailed();
};
window.sioniResumeEditing = () => { if (mode==="compose" && !AppLock.locked) $("#app").inert=false; };
window.sioniPrepareExit = async round => {
  if (mode!=="compose") return;
  $("#app").inert=true;
  let ready=true;
  try { await Forms.finishDraft(); }
  catch { ready=false; }
  await call("desktopDraftReady",{round,ready});
};
if (mode==="compose" && window.sioniExitRound) window.sioniPrepareExit(window.sioniExitRound).catch(showError);
window.sioniClose = async (request) => {
  if (!AppLock.locked) { try { await InlineReply.flushAll(); } catch(e) {showError(e);return;} }
  if (mode === "main") return DesktopOptions.requestClose(request || {}).catch(showError);
  if (AppLock.locked) return call("close").catch(showError);
  if (mode === "compose" && Forms.sending) return notify(tr("Nachricht wird für den Versand vorbereitet …"));
  if (state.composeDirty) {
    confirmBox(
      I18n.translate("Schreibfenster schließen"),
      I18n.translate("Entwurf vor dem Schließen speichern?"),
      async () => {
        await Forms.finishDraft();
        await call("close");
      },
      I18n.translate("Speichern und schließen"),
    );
    const discard = button(I18n.translate("Verwerfen"), "trash", () => {
      state.composeDirty = false;
      return call("close");
    });
    $("#dialog-body").append(discard);
  } else if (state.busy) {
    confirmBox(
      I18n.translate("Hintergrundaufgabe läuft"),
      I18n.translate("Fenster schließen und die laufende Aufgabe beenden?"),
      () => call("close"),
      I18n.translate("Beenden"),
    );
  } else {
    call("close").catch(showError);
  }
};
let manualReceiveQueued=false, mailCheckRunning=false;
async function syncMail(auto = false, id = 0) {
  if(typeof MailFocus!=="undefined" && MailFocus.offline()) {
    if(!auto) notify(MailFocus.explanation());
    return;
  }
  if (state.prefs.demo_mode) {
    if(!auto) {state.info=tr("Demoprofil ist offline.");status();notify(state.info);}
    return;
  }
  if (mailCheckRunning) {
    if(!auto) notify(tr("Der Mailabruf läuft bereits."));
    return;
  }
  if (state.busy) {
    if(auto) return;
    if(manualReceiveQueued)return;
    manualReceiveQueued=true;
    notify(tr("Der Mailabruf startet nach dem laufenden Vorgang."));
    try {
      while(state.busy) await new Promise(resolve=>window.addEventListener("sioni-job-idle",resolve,{once:true}));
    } finally {manualReceiveQueued=false;}
  }
  const active=state.accounts.some(account=>account.enabled && (!id || account.id===id));
  if(!active && (id || (!state.davSources.length && !state.feedIds.length))) {
    if(!auto) {
      state.info=tr("Kein Postfach ist für den Abruf aktiviert.");
      status(); notify(state.info);
    }
    return;
  }
  mailCheckRunning=true;
  let mailFailure;
  try {
    if (active) {
      const result=await job("sync", { id, automatic:auto }, I18n.translate("Synchronisierung"));
      if(result?.failed>0 && result.failed===result.attempted) mailFailure={info:state.info,issues:state.issues};
    }
    if (!id && state.davSources.length) await Forms.syncCollections();
    if (!id && state.feedIds.length) await NewsFeeds.sync(0, true);
  } catch (e) {
    if (!auto) showError(e);
  } finally {
    mailCheckRunning=false;
    if(mailFailure){state.info=mailFailure.info;state.issues=[...new Set([...mailFailure.issues,...state.issues])];}
  }
  await snap();
  status();
  if (state.page === "mail") {
    folders();
    await loadList(false);
  }
}
let lastSync = Date.now();
window.sioniBackgroundTick = () => { if (mode === "main" && !AppLock.locked && document.querySelector("#shell")) autoSync(); };
function autoSync() {
  if (AppLock.locked || (typeof MailFocus!=="undefined" && (MailFocus.offline() || MailFocus.resuming()))) return;
  if (
    !state.prefs.demo_mode &&
    state.prefs.sync_enabled !== false &&
    Date.now() - lastSync >=
      Math.max(1, Number(state.prefs.sync_minutes || 5)) * 60000 &&
    !state.busy
  ) {
    lastSync = Date.now();
    syncMail(true);
  }
}
function shell() {
  FolderNav.rememberScroll();
  $("#app").innerHTML =
    '<div id="shell"><header class="top"><div class="brand"><img src="logo.png" alt=""><span>Sioni Mail Studio</span></div><div class="search">' +
    icon("search") +
    I18n.html('<input id="search" type="search" placeholder="In E-Mails suchen …" aria-label="In E-Mails suchen"></div><span class="spacer"></span><div class="controls"></div></header><div id="search-chips" class="search-chips" role="group" aria-label="Aktive Suchfilter" hidden></div><div class="frame"><nav class="rail" aria-label="Bereiche"></nav><main class="workspace"></main></div><footer class="status" id="status" role="status"></footer></div>');
  $(".search").append(ib(I18n.translate("Suchfilter"), "filter", () => Forms.search()));
  const search = $("#search");
  search.oninput = () => {
    clearTimeout(searchTimer);
    if (search.value === state.query) return;
    searchTimer = setTimeout(wrap(search.commitSearch), 220);
  };
  search.commitSearch = async () => {
      state.query = search.value;
      if (!state.searchActive && state.query) {
        MailComfort.rememberSearchOrigin();
        state.filters = MailFavorites.searchFilters(state.kind, state.filters);
        SearchOptions.begin();
        state.searchActive = true;
        state.category = state.tab = "";
      }
      if (!MailComfort.restoreQuickSearch() && state.searchActive) state.title = tr("Suchergebnisse");
      state.selected = 0;
      state.checked.clear();
      if (state.page === "mail") mail();
      else await navigate("mail");
  };
  search.onkeydown = e => {
    if (e.key !== "Escape" || e.isComposing || (!state.searchActive && !search.value)) return;
    e.preventDefault();
    e.stopPropagation();
    MailComfort.endSearch();
  };
  StudioExtras.installSearch(search);
  MailNavigation.install(search);
  MailDocuments.start();
  const controls = $(".controls");
  controls.append(
    AppLock.control(),
    Reminders.control(),
    ib(I18n.translate("Synchronisieren"), "refresh", () => syncMail()),
    ib(I18n.translate("Einstellungen"), "rules", () => navigate("settings")),
    ib(I18n.translate("Hilfe"), "help", help),
    ib(I18n.translate("Mein Tag ein- oder ausblenden"), "calendar", async () => {
      if (dayDrawer.matches) {
        if (state.page !== "mail") await navigate("mail");
        return openMailLayer("day");
      }
      state.prefs.my_day = state.prefs.my_day === false;
      await call("setting", { key: "my_day", value: state.prefs.my_day });
      if (state.page === "mail") mail();
    }),
  );
  controls.lastElementChild.classList.add("day-control");
  const about = ib(I18n.translate("Über Sioni Mail Studio"), "info", showAbout);
  about.classList.add("about-control");
  about.setAttribute("aria-haspopup", "dialog");
  controls.append(about);
  for (const [id, name, i] of modules) {
    const b = button(name, i, () => navigate(id));
    b.dataset.nav = id;
    if (id === "data") b.classList.add("push");
    $(".rail").append(b);
  }
  status();
}
function help(topic) {
  return MailHelp.open(typeof topic === "string" ? topic : "");
}
async function navigate(section) {
  if(state.page==="notes")await Notes15.leave();
  if(state.page==="attachments")AttachmentPreview.close();
  clearTimeout(searchTimer);
  const search = $("#search");
  if (search) search.value = state.query;
  FolderNav.rememberScroll();
  closeMailLayer();
  clearTimeout(compactOpenTimer);
  senderPictures.reset();
  state.page = section;
  if(section!=="settings") DesktopOptions.viewChanged();
  MailComfort.renderChips();
  document
    .querySelectorAll("[data-nav]")
    .forEach((b) => b.classList.toggle("active", b.dataset.nav === section));
  Reader.stop();
  if (section === "mail") mail();
  else {await Forms.section(section);status();}
  if(section==="events")CalendarShare.openCalendar();
}
const dayDate = I18n.formatter(Intl.DateTimeFormat, {weekday:"short", day:"numeric", month:"short", year:"numeric"});
function daySection(title, symbol) {
  const section = document.createElement("section");
  section.className = "day-section";
  const heading = document.createElement("h3");
  heading.innerHTML = icon(symbol);
  heading.append(document.createTextNode(title));
  section.setAttribute("aria-label", title);
  section.append(heading);
  return section;
}
function day() {
  const d = $("#day");
  if (!d) return;
  d.hidden = state.prefs.my_day === false;
  const header = document.createElement("header");
  header.className = "day-summary";
  header.innerHTML = I18n.html("<h2>Mein Tag</h2>");
  const today = new Date(), date = document.createElement("time");
  date.dateTime = [today.getFullYear(), String(today.getMonth()+1).padStart(2,"0"), String(today.getDate()).padStart(2,"0")].join("-");
  date.textContent = dayDate.format(today);
  header.append(date);
  const schedule = daySection(tr("Termine"), "calendar"), agenda = document.createElement("div");
  agenda.className = "day-agenda";
  schedule.append(agenda);
  const tasks = daySection(tr("Aufgaben"), "tasks");
  if (!state.tasks.length) {
    const empty = document.createElement("p");
    empty.className = "day-empty";
    empty.textContent = tr("Alles erledigt.");
    tasks.append(empty);
  }
  let lastGroup="";
  for (const t of state.tasks){
    const group=!t.due?"Ohne Fälligkeit":t.due<date.dateTime?"Überfällig":t.due===date.dateTime?"Heute":"Demnächst";
    if(group!==lastGroup){const h=document.createElement("small");h.textContent=tr(group);tasks.append(h);lastGroup=group}
    const item=button(t.title,"tasks",()=>Forms.item("tasks",t.id),"dayitem day-task");
    item.title=t.due||t.title;tasks.append(item);
  }
  tasks.append(button(tr("Aufgabe hinzufügen"), "plus", () => Forms.item("tasks", 0), "day-add"));
  d.replaceChildren(button(tr("Zurück zur Mailansicht"), "chevron_left", closeMailLayer, "layer-back"), header, schedule, tasks);
  Planner.dayItems(agenda).catch(showError);
  Workflows.dayItems(d).catch(showError);
}
const folderDrawer = matchMedia("(max-width: 1120px)");
const singleMailPane = matchMedia("(max-width: 880px)");
const dayDrawer = matchMedia("(max-width: 1280px)");
let compactOpenTimer;
function closeMailLayer() {
  const w = $(".workspace");
  if (!w) return;
  const layer = w.dataset.layer;
  if (layer === "folders") FolderNav.rememberScroll();
  delete w.dataset.layer;
  for (const part of w.querySelectorAll(".messages,.folders,.reader#reader,.day")) part.inert = false;
  FolderNav.updatePane();
  if (layer === "folders") w.querySelector(".folder-reveal")?.focus();
  if (layer === "day") $(".day-control")?.focus();
}
function openMailLayer(layer) {
  Reader.cancelAutoRead();
  const w = $(".workspace");
  if (!w) return;
  if (w.dataset.layer === layer) return closeMailLayer();
  closeMailLayer();
  w.dataset.layer = layer;
  const part = layer === "day" ? $("#day") : $(".folders");
  for (const item of w.querySelectorAll(".messages,.folders,.reader#reader,.day")) item.inert = item !== part;
  FolderNav.updatePane();
  if (layer === "folders") FolderNav.restoreScroll();
  part?.querySelector(".layer-back")?.focus({preventScroll:true});
}
function mailListBack() {
  Reader.cancelAutoRead();
  clearTimeout(compactOpenTimer);
  $(".mail-grid")?.classList.remove("narrow-reader");
  if (state.selected) $(".mailrow.active")?.focus({preventScroll:true});
}
for (const media of [folderDrawer, singleMailPane, dayDrawer])
  media.addEventListener("change", () => { closeMailLayer(); mailListBack(); });
function mail() {
  if(state.page==="mail")Comfort18.remember24();
  MailDrag.clear();
  FolderNav.rememberScroll();
  MailComfort.renderChips();
  Reader.stop();
  Deletion.syncScope();
  clearTimeout(compactOpenTimer);
  closeMailLayer();
  state.list = [];
  MailList.reset(MailNavigation.setup());
  MailColumns.activate(Views139.current()?.layout||state.prefs.mail_column_layout);
  const w = $(".workspace");
  if (!w) return;
  w.innerHTML =
    I18n.html('<div class="mail-grid"><aside class="folders"></aside><section class="messages"><header class="listhead"><div class="buttons"></div><div class="tabs"></div><div class="delete-tools" role="group" aria-label="Nachrichtenauswahl"></div></header><div class="rows" role="listbox" aria-label="Nachrichten" aria-multiselectable="true"></div><button class="more-rows" hidden>Weitere Nachrichten laden</button></section><article class="reader" id="reader"></article></div><aside id="day" class="day"></aside>');
  $(".messages").classList.toggle("spam-review", state.tab === "spam");
  const dismiss = button(I18n.translate("Seitenleiste schließen"), "", closeMailLayer, "mail-scrim");
  dismiss.tabIndex = -1;
  w.append(dismiss);
  const visible = state.prefs.reading_pane_enabled !== false;
  if (visible && !state.selected) firstMailPending = true;
  $(".mail-grid").classList.toggle("no-pane", !visible);
  if (visible) MailSplitters.readerWidth($(".mail-grid"));
  Work19.home24($(".listhead"));
  const head = $(".listhead .buttons");
  const reveal = ib(I18n.translate("Ordner anzeigen"), "folder", FolderNav.togglePane);
  reveal.setAttribute("aria-expanded", "false");
  reveal.classList.add("folder-reveal");
  head.append(reveal);
  FolderNav.updatePane();
  const h = document.createElement("h2");
  h.className = "cut";
  h.textContent = state.title;
  h.title = state.title;
  head.append(h);
  const scope = document.createElement("div");
  scope.className = "mailbox-context cut";
  scope.textContent = state.account
    ? state.accounts.find((a) => a.id === state.account)?.email || ""
    : state.localScope
      ? I18n.translate("Lokale Ordner")
      : I18n.translate("Alle Postfächer");
  if (state.tab === "unread" && FolderNav.mailboxInbox() && (state.account || state.localScope))
    scope.textContent += " · " + tr("Mit Unterordnern");
  if (state.kind === "profile_unread") scope.textContent = tr("Alle Ordner");
  scope.title = scope.textContent;
  head.after(scope);
  MailNavigation.decorate(head,scope);
  const toggle = button(
    I18n.translate("Lesebereich"),
    "layout",
    async () => {
      state.prefs.reading_pane_enabled = !visible;
      await call("setting", { key: "reading_pane_enabled", value: !visible });
      mail();
    },
    "pane-toggle",
  );
  toggle.setAttribute("aria-pressed", String(visible));
  head.append(toggle);
  const tabs = state.kind === "profile_unread" ? [[tr("Ungelesen"),"unread"]] :
    state.kind === "followup"
      ? [
          [I18n.translate("Offen"), ""],
          [I18n.translate("Fällig"), "due"],
          [I18n.translate("Erledigt"), "done"],
        ]
      : [
          [I18n.translate("Alle"), ""],
          [I18n.translate("Ungelesen"), "unread"],
          [I18n.translate("Markiert"), "starred"],
          [I18n.translate("Spam"), "spam"],
        ];
  for (const [label, key] of tabs) {
    const b = button(label, "", () => selectMailTab(key));b.dataset.counter134=key||"all";
    if(key==="starred")b.title=tr("Nur markierte E-Mails. Häkchen zur Auswahl und Mail-Favoriten zählen nicht mit.");
    if(key==="spam")b.title=tr("Spam aus allen Postfächern anzeigen");
    if(key==="spam")b.classList.add("spam132");
    b.classList.toggle("active", state.tab === key);
    b.setAttribute("aria-pressed", String(state.tab === key));
    $(".tabs").append(b);
  }
  if(state.tab!=="spam"){
    $(".tabs").append(ib("Lesebestätigungen · alle Postfächer","mail",Comfort28.notices));
    if(state.kind==="outbox")$(".tabs").append(button("Geplanter Versand","clock",Comfort28.plans));
    if(state.tab||state.filters.attachments||state.filters.unread||state.filters.starred){
      $(".tabs").append(button(Comfort18.scope28()+" ×","",()=>{
        for(const k of ["attachments","unread","starred"])delete state.filters[k];
        selectMailTab("")
      }))
    }
  }
  const quick = ib(I18n.translate("Schnellschritte"), "quick", () =>
    Workflows.quickMenu([...state.checked]),
  );
  const listTools = document.createElement("div");
  listTools.className = "tab-tools";
  listTools.append(
    quick,
    button(I18n.translate("Sortieren"),"sort",MailList.compactSort,"compact-sort"),
    ib(I18n.translate("Nachrichtenansicht und Sortierung"), "sort", MailTools.sortMenu),
  );
  if(state.tab!=="spam"){
    const people=ib(tr("Von Kontakten"),"contacts",()=>{
      if(state.filters.contacts26)delete state.filters.contacts26;else state.filters.contacts26=true;
      state.selected=0;return mail()
    });
    people.setAttribute("aria-pressed",String(!!state.filters.contacts26));
    people.classList.toggle("active",!!state.filters.contacts26);$(".tabs").append(people)
  }
  $(".tabs").append(listTools);
  if (typeof MailFocus!=="undefined") MailFocus.tabs($(".tabs"));
  Deletion.bar();
  Daily132.install();
  MailList.watchPaging($(".rows"), $(".more-rows"));
  folders();
  status();
  day();
  if (visible) Reader.show($("#reader"), state.selected).catch(showError);
  Mail14.start().catch(showError);
}
// Spam spans every mailbox. The other tabs still apply to the folder or search we left.
let spamOrigin = null;
function selectMailTab(key) {
  if (key === "spam") {
    if (state.tab === key) return;
    const {account,localScope,kind,folder,category,title,filters,query,searchActive,
      searchFolderScope,quickSearchOrigin,arrivalIds} = state;
    if (quickSearchOrigin?.tab !== "spam") {
      spamOrigin = {account,localScope,kind,folder,category,title,filters:{...filters},query,
        searchActive,searchFolderScope,quickSearchOrigin,arrivalIds};
    }
    state.account = 0;
    state.localScope = false;
    return openFolder("junk", tr("Spam"), 0, "", key);
  }
  if (state.tab === "spam") {
    const origin = spamOrigin;
    spamOrigin = null;
    clearTimeout(searchTimer);
    Deletion.reset();
    MailNavigation.reset();
    const valid = origin && (!origin.account || state.accounts.some(a => a.id === origin.account)) &&
      (!origin.folder || state.folders.some(f => f.id === origin.folder));
    if (valid) Object.assign(state, origin);
    else {
      state.account = 0;
      state.localScope = false;
      return openFolder("inbox", tr("Alle Posteingänge"), 0, "", key);
    }
    $("#search").value = state.query;
  }
  state.tab = key;
  state.selected = 0;
  state.checked.clear();
  mail();
}
async function openFolder(kind, title, folder = 0, category = "", tab = "", favoriteLabel = 0, includeDeferred = false, missing132=false) {
  Deletion.reset();
  MailNavigation.reset();
  clearTimeout(searchTimer);state.quickSearchOrigin=null;state.searchActive=false;state.searchFolderScope=false;
  state.kind = kind;
  state.title = title;
  state.folder = folder;
  state.category = category;
  state.selected = 0;
  state.checked.clear();
  const keep18=Comfort18.keep(tab,favoriteLabel);tab=keep18.tab||tab;
  state.filters = favoriteLabel ? {favorite_label:favoriteLabel} : keep18.filters||{};
  if(missing132)state.filters.missing132=true;
  if (includeDeferred) state.filters.folder_unread_report = true;
  state.query = "";
  $("#search").value = "";
  state.tab = tab;
  if (state.page !== "mail") return navigate("mail");
  mail();
}
function folders() {
  Daily132.refresh();
  const container = $(".folders");
  if (container && !SidebarOrder.defer(container)) {
    FolderNav.render(container);
    container.prepend(button(I18n.translate("Zur Nachrichtenliste"), "chevron_left", closeMailLayer, "layer-back"));
  }
}
function mailScope134(){return state}
function args(offset = 0, state=mailScope134()) {
  const inbox = FolderNav.mailboxInbox(state);
  const combinedInboxes = inbox && !state.account && !state.localScope;
  const mailboxUnread = state.tab === "unread" && inbox && !combinedInboxes;
  return {
    branches18:Comfort18.hidden(),...state.filters,...Mail14.scopes(state.filters),
    ...(typeof MailFocus!=="undefined" ? MailFocus.options() : {}),
    folder_unread_report: state.tab === "unread" && !state.searchActive && !!state.filters.folder_unread_report,
    ...(state.kind === "arrivals" ? {arrival_ids: state.arrivalIds} : {}),
    account: state.tab==="spam" ? Number(state.filters.spamAccount)||0 : state.account,
    local_only: state.tab==="spam"?state.filters.spamAccount==="local":!!state.localScope,
    kind: combinedInboxes ? "account_inboxes" : mailboxUnread ? "mailbox_unread" : state.kind === "fav" ? "all" : state.kind,
    folder: mailboxUnread ? 0 : state.folder,
    category: state.category || state.filters.category || "",
    query: state.query,
    search_active: !!state.searchActive,
    include_trash: !!state.searchActive && SearchOptions.flags().include_trash,
    followup_view: state.kind === "followup" ? state.tab : "",
    unread: state.tab === "unread" || state.filters.unread,
    favorites_only: state.kind === "fav" || state.filters.favorites_only,
    starred: state.tab === "starred" || state.filters.starred,
    ...(MailNavigation.focusId() ? {focus_id:MailNavigation.focusId()} : {}),
    threads: !state.filters.archive_group && !MailNavigation.focusId() && state.kind !== "arrivals" && state.tab !== "spam" && !!state.prefs.conversation_view,
    ...Views139.options(),
    sort: MailList.currentSort(),
    explicit_special_sort: MailList.special() && MailList.currentSort() !== "automatic",
    offset,
  };
}
async function loadList(more,restore139=0) {
  Deletion.syncScope();
  const target = $(".rows");
  if (!target) return;
  const round = ++seq;
  if(!more&&["all","unread","starred"].some(k=>state.prefs.options134?.[k]))Daily132.refresh(true);
  if (MailList.enabled()) {
    const groups = await Mail14.periods({ ...args(),interactive139:true, ...MailList.options() });
    if (round !== seq || target !== $(".rows")) return;
    MailList.accept(groups);
    Workflows.reconcileSelection();
    drawRows();
    SearchOptions.load(target,args());
    $(".more-rows").hidden = !groups.at(-1)?.more139;
    $(".more-rows").textContent=tr("Weitere Gruppen laden");
    return;
  }
  MailList.flat();
  const list = more ? [...state.list] : [];
  const seen = new Set(list.map(row => row.id));
  const goal = more ? list.length + 100 : Math.max(100,restore139||state.list.length, MailNavigation.restoreCount());
  let restarted = false, hasMore = true;
  while (list.length < goal) {
    const take = Math.min(goal - list.length, 500);
    const anchor = list.at(-1);
    const overlap = anchor ? 1 : 0;
    // The overlap detects arrivals/removals since the last page. One lookahead row
    // distinguishes an exactly full last page from a page with more mail.
    const response = await call("list", {...args(list.length - overlap),interactive139:true,limit:take + overlap + 1});
    if (round !== seq || target !== $(".rows")) return;
    const page = response.slice(overlap, overlap + take);
    if ((anchor && response[0]?.id !== anchor.id) || page.some(row => seen.has(row.id))) {
      if (restarted) break;
      list.length = 0;
      seen.clear();
      restarted = true;
      continue;
    }
    list.push(...page);
    for (const row of page) seen.add(row.id);
    hasMore = response.length > take + overlap;
    if (!hasMore) break;
  }
  state.list = list;
  if(!more)for(const g of document.querySelectorAll(".group21")){clearTimeout(g.timer21);g.timer21=setTimeout(()=>g.oncheck21?.().catch(showError),500)}
  Workflows.reconcileSelection();
  drawRows(more && !restarted);
  if(!more || restarted) SearchOptions.load(target,args());
  $(".more-rows").textContent=tr("Weitere Nachrichten laden");
  $(".more-rows").hidden = !hasMore;
}
function drawRows(appendOnly = false) {
  const target = $(".rows");
  if (!target) return;
  if (firstMailPending && state.list.length) {
    firstMailPending = false;
    if (!state.selected && !state.checked.size && !Deletion.active) {
      state.selected = state.list[0].id;
      state.checked.add(state.selected);
      if (state.prefs.reading_pane_enabled !== false)
        Reader.show($("#reader"), state.selected, {mark:false}).catch(showError);
    }
  }
  Deletion.bar();
  const y = target.scrollTop;
  if (!appendOnly) senderPictures.reset();
  if (!state.list.length && !MailList.any()) {
    const hasMail = state.accounts.length || state.folders.some(f => f.total);
    const message = state.searchActive ? tr("Keine passenden E-Mails gefunden.") :
      state.tab === "unread" ? tr("Hier gibt es keine ungelesenen E-Mails.") :
      hasMail ? tr("Keine Nachrichten in dieser Ansicht.") : tr("Dein Posteingang ist bereit.");
    target.replaceChildren(emptyState(state.searchActive ? "search" : "inbox", message));
    if (state.searchActive) {
      WritingAssist.suggest(target.firstChild, args());
      target.firstChild.append(button(tr("Suchfilter ändern"),"filter",() => Forms.search()));
    } else if (!hasMail)
      target.firstChild.append(
        button(I18n.translate("Konto hinzufügen"), "plus", () => Forms.account(), "primary"),
      );
    MailList.columns(target);
    MailNavigation.finish(target);
    return;
  }
  target.querySelector(".empty")?.remove();
  const combined = !state.account && !state.localScope && !state.folder;
  const folderPaths = (state.searchActive || state.tab === "spam" || state.tab === "unread" && (FolderNav.mailboxInbox() || state.kind === "profile_unread")) && new Map(state.folders.map(f => [f.id,f]));
  const mailboxAddresses = (combined || state.searchActive) && new Map(state.accounts.map(account => [account.id, account.email]));
  const restoreLabel = esc(tr("Kein Spam"));
  const restoreButton = state.tab === "spam" ? '<button type="button" class="row-not-spam" aria-label="'+restoreLabel+'" title="'+restoreLabel+'">'+icon("check")+'</button>' : "";
  MailList.render(target, (m, old) => {
    if (appendOnly && old) return old;
    const b = old || document.createElement("div");
    b.tabIndex = 0;
    b.setAttribute("role", "option");
    b.setAttribute("aria-selected", String(state.checked.has(m.id)));
    const unread = Boolean(m.thread_unread ?? m.unread);
    b.className =
      "mailrow" + (Deletion.active ? " picking" : "") +
      (unread ? " unread" : "") +
      (state.selected === m.id ? " active" : "");
    const sourceFolder = folderPaths && folderPaths.get(m.folder_id);
    const owner = sourceFolder ? sourceFolder.account_id : m.account_id;
    const address = combined && (owner ? mailboxAddresses.get(owner) : I18n.translate("Lokale Ordner"));
    const mailbox = state.searchActive ? ArchiveTools.path(sourceFolder,mailboxAddresses.get(owner)) : [address,sourceFolder && (sourceFolder.path || sourceFolder.name)].filter(Boolean).join(" · ");
    const rowStatus = m.thread_count > 1
      ? (unread ? I18n.translate("Unterhaltung mit ungelesenen Nachrichten") : I18n.translate("Unterhaltung gelesen"))
      : (unread ? I18n.translate("Ungelesen") : I18n.translate("Gelesen"));
    if(m.expires16 && m.expires16*1000<Date.now() && localStorage.expired16!=="off")b.classList.add("expired16");
    b.title = [rowStatus, m.sender_name || m.sender, m.subject || I18n.translate("(Ohne Betreff)"), mailbox].filter(Boolean).join(" · ");
    b.setAttribute("aria-label", b.title);
    const flag = Workflows.flagInfo(m);
    const cat=m.category || "";
    b.classList.toggle("categorized",!!cat);
    if(cat){b.style.setProperty("--mail-category",categoryColor(cat));b.title+=" · "+cat;} else b.style.removeProperty("--mail-category");
    const subject=(m.title28?esc(m.title28)+" · ":"")+esc(m.subject || I18n.translate("(Ohne Betreff)"));
    b.classList.toggle("favorite-stripe", Boolean(m.starred) && state.prefs.favorite_row_stripe !== false);
    b.style.setProperty("--favorite-color", m.favorite_color || MailFavorites.gold);
    const colorSubject=m.starred && state.prefs.favorite_subject_color === true;
    const showPreview = state.prefs.mail_preview_text !== false;
    const details = [];
    if (state.kind === "followup" && flag) details.push(Workflows.flagMarkup(flag, true));
    if (m.watch_answered != null) details.push(esc(m.watch_answered
      ? I18n.translate("Antwort eingegangen") : I18n.translate("Antwort ausstehend")));
    if (m.folder_kind === "outbox") details.push(esc(MailTools.summary(m)));
    else {
      if (state.kind === "snoozed") details.push(esc(MailTools.stamp(m.wake)));
      if (showPreview && m.preview) details.push(esc(MailList.previewText(m.preview)));
    }
    const snippet = details.filter(Boolean).join(" · ");
    b.classList.toggle("preview-off", !showPreview && !snippet);
    const markup =
      (Deletion.active ? Deletion.check(m) : avatar(m.sender_name || m.sender)) +
      (m.folder_kind==="outbox" ? "" : '<button type="button" class="row-star'+(m.starred?' marked':'')+'" aria-label="'+esc(m.starred?I18n.translate('Favorit bearbeiten · ')+(m.favorite_name || I18n.translate('Gold')):I18n.translate('Als Favorit markieren'))+'" title="'+esc(m.favorite_name || (m.starred?I18n.translate('Favorit bearbeiten'):I18n.translate('Favoritenfarbe wählen')))+'">'+icon("marker")+'</button>') +
      I18n.html('<span class="sender"><span class="compact-from">Von </span>') +
      esc(m.sender_name || m.sender || I18n.translate("(Unbekannt)")) +
      (mailbox ? '<small class="row-mailbox" title="'+esc(mailbox)+'">'+MailComfort.envelope(m.account_id)+esc(mailbox)+'</small>' : "") +
      "</span>" + MailList.metadata(m) + Views139.metadata(m) +
      '<span class="subject">' +
      (state.kind === "followup" ? "" : Workflows.flagMarkup(flag, false)) +
      (m.pinned ? '<span class="pin-mark">' + icon("pin") + "</span>" : "") +
      Daily132.badge(m,sourceFolder) + ArchiveTools.badge(m) +
      (m.thread_count > 1
        ? '<span class="thread-count">' +
          icon("conversation") +
          " " +
          m.thread_count +
          "</span> "
        : "") +
      (cat ? '<span class="mail-category" title="'+esc(cat)+'">'+esc(cat)+'</span> ' : "") +
      (colorSubject ? '<span class="favorite-subject">'+subject+'</span>' : subject) +
      '</span><span class="snippet">' +
      snippet +
      '</span><span class="row-category">'+Mail14.badges(m)+'</span>' + restoreButton;
    if (b._markup !== markup) {
      b.innerHTML = markup;
      b._markup = markup;
    }
    if (!Deletion.active && (m.sender_photo || b._hadSenderPhoto)) {
      senderPictures.apply(b.querySelector(".avatar"), m.sender_photo);
    }
    Organize.paint(b,m);
    b._hadSenderPhoto = Boolean(m.sender_photo);
    b.dataset.mid = m.id;
    if(typeof SwipeMail!=="undefined")SwipeMail.bind(b,m);
    b.draggable = m.folder_kind !== "outbox";
    b.ondragstart = e => MailDrag.start(e,m);
    b.ondragend = MailDrag.clear;
    b.onclick = wrap(async (e) => {
      if (e.target.closest(".row-not-spam")) return e.detail < 2 && spamAction([m.id], false);
      if (e.target.closest(".archive-copies")) return ArchiveTools.locations(m);
      if (e.target.closest(".row-star")) return MailFavorites.choose([m.id]);
      if (e.target.closest(".thread-count"))
        return Mail14.expand(b,m);
      if (Deletion.explicit || e.ctrlKey || e.metaKey || e.shiftKey || e.target.closest(".row-check")) {
        return Deletion.toggle(m.id, e.shiftKey, e.ctrlKey || e.metaKey);
      }
      if (Deletion.active) {
        Deletion.single(m.id);
        return drawRows();
      }
      await selectRow(true);
    });
    async function selectRow(reveal) {
      MailNavigation.rememberSearch();
      Deletion.single(m.id);
      Deletion.bar();
      for (const row of target.querySelectorAll('.mailrow.active, .mailrow[aria-selected="true"]')) {
        if (row !== b) {
          row.classList.remove("active");
          row.setAttribute("aria-selected","false");
        }
      }
      b.classList.add("active");
      b.setAttribute("aria-selected","true");
      clearTimeout(compactOpenTimer);
      if (reveal && singleMailPane.matches && state.prefs.reading_pane_enabled !== false) {
        const grid = $(".mail-grid");
        compactOpenTimer = setTimeout(() => {
          if (grid?.isConnected && state.selected === m.id) {
            grid.classList.add("narrow-reader");
            grid.querySelector(".reader-back")?.focus();
          }
        }, 380);
      }
      if (
        state.prefs.reading_pane_enabled !== false &&
        $("#reader")?.dataset.messageId !== String(m.id)
      )
        await Reader.show($("#reader"), m.id);
      if (state.selected === m.id && $("#reader")?.dataset.messageId === String(m.id))
        MailNavigation.rememberMail(m.id);
    }
    b.ondblclick = wrap((e) => { if(e.target.closest(".row-star,.row-not-spam"))return; clearTimeout(compactOpenTimer); if (!Deletion.active) return openMessage(m); });
    b.onkeydown = wrap(async e => {
      if (e.target !== b || e.isComposing) return;
      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
        e.preventDefault();
        const next = await MailList.adjacent(b, e.key === "ArrowDown" ? 1 : -1);
        if (!next || document.activeElement !== b) return;
        next.focus({preventScroll:true});
        next.scrollIntoView({block:"nearest"});
        if (!Deletion.active && next.classList.contains("mailrow")) await next.selectMail(false);
        return;
      }
      if (e.key === " ") { e.preventDefault(); return Deletion.toggle(m.id, e.shiftKey, e.ctrlKey || e.metaKey); }
      if (e.key === "Enter") {
        e.preventDefault();
        return openMessage(m).catch(showError);
      }
    });
    b.selectMail = selectRow;
    b.onauxclick=wrap(e=>{if(e.button===1){e.preventDefault();return Work19.reading([m.id])}});
    b.oncontextmenu = wrap((e) => {
      e.preventDefault();
      Reader.cancelAutoRead();
      state.selected = m.id;
      if (!state.checked.has(m.id)) Deletion.single(m.id);
      drawRows();
      MailNavigation.rememberSearch();
      messageMenu(m, [...state.checked]);
    });
    return b;
  });
  target.scrollTop = y;
  MailNavigation.finish(target);Mail14.observe(target);
}
async function openMessage(m) {
  if (m.folder_kind === "outbox") return MailTools.outboxMenu(m);
  if (m.folder_kind === "drafts") {
    await openComposer("draft", m);
  } else {
    await call("window", { mode: "reader", seed: { id: m.id } });
  }
}
async function openComposer(type, m = null) {
  if(type==="reply" && mode==="main" && m && state.prefs.inline_reply!==false) {
    const foot=document.querySelector('.reader[data-message-id="'+Number(m.id)+'"] .replyfoot');
    if(foot && foot.getClientRects().length){
      const field=foot.querySelector(".inline-editor");
      if(field)field.focus();else foot.querySelector("button.primary")?.click();
      return;
    }
  }
  await call("window", {
    mode: "compose",
    seed: {
      type,
      id: m?.id || 0,
      account: m?.account_id || state.account || 0,
    },
  });
}
async function markSelectionRead(ids=[...state.checked]) {
  if(!ids.length)return;
  Reader.cancelAutoRead();
  const listAtStart = $(".rows");
  const result=await call("markSelectionRead",{ids});
  if(mode==="main" && state.page==="mail"){
    if (listAtStart === $(".rows") && args().unread)
      for (const id of ids) state.checked.delete(id);
    await snap();folders();status();await loadList(false);
  }
  notify(result.count?I18n.counted(result.count,"{count} Mail als gelesen markiert.","{count} Mails als gelesen markiert."):tr("Alle ausgewählten Mails sind bereits gelesen."));
}
async function mailAction(op, value = null, ids = [...state.checked]) {
  if (!ids.length && state.selected) ids = [state.selected];
  if (!ids.length) return;
  if (op === "read") Reader.cancelAutoRead();
  const result=await call("action", { ids, op, value });
  if(result?.unopened) return notify(I18n.counted(result.unopened,"{count} ungeöffnete Mail bleibt ungelesen.","{count} ungeöffnete Mails bleiben ungelesen."));
  if (
    ["archive", "trash", "junk", "move", "purge", "inbox"].includes(op) &&
    ids.includes(state.selected)
  ) {
    state.selected = 0;
    state.checked.clear();
    if ($("#reader")) await Reader.show($("#reader"), 0);
  }
  notify(I18n.counted(ids.length,"{count} Nachricht bearbeitet.","{count} Nachrichten bearbeitet."));
}
async function similarSpam(anchors) {
  const panel=document.createElement("div"), info=document.createElement("p"),list=document.createElement("div"),nav=document.createElement("div");
  info.setAttribute("role","status");list.className="spam-match-list";nav.className="toolrow";panel.append(info,list,nav);
  let rows=[], page=0, finished=false, chosen=new Set(), seen=new Set();
  function paint() {
    if (!panel.isConnected) return;
    info.textContent=finished ? tr("{count} ähnliche Nachrichten gefunden",{count:I18n.number(rows.length)}) : tr("Lokal verfügbare Mails aller Postfächer werden verglichen …");
    list.replaceChildren();nav.replaceChildren();
    for(const row of rows.slice(page*40,(page+1)*40)) {
      const label=document.createElement("label"), mark=document.createElement("input"),caption=document.createElement("span"),description=document.createElement("small");
      mark.type="checkbox";if (!seen.has(row.id)){chosen.add(row.id);seen.add(row.id);}
      mark.checked=chosen.has(row.id);mark.onchange=()=>{if(mark.checked)chosen.add(row.id);else chosen.delete(row.id);syncButton();};
      caption.textContent=row.subject||tr("Ohne Betreff");
      description.textContent=[row.sender,row.mailbox||tr("Lokale Ordner")].filter(Boolean).join(" · ");
      caption.append(description);label.append(mark,caption);list.append(label);
    }
    if(page>0)nav.append(button(tr("Zurück"),"left",()=>{page--;paint();}));
    if(rows.length>(page+1)*40)nav.append(button(tr("Weiter"),"right",()=>{page++;paint();}));
    syncButton();
  }
  function syncButton() {const ok=$("#dialog .submit");ok.disabled=!chosen.size;ok.textContent=tr("Auswahl in Spam verschieben")+" ("+I18n.number(chosen.size)+")";}
  modal(tr("Ähnliche Nachrichten anzeigen"),panel,async()=>{
    const result=await call("applySimilarSpam",{ids:[...chosen],anchors});await spamResult(result,true);
  },tr("Auswahl in Spam verschieben"));
  paint();
  let after=0,until=null,lastPaint=0;
  try {
    while(panel.isConnected && !finished){
      const data=await call("similarSpam",{ids:anchors,after,until});
      if(!panel.isConnected)return;
      rows.push(...data.items);after=data.next;until=data.until;finished=data.done;
      if(finished || Date.now()-lastPaint>300){paint();lastPaint=Date.now();}
    }
  }catch(e){if(panel.isConnected)info.textContent=I18n.error(e.message);}
}
const restoringSpam = new Set();
async function spamAction(ids, spam) {
  if (!spam) {
    const pending = ids.filter(id => !restoringSpam.has(id));
    if (!pending.length) return;
    Reader.cancelAutoRead();
    clearTimeout(compactOpenTimer);
    for (const id of pending) restoringSpam.add(id);
    try {
      const result = await call("correctSpam", {ids:pending, destination:"inbox", selected_only:true});
      await spamResult(result, false);
    } finally {
      for (const id of pending) restoringSpam.delete(id);
    }
    return;
  }
  const plan=await call("spamPlan",{ids});
  const count=plan.anchors.length, extra=plan.ids.length-count;
  if (!count) return notify(tr("Diese Auswahl enthält keine verschiebbaren Nachrichten."));
  const addresses=[...new Set(plan.anchors.map(a=>a.address).filter(Boolean))];
  const panel=document.createElement("div");panel.className="spam-scope";
  const lead=document.createElement("p");lead.className="spam-sender";
  lead.textContent=addresses.length ? addresses.join(", ") : I18n.translate("Keine eindeutige Absenderadresse");
  panel.append(lead);
  function choice(value,label,checked) {
    const row=document.createElement("label"), input=document.createElement("input");
    input.type="radio";input.name="spam-scope";input.value=value;input.checked=checked;
    row.append(input,document.createTextNode(label));panel.append(row);return input;
  }
  choice("selected",count===1?I18n.translate("Nur diese Mail"):tr("Nur die {count} ausgewählten Mails",{count:I18n.number(count)}),true);
  const others=extra ? choice("senders",tr(addresses.length===1?"Alle {count} Mails dieses Absenders":"Alle {count} Mails dieser Absender",{count:I18n.number(plan.ids.length)}),false) : null;
  const detail=document.createElement("small");
  const found=extra ? I18n.counted(extra,"{count} weitere Mail gefunden.","{count} weitere Mails gefunden.") : tr("Keine weiteren passenden Mails gefunden.");
  detail.textContent=found+" "+tr("Durchsucht wurden die Posteingänge, Archive und eigenen Ordner aller Postfächer.");
  panel.append(detail);
  if(ids.length<=256)panel.append(button(tr("Ähnliche Nachrichten anzeigen"),"search",()=>similarSpam(ids)));
  const rule=document.createElement("input");rule.type="checkbox";
  if (addresses.length) {
    const label=document.createElement("label");label.className="spam-remember";
    label.append(rule,document.createTextNode(tr("Diese Absender für alle Postfächer sperren")));
    panel.append(label);
  }
  let applying=false;
  modal(I18n.translate("Als Spam markieren"),panel,async()=>{
    if (applying) return false;
    applying=true;
    try {
      const result=await call("applySpamPlan",{anchors:plan.anchors,ids:plan.ids,scope:others?.checked?"senders":"selected",remember:rule.checked});
      await spamResult(result,true);
    } finally {applying=false;}
  },I18n.translate("In Spam verschieben"));
  $("#dialog .cancel").textContent=I18n.translate("Abbrechen");
}
async function spamResult(result,spam) {
  for (const id of result.ids) state.checked.delete(id);
  if (mode === "main" && state.page === "mail") {
    await snap();await loadList(false);folders();Workflows.reconcileSelection();status();
  }
  if(mode==="main")Daily132.refresh(true);
  await Workflows.refreshReader();
  if (result.queued && !state.busy && !state.prefs.demo_mode && !(typeof MailFocus !== "undefined" && MailFocus.offline())) {
    job("syncMarked", {ids:result.ids}, I18n.translate("Spamordnerabgleich")).catch(e=>{
      if (e.message !== tr("Eine Hintergrundaufgabe läuft bereits.")) showError(e);
    });
  }
  if (!result.count) {
    notify(spam ? tr("Die Auswahl hat sich inzwischen geändert.") : tr("Die ausgewählten Mails liegen inzwischen außerhalb des Spamordners."));
    return;
  }
  if(result.restored132)return notify(tr("Spam-Entscheidung rückgängig gemacht."));
  if(result.source){
    SenderDirectory.receipt(tr("{address} ist für alle Postfächer zugelassen. Die Mail liegt im Posteingang.",{address:result.source}),result.source);
    return;
  }
  const message = spam ? I18n.counted(result.count,"{count} Mail in Spam verschoben.","{count} Mails in Spam verschoben.")
    : I18n.counted(result.count,"{count} Mail in den Posteingang verschoben.","{count} Mails in die jeweiligen Posteingänge verschoben.");
  notify(result.missing > 0 ? message+" "+tr("Die Auswahl hat sich inzwischen geändert.") : message);
}
async function alwaysAllowSpamSender(id) {
  const result=await call("allowSpamSender",{id});
  await spamResult(result,false);
}
async function showReadStatus(message) {
  Reader.cancelAutoRead();
  const status = await call("readStatus", {id: message.id});
  const origins = {
    imap: I18n.translate("Vom IMAP-Server übernommen"),
    import_unopened: I18n.translate("Als ungeöffnete Nachricht importiert"),
    sioni_restore: I18n.translate("Öffnungszeit aus dem Sioni-Postfachpaket übernommen"),
    imap_local: I18n.translate("Auf diesem Gerät als ungelesen empfangen"),
    imap_arrival: I18n.translate("Beim Eingang in Sioni als ungelesen gespeichert"),
    read_correction: I18n.translate("Frühere Markierung in Sioni auf ungelesen zurückgesetzt"),
    pop3: I18n.translate("Beim POP3-Abruf als ungelesen gespeichert"),
    import: I18n.translate("Aus den Lesedaten der Importdatei übernommen"),
    import_default: I18n.translate("Ohne Lesestatus importiert und als ungelesen gespeichert"),
    manual: I18n.translate("In Sioni manuell markiert"),
    selection: I18n.translate("In Sioni manuell markiert"),
    folder_action: I18n.translate("Über „Ordner als gelesen markieren“ geändert"),
    reader: I18n.translate("Im eigenen Nachrichtenfenster als gelesen markiert"),
    preview: I18n.translate("Im sichtbaren Lesebereich als gelesen markiert"),
    rule: I18n.translate("Durch eine Nachrichtenregel geändert"),
    quick_step: I18n.translate("Durch einen Schnellschritt geändert"),
    draft: I18n.translate("Beim Speichern des Entwurfs als gelesen abgelegt"),
    queued: I18n.translate("Im Postausgang als gelesen abgelegt"),
    sent: I18n.translate("Beim Versand als gelesen abgelegt"),
    local: I18n.translate("Beim lokalen Anlegen als ungelesen gespeichert"),
  };
  const panel = document.createElement("div");
  panel.className = "read-status-panel";
  const fields = document.createElement("dl");
  const add = (label, value) => {
    const term = document.createElement("dt"), detail = document.createElement("dd");
    term.textContent = label;
    detail.textContent = value;
    fields.append(term, detail);
  };
  add(I18n.translate("Betreff"), status.subject || I18n.translate("(Ohne Betreff)"));
  add(I18n.translate("Postfach"), status.mailbox || I18n.translate("Lokale Ordner"));
  add(I18n.translate("Ordner"), status.folder);
  add(I18n.translate("Lesestatus"), status.unread ? I18n.translate("Ungelesen") : I18n.translate("Gelesen"));
  if(status.opened_at) add(I18n.translate("In Sioni geöffnet"),new Date(status.opened_at*1000).toLocaleString(I18n.locale));
  add(I18n.translate("Herkunft"), origins[status.read_origin] || I18n.translate("Für diesen Lesestatus liegt keine Aufzeichnung vor."));
  if (status.read_origin_at) add(I18n.translate("In Sioni erfasst"), new Date(status.read_origin_at * 1000).toLocaleString(I18n.locale));
  panel.append(fields);
  if(status.filing_reason)panel.append(MailDocuments.filing(status.filing_reason));
  if (message.thread_count > 1) {
    const hint = document.createElement("p");
    hint.textContent = I18n.translate("Die Angaben gelten für die Nachricht mit diesem Betreff.");
    panel.append(hint);
  }
  modal(I18n.translate("Postfach und Lesestatus"), panel);
}
async function safeSourceMenu(id) {
  const permissions = () => Promise.all([call("safeSources",{id}), call("mailContentPolicy",{id})]);
  const [policy, content] = await permissions();
  if (!policy.address) return notify(tr("Keine eindeutige Absenderadresse"));
  const account = state.accounts.find(item => item.id === policy.owner);
  const box = document.createElement("div");
  box.className = "safe-source-menu";
  const explain = document.createElement("p");
  explain.textContent = tr("Bei sicheren Adressen und Domains überspringt Sioni den automatischen Vergleich von sichtbarer Webadresse und Linkziel. Das gilt für alte und neue Mails in diesem Postfach. Spam bleibt gesperrt.");
  box.append(explain);
  function grant(kind, label, icon, removing, save) {
    const action = button(label, removing ? "close" : icon, async () => {
      action.disabled = true;
      try {
        const saved = await save();
        formDone();
        const mailbox = saved.owner === -1 ? tr("Alle Postfächer") : saved.mailbox || tr("Lokale Ordner");
        const name = saved.kind === "domain" ? "@"+saved.source : saved.source;
        let message = tr(removing ? "{source} · Freigabe für {mailbox} entfernt." : "{source} · Freigabe für {mailbox} gespeichert.",{source:name,mailbox});
        if (removing) {
          // Re-read both lists. A different window may have changed another permission.
          const [current, images] = await permissions();
          const remaining = [];
          if (current.address_safe) remaining.push(tr("Sicherer Absender"));
          if (current.domain_safe) remaining.push(tr("Sichere Domain")+" @"+current.domain);
          if (current.always_allowed) remaining.push(tr("Immer zugelassener Absender"));
          if (images.image_sender_allowed) remaining.push(tr("Nur externe Bilder"));
          if (state.prefs.mail_image_mode === "always") remaining.push(tr("Automatisch bei allen Absendern"));
          if (remaining.length)
            message += " " + tr("Weitere Freigaben bleiben bestehen · {permissions}",{permissions:remaining.join(", ")});
        }
        SenderDirectory.receipt(message,removing ? null : saved.source);
        await Reader.refreshPolicy();
      } finally { action.disabled = false; }
    }, "menu-item" + (removing ? "" : " spam-restore"));
    action.dataset.trustKind = kind;
    box.append(action);
    return action;
  }
  for (const [kind, source, active] of [
    ["address", policy.address, policy.address_safe],
    ["domain", policy.domain, policy.domain_safe],
  ]) {
    if (!source) continue;
    let label;
    if (kind === "address")
      label = active ? tr("Freigabe für {address} entziehen",{address:source}) : tr("{address} als sicheren Absender hinzufügen",{address:source});
    else
      label = active ? tr("Domainfreigabe für @{domain} entziehen",{domain:source}) : tr("@{domain} als sichere Domain hinzufügen",{domain:source});
    const action = grant(kind, label, kind === "address" ? "shield" : "globe", active,
      () => call("setSafeSource",{id,kind,enabled:!active}));
    if (!active && (kind === "domain" ? policy.domain_blocked : policy.sender_rule === true || (policy.domain_blocked && !policy.always_allowed))) action.disabled = true;
  }
  if(policy.always_allowed || policy.sender_rule===true || policy.domain_blocked) {
    const info=document.createElement("p");
    info.textContent=policy.always_allowed ? tr("Diese Adresse ist für alle Postfächer ausdrücklich zugelassen.") :
      tr("Diese Sperre gilt für alle Postfächer. Entferne sie unter Gesperrt oder lasse die genaue Adresse im Spamordner zu.");
    box.append(info);
  }
  if (policy.always_allowed)
    grant("always", tr("Dauerhafte Freigabe für {address} in allen Postfächern aufheben",{address:policy.address}), "close", true,
      () => call("setSafeSource",{id,kind:"address",scope:"always",enabled:false}));
  if (content.image_sender_allowed)
    grant("images", tr("Bildfreigabe für {address} in allen Postfächern aufheben",{address:policy.address}), "close", true, async () => {
      // The image list uses the original sender, which can differ from the IDNA address.
      const email = state.list.find(m => m.id === id)?.sender || (await call("message",{id})).sender;
      await call("trust",{email,remove:true});
      return {owner:-1,kind:"address",source:email};
    });
  if (policy.sender_rule !== true || (policy.domain && !policy.domain_blocked)) {
    const heading = document.createElement("h3");
    heading.textContent = tr("Sperren");
    box.append(heading);
  }
  for(const [kind,source,blocked] of [["address",policy.address,policy.sender_rule===true],["domain",policy.domain,policy.domain_blocked]]){
    if(!source || blocked)continue;
    const name=kind==="domain"?"@"+source:source;
    const action=button(tr("{source} für alle Postfächer sperren",{source:name}),"spam",async()=>{
      action.disabled=true;
      try {
        await call("setSafeSource",{id,kind,scope:"blocked",enabled:true});
        formDone();SenderDirectory.receipt(tr("{source} ist für alle Postfächer gesperrt.",{source:name}),name,"blocked");
        await Reader.refreshPolicy();
      } finally {action.disabled=false;}
    },"menu-item spam-mark");
    box.append(action);
  }
  box.append(button(tr("Absender und Domains verwalten"),"contacts",() => SenderDirectory.open()));
  modal(tr("Sichere Absender · {mailbox}",{mailbox:account?.email || tr("Lokale Ordner")}),box);
}
function messageMenu(m, ids) {
  if (m.folder_kind === "outbox") return MailTools.outboxMenu(m);
  const panel = document.createElement("div");
  panel.className = "message-actions compact-actions actions25";
  const groups25=[];
  function addGroup(title,items){groups25.push(items)}
  addGroup(tr("Favoriten und Markierungen"), [
    [tr("Favorit und Farbe …"), "marker", () => MailFavorites.choose(ids), "favorite-action"],
    [tr("Nachverfolgung …"), "flag", () => Workflows.chooseFlag(ids)],
    [tr("Kategorien bearbeiten …"),"flag",()=>Mail14.categories(ids)],
    [tr("Kategorie …"), "flag", () => menu(tr("Kategorie"), ["", ...cats()].map(name => [
      name || tr("Kategorie entfernen"), "flag", () => mailAction("category", name, ids),
    ]))],
    [m.pinned ? tr("Anheften aufheben") : tr("Oben anheften"), "pin", () => mailAction("pin", !m.pinned, ids)],
  ]);


  const read = [];
  if(ids.length===2)read.push(["Zwei Mails vergleichen","mail",()=>Work19.reading([...ids])]);
  if (state.checked.size && ids.some(id => state.checked.has(id))) {
    read.push([tr("Auswahl als gelesen markieren"), "mail", () => markSelectionRead(ids)]);
  } else if (ids.length > 1 || m.opened_at) {
    read.push([tr("Als gelesen markieren"), "mail", () => mailAction("read", true, ids)]);
  }
  read.push(
    [tr("Als ungelesen markieren"), "mail", () => mailAction("read", false, ids)],
    [tr("Als E-Mail-Anhang weiterleiten"), "forward", () => MailDocuments.forwardMessages(ids)],
    [tr("In eigenem Fenster öffnen"), "external", () => openMessage(m)],
    [tr("Unterhaltung öffnen"), "conversation", () => MailTools.conversation(m.id)],
    ...(ids.length===1 && ["inbox","archive","custom","sent"].includes(m.folder_kind) ?
      [[tr("Diesen Antwortzweig ausblenden …"),"conversation",()=>Comfort18.branches(m)],[tr("Unterhaltung ignorieren …"), "conversation", () => InboxCleanup.mute(m)]] : []),
  );
  if (ids.length === 1) read.push([tr("Postfach und Lesestatus"), "info", () => showReadStatus(m)],

    ["Lokaler Titel …","edit",()=>Comfort28.title(m)],
    ["Hinweise für Unterhaltung …","bell",()=>Comfort28.alerts(m)],
    ["Textkopie ohne Anhänge speichern …","download",()=>call("studio16",{op:"export21",id:m.id,kind:"txt"})],
    ["In Nachrichtentab öffnen","mail",()=>Work19.reading([m.id])],
    ["Für später beiseitelegen","clock",()=>Work19.aside(m.id)],
    [tr("Private Notiz"),"notes",()=>ReaderTools.editNote(m)]);
  if (ids.length === 1 && m.folder_kind === "sent") {
    read.push([tr("Als neue Mail bearbeiten"), "edit", () => openComposer("editAsNew", m)]);
  }
  if (ids.length===1) read.push(...SentTools.actions(m));
  read.push(...MailNavigation.folderActions(m, ids));
  addGroup(tr("Öffnen und lesen"), read);

  const permanent = m.folder_kind === "trash";
  addGroup(tr("Ablage und Regeln"), [
    ...(ids.length===1 && m.folder_kind==="inbox" && typeof MailFocus!=="undefined" && MailFocus.active() ?
      [[tr("Posteingang zuordnen"),"mail",()=>MailFocus.classification(m)]] : []),
    ...(permanent ? [[tr("Wiederherstellen"), "undo", () => Deletion.restore(ids)]] : []),
    [tr("Verschieben …"), "folder", () => Forms.move(ids)],
    [tr("Regeln für diese Mail testen"),"rules",()=>Mail14.rules(m.id)],
    [tr("Unterhaltung aufklappen"),"conversation",()=>Mail14.expand(document.querySelector('.mailrow[data-mid="'+m.id+'"]'),m)],
    [tr("Unterhaltung bereinigen …"),"trash",()=>Mail14.review(m)],
    [tr("Schnellschritte …"), "quick", () => Workflows.quickMenu(ids)],
    [tr("Regel für diesen Absender …"), "rules", () => Forms.rule(null, m)],
    ...(ids.length===1 && ["inbox","archive","custom"].includes(m.folder_kind) ?
      [[tr("Posteingang aufräumen …"), "archive", () => InboxCleanup.options(m)]] : []),
    [permanent ? tr("Endgültig löschen") : tr("In den Papierkorb verschieben"), "trash", () => Deletion.selected(permanent, ids)],
  ]);

  const tasks = [[tr("Aufgabe aus E-Mail erstellen"), "tasks", () => Planning.fromMessage(m)]];
  if (ids.length === 1) tasks.unshift([tr("Termin aus E-Mail erstellen"), "calendar", () => StudioExtras.eventFromMail(m)]);
  if (["inbox", "archive", "custom"].includes(m.folder_kind)) {
    tasks.push([tr("Zurückstellen …"), "clock", () => MailTools.snooze(ids, m.wake)]);
  }
  if (m.folder_kind === "sent") tasks.push([tr("Auf Antwort warten …"), "bell", () => MailTools.watchReply(m)]);
  addGroup(tr("Aufgaben und Erinnerungen"), tasks);

  const security = [];
  if(ids.length===1)security.push([tr("Warum diese Farbe?"),"info",()=>Organize.explain(m)]);
  if(ids.length===1)Daily132.actions(m,security);
  if (ids.length === 1) security.push([tr("Mail prüfen"), "shield", () => ReaderTools.inspectMail(m.id)]);
  if (typeof DispatchRules!=="undefined" && ids.length===1 && !["sent","drafts","outbox"].includes(m.folder_kind))
    security.push([tr("Phishing melden"),"shield",()=>DispatchRules.report(m)]);
  security.push(...MailNavigation.domainActions(m, ids));
  if (m.sender) {
    security.push([tr("Absender als Kontakt speichern"), "contacts", () => Forms.item("contacts", 0, {
      name: m.sender_name || "", email: m.sender,
    })]);
    if (ids.length === 1) {
      security.push([tr("Sichere Absender und Domains …"), "shield", () => safeSourceMenu(m.id), "spam-restore"]);
      if (m.folder_kind === "junk") {
        security.push([tr("Absender immer zulassen"), "shield", () => alwaysAllowSpamSender(m.id), "spam-restore"]);
      }
    }
  }
  const junk = m.folder_kind === "junk";
  security.push([junk ? tr("Kein Spam") : tr("Als Spam markieren"), junk ? "check" : "spam",
    () => spamAction(ids, !junk), junk ? "spam-restore" : "spam-mark"]);
  if (m.folder_kind === "inbox" && ids.length <= 256) {
    security.push([tr("Als erwünscht lernen"), "check", async () => {
      await call("learnWanted", {ids});
      notify(tr("Als erwünscht gelernt. Die Auswahl bleibt im Posteingang."));
    }]);
  }
  if (ids.length <= 256) security.push([tr("Ähnliche Nachrichten anzeigen"), "search", () => similarSpam(ids)]);
  addGroup(tr("Absender und Schutz"), security);

  addGroup(tr("Details und Ausgabe"), [
    [tr("Anhänge der Auswahl speichern"), "download", () => AttachmentPreview.saveMessages(ids)],
    ...(ids.length>1?[["Bereinigte EML-Kopien …","download",()=>Comfort28.batch29(ids)]]:[]),
    ...(ids.length===1&&m.has_attachments?[["EML-Kopie ohne ausgewählte Anlagen …","download",()=>Comfort28.eml(m)]]:[]),
    ...(ids.length>1?[["PDF-Anlagen gesammelt drucken …","print",()=>MailTools.bundle26(ids[0],"pdf",ids)]]:[]),
    [tr("Original-Kopfzeilen anzeigen"), "file", () => MailTools.headers(m.id)],
    ...(ids.length===1?[[tr("Unterhaltung drucken …"),"print",()=>MailTools.bundle26(m.id,"thread")],
      ...(m.has_attachments?[[tr("Mit PDF-Anlagen drucken …"),"print",()=>MailTools.bundle26(m.id,"pdf")]]:[])]:[]),
    [tr("Druckansicht …"), "print", () => call("window", {mode: "print", seed: {id: m.id}})],
    [tr("Als PDF speichern …"), "download", () => call("window", {mode: "print", seed: {id: m.id, action: "pdf"}})],
    ...(ids.length === 1 ? [[tr("E-Mail als EML speichern …"), "download", () => MailDocuments.saveOriginal(m)]] : []),
    [tr("Auswahl exportieren …"), "download", () => Forms.exportMail(ids)],
  ]);

  const names=["Lesen & öffnen","Markieren","Ablage & Regeln","Unterhaltung","Zeit & Aufgaben","Absender & Kontakt","Schutz & Spam","Speichern & Drucken"];
  const defaults=["Verschieben …","Kategorie …","Zurückstellen …","Anhänge der Auswahl speichern"];
  const choices=[...defaults,"Oben anheften","Favorit und Farbe …","Als ungelesen markieren","Nachverfolgung …","Schnellschritte …","Auswahl exportieren …","Als E-Mail-Anhang weiterleiten","Kategorien bearbeiten …","In eigenem Fenster öffnen","Unterhaltung öffnen","Druckansicht …","Als PDF speichern …","Private Notiz","Termin aus E-Mail erstellen","Aufgabe aus E-Mail erstellen"];
  const key="quick25:"+state.root;
  const byName=(item,labels)=>labels.some(t=>item[0]===tr(t)||item[0]===t);
  const groups=names.map(()=>[]);
  const single=["Auf Antwort warten …","In eigenem Fenster öffnen","Unterhaltung öffnen","Regeln für diese Mail testen","Unterhaltung aufklappen","Unterhaltung bereinigen …","Regel für diesen Absender …","Aufgabe aus E-Mail erstellen","Absender als Kontakt speichern","Original-Kopfzeilen anzeigen","Druckansicht …","Als PDF speichern …","Weitere Mails dieser Domain","Teams-Chat mit Absender"];
  for(const [index,entries] of groups25.entries())for(const item of entries){
    if(ids.length>1&&byName(item,single))continue;
    let group=[1,0,2,4,6,7][index];
    if(item[1]==="conversation"||byName(item,["Unterhaltung bereinigen …"]))group=3;
    if(byName(item,["Private Notiz","Für später beiseitelegen"]))group=4;
    if(byName(item,["Absender als Kontakt speichern","Weitere Mails dieser Domain","Ähnliche Nachrichten anzeigen","Teams-Chat mit Absender"])||item[0].includes("Teams-Chat"))group=5;
    if(byName(item,["Dauerhaft offline speichern","Textkopie ohne Anhänge speichern …"])||index===4&&item[1]==="download")group=7;
    if(byName(item,["Original-Kopfzeilen anzeigen"]))group=6;
    groups[group].push(item);
  }
  const visible=groups.flat();
  const node=(tag,cls="")=>{const x=document.createElement(tag);x.className=cls;return x};
  const tools=node("div","toolrow"),find=node("input"),fast=node("div","quick25"),split=node("div","split25"),left=node("div","topics25"),right=node("div","choices25"),heading=node("h3"),rows=node("div");
  let current=2,pins=defaults;
  try{const a=JSON.parse(localStorage.getItem(key));if(Array.isArray(a)&&a.length===4&&a.every(x=>choices.includes(x)))pins=a}catch{}
  const label=t=>t==="Kategorie …"?"Kategorie zuweisen …":t==="Kategorien bearbeiten …"?"Kategorien verwalten …":t==="Anhänge der Auswahl speichern"?"Anhänge speichern":t;
  function make(item,quick=false){
    const value=[...item];
    if(quick||item[1]==="flag")value[0]=label(item[0]);
    if(ids.length>1&&byName(item,["Verschieben …"]))value[0]=ids.length+" Mails verschieben …";
    if(ids.length>1&&byName(item,["Anhänge der Auswahl speichern"]))value[0]="Anhänge der Auswahl speichern";
    if(item[1]==="trash" && byName(item,["In den Papierkorb verschieben","Endgültig löschen"])){
      value[2]=()=>confirmBox(value[0],ids.length+" Nachricht(en) · "+value[0]+"?",item[2],tr("Bestätigen"))
    }
    const b=menuItem(value);
    if(item[3]==="favorite-action")MailFavorites.tint(b,ids.length===1&&m.starred?m.favorite_color:null);
    return b
  }
  function drawFast(){
    fast.replaceChildren();
    for(const t of pins){
      const item=visible.find(v=>byName(v,[t]));
      if(item)fast.append(make(item,true));
      else {const b=button(label(tr(t)),"",()=>{});b.disabled=true;b.title="Für diese Auswahl nicht verfügbar";fast.append(b)}
    }
  }
  function configure(){
    const body=node("div","s16"),inputs=pins.map((t,i)=>{
      const l=node("label","field"),select=node("select");l.textContent="Platz "+(i+1);
      for(const name of choices)select.add(new Option(label(tr(name)),name));select.value=t;l.append(select);body.append(l);return select
    });
    body.append(button("Standard wiederherstellen","undo",()=>inputs.forEach((v,i)=>v.value=defaults[i])));
    modal("Schnellaktionen anpassen",body,()=>{const a=inputs.map(c=>c.value);if(new Set(a).size!==4)throw Error("Jede Aktion nur einmal auswählen.");localStorage.setItem(key,JSON.stringify(a));messageMenu(m,ids)})
  }
  find.type="search";find.placeholder="Aktion suchen …";find.ariaLabel="Aktion suchen";tools.append(find,button("Anpassen …","settings",configure));
  function draw(){
    const q=find.value.toLocaleLowerCase().trim();
    const matches=q?visible.filter(i=>{let text=i[0];if(byName(i,["Original-Kopfzeilen anzeigen"]))text+=" Quelle Header";if(byName(i,["Druckansicht …"]))text+=" Drucken";if(byName(i,["In den Papierkorb verschieben"]))text+=" Löschen";if(byName(i,["Anhänge der Auswahl speichern"]))text+=" Anlagen Dateien";return q.split(/ +/).every(t=>text.toLocaleLowerCase().includes(t))}):groups[current];
    heading.textContent=q?matches.length+" Treffer in allen Themen":names[current];
    Array.from(left.children).forEach((b,i)=>b.setAttribute("aria-pressed",String(!q&&i===current)));
    rows.replaceChildren(...matches.map(i=>make(i)));right.scrollTop=0;
    if(!matches.length)rows.textContent="Keine passende Aktion."
  }
  for(const [i,name] of names.entries()){
    const b=button(name,"",()=>{current=i;find.value="";draw()});b.disabled=!groups[i].length;
    const count=node("small");count.textContent=groups[i].length;b.append(count);left.append(b)
  }
  find.oninput=draw;
  panel.onkeydown=e=>{
    if(e.key==="Escape"&&find.value){e.preventDefault();e.stopPropagation();find.value="";draw();find.focus()}
    if(["ArrowDown","ArrowUp"].includes(e.key)&&!left.contains(e.target)){
      const a=[...rows.querySelectorAll("button")],i=a.indexOf(e.target);e.preventDefault();a[i<0?0:(i+(e.key==="ArrowDown"?1:-1)+a.length)%a.length]?.focus()
    }
    if(e.target===find&&e.key==="Enter"){e.preventDefault();rows.querySelector("button")?.focus()}
  };
  right.append(heading,rows);split.append(left,right);panel.append(tools,fast,split);drawFast();draw();
  modal(tr("Nachrichtenaktionen")+" · "+ids.length+" ausgewählt",panel);find.focus();

}
document.addEventListener("keydown", e => {
  if (e.defaultPrevented || MailComfort.shortcut(e) || ReaderTools.shortcut(e) || mode !== "main" || AppLock.locked || $("#dialog").open || e.isComposing) return;
  if (!e.ctrlKey || e.altKey || e.shiftKey || e.key.toLowerCase() !== "f") return;
  e.preventDefault();
  if (state.page === "contacts") ContactBook.focusSearch();
  else (state.page === "help" ? $("#help-query") : $("#search"))?.focus();
});
document.addEventListener(
  "keydown",
  wrap(async (e) => {
    if (AppLock.locked || $("#dialog").open) return;
    if (e.key === "F1" && mode === "main") { e.preventDefault(); await help(); return; }
    if (e.key === "Escape" && state.page === "mail") {
      if ($(".workspace")?.dataset.layer) return closeMailLayer();
      if (singleMailPane.matches && $(".mail-grid.narrow-reader")) return mailListBack();
    }
    if (e.ctrlKey && e.key.toLowerCase() === "n" && mode === "main") {
      e.preventDefault();
      await openComposer("new");
    }
    if (
      mode === "main" &&
      e.target.closest(".mailrow") &&
      state.selected &&
      e.ctrlKey &&
      e.key.toLowerCase() === "r"
    ) {
      e.preventDefault();
      await openComposer(
        e.shiftKey ? "replyAll" : "reply",
        state.list.find((m) => m.id === state.selected),
      );
    }
    if (
      e.ctrlKey &&
      e.key.toLowerCase() === "p" &&
      (mode === "reader" ||
        (mode === "main" && state.page === "mail" && state.selected))
    ) {
      e.preventDefault();
      await call("window", { mode: "print", seed: { id: mode==="reader" ? seed.id : state.selected, action:"print" } });
    }
    if (mode === "main" && e.target.closest(".messages")) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        await Deletion.all();
      } else if (e.key === "Delete") {
        e.preventDefault();
        await Deletion.selected(state.kind === "trash");
      } else if (e.key === "Escape" && Deletion.active) {
        Deletion.setMode(false);
      }
    }
    if (e.ctrlKey && e.key.toLowerCase() === "s" && mode === "compose") {
      e.preventDefault();
      await Forms.saveDraft(true);
    }
  }),
);
async function boot() {
  if (mode==="import-progress") {ImportProgress.mount();return;}
  if (mode==="reminders") {await Reminders.mountPopup();return;}
  await snap();
  if (mode !== "compose") Workflows.watchDate();
  if (mode === "main") {
    shell();
    const restored = state.prefs.restore_notice;
    state.diagnostic28=await Comfort28.api("diag");
    const requestedPage = state.diagnostic28?"mail":DesktopOptions.restore();
    await navigate(restored ? "mail" : requestedPage);
    if (restored) {
      state.info = tr("Sicherung eingespielt") + " · " + I18n.counted(restored.messages, "{count} Nachricht", "{count} Nachrichten");
      status();
      notify(state.info);
      await call("restoreNoticeSeen");
    }
    if(state.diagnostic28){
      state.info="Diagnosestart · offline · automatischer Abruf, Versand und Updates pausiert";status();notify(state.info);return;
    }
    if (typeof Profiles !== "undefined" && !restored) Profiles.onLaunch();
    CalendarShare.start();
    Reminders.start();
    MailGuard.start();
    BackupSchedule.start();
    setTimeout(()=>AppUpdates.startup(),1500);
    if(state.recoveryWarning201)setTimeout(()=>{if(!AppLock.locked&&state.recoveryWarning201)notify("Wiederherstellungsschlüssel fehlt. Unter Daten → Datenschutz einrichten.")},3200);
    lastSync = 0;
    setTimeout(autoSync, 2500);
    setInterval(autoSync, 15000);
    setTimeout(()=>Studio16.resumeArchive().catch(console.warn),12000);
    setInterval(Studio16.tick,3600000);
  } else if (mode === "reader") {
    state.selected = Number(seed.id);
    const a = document.createElement("main");
    a.className = "reader standalone-reader";
    $("#app").replaceChildren(a);
    await Reader.show(a, state.selected, {mark:true});
    const m = await call("message", { id: state.selected });
    await call("title", {
      title: (m.subject || "Nachricht") + " · Sioni Mail Studio",
    });
  } else if (mode === "print") {
    if(seed.calendar) await CalendarOutput.preview(seed.calendar);
    else await MailTools.printView(seed.id);
  }
  else await Forms.compose();
}
if(typeof MailFocus!=="undefined") MailFocus.start();
AppLock.start(boot).catch((e) => {
  $("#app").replaceChildren(emptyState("info", e.message));
});
