"use strict";
const PopSwitch = (() => {
  function element(tag, className, text) {
    const item = document.createElement(tag);
    if (className) item.className = className;
    if (text !== undefined) item.textContent = text;
    return item;
  }
  function field(parent, title, control) {
    const label = element("label", "field", title);
    control.setAttribute("aria-label", title);
    label.append(control);
    parent.append(label);
    return control;
  }
  async function open(account) {
    const converting = account.protocol === "imap";
    const panel = element("div", "import-routing");
    const title = converting ? I18n.translate("Auf POP3 umstellen") : I18n.translate("POP3-Zugang bearbeiten");
    const intro = element("div", "import-identity");
    intro.append(element("strong", "", account.email));
    if (converting) intro.append(element("small", "", I18n.translate("IMAP → POP3 · Dasselbe Postfach auf diesem Gerät")));
    panel.append(intro);
    const inventory = element("p", "dialog-detail");
    if (converting) {
      inventory.textContent = I18n.translate("Lokalen Bestand lesen …");
      panel.append(inventory);
    }
    const host = field(panel, I18n.translate("POP3-Server"), element("input"));
    host.required = true;
    host.value = converting && /^imap\d*\./i.test(account.imap_host) ? "" : account.imap_host;
    host.placeholder = I18n.translate("Server deines Anbieters");
    const row = element("div", "fields2");
    panel.append(row);
    const port = field(row, I18n.translate("POP3-Port"), element("input"));
    port.type = "number"; port.min = "1"; port.max = "65535"; port.required = true;
    port.value = converting ? "995" : account.imap_port;
    const security = field(row, I18n.translate("Verschlüsselung"), element("select"));
    security.add(new Option("SSL/TLS", "ssl"));
    security.add(new Option("STARTTLS", "starttls"));
    security.value = converting ? "ssl" : account.imap_security;
    security.onchange = () => { if (["995", "110"].includes(port.value)) port.value = security.value === "ssl" ? "995" : "110"; };
    const user = field(panel, I18n.translate("POP3-Benutzername"), element("input"));
    user.required = true; user.value = account.pop_username || account.username || account.email;
    const password = field(panel, I18n.translate("POP3-Passwort oder App-Passwort"), element("input"));
    password.type = "password"; password.autocomplete = "new-password";
    const hint = element("small", "dialog-detail"); panel.append(hint);
    function passwordHint() {
      const reusable = (!converting || account.auth_type !== "oauth2") && host.value.trim().toLowerCase() === account.imap_host.toLowerCase() && user.value.trim() === (account.pop_username || account.username);
      password.required = !reusable;
      hint.textContent = reusable ? I18n.translate("Leer lassen, um das gespeicherte Passwort zu verwenden.") : I18n.translate("Gib den Zugang für diesen POP3-Server ein. Der Versand verwendet weiterhin seine bisherige Anmeldung.");
    }
    host.addEventListener("input", passwordHint); user.addEventListener("input", passwordHint); passwordHint();
    const pending = element("p", "dialog-detail");
    if (converting) {
      panel.append(element("p", "dialog-detail", I18n.translate("Sioni liest die IMAP-Ordner und lädt fehlende Inhalte mit Anhängen. Sobald alles erreichbar ist und lokal vorliegt, übernimmt POP3 den Abruf. Bereits gesicherte Inhalte stehen auch nach einem Abbruch zur Verfügung.")), pending);
    }
    const submitText = converting ? I18n.translate("Prüfen und umstellen") : I18n.translate("Prüfen und speichern");
    let ready = !converting;
    modal(title, panel, async () => {
      if (!ready) return false;
      const args = {account: account.id, email: account.email, from: account.protocol, host: host.value.trim(), port: Number(port.value), security: security.value, username: user.value.trim(), password: password.value};
      // Closing the form exposes the normal progress bar and its cancel button.
      formDone();
      let result;
      try { result = await ProtocolWizard.runSwitch("popSwitch", args, converting ? I18n.translate("Postfach auf POP3 umstellen") : I18n.translate("POP3-Zugang prüfen"), account); }
      catch (error) {
        const message = element("div", "import-routing");
        message.append(element("strong", "", account.email), element("p", "dialog-detail", error.message || String(error)));
        message.append(button(I18n.translate("Zugang prüfen"), "edit", () => open(account)));
        modal(converting ? I18n.translate("Postfach bleibt bei IMAP") : I18n.translate("POP3-Zugang prüfen"), message);
        return false;
      } finally { password.value = ""; args.password = ""; }
      await snap();
      if (state.page === "mail") { folders(); await loadList(false); }
      else if (state.page === "settings") await Forms.section("settings");
      if (result.cancelled) { notify(converting ? I18n.translate("Umstellung abgebrochen. Das Postfach verwendet weiter IMAP.") : I18n.translate("Änderung abgebrochen.")); return; }
      const info = element("div", "import-routing"); info.append(element("strong", "", account.email));
      info.append(element("p", "dialog-detail", converting ? `${result.folders.toLocaleString(I18n.locale)} Ordner und ${result.messages.toLocaleString(I18n.locale)} Nachrichten liegen im selben Postfach. Neue Mails werden über POP3 abgerufen.` : I18n.translate("Der POP3-Zugang wurde geprüft und gespeichert.")));
      if (result.blocked) info.append(element("p", "dialog-detail", `${result.blocked} vom Dateischutz gesperrte Nachrichten sind als solche gekennzeichnet.`));
      info.append(button(I18n.translate("Postfach öffnen"), "inbox", async () => { formDone(); await navigate("mail"); await FolderNav.openOwner(account.id); }));
      modal(converting ? I18n.translate("Postfach auf POP3 umgestellt") : I18n.translate("POP3-Zugang gespeichert"), info);
    }, submitText);
    if (!converting) return;
    const submit = $("#dialog .submit"); submit.disabled = true;
    let edited = false;
    [host, port, security].forEach(control => control.addEventListener("input", () => { edited = true; }));
    call("discover", {email: account.email, provider: ""}).then(hint => {
      if (panel.isConnected && !edited && hint.pop3_host) {
        host.value = hint.pop3_host; port.value = hint.pop3_port; security.value = hint.pop3_security; passwordHint();
      }
    }).catch(() => {});
    try {
      const stats = await call("popSwitchPreview", {account: account.id});
      if (!panel.isConnected) return;
      inventory.textContent = `${stats.folders.toLocaleString(I18n.locale)} Ordner · ${stats.messages.toLocaleString(I18n.locale)} Nachrichten · ${stats.headers.toLocaleString(I18n.locale)} bisher nur als Kopfzeile`;
      if (stats.blocked) inventory.textContent += ` · ${stats.blocked} vom Dateischutz gesperrt`;
      pending.textContent = (stats.uploads || stats.pending ? `${stats.uploads} Importübertragungen und ${stats.pending} weitere Serveraufträge sind vorgemerkt. ` : "") + I18n.translate("Mit dem Wechsel enden ausstehende IMAP-Aufträge für diese Adresse. Die lokale Ordnerstruktur und die Mails auf dem Server bleiben erhalten.");
      ready = true; submit.disabled = false;
    } catch (error) { if (panel.isConnected) inventory.textContent = error.message; }
  }
  return {open};
})();
