"use strict";
const MailGuard = (() => {
  function text(tag, value, cls = "") {
    const node = document.createElement(tag);
    node.className = cls; node.textContent = value; return node;
  }
  function heading(tag,label,glyph) {
    const node = document.createElement(tag);
    const inner = document.createElement("span");
    inner.className = "settings-subheading";
    inner.innerHTML = icon(glyph);
    inner.append(text("span",label));
    node.append(inner);
    return node;
  }
  function notice(result, autoImages = false) {
    const box = document.createElement("details");
    box.className = "guard-notice";
    const title = document.createElement("summary");
    const source = {
      pop3: "Die POP3-Mail trägt die Spammarkierung [spam] im Betreff.",
      windows: "Die Windows-Inhaltsprüfung hat diese Nachricht gesperrt.",
      server: "Der Mailserver hat diese Nachricht als Spam markiert.",
      local: "Mehrere Merkmale deuten auf Phishing hin.",
      engine: "Der lokale Zusatzfilter hat diese Nachricht als Spam eingestuft.",
      campaign: "Diese Mail entspricht einem bestätigten Spam-Muster.",
      learned: "Der lokale Wortfilter hat diese Mail als Spam eingestuft.",
    };
    title.innerHTML = icon("shield");
    title.append(text("span",tr(source[result.filed] || result.primary || "Diese Nachricht enthält auffällige Merkmale.")));
    box.append(title);
    const list = document.createElement("ul");
    for (const reason of result.reasons || []) if (source[result.filed] || reason !== result.primary) list.append(text("li",tr(reason)));
    if (list.childElementCount) box.append(list);
    box.append(text("p",tr(autoImages ? "Bilder sind freigegeben. Prüfe den Absender und das tatsächliche Ziel eines Links." : "Externe Bilder bleiben zunächst gesperrt. Prüfe den Absender und das tatsächliche Ziel eines Links.")));
    return box;
  }
  async function openLink(id, url, label, privateWarning, current, account) {
    const request = {id, url, label, private_warning: privateWarning};
    async function activate(once) {
      if (!current()) return;
      const reply = await call("guardLink", {...request, once});
      if (!current()) return;
      if (reply?.compose) await call("window", {mode:"compose", seed:{...reply.compose, account}});
      return reply;
    }
    const reply = await activate(false);
    if (!reply?.ask) return;
    const body = document.createElement("div");
    body.className = "guard-link";
    body.append(text("p",tr("Dieser Link hat ein auffälliges Merkmal oder stammt aus einer verdächtigen Nachricht. Er führt zu")),text("strong",reply.host,"real-host"));
    const target = text("code",reply.target,"actual-target");
    target.dir = "ltr"; body.append(target);
    for (const address of reply.destinations || []) {
      const decoded = text("code",address,"actual-target");
      decoded.dir = "ltr";
      body.append(text("p",tr("Weiterleitung")),decoded);
    }
    if (label) body.append(text("p",tr("Text in der Mail: {label}", {label:label.slice(0,250)})));
    for (const reason of reply.reasons || []) body.append(text("p",tr(reason)));
    modal(tr("Linkziel prüfen"),body,() => activate(true),tr("Trotzdem öffnen"));
    $("#dialog .cancel").textContent = I18n.translate("Abbrechen");
    $("#dialog .cancel").focus();
  }
  function choice(parent, label, key, setPref) {
    const field = document.createElement("label");
    field.className = "check";
    const input = document.createElement("input"); input.type = "checkbox"; input.checked = state.prefs[key] !== false;
    input.onchange = wrap(async () => {
      const next = input.checked; input.disabled = true;
      try {await setPref(key,next); input.dispatchEvent(new Event("pref-saved"));} catch(e) {input.checked = !next; throw e;} finally {input.disabled=false;}
    });
    field.append(input,document.createTextNode(label)); parent.append(field);
    return input;
  }
  function bitdefenderPanel(parent, windows, setPref) {
    const panel = document.createElement("section");
    panel.className = "bitdefender-panel";
    panel.append(heading("h4",tr("Bitdefender-Spamschutz"),"shield"));
    const field = text("label",tr("POP3-Mails mit [spam] im Betreff einsortieren"),"field");
    const select = document.createElement("select");
    for (const [key,label] of [["auto",tr("Automatisch bei aktivem Bitdefender")],["on",tr("Spammarkierung immer auswerten")],["off",I18n.translate("Aus")]]) {
      select.add(new Option(label,key));
    }
    select.value = state.prefs.bd_pop3_mode || "auto";
    field.append(select); panel.append(field);
    const boxes = document.createElement("details"); boxes.className = "provider-detail";
    boxes.append(heading("summary",tr("Schutz für meine Postfächer"),"mail"));
    const active = (windows.products || []).some(p=>/bitdefender/i.test(p.name) && p.state === "Aktiv");
    function renderAccounts() {
      for (const old of boxes.querySelectorAll(".provider-line, p")) old.remove();
      for (const a of state.accounts || []) {
        const pop = a.protocol === "pop3", compatible = pop && Number(a.imap_port) === 995 && a.imap_security === "ssl";
        let status = pop ? tr("POP3 · Für die Bitdefender-Markierung ist TLS auf Port 995 vorgesehen.") : tr("IMAP · Der Bitdefender-POP3-Filter greift hier nicht.");
        if (compatible) {
          const enabled = select.value === "on" || (select.value === "auto" && active);
          let tagStatus;
          if (!a.enabled) tagStatus = "Postfach deaktiviert";
          else if (state.prefs.guard_sort === false) tagStatus = "Automatische Spamablage aus";
          else if (enabled) tagStatus = "Vorhandene [spam]-Markierung wird ausgewertet";
          else if (select.value === "off") tagStatus = "Auswertung ausgeschaltet";
          else tagStatus = "Windows meldet keinen aktiven Bitdefender-Geräteschutz";
          status = tr("POP3 mit TLS · {status}", {status:tr(tagStatus)});
        }
        const row = text("div","","provider-line");
        row.append(text("strong",a.email),text("span",status)); boxes.append(row);
      }
      if (!(state.accounts || []).length) boxes.append(text("p",tr("Nach der Kontoeinrichtung erscheinen hier deine Postfächer.")));
    }
    renderAccounts();
    select.onchange = wrap(async () => {
      const old = state.prefs.bd_pop3_mode || "auto";
      select.disabled = true;
      try { await setPref("bd_pop3_mode",select.value); } catch(e) { select.value = old; throw e; }
      finally {select.disabled=false; renderAccounts();}
    });
    panel.append(boxes,text("p",tr("Beim Abruf verschiebt Sioni passend markierte Mails in den Spamordner des Postfachs. Eine Betreffmarkierung allein belegt keinen Scan. Sionis Absender- und Phishingregeln arbeiten auch bei IMAP.")));
    parent.append(panel);
    return renderAccounts;
  }
  function authPanel(parent,services) {
    if(!state.accounts?.length)return;
    const box=document.createElement("details");box.className="provider-detail";
    box.append(heading("summary",tr("Absenderprüfung des Postfachanbieters"),"shield"));
    box.append(text("p",tr("Trage hier nur den vom Postfachanbieter bestätigten Prüfserver ein. Fehlt ein verlässliches Ergebnis, bleibt die Herkunft offen.")));
    const account=document.createElement("select"),host=document.createElement("input");
    for(const a of state.accounts)account.add(new Option(a.email,a.id));
    const saved=new Map((services||[]).map(v=>[String(v.owner),v.host]));
    const fields=[[tr("Postfach"),account],[tr("Prüfserver des Anbieters"),host]];
    for(const [label,input] of fields){const field=text("label",label,"field");field.append(input);box.append(field);}
    function select(){
      const a=state.accounts.find(a=>String(a.id)===account.value);
      host.value=saved.get(account.value)||"";
      host.placeholder=/^(imap|pop)\.(gmail|googlemail)\.com$/i.test(a?.imap_host||"")?"mx.google.com":"";
    }
    select();account.onchange=select;
    box.append(button(tr("Speichern"),"check",async()=>{
      const owner=account.value,value=host.value.trim();await call("configureAuthService",{account:Number(owner),host:value});saved.set(owner,value);notify(tr("Gespeichert."));
    }));
    parent.append(box);
  }
  function settings(view,group,setPref) {
    const core = group(view,tr("Schutz beim Lesen und Empfangen"),tr("Sioni prüft Absender, Linkziele und Dateinamen auf diesem Gerät. Die Prüfung beginnt beim Abruf der Kopfzeilen und ergänzt sich, sobald der Inhalt vorliegt."));
    core.classList.add("protection-core");
    choice(core,tr("Auffällige Linkziele vor dem Öffnen anzeigen"),"guard_links",setPref);
    let updateAccounts = () => {};
    const sorting = choice(core,tr("Eindeutige Treffer in den Spamordner des Postfachs verschieben"),"guard_sort",setPref);
    sorting.addEventListener("pref-saved",()=>updateAccounts());
    const providers = group(view,tr("Virenschutz und Zusatzfilter"));
    const detail = document.createElement("div"); const toolbar = document.createElement("div"); toolbar.className="toolrow";
    const refresh = button(tr("Erneut erkennen"),"refresh",load);
    toolbar.append(refresh); providers.append(detail,toolbar);
    function line(parent,name,status) {
      const row = document.createElement("div"); row.className = "provider-line";
      row.append(text("strong",name),text("span",status)); parent.append(row);
    }
    async function load() {
      refresh.disabled = true;
      detail.replaceChildren(text("p",tr("Schutzanbieter werden ermittelt …")));
      try {
        const {windows,scanner,amsi,authServices} = await call("securityProviders");
        if (!providers.isConnected) return;
        detail.replaceChildren();
        const products = windows.products || [], addons = windows.addons || [];
        updateAccounts = bitdefenderPanel(detail, windows, setPref);
        detail.append(heading("h4",tr("Windows-Sicherheitscenter"),"shield"));
        if (!products.length) detail.append(text("p",windows.reported ? tr("Windows meldet kein registriertes Virenschutzprodukt.") : tr("Windows stellt den Anbieterstatus hier nicht bereit.")));
        for (const p of products) line(detail,p.name,tr(p.state));
        if (amsi?.supported) {
          detail.append(heading("h4",tr("Windows-Inhaltsprüfung (AMSI)"),"filter"));
          choice(detail,tr("Neu geladene Mailtexte bis 512 KiB durch Windows prüfen"),"guard_windows",setPref);
          choice(detail,tr("Dateiinhalte beim Empfang, Import, in der Vorschau und vor Regelweiterleitungen prüfen"),"guard_attachments",setPref);
          const verdict={checked:I18n.translate("Prüfung beantwortet"),blocked:I18n.translate("Inhalt gesperrt"),unavailable:I18n.translate("Keine auswertbare Antwort")};
          const lastCheck=amsi.last ? tr(verdict[amsi.last.result] || "Status unbekannt")+" · "+dateTime(new Date(amsi.last.at*1000))
            : tr("In dieser Sitzung liegt noch kein Prüfergebnis vor.");
          detail.append(text("p",lastCheck));
        }
        authPanel(detail,authServices);
        const extension = document.createElement("details"); extension.className = "provider-detail";
        extension.append(heading("summary",tr("Mail-Erweiterungen von Herstellern") + (addons.length ? " (" + I18n.number(addons.length) + ")" : ""),"link"));
        extension.append(text("p",tr("Bitdefender stellt seine Antispam-Leiste für klassisches Outlook und Thunderbird bereit. Der Produktstatus oben zeigt den Geräteschutz. Die folgenden Einträge gehören zum jeweils genannten Mailprogramm.")));
        if (!addons.length) extension.append(text("p",tr("Für Outlook und Thunderbird wurde keine bekannte Sicherheitserweiterung gefunden.")));
        for (const a of addons) line(extension,a.name,a.host + " · " + tr(a.state));
        detail.append(extension);
        const local = document.createElement("details"); local.className="provider-detail";
        const status = scanner.enabled ? (scanner.available ? tr("Verbunden") : tr("Dienst nicht erreichbar")) : (scanner.available ? tr("Dienst verfügbar · Freigabe aus") : I18n.translate("Aus"));
        local.append(heading("summary",tr("Lokaler Zusatzfilter · {status}",{status}),"filter"),text("p",tr("Optional für einen bereits eingerichteten SpamAssassin-kompatiblen Dienst. Nach deiner Freigabe sendet Sioni neu geladene Eingangsmails bis 512 KiB an diesen Rechner. Der Dienst kann eigene Cloudfunktionen verwenden.")));
        const field=text("label",tr("Port auf diesem Gerät"),"field");
        const number=document.createElement("input"); number.type="number"; number.min=1; number.max=65535; number.value=scanner.port;
        field.append(number);local.append(field);
        const actions=document.createElement("div"); actions.className="toolrow"; const msg=text("p","","inline-feedback"); msg.setAttribute("role","status");
        async function configure(enabled) {
          const port = enabled ? Number(number.value) : scanner.port;
          if (!Number.isInteger(port)||port<1||port>65535){ msg.textContent=tr("Wähle einen Port zwischen 1 und 65535."); return; }
          const buttons = [...actions.querySelectorAll("button")]; buttons.forEach(b=>b.disabled=true);
          msg.textContent = enabled ? tr("Verbindung wird geprüft …") : "";
          try { await call("configureLocalScanner",{port,enabled}); state.prefs.local_scanner_enabled = enabled; await load(); }
          catch(e) {msg.textContent=e.message;} finally {buttons.forEach(b=>b.disabled=false);}
        }
        actions.append(button(scanner.enabled ? tr("Port übernehmen") : tr("Verbindung prüfen und freigeben"),"shield",()=>configure(true)));
        if (scanner.enabled) actions.append(button(tr("Freigabe aufheben"),"close",()=>configure(false)));
        if (scanner.enabled && scanner.last?.at) {
          const results={ham:I18n.translate("erwünscht"),spam:I18n.translate("Spam"),error:I18n.translate("Dienst antwortete nicht")};
          local.append(text("small",tr("Letzter Versuch: {time} · {result}", {
            time:dateTime(new Date(scanner.last.at*1000)),
            result:tr(results[scanner.last.result] || "Status unbekannt"),
          })));
        }
        local.append(actions,msg); detail.append(local);
      } catch(e) { detail.replaceChildren(text("p",tr("Anbieter konnten nicht ermittelt werden. {error}",{error:e.message}))); }
      finally {refresh.disabled=false;}
    }
    load();
  }
  function start() {
    let running = false;
    const tick = async () => {
      if (AppLock.locked) return;
      if (running || !state.prefs?.local_scanner_enabled) return;
      running=true;
      try {await call("securityTick");} catch(e) {console.debug(I18n.translate("Zusatzfilter"),e.message);} finally {running=false;}
    };
    setTimeout(tick,7000); setInterval(tick,45000);
  }
  return {openLink,settings,notice,start};
})();
