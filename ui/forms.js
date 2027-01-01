"use strict";
const Forms = (() => {
  let currentDraft = 0,
    composeForm = {},
    fileList = [],
    editRevision = 0,
    savedRevision = -1,
    pendingDraft = null,
    sending = false;
  const fld = (label, id, value = "", type = "text", extra = "") =>
    '<label class="field">' +
    esc(label) +
    '<input id="' +
    id +
    '" type="' +
    type +
    '" value="' +
    esc(value ?? "") +
    '" ' +
    extra +
    "></label>";
  const area = (label, id, value = "", rows = 4) =>
    '<label class="field">' +
    esc(label) +
    '<textarea id="' +
    id +
    '" rows="' +
    rows +
    '">' +
    esc(value || "") +
    "</textarea></label>";
  const select = (label, id, entries, value) =>
    '<label class="field">' +
    esc(label) +
    '<select id="' +
    id +
    '" aria-label="' +
    esc(label) +
    '">' +
    entries
      .map(
        ([k, name]) =>
          '<option value="' +
          esc(k) +
          '"' +
          (String(k) === String(value) ? " selected" : "") +
          ">" +
          esc(name) +
          "</option>",
      )
      .join("") +
    "</select></label>";
  const check = (label, id, val) =>
    '<label class="check"><input id="' +
    id +
    '" type="checkbox" ' +
    (val ? "checked" : "") +
    ">" +
    esc(label) +
    "</label>";
  const val = (id) => $("#" + id)?.value ?? "";
  const checked = (id) => !!$("#" + id)?.checked;
  const localDate = (d) =>
    [
      d.getFullYear(),
      String(d.getMonth() + 1).padStart(2, "0"),
      String(d.getDate()).padStart(2, "0"),
    ].join("-");
  const defaultCats = ["Geschäftlich", "Familie", "Rechnungen", "Projekte"];
  async function setPref(key, value) {
    await call("setting", { key, value });
    state.prefs[key] = value;
  }
  function group(parent, title, desc = "", glyph = "") {
    const g = document.createElement("section");
    g.className = "settingsrow";
    if (parent.closest(".settings-pane")) {
      const names = [["Sprache","globe"],["Erscheinungsbild","layout"],["Synchronisierung","refresh"],
        ["Lesestatus","mail"],["Versand","send"],["Erinnerungen und Teilnahmeantworten","bell"],
        ["Kategorien","folder"],["Favoriten in der Nachrichtenliste","marker"],["Lokaler Spamfilter","filter"],
        ["Für Bilder freigegebene Absender","user"],["Empfängerzertifikate","contacts"]];
      glyph ||= names.find(([name]) => title === name || title === tr(name))?.[1] || parent.dataset.icon;
    }
    g.innerHTML = "<h3>" + (glyph ? icon(glyph) : "") + "<span>"+esc(title)+"</span></h3>" +
      (desc ? "<p>"+esc(desc)+"</p>" : "");
    parent.append(g);
    return g;
  }
  function entry(parent, title, sub, actions = []) {
    const el = document.createElement("div");
    el.className = "entry";
    el.innerHTML =
      "<div><strong>" +
      esc(title) +
      "</strong><small>" +
      esc(sub) +
      '</small></div><span class="spacer"></span>';
    for (const a of actions) el.append(ib(...a));
    parent.append(el);
    return el;
  }
  async function account(a = null) {
    const x = a || {
      imap_port: 993,
      smtp_port: 587,
      imap_security: "ssl",
      smtp_security: "starttls",
      enabled: 1,
    };
    let initialChoice, unsupportedAddress = "", requestNumber = 0, pendingDiscovery, lookupEmail = "";
    const microsoftNotice = "Diese Version unterstützt keine Microsoft-Postfächer (Live, Hotmail, Outlook.com und Microsoft 365).";
    function microsoftUnavailable() {
      return !a && unsupportedAddress !== "" && unsupportedAddress === val("acc-email").trim()
        && !(val("acc-auth") === "oauth2" && val("provider") === "Microsoft" && val("clientid").trim());
    }
    const oauth = (s) => (s === "oauth2" ? "oauth2" : "password");
    let body = modal(
      a ? I18n.translate("Konto bearbeiten") : I18n.translate("Konto hinzufügen"),
      (a ? "" : I18n.html('<p id="account-signin-intro">Gib die E-Mail-Adresse deines bestehenden Postfachs ein. Melde dich mit dem Passwort dieses Postfachs oder auf der Anmeldeseite deines Mailanbieters an. Nach erfolgreicher Anmeldung richtet Sioni dein Konto ein.</p>')) +
      fld(
        I18n.translate("E-Mail-Adresse"),
        "acc-email",
        x.email,
        "email",
        a ? 'required autocomplete="off"' : 'required autocomplete="username" aria-describedby="account-signin-intro account-microsoft-note"',
      ) +
        (a ? "" : '<p class="sub" id="account-microsoft-note">' + esc(tr(microsoftNotice)) + '</p>') +
        check(I18n.translate("Konto beim Abruf berücksichtigen"), "acc-enabled", x.enabled || x.restore_pending) +
        select(
          I18n.translate("Anmeldung"),
          "acc-auth",
          [
            ["password", I18n.translate("Passwort oder App-Passwort")],
            ["oauth2", I18n.translate("Im Browser anmelden")],
          ],
          oauth(x.auth_type),
        ) +
        '<div id="pwrow">' +
        fld(
          a
            ? I18n.translate("Neues Passwort (bei unverändertem Zugang leer lassen)")
            : I18n.translate("Passwort deines E-Mail-Postfachs"),
          "acc-password",
          "",
          "password",
          'autocomplete="current-password"',
        ) +
        '</div><div id="oauthrow" hidden>' +
        select(
          I18n.translate("Anbieter"),
          "provider",
          [
            ["Microsoft", "Microsoft"],
            ["Google", "Google"],
          ],
          (x.imap_host || "").includes("gmail") ? "Google" : "Microsoft",
        ) +
        '<p id="oauth-hint" class="sub" role="status"></p>' +
        I18n.html('<details id="oauth-registration"><summary>Eigene App-Registrierung</summary>') +
        fld(
          I18n.translate("Desktop-App-Client-ID (bei vorhandener Registrierung optional)"),
          "clientid",
        ) +
        fld(I18n.translate("Mandant (Microsoft)"), "tenant", "common") +
        fld(
          I18n.translate("Clientschlüssel (Google-Desktop-App)"),
          "clientsecret",
          "",
          "password",
        ) +
        I18n.html('<div id="google-json"></div></details>') +
        (a ? check(I18n.translate("Erneut im Browser anmelden"), "oauth-renew", false) : "") +
        '</div><p id="account-connection-note" role="status" hidden></p>' +
        (a ? "" : '<div id="initial-import-slot"></div>') +
        '<div id="discovery"></div>' +
        select(
          I18n.translate("Abrufverfahren"),
          "acc-protocol",
          [
            ["imap", I18n.translate("IMAP · Serverordner")],
            ["pop3", I18n.translate("POP3 · lokale Ordner")],
          ],
          x.protocol || "imap",
        ) +
        fld(I18n.translate("Anzeigename"), "acc-name", x.name) +
        fld(I18n.translate("Benutzername"), "acc-user", x.username) +
        I18n.html('<details id="server"><summary>Posteingangs- und Postausgangsserver</summary>') +
        fld(I18n.translate("IMAP-Server"), "imap-host", x.imap_host) +
        '<div class="fields2">' +
        fld(I18n.translate("IMAP-Port"), "imap-port", x.imap_port, "number") +
        select(
          I18n.translate("Verschlüsselung"),
          "imap-sec",
          [
            ["ssl", "SSL/TLS"],
            ["starttls", "STARTTLS"],
          ],
          x.imap_security,
        ) +
        "</div>" +
        fld(I18n.translate("SMTP-Server"), "smtp-host", x.smtp_host) +
        '<div class="fields2">' +
        fld(I18n.translate("SMTP-Port"), "smtp-port", x.smtp_port, "number") +
        select(
          I18n.translate("Verschlüsselung"),
          "smtp-sec",
          [
            ["ssl", "SSL/TLS"],
            ["starttls", "STARTTLS"],
          ],
          x.smtp_security,
        ) +
        "</div></details>",
      async () => {
        const address = emailField.value.trim();
        if (!a && lookupEmail !== address) await discovery();
        else if (pendingDiscovery) await pendingDiscovery;
        if (!emailField.isConnected || !$("#dialog").open || emailField.value.trim() !== address) return false;
        if (microsoftUnavailable()) throw Error(tr(microsoftNotice));
        if (!a && val("acc-auth") === "password" && !val("acc-password")) {
          $("#acc-password").focus();
          throw Error(tr("Gib das Passwort deines E-Mail-Postfachs ein."));
        }
        const data = {
          id: x.id || 0,
          email: val("acc-email").trim(),
          name: val("acc-name").trim() || val("acc-email").trim(),
          username: val("acc-user").trim() || val("acc-email").trim(),
          auth_type: val("acc-auth"),
          protocol: val("acc-protocol"),
          imap_host: val("imap-host").trim(),
          smtp_host: val("smtp-host").trim(),
          imap_port: +val("imap-port"),
          smtp_port: +val("smtp-port"),
          imap_security: val("imap-sec"),
          smtp_security: val("smtp-sec"),
          enabled: checked("acc-enabled"),
        };
        if (!data.imap_host || !data.smtp_host) {
          $("#server").open = true;
          throw Error(
            I18n.translate("Bitte beide Mailserver eintragen oder die Serverdaten ermitteln."),
          );
        }
        const args = {
          data,
          password: data.auth_type === "oauth2" ? "" : val("acc-password"),
          imapPassword: $("#acc-imap-pass")?.value || "",
          receivePassword: $("#acc-receive-pass")?.value || $("#acc-imap-pass")?.value || "",
          authorize: data.auth_type === "oauth2" && (!a || !!val("clientid") || (a && checked("oauth-renew"))),
          registration: {
            provider: val("provider"),
            tenant: val("tenant") || "common",
            client_id: val("clientid").trim(),
            client_secret: val("provider") === "Google" ? val("clientsecret") : "",
          },
        };
        const initial = initialChoice?.read();
        if (initial) {
          const dialog=closingDialog;
          const detached=await initialChoice.beforeImport();
          if(!detached && (closingDialog!==dialog || !$("#dialog").open))return false;
          args.initialImport = initial;
          if(detached){
            while(state.busy)await new Promise(r=>window.addEventListener("sioni-job-idle",r,{once:true}));
            const acct=await job("account",args,tr("Kontoverbindung"));return afterAccountImport(acct,args);
          }
          return connectWithImport(body, args);
        }
        const owner = closingDialog;
        const note = body.querySelector("#account-connection-note");
        note.textContent = tr(args.authorize ? "Schließe die Anmeldung im Browser ab. Danach prüft Sioni die Verbindung zu deinem Postfach." : "Anmeldung beim Mailanbieter wird geprüft …");
        note.hidden = false;
        let acct;
        try {
          acct = await job("account", args, I18n.translate("Kontoverbindung"));
        } finally {
          note.hidden = true;
        }
        if (closingDialog === owner) formDone();
        await snap();
        notify(I18n.translate("Konto eingerichtet für ") + acct.email);
        if (state.page === "settings") await section("settings");
        if (acct.enabled) await syncMail(false, acct.id);
      },
      I18n.translate(a ? "Verbinden und speichern" : "Anmelden und Konto einrichten"),
    );
    let importing = false;
    function submitLabel() {
      let label = a ? "Verbinden und speichern" : "Anmelden und Konto einrichten";
      if (!a && val("acc-auth") === "oauth2") {
        label = val("provider") === "Microsoft" ? "Mit Microsoft anmelden" : "Mit Google anmelden";
      }
      const submit = $("#dialog .submit");
      submit.hidden = microsoftUnavailable();
      submit.textContent = tr(importing ? "Anmelden und importieren" : label);
    }
    if (!a) {
      const slot = body.querySelector("#initial-import-slot");
      initialChoice=AccountImport.chooser(slot,()=>val("acc-email"),()=>val("acc-protocol"),(valid,selected)=>{
        const submit=$("#dialog .submit");
        submit.disabled=!valid;
        importing = selected;
        submitLabel();
      },true);
      $("#acc-email").addEventListener("input", () => {
        initialChoice.identityChanged();
        $("#dialog-error").textContent = "";
        submitLabel();
      });
    }
    const emailField = $("#acc-email");
    let suggestedUser = "", suggestedServers;
    const discovery = (preferred = "") => {
      const seq = ++requestNumber;
      lookupEmail = emailField.value.trim();
      pendingDiscovery = discover(preferred, seq);
      return pendingDiscovery;
    };
    async function discover(preferred, seq) {
      const email = emailField.value.trim();
      if (!email.includes("@")) return;
      const v = await call("discover", { email, provider: preferred });
      if (seq !== requestNumber || !emailField.isConnected || emailField.value.trim() !== email) return;
      unsupportedAddress = v.provider === "Microsoft" && v.oauthConfigured === false ? email : "";
      submitLabel();
      if (!val("acc-user") || val("acc-user") === suggestedUser) {
        suggestedUser = v.username || email;
        $("#acc-user").value = suggestedUser;
      }
      if (val("acc-protocol") === "pop3") {
        if (v.smtp_host) {
          $("#smtp-host").value = v.smtp_host;
          $("#smtp-port").value = v.smtp_port;
          $("#smtp-sec").value = v.smtp_security;
        }
        if (v.pop3_host) {
          $("#imap-host").value = v.pop3_host;
          $("#imap-port").value = v.pop3_port;
          $("#imap-sec").value = v.pop3_security;
        }
        if (!val("acc-user")) $("#acc-user").value = email;
        $("#server").open = true;
        return;
      }
      if (!v.imap_host) {
        if (suggestedServers && suggestedServers.email !== email) {
          if (val("imap-host") === suggestedServers.imap_host) $("#imap-host").value = "";
          if (val("smtp-host") === suggestedServers.smtp_host) $("#smtp-host").value = "";
          $("#acc-auth").value = "password";
          update();
        }
        $("#server").open = true;
        notify(I18n.translate("Bitte die IMAP- und SMTP-Daten deines Anbieters eintragen."));
        return;
      }
      suggestedServers = { email, imap_host: v.imap_host, smtp_host: v.smtp_host };
      for (const [id, k] of [
        ["imap-host", "imap_host"],
        ["smtp-host", "smtp_host"],
        ["imap-port", "imap_port"],
        ["smtp-port", "smtp_port"],
        ["imap-sec", "imap_security"],
        ["smtp-sec", "smtp_security"],
        ["acc-auth", "auth_type"],
      ])
        $("#" + id).value = k === "auth_type" ? oauth(v[k]) : v[k];
      if (v.provider) $("#provider").value = v.provider;
      if (!val("acc-user")) $("#acc-user").value = email;
      update();
    }
    function update() {
      const enabled = val("acc-auth") === "oauth2";
      const microsoft = val("provider") === "Microsoft";
      $("#oauthrow").hidden = !enabled;
      $("#pwrow").hidden = enabled;
      $("#acc-password").disabled = enabled;
      $("#acc-password").setAttribute("aria-required", String(!a && !enabled));
      $("#tenant").parentElement.hidden = !microsoft;
      $("#clientsecret").parentElement.hidden = microsoft;
      $("#google-json").hidden = microsoft;
      $("#oauth-hint").textContent = microsoft && !microsoftUnavailable()
        ? tr("Beim Verbinden öffnet sich die Microsoft-Anmeldung im Browser.")
        : "";
      submitLabel();
    }
    $("#clientid").addEventListener("input", update);
    const separatePop=x.protocol==="pop3" && !!x.pop_secret_key;
    const separateImap=x.protocol==="imap" && !!x.imap_secret_key;
    const protocol = $("#acc-protocol");
    protocol.disabled = !!x.id;
    function protocolLabels() {
      const pop = protocol.value === "pop3",
        kind = pop ? "POP3" : "IMAP";
      for (const [field, text] of [
        ["imap-host", I18n.translate("{protocol}-Server", {protocol:kind})],
        ["imap-port", I18n.translate("{protocol}-Port", {protocol:kind})],
        ["imap-sec", I18n.translate("{protocol}-Verschlüsselung", {protocol:kind})],
      ]) {
        const input = $("#" + field);
        if (input?.parentElement.firstChild?.nodeType === Node.TEXT_NODE)
          input.parentElement.firstChild.textContent = text;
      }
      if (pop && !separatePop) $("#acc-auth").value = "password";
      $("#acc-auth").disabled = pop && !separatePop;
      update();
    }
    protocol.onchange = () => {
      initialChoice?.protocolChanged();
      protocolLabels();
      $("#server").open = true;
      $("#imap-host").value = "";
      $("#imap-port").value = protocol.value === "pop3" ? "995" : "993";
      $("#imap-sec").value = "ssl";
      discovery().catch(showError);
    };
    protocolLabels();
    if(a && ["imap","pop3"].includes(a.protocol)){
      protocol.parentElement.after(button(I18n.translate(a.protocol==="imap"?"Auf POP3 umstellen":"Auf IMAP umstellen"),"refresh",()=>ProtocolWizard.open(a)));
      if(separatePop)protocol.parentElement.after(button(I18n.translate("POP3-Zugang bearbeiten"),"edit",()=>PopSwitch.open(a)));
    }
    if(separateImap || separatePop){
      $("#imap-sec").parentElement.after(document.createRange().createContextualFragment(fld(I18n.translate("Abweichendes Passwort für den Empfang (optional)"),"acc-receive-pass","","password",'autocomplete="new-password"')));
    }
    if(separatePop || separateImap) {
      for(const id of ["imap-host","imap-port","imap-sec"])$("#"+id).disabled=true;
      $("#acc-user").parentElement.firstChild.textContent=I18n.translate("Benutzername für den Versand");
      $("#acc-auth").parentElement.firstChild.textContent=I18n.translate("Anmeldung für den Versand");
      $("#acc-password").parentElement.firstChild.textContent=I18n.translate("Postfachpasswort (bei einer Änderung eingeben)");
    }
    if(!separatePop && !separateImap) $("#discovery").append(
      button(I18n.translate("Serverdaten ermitteln"), "search", () => discovery()),
    );
    if (!a) $("#server summary").after(button(tr("Microsoft als Mailanbieter verwenden"), "mail", () => {
      if (!emailField.validity.valid || !emailField.value.trim()) { emailField.reportValidity(); return; }
      if (protocol.value !== "imap") {
        protocol.value = "imap";
        initialChoice?.protocolChanged();
        protocolLabels();
      }
      return discovery("Microsoft");
    }));
    $("#acc-auth").onchange = () => {
      update();
      if (val("acc-auth") === "oauth2" && !val("imap-host"))
        discovery(val("provider")).catch(showError);
    };
    $("#provider").onchange = wrap(() => {
      $("#clientid").value = "";
      $("#clientsecret").value = "";
      $("#oauth-registration").open = val("provider") === "Google";
      update();
      return discovery(val("provider"));
    });
    if (!a) $("#acc-email").onchange = wrap(() => discovery());
    $("#server").open = !!a;
    const importer = document.createElement("input");
    importer.type = "file";
    importer.accept = ".json";
    importer.hidden = true;
    importer.onchange = wrap(async () => {
      const cfg = JSON.parse(await importer.files[0].text()).installed;
      if (!cfg?.client_id)
        throw Error(I18n.translate("Google-Desktop-Client fehlt in der JSON-Datei."));
      $("#provider").value = "Google";
      $("#clientid").value = cfg.client_id;
      $("#clientsecret").value = cfg.client_secret || "";
      await discovery("Google");
    });
    $("#google-json").append(
      importer,
      button(I18n.translate("Google-Client aus JSON übernehmen"), "folder", () =>
        importer.click(),
      ),
    );
    update();
  }
  async function folderRefresh(owner) {
    await snap();
    if (state.page === "mail") {
      const current = state.folders.find((f) => f.id === state.folder);
      if (
        state.folder &&
        (!current || (current.trash_root && state.kind !== "trash"))
      ) {
        await openFolder("trash", I18n.translate("Papierkorb"));
      } else {
        if (current) {
          state.title = current.name;
          const heading = $(".listhead h2");
          if (heading) {
            heading.textContent = current.name;
            heading.title = current.name;
          }
        }
        folders();
        await loadList(false);
      }
    }
    if (
      owner &&
      !state.accounts.some((a) => a.id === owner && a.protocol === "pop3") &&
      !state.busy &&
      !state.prefs.demo_mode &&
      state.accounts.some((a) => a.id === owner && a.enabled)
    ) {
      job("syncFolders", { id: owner }, I18n.translate("Ordnerabgleich")).catch(showError);
    }
  }
  function folder(owner = state.account || null, parent = null) {
    const options = [
      [0, I18n.translate("Lokale Ordner")],
      ...state.accounts.map((a) => [a.id, a.email]),
    ];
    const fixed = owner !== null || parent !== null;
    const accountLabel = (options.find(([k]) => k === (owner || 0)) ||
      options[0])[1];
    modal(
      parent ? I18n.translate("Unterordner erstellen") : I18n.translate("Ordner erstellen"),
      (fixed
        ? '<p class="dialog-detail">' +
          esc(accountLabel + (parent ? " / " + parent.name : "")) +
          "</p>"
        : select(I18n.translate("Postfach"), "folder-account", options, state.account || 0)) +
        fld(
          I18n.translate("Ordnername"),
          "folder-name",
          "",
          "text",
          'required maxlength="180"',
        ),
      async () => {
        const account = fixed ? owner || 0 : +val("folder-account");
        await call("folder", {
          account_id: account,
          name: val("folder-name"),
          parent_id: parent?.id || 0,
        });
        await folderRefresh(account);
        notify(
          account ? I18n.translate("Ordner zum Abgleich vorgemerkt.") : I18n.translate("Ordner erstellt."),
        );
      },
      I18n.translate("Erstellen"),
    );
    $("#folder-name").focus();
  }
  function moveFolder(f) {
    const owner=f.account_id||0, path=f.path||f.name, sep=f.delimiter??"/";
    const options=[[0,I18n.translate("Oberste Ebene des Postfachs")], ...state.folders
      .filter(x => (x.account_id||0)===owner && x.id!==f.id && !x.trash_root && !x.pending_op && !["trash","junk"].includes(x.kind) && sep && !(x.path||x.name).startsWith(path+sep))
      .map(x => [x.id,x.path||x.name])];
    modal(I18n.translate("Ordner verschieben"), '<p class="dialog-detail">'+esc(folderLabel(f))+I18n.html('</p><p>Der Ordner wird zusammen mit seinen Nachrichten und Unterordnern verschoben.</p>')+select(I18n.translate("Zielordner"),"folder-parent",options,0),async()=>{
      await call("changeFolder",{id:f.id,account_id:owner,op:"move",parent_id:+val("folder-parent")});
      await folderRefresh(owner);
      notify(owner && f.remote_name ? I18n.translate("Ordner zum Verschieben vorgemerkt.") : I18n.translate("Ordner verschoben."));
    },I18n.translate("Verschieben"));
  }
  function markFolderRead(f) {
    const description = '<p>'+esc(folderLabel(f))+'</p>'+check(tr("Unterordner einschließen"),"read-children",true)+
      '<p>'+esc(tr("Alle ungelesenen Mails im gewählten Ordner werden als gelesen markiert, auch bisher ungeöffnete."))+'</p>';
    modal(tr("Ordner als gelesen markieren"),description,async () => {
      const result = await call("markFolderRead",{id:f.id,account_id:f.account_id||0,subfolders:checked("read-children"),include_unopened:true});
      await snap();folders();status();await loadList(false);
      notify(result.count ? I18n.counted(result.count,"{count} Nachricht als gelesen markiert.","{count} Nachrichten als gelesen markiert.") : tr("Keine ungelesenen Nachrichten."));
      if (result.ids.length && !state.busy && !state.prefs.demo_mode && state.accounts.some(a=>a.id===f.account_id && a.enabled))
        job("syncMarked",{ids:result.ids},tr("Lesestatus abgleichen")).catch(showError);
    },tr("Als gelesen markieren"));
  }
  async function mailboxStats(owner=state.account||0) {
    const data=await call("mailboxStorage");
    const options=[[-1,I18n.translate("Alle Postfächer")],[0,I18n.translate("Lokale Ordner")],...data.accounts.map(a=>[a.id,a.email])];
    const body=modal(I18n.translate("Speicherübersicht"),select(I18n.translate("Postfach"),"storage-account",options,owner)+I18n.html('<div id="storage-content"></div><p class="dialog-detail">Volumen der in Sioni erfassten Nachrichten einschließlich Anhänge. „Lokal geladen“ zählt vollständige Nachrichten. Datenbankgröße, gemeinsam gespeicherte Dateien und die Speichergrenze beim Anbieter können davon abweichen.</p>'));
    const volume=value=>{const units=["B","KiB","MiB","GiB"];let u=0;while(value>=1024&&u<3){value/=1024;u++;}return value.toLocaleString(I18n.locale,{maximumFractionDigits:u?1:0})+" "+units[u];};
    const render=()=>{
      const selected=+val("storage-account"),holder=$("#storage-content",body);holder.replaceChildren();
      for(const account of [...data.accounts,{id:0,email:I18n.translate("Lokale Ordner")}].filter(a=>selected<0||a.id===selected)){
        const list=data.folders.filter(f=>(f.account_id||0)===account.id);
        const total=list.reduce((n,f)=>n+f.total,0),bytes=list.reduce((n,f)=>n+f.bytes,0),loaded=list.reduce((n,f)=>n+f.loaded,0);
        const box=group(holder,account.email,I18n.counted(total,"{count} Nachricht","{count} Nachrichten")+" · "+volume(bytes)+" · "+tr("{count} lokal geladen",{count:I18n.number(loaded)}));
        const table=document.createElement("table");table.className="storage-table";
        table.innerHTML=I18n.html('<thead><tr><th>Ordner</th><th>Mails</th><th>Volumen</th><th>Lokal geladen</th></tr></thead>');
        const rows=document.createElement("tbody");table.append(rows);box.append(table);
        const refs=new Map();
        const headers=[...table.querySelectorAll("th")];
        const sort=(idx,desc)=>{
          for(const h of headers)h.removeAttribute("aria-sort");
          headers[idx].setAttribute("aria-sort",desc?"descending":"ascending");
          const key=["path","total","bytes","loaded_bytes"][idx];
          list.sort((a,b)=>(desc?-1:1)*(idx?Number(a[key])-Number(b[key]):(a.path||a.name).localeCompare(b.path||b.name)));
          for(const f of list)rows.append(refs.get(f.id));
        };
        headers.forEach((h,i)=>h.replaceChildren(button(h.textContent,"",()=>sort(i,h.getAttribute("aria-sort")!=="descending"))));
        for(const f of list){const tr=document.createElement("tr"),name=document.createElement("td");refs.set(f.id,tr);
          const title=f.kind!=="custom" && f.path && f.name!==f.path ? f.name+" · "+f.path : f.path||f.name;
          name.append(button(title,"folder",async()=>{formDone();await navigate("mail");const folder=state.folders.find(x=>x.id===f.id);if(folder)await FolderNav.open(folder);},"storage-folder"));
          name.append(ib("Größte Mails hier","search",()=>{
            const order=headers.findIndex(h=>h.hasAttribute("aria-sort")),desc=headers[order]?.getAttribute("aria-sort")==="descending";
            const scroller=body.parentElement,top=scroller.scrollTop,pos=body.scrollTop,index=Array.from(holder.querySelectorAll("table")).indexOf(table);
            Studio16.top({...f,account_id:account.id},async()=>{
              await mailboxStats(selected);
              const restored=document.querySelector("#storage-content")?.querySelectorAll("table")[index];
              if(restored&&order>=0){
                const h=restored.querySelectorAll("th")[order];h.querySelector("button").click();if(!desc)h.querySelector("button").click();
              }
              const page=document.querySelector("#dialog-body");if(page){page.scrollTop=pos;page.parentElement.scrollTop=top}
            })
          }));
          tr.append(name);
          for(const value of [f.total.toLocaleString(I18n.locale),volume(f.bytes),volume(f.loaded_bytes)]){const td=document.createElement("td");td.textContent=value;tr.append(td);}
          rows.append(tr);
        }
      }
    };
    $("#storage-account").onchange=render;render();
  }
  const offlineFolder=f=>!f.pending_op&&!f.trash_root&&!["trash","junk"].includes(f.kind);
  async function offlinePicker(panel,offlineAccounts,selected,fixed=null){
    panel.insertAdjacentHTML("beforeend", select(tr("Postfach"), "g-off-account",
      offlineAccounts.map(a=>[a.id,a.email]), selected.id)+select(tr("Ordner"),"g-off-folder",[],0));
    const folder=panel.querySelector("#g-off-folder");
    const params=()=>({id:Number(owner.value),folder:Number(folder.value)});
    folder.disabled=true;
    const owner = panel.querySelector("#g-off-account"), info = document.createElement("small");
    info.setAttribute("role","status");
    const stop = button(tr("Abbrechen"),"close",async()=>{
      stop.disabled=true;
      try { await call("cancel"); } catch (e) { stop.disabled=false; throw e; }
    });
    stop.hidden = true;
    const fetch = button(tr("Fehlende Inhalte herunterladen"),"download",()=>download(params()));
    async function download(request){
      if(fixed && (request.id!==fixed.account_id || request.folder!==fixed.id))return;
      owner.disabled = folder.disabled = fetch.disabled = true;
      policy.busy(true);
      stop.disabled = stop.hidden = false;
      info.textContent = tr("Offlineabruf");
      const update = setInterval(()=>{
        const progress = state.progress;
        if (progress?.total) info.textContent = tr("Offlineabruf")+" · "+
          I18n.number(progress.current || 0)+" / "+I18n.number(progress.total);
      },500);
      try {
        const result=await job("offlineFetch",request,tr("Offlineabruf"));
        if (result?.issues?.length) notify(result.issues[0]);
      } finally {
        clearInterval(update);
        stop.hidden = true;
        owner.disabled = !!fixed;
        await snap();
        if(panel.isConnected)await refreshOffline(request.folder);
      }
    }
    let generation=0;
    async function refreshOffline(id=0){
      policy.busy(true);
      const ticket=++generation,account=Number(owner.value);
      folder.disabled=fetch.disabled=true;
      delete fetch.dataset.waiting;
      info.textContent="…";
      const stats=await call("offlineStatus",{id:account,folder:id});
      if (ticket!==generation) return;
      const counts=new Map(stats.folders.map(r=>[r.folder,r.incomplete]));
      const options=state.folders.filter(f=>f.account_id===account && offlineFolder(f))
        .sort((a,b)=>(a.path||a.name).localeCompare(b.path||b.name,I18n.locale));
      const label=(title,count)=>title+" · "+tr("{count} unvollständig",{count:I18n.number(count)});
      folder.replaceChildren(new Option(tr("Alle Ordner"),0),...options.map(f=>
        new Option(label(f.path||f.name,counts.get(f.id)||0),f.id)));
      folder.value=String(id);
      if(!folder.value){info.textContent=tr("Dieser Ordner ist nicht mehr verfügbar.");return;}
      folder.disabled=!!fixed;
      policy.render(stats.policy);
      info.textContent=tr("{loaded} lokal verfügbar · {pending} ausstehend",{
        loaded:I18n.number(stats.loaded),pending:I18n.number(stats.pending)});
      if (stats.bytes>0) info.textContent+=" · "+I18n.number(Math.ceil(stats.bytes/1048576))+" MiB";
      if(stats.incomplete>stats.pending)info.textContent+=" · "+tr("{count} ohne Abrufkennung",{count:I18n.number(stats.incomplete-stats.pending)});
      fetch.dataset.waiting=String(stats.pending);
      fetch.disabled=!stats.pending || (typeof MailFocus!=="undefined" && MailFocus.offline());
    }
    fetch.id="offline-download";
    panel.append(info,fetch,stop);
    const policy=OfflinePolicy.controls(panel,select,check,params,download,refreshOffline);
    owner.disabled=!!fixed;
    owner.onchange=wrap(()=>refreshOffline(0));
    folder.onchange=wrap(()=>refreshOffline(Number(folder.value)));
    await refreshOffline(fixed?.id||0);
  }
  function folderMenu(f) {
    const owner = f.account_id || 0,
      prefix =
        (state.accounts.find((a) => a.id === owner)?.email || I18n.translate("Lokal")) +
        " / " +
        f.name;
    const apply = async (op, name = "") => {
      await call("changeFolder", { id: f.id, account_id: owner, op, name });
      await folderRefresh(owner);
      notify(
        owner && f.remote_name && op !== "cancel"
          ? I18n.translate("Ordneränderung zum Abgleich vorgemerkt.")
          : I18n.translate("Ordnerliste aktualisiert."),
      );
    };
    const choices = [[tr("Ordner als gelesen markieren"), "check", () => markFolderRead(f)], [I18n.translate("Speicherübersicht"), "data", () => mailboxStats(owner)]];
    choices.unshift(...Deletion.folderChoice(f));
    if (!f.trash_root) choices.push(FolderNav.favoriteChoice(f),Organize.folderAction(f));
    choices.push(...ArchiveTools.choose(f,folderRefresh));
    const mailbox=state.accounts.find(a=>a.id===owner && a.enabled && !a.restore_pending);
    if(mailbox && !state.prefs.demo_mode && offlineFolder(f)){
      choices.push([tr("Ordner offline verfügbar machen"),"download",async()=>{
        const panel=document.createElement("div");
        panel.className="recipient-book";
        modal(tr("Offlinezugriff"),panel);
        await offlinePicker(panel,[mailbox],mailbox,f);
      }]);
    }
    choices.push(...SharedMail.folderActions(f));
    if (f.pending_op) {
      if (owner)
        choices.push([
          I18n.translate("Jetzt abgleichen"),
          "refresh",
          () => folderRefresh(owner),
        ]);
      if (!f.folder_started)
        choices.push([
          "Auftrag verwerfen",
          "close",
          () =>
            confirmBox(
              I18n.translate("Ordnerauftrag verwerfen"),
              prefix,
              () => apply("cancel"),
              I18n.translate("Verwerfen"),
            ),
        ]);
    } else if (f.trash_root) {
      if (f.trash_root === f.id)
        choices.push([
          I18n.translate("Ordner wiederherstellen"),
          "restore",
          () => apply("restore"),
        ]);
    } else {
      if (f.delimiter !== "" && !["trash", "junk"].includes(f.kind))
        choices.push([I18n.translate("Unterordner erstellen"), "plus", () => folder(owner, f)]);
      if (f.kind === "custom")
        choices.push(
          [I18n.translate("Ordner verschieben"), "folder", () => moveFolder(f)],
          [
            I18n.translate("Umbenennen"),
            "edit",
            () => {
              const sep = f.delimiter ?? "/";
              const name = sep ? f.name.split(sep).pop() : f.name;
              modal(
                I18n.translate("Ordner umbenennen"),
                '<p class="dialog-detail">' +
                  esc(prefix) +
                  "</p>" +
                  fld(
                    I18n.translate("Neuer Name"),
                    "folder-new",
                    name,
                    "text",
                    'required maxlength="180"',
                  ),
                () => apply("rename", val("folder-new")),
                I18n.translate("Umbenennen"),
              );
              $("#folder-new").select();
            },
          ],
          [
            I18n.translate("Ordner löschen"),
            "trash",
            () =>
              confirmBox(
                I18n.translate("Ordner löschen"),
                tr("„{folder}“ mit seinen Nachrichten und Unterordnern in den Papierkorb verschieben?", {folder:prefix}),
                () => apply("trash"),
                I18n.translate("In den Papierkorb"),
              ),
          ],
        );
    }
    menu(I18n.translate("Ordneraktionen"), choices);
    const note = document.createElement("p");
    note.className = "dialog-detail";
    note.textContent =
      prefix +
      (f.pending_op ? " · " + (f.folder_error || I18n.translate("Abgleich ausstehend")) : "");
    $("#dialog-body").prepend(note);
  }
  async function move(ids) {
    const source=await call("moveRuleSeed",{ids});
    if(!source.sameOwner)return notify(I18n.translate("Bitte für die Schnellablage Mails desselben Postfachs auswählen."));
    const destinations=state.folders.filter(f=>(f.account_id||0)===source.owner && !f.trash_root);
    if (!destinations.length) return notify(I18n.translate("In diesem Postfach ist kein Zielordner verfügbar."));
    const first=destinations.find(f=>f.id!==source.source && f.kind==="custom") || destinations.find(f=>f.id!==source.source) || destinations[0];
    const criteria=[];
    if(source.senders.length) criteria.push(["sender",I18n.translate("Absender ist genau")]);
    criteria.push(["subject",I18n.translate("Betreff enthält")]);
    let preview=null, timer, generation=0;
    const body=modal(I18n.translate("Schnellablage"),
      fld(I18n.translate("Ordner suchen"),"move-search","","search",'placeholder="Name oder Ordnerpfad"')+
      '<div id="move-favorites" class="move-favorites" hidden></div>'+
      select(I18n.translate("Zielordner"),"move-dest",destinations.map(f=>[f.id,f.path||f.name]),first.id)+
      '<div id="move-options">'+check(I18n.translate("Regel für künftige Mails anlegen"),"move-rule",false)+
      '<div class="move-rule-fields" id="move-criteria" hidden>'+
      select(I18n.translate("Bedingung"),"move-field",criteria,criteria[0][0])+
      '<div id="move-address">'+select(I18n.translate("Absenderadresse"),"move-sender",source.senders.map(a=>[a,a]),source.senders[0])+'</div>'+
      '<div id="move-text">'+fld(I18n.translate("Text im Betreff"),"move-subject",source.subject)+'</div>'+
      check(I18n.translate("Passende vorhandene Mails ebenfalls verschieben"),"move-history",false)+
      check(I18n.translate("Auch Entwürfe, Gesendet, Spam und Papierkorb durchsuchen"),"move-everywhere",false)+
      '<p class="dialog-detail" id="move-count" role="status"></p></div></div>',
      async()=>{
        const args=request();
        if(!args.folder)throw Error(I18n.translate("Bitte einen Zielordner auswählen."));
        if(!ruleOn()){
          return MailComfort.moveTo(ids,args.folder);
        }
        if(!args.value) throw Error(I18n.translate("Bitte einen Suchtext für die Regel eingeben."));
        const past=checked("move-history");
        if(past && (!preview || preview.key!==JSON.stringify(args))) throw Error(I18n.translate("Die Trefferzahl wird ermittelt. Bitte kurz warten."));
        const r=await call("applyMoveRule",{...args,reviewed:past?preview.ids:[]});
        await MailComfort.finishFiling(r,I18n.translate("Regel aktiv. ")+(r.ids.length===1?I18n.translate("1 Mail verschoben."):r.ids.length+I18n.translate(" Mails verschoben.")));
      },I18n.translate("Verschieben"));
    $("#dialog .cancel").textContent=I18n.translate("Abbrechen");
    function eligible() {
      const folder=destinations.find(f=>f.id===+val("move-dest"));
      return source.sameOwner && ["custom","inbox","archive"].includes(folder?.kind);
    }
    function ruleOn(){return eligible() && checked("move-rule");}
    function request(){
      const field=val("move-field");
      return {folder:+val("move-dest"),ids,field,allFolders:checked("move-everywhere"),value:val(field==="sender"?"move-sender":"move-subject").trim()};
    }
    function update(){
      const stamp=++generation;
      clearTimeout(timer);preview=null;
      $("#dialog .submit").disabled=!Number(val("move-dest"));
      $("#move-options").hidden=!eligible();$("#move-criteria").hidden=!ruleOn();
      $("#move-favorites").hidden=ruleOn() || !$("#move-favorites").childElementCount;
      $("#move-address").hidden=val("move-field")!=="sender";$("#move-text").hidden=val("move-field")!=="subject";
      $("#dialog .submit").textContent=ruleOn()?I18n.translate("Verschieben und Regel speichern"):I18n.translate("Verschieben");
      const status=$("#move-count");
      if(!ruleOn()) return;
      const args=request();
      if(!args.value) {status.textContent=I18n.translate("Gib ein Wort oder einen Teil des Betreffs ein.");return;}
      status.textContent=I18n.translate("Vorhandene Mails werden gezählt …");
      timer=setTimeout(async()=>{
        try {
          const result=await call("moveRulePreview",args);
          if(stamp!==generation || !status.isConnected) return;
          preview={key:JSON.stringify(args),ids:result.ids};
          const count=result.ids.length;
          status.textContent=(count===0?I18n.translate("Keine weitere passende Mail"):count===1?I18n.translate("1 weitere passende Mail"):count.toLocaleString(I18n.locale)+" weitere passende Mails")+(args.allFolders?I18n.translate(" in allen Ordnern dieses Postfachs. Geplante Sendungen sind ausgenommen."):I18n.translate(" in Posteingang, Archiv und eigenen Ordnern dieses Postfachs."));
        } catch(e){if(stamp===generation && status.isConnected)status.textContent=e.message;}
      },160);
    }
    for(const id of ["move-dest","move-rule","move-field","move-sender","move-everywhere"]) body.querySelector("#"+id).addEventListener("change",update);
    $("#move-subject").addEventListener("input",update);
    MailComfort.destinationPicker(destinations,source,$("#move-dest"),$("#move-search"),update);
    $("#move-search").focus();
  }
  function search(edit=null) {
    if(!edit?.filters)edit=null;
    const f = structuredClone(edit?.filters||state.filters||{});
    if(edit){f.from??=f.sender;f.to??=f.recipient;}
    const body = modal(
      I18n.translate("E-Mails suchen"),
      fld(I18n.translate("Suchbegriff"), "sq", edit?(edit.query||edit.text||f.query||""):state.query) +
        fld(I18n.translate("Absender"), "sf", f.from) +
        fld(I18n.translate("Empfänger"), "st", f.to) +
        '<details'+(f.delivery27||f.msgid27?' open':'')+'><summary>Technische Kopfzeilen</summary>'+
        fld("Zugestellt an (Delivered-To)","delivery27",f.delivery27||"")+fld("Message-ID","msgid27",f.msgid27||"")+
        '<small>Nur lokal vorhandene Kopfzeilen. Fehlende Angaben gelten als unbekannt.</small></details>'+
        '<label class="field">Eigene Adresse<select id="address26">'+[["","Beliebig"],["to","An mich"],["only","Nur an mich"],["cc","Nur Cc"]].map(([k,v])=>'<option value="'+k+'" '+(f.address26===k?"selected":"")+'>'+v+'</option>').join("")+'</select></label>' +
        fld(I18n.translate("Betreff enthält"), "ss", f.subject) +
        fld(I18n.translate("Nachrichtentext enthält"), "sb", f.body) +
        select(I18n.translate("Zeitraum"),"s-period",[[0,I18n.translate("Eigener Zeitraum oder jederzeit")],[7,I18n.translate("Letzte 7 Tage")],[30,I18n.translate("Letzte 30 Tage")],[90,I18n.translate("Letzte 90 Tage")]],f.period_days||0)+
        '<div class="fields2" id="s-dates">' +
        fld(I18n.translate("Von"), "s-since", f.since, "date") +
        fld(I18n.translate("Bis"), "s-until", f.until, "date") +
        "</div>" +
        '<div class="fields2">' +
        select(tr("Anhänge"), "s-att", [
          ["", tr("Alle Nachrichten")], ["any", tr("Nur mit Anhängen")],
          ...MailComfort.attachmentTypes(),
        ], f.attachment_type || (f.attachments ? "any" : "")) +
        fld(tr("E-Mail größer als (MB)"), "s-size", MailComfort.searchSize(f.larger_than_bytes),
          "text", 'inputmode="decimal" maxlength="14"') +
        '</div><small class="muted" id="s-att-note" hidden>' +
        esc(tr("Der Dateityp ist erst bekannt, wenn die E-Mail vollständig geladen ist.")) +
        "</small>" +
        select(
          I18n.translate("Suchbereich"),
          "s-scope",
          [
            ...(edit?.folder_only?[["keep",tr("Gespeicherter Ordner")]]:[]),
            ...(SearchOptions.canUseFolder()?[["here",tr("Aktueller Ordner")]]:[]),
            [0, I18n.translate("Alle Konten")],
            [-1, I18n.translate("Lokale Ordner")],
            ...state.accounts.map((a) => [a.id, a.email]),
          ],
          edit?(edit.folder_only?"keep":edit.local_only?-1:edit.account_id||0):SearchOptions.suggestion(),
        ) +
        ArchiveTools.fields(f,select) +
        check(tr("Nur vollständig lokal verfügbare E-Mails"),"s-full-only",f.full_only) +
        fld(I18n.translate("Name für einen Suchordner (optional)"), "s-name",edit?.name||""),
      async () => {
        const type = more24.open ? checks24.filter(c=>c.checked).map(c=>c.value).join(",") || val("s-att") : val("s-att");
        const size = val("s-size").trim().replace(",", ".");
        const bytes = Math.floor(Number(size) * MailComfort.mailMB);
        if (size && (!/^\d+(?:\.\d{1,3})?$/.test(size) || !Number.isSafeInteger(bytes) || bytes <= 0)) {
          $("#s-size").focus();
          throw Error(tr("Gib eine Zahl über 0 mit höchstens drei Nachkommastellen ein oder lass die Größe leer."));
        }
        const filter = {
          ...(edit||state.searchActive ? f : MailFavorites.searchFilters(state.kind, f)),
          from: val("sf"),
          to: val("st"), address26:val("address26"),delivery27:val("delivery27").trim(),msgid27:val("msgid27").trim(),
          subject: val("ss"),
          body: val("sb"),
          period_days: Number(val("s-period")),
          since: Number(val("s-period")) ? "" : val("s-since"),
          until: Number(val("s-period")) ? "" : val("s-until"),
          attachments: type === "any",
          all_types24: more24.open && all24.checked,
          attachment_type: type === "any" ? "" : type,
          larger_than_bytes: bytes,
        };
        collect139(filter);
        ArchiveTools.filters(filter);
        applySearchArea(filter);
        if(checked("s-full-only"))filter.full_only=true;
        else delete filter.full_only;
        delete filter.sender;delete filter.recipient;delete filter.query;
        if (filter.since && filter.until && filter.until < filter.since)
          throw Error(I18n.translate("Das Enddatum liegt vor dem Anfangsdatum."));
        const query = val("sq"),
          name = val("s-name").trim(),
          current = val("s-scope")==="keep"?{account:edit.account_id||0,localScope:!!edit.local_only,folder:edit.folder_id||0,kind:edit.kind||"all",searchFolderScope:true}:SearchOptions.scope(val("s-scope"));
        if(edit&&!name)throw Error(tr("Bitte einen Namen eingeben."));
        if(edit?.sender139&&!filter.from.trim())throw Error(tr("Bitte einen Absender eingeben."));
        if(name){
          const saved={id:edit?.id||Views139.uid(),name,filters:filter,query,account_id:current.account,
            local_only:current.localScope,pin139:!!edit?.pin139,count139:edit?.count139||"",tab:edit?.tab||"",
            ...(current.searchFolderScope?{folder_only:true,kind:current.kind,folder_id:current.folder,category:val("s-scope")==="keep"?edit.category:state.category}:{})};
          const items=state.prefs.saved_searches||[];
          await setPref("saved_searches",edit?.id?items.map(x=>x.id===edit.id?saved:x):[...items,saved]);
        }
        MailComfort.rememberSearchOrigin();
        Object.assign(state, {
          ...current, filters:filter, searchActive:true, tab:edit?.tab||"", category:val("s-scope")==="keep"?edit.category||"":"" ,
          query,
          title: name || I18n.translate("Suchergebnisse"),
          selected: 0,
        });
        state.checked.clear();
        $("#search").value = query;
        MailNavigation.rememberSearch();
        await navigate("mail");
      },
      I18n.translate("Suchen"),
    );
    const applySearchArea=SearchProfiles.mail(body,f);
    const collect139=Search139.conditions(body,f);
    ArchiveTools.bind(body);
    const dates=()=>{body.querySelector("#s-dates").hidden=Number(val("s-period"))>0;};
    body.querySelector("#s-period").onchange=dates;dates();
    const typeField = body.querySelector("#s-att");
    typeField.setAttribute("aria-describedby","s-att-note");
    const explainType = () => {
      body.querySelector("#s-att-note").hidden = !typeField.value || typeField.value === "any";
    };
    const more24=document.createElement("details"),summary24=document.createElement("summary"),grid24=document.createElement("div");
    summary24.textContent="Mehrere Dateitypen";grid24.className="fields2";more24.append(summary24,grid24);
    const chosen24=(f.attachment_type||"").split(",");
    function check24(key,title,checked){
      const c=document.createElement("input"),l=document.createElement("label");
      c.type="checkbox";c.value=key;c.checked=checked;l.className="check";l.append(c,title);grid24.append(l);return c
    }
    const all24=check24("","Alle gewählten Typen erforderlich",!!f.all_types24);
    const checks24=MailComfort.attachmentTypes().map(([k,t])=>check24(k,t,chosen24.includes(k)));
    more24.open=chosen24.length>1;
    body.querySelector("#s-att-note").after(more24);
    typeField.onchange=()=>{more24.open=false;checks24.forEach(c=>c.checked=c.value===typeField.value);explainType()};
    explainType();
  }
  function itemField(t, x, series) {
    if(t==="contacts")return ContactBook.editor(x,fld,area);
    if (t === "tasks")
      return (
        fld(I18n.translate("Aufgabe"), "i-title", x.title, "text", "required") +
        fld(I18n.translate("Fällig am"), "i-due", (x.due || "").slice(0, 10), "date") +
        select(
          I18n.translate("Priorität"),
          "i-priority",
          [
            [0, I18n.translate("Niedrig")],
            [1, I18n.translate("Normal")],
            [2, I18n.translate("Hoch")],
          ],
          x.priority ?? 1,
        ) +
        check(I18n.translate("Erledigt"), "i-done", x.done) +
        Planning.taskFields(x)
      );
    if (t === "message_templates")
      return (
        fld(I18n.translate("Name"), "i-name", x.name, "text", "required") +
        fld(I18n.translate("Betreff (optional)"), "i-subject", x.subject)
      );
    return (
      fld(I18n.translate("Titel"), "i-title", x.title, "text", "required") +
      '<div class="fields2">' +
      fld(I18n.translate("Beginn"), "i-start", "", "datetime-local", "required") +
      fld(I18n.translate("Ende"), "i-end", "", "datetime-local") +
      "</div>" +
      check(I18n.translate("Ganztägig"), "i-all_day", x.all_day) +
      '<div class="fields2">' +
      select(I18n.translate("Priorität"),"i-priority",EventEditor.levels.map(p => [p.value,p.label]),EventEditor.level(x.priority).value) +
      select(I18n.translate("Terminfarbe"), "i-color", [["auto",I18n.translate("Kalenderfarbe verwenden")],["#4f94ff",I18n.translate("Blau")],...Planner.palette.slice(1), ...(/^#[0-9a-f]{6}$/i.test(x.color) && !Planner.palette.some(([v]) => v === x.color) ? [[x.color, I18n.translate("Eigene Farbe")]] : [])], !x.color || x.color==="#3985ff" ? "auto" : x.color) +
      "</div>" + Planning.eventField(x) +
      fld(I18n.translate("Ort"), "i-location", x.location) +
      area(I18n.translate("Beschreibung"), "i-description", x.description) +
      select(tr("Wiederholung"),"i-recurrence",Follow221.options(x,series),x.recurrence||"")
    );
  }
  function eventView222(body,x){
    const find=s=>body.querySelector(s),field=s=>find("#i-"+s).closest("label");
    const box=document.createElement("section"),bar=document.createElement("div");
    box.className="quick222";bar.className="switch222";
    const title=find(".event-edit-title")||field("title");
    const time=field("start").closest(".fields2"), reminder=field("reminder_minutes").closest(".fields2");
    const second=field("second_minutes"),repeat=field("recurrence");
    const meta=document.createElement("div");meta.className="time222";
    meta.append(field("all_day"),find("#event-duration"));
    const extra=document.createElement("div");extra.className="fields2";
    const category=find("#i-category")?.closest("label");
    reminder.before(extra);
    if(category)extra.append(category);
    extra.append(second);reminder.append(repeat);
    const book=find("#i-book"),summary=document.createElement("small");
    summary.className="dialog-detail summary222";
    const updateSummary=()=>{
      const privacy=find("#i-calendar_private")?.checked?tr("Privat"):"";
      summary.textContent=[book?.selectedOptions[0]?.textContent,privacy].filter(Boolean).join(" · ");
    };
    book?.addEventListener("change",updateSummary);
    find("#i-calendar_private")?.addEventListener("change",updateSummary);
    updateSummary();
    box.append(summary,title,time,meta,find("#event-zone-note"),field("location"),reminder);
    const chooser=find(".repeat221");if(chooser)box.append(chooser);
    box.append(field("description"),bar);
    body.prepend(box);
    const pref=state.prefs.event_view222;
    let expanded=pref==="expanded",pending=Promise.resolve();
    const remember=document.createElement("input"),label=document.createElement("label");
    remember.type="checkbox";remember.checked=expanded||pref==="compact";
    label.className="check";label.append(remember,tr("Ansicht merken"));
    for(const ev of ["input","change"])remember.addEventListener(ev,e=>e.stopPropagation());
    const persist=()=>{
      const value=remember.checked?(expanded?"expanded":"compact"):"default";
      const root=state.root;
      pending=pending.then(async()=>{
        if(root!==state.root||AppLock.locked)return;
        await call("setting",{key:"event_view222",value});
        if(root===state.root)state.prefs.event_view222=value;
      }).catch(showError);
    };
    const toggle=button("",null,()=>{
      expanded=!expanded;paint();
      if(remember.checked)persist();
      if(!expanded)body.scrollTop=0;
      else toggle.scrollIntoView({block:"nearest"});
    });
    function paint(){
      const text=tr(expanded?"Weniger Optionen":"Weitere Optionen");
      toggle.querySelector(".txt").textContent=text;
      toggle.title=text;toggle.setAttribute("aria-label",text);
      toggle.setAttribute("aria-expanded",String(expanded));
      box.classList.toggle("collapsed222",!expanded);
    }
    remember.addEventListener("change",persist);
    bar.append(toggle,label);paint();
    body.scrollTop=0;
    box.addEventListener("keydown",e=>{if(e.key==="Enter"&&e.target===remember)e.preventDefault()});
    // Hidden fields still belong to the same form, including their validation.
    const reveal=e=>{
      if(!box.isConnected){body.removeEventListener("invalid",reveal,true);return;}
      if(!box.contains(e.target)&&!expanded){expanded=true;paint();}
    };
    body.addEventListener("invalid",reveal,true);
    const observer=new MutationObserver(()=>{
      if(!box.isConnected){observer.disconnect();body.removeEventListener("invalid",reveal,true);}
    });
    observer.observe(body,{childList:true});
  }
  async function item(t, id = 0, base = {}) {
    const series = t==="events" ? base.seriesContext : null;
    const singleEvent = t==="events" && id && !series;
    const profileAtOpen=state.root;
    const all = id && !series && !singleEvent ? await call("organizer", { table: t, summary:t==="contacts" }) : [];
    const x = singleEvent ? await call("eventById",{id}) : series ? base.seriesItem : all.find((a) => a.id === id) || base;
    if(singleEvent && (AppLock.locked || profileAtOpen!==state.root))return;
    if(singleEvent && !x)throw Error(tr("Dieser Termin ist nicht mehr verfügbar. Aktualisiere den Kalender."));
    if(t==="events"&&base.alternative22){
      if(!x.id||x.recurrence)throw Error("Termin nicht mehr verfügbar.");
      x.start=base.alternative22.start;x.end=base.alternative22.end
    }
    const names = {
      contacts: I18n.translate("Kontakt"),
      tasks: I18n.translate("Aufgabe"),
      events: I18n.translate("Termin"),
      message_templates: I18n.translate("Vorlage"),
    };
    const possible = (state.davSources || []).filter((c) => c.kind === t && c.ms_editable !== 0);
    const token = crypto.randomUUID();
    if(t==="events"){
      await CalendarBooks.load();
      if(!id && x.local_calendar===undefined && x.dav_source===undefined)Object.assign(x,CalendarBooks.target());
    }
    let collectEvent,calendarAudience;
    const eventTarget=t==="events" && (!id || !x.dav_source);
    const location = eventTarget
      ? select(I18n.translate("Kalender"),"i-book",[
          ["main",I18n.translate("Mein Kalender")],...CalendarBooks.local().map(c=>["local:"+c.id,c.name]),
          ...(!id?possible.map(c=>["dav:"+c.id,c.name]):[])
        ],x.dav_source?"dav:"+x.dav_source:x.local_calendar?"local:"+x.local_calendar:"main")
      : possible.length && !id
        ? select(
            "Speichern in",
            "i-dav_source",
            [[0, I18n.translate("Auf diesem Gerät")], ...possible.map((c) => [c.id, c.name])],
            x.dav_source || 0,
          )
        : x.dav_name
          ? '<p class="dialog-detail">' + esc(x.dav_name) + "</p>"
          : "";
    const body = modal(
      names[t] + (id ? " bearbeiten" : I18n.translate(" hinzufügen")),
      location + itemField(t, x, series),
      async () => {
        const data = { ...x, id };
        for (const el of body.querySelectorAll('[id^="i-"]')) {
          const k = el.id.slice(2);
          data[k] = el.type === "checkbox" ? el.checked : el.value;
        }
        if(t==="events" && eventTarget){
          const [kind,raw]=data.book.split(":");
          if(id){
            data.from_calendar=x.local_calendar?"local:"+x.local_calendar:"main";
            data.calendar_audience=calendarAudience;
          }
          data.local_calendar=kind==="local"?Number(raw):null;
          data.dav_source=kind==="dav"?Number(raw):0;delete data.book;
        }
        if(t==="contacts")await ContactBook.collect(body,data);
        if(t==="message_templates")data.body=readTemplateEditor();
        if (data.dav_source) data.dav_source = Number(data.dav_source);
        data.resource_token = token;
        if (t === "tasks") {
          data.priority = +data.priority;
          Planning.taskData(body, data);
        }
        if (t === "events")
          data.reminder_minutes =
            data.reminder_minutes === "original"
              ? null
              : Number(data.reminder_minutes);
        if (t === "events") {
          collectEvent(data); MicrosoftCalendar.prepare(data);
          // The invitation window can have committed its first room while this
          // editor was still open. Keep that link on a subsequent parent save.
          if(body._invitationOpened && id){
            const latest=await call("meetingReview",{id,op:"conference"});
            const before=(x.description||"").replace(/\r\n?/g,"\n");
            const now=(latest.description||"").replace(/\r\n?/g,"\n");
            if(before!==now && data.description!==now){
              if(data.description!==before || !now.startsWith(before) || !MeetingExtras.line(now))
                throw Error(tr("Die Besprechung hat sich geändert. Bitte neu öffnen."));
              data.description=latest.description;
            }
          }
          data.second_minutes = Number(data.second_minutes) < 0 ? null : Number(data.second_minutes);
          if (data.second_minutes !== null && data.second_minutes === data.reminder_minutes) throw Error(tr("Bitte zwei verschiedene Erinnerungszeiten wählen."));
        }
        if (t==="events" && base.seriesReadonly) return false;
        if (t==="events" && await body._repeat221?.(data)) return;
        if (body._saveReview) await body._saveReview();
        if(t==="events"&&base.alternative22){
          const alt=base.alternative22;
          if(data.all_day||data.recurrence||Date.parse(data.start)!==Date.parse(alt.start)||Date.parse(data.end)!==Date.parse(alt.end))throw Error("Bitte geänderte Zeiten erneut prüfen.");
          await alt.verify()
        }
        const saved=series ? await Series.save(series,data) : await call("saveItem", { table: t, data });
        if(!series && t==="events" && !data.dav_source && !x.dav_source) await CalendarActions.saved(x,saved);
        if(t==="events" && data.ms_teams_create===true && !id) await MsMeet.showResult(saved,body);
        if(t==="events" && base.invite16 && !id && Number.isInteger(saved)){
          const event=await call("eventById",{id:saved});
          if(event&&base.room19)await call("studio16",{op:"save21",key:"rooms",id:event.id,data:base.room19});
          if(event)await MailTools.composeMeeting({...event,room19:base.room19},"REQUEST",[base.invite16],base.room19?.account||state.account);
        }
        if(t==="contacts"){ContactBook.saved(saved);Reminders.tick();}
        await snap();
        if (state.page !== "mail" && mode === "main") await section(state.page);
        else day();
      },
    );
    const readTemplateEditor=t==="message_templates" ? ComposeTools.templateEditor(body,x.body) : null;
    if(t==="events")delete body._repeat221;
    if(t==="events") StudioExtras.eventLinks(body,series?Series.reviewItem(series,x):x);
    if(t==="contacts")ContactBook.bind(body,x);
    if (t === "tasks") {
      Planning.taskEditor(body, x);
      const source=body.querySelector("#i-dav_source"),repeat=body.querySelector("#i-repeat");
      const hint=document.createElement("p");hint.className="dialog-detail";
      hint.textContent=x.task_readonly||I18n.translate("Wiederholungen werden für lokale Aufgaben unterstützt. Synchronisierte Aufgabenserien bleiben vorerst schreibgeschützt.");
      const update=()=>{const remote=Number(source?.value||x.dav_source||0)>0;repeat.disabled=remote;if(remote&&!x.id)repeat.value="";hint.hidden=!remote&&!x.task_readonly;};
      body.append(hint);if(source)source.addEventListener("change",update);update();
      if(x.task_readonly){
        for(const e of body.querySelectorAll("input,textarea,select,.task-steps button"))e.disabled=true;
        const submit=$("#dialog .submit");if(submit)submit.hidden=true;
      }
    }
    if (t === "events") {
      const book=body.querySelector("#i-book");
      if(id && book){
        const source=book.value, hint=document.createElement("p");
        hint.className="dialog-detail book-move-hint";hint.hidden=true;book.closest("label").after(hint);
        const update=()=>{
          calendarAudience=CalendarBooks.audience(book.value);
          CalendarBooks.moveHint(hint,book.value,book.value!==source,
            !!(x.recurrence || /(?:^|\n)(?:RECURRENCE-ID|RDATE|RRULE)[;:]/i.test(x.ical_raw||"")));
        };
        book.addEventListener("change",update);update();
      }
      if(x.review_followup){
        for(const opt of [...(book?.options||[])])if(opt.value.startsWith("dav:"))opt.remove();
        body.querySelector("#i-recurrence").disabled=true;
        const hint=document.createElement("p");hint.className="dialog-detail review-carry-hint";
        hint.textContent=tr("Offene Aufgaben werden beim Speichern verknüpft.")+" ("+x.review_followup.tasks.length+")";
        body.prepend(hint);
      }
      collectEvent = await EventEditor.bind(body,x);
      if(typeof MeetingExtras!=="undefined")MeetingExtras.checkEditor(body,x);
      if(!base.seriesReadonly && !base.alternative22) Follow221.bind(body,x,state.calendarRevision);
      else if(base.alternative22) body.querySelector("#i-recurrence").disabled=true;
      if(series) {Series.bind(body,series);CalendarShare.checkEditor(body,id);eventView222(body,x);return;}
      if(base.seriesReadonly) {
        for(const control of body.querySelectorAll("input,textarea,select,button")) control.disabled=true;
        $("#dialog .submit").hidden=true;
        const note=document.createElement("p");note.className="dialog-detail";
        note.textContent=base.seriesNote || tr("Einzelne Vorkommen lassen sich nur in lokalen Terminserien ohne Einladungen bearbeiten.");
        body.prepend(note);return;
      }
      if(typeof MeetingExtras!=="undefined" && !x.invitation_organizer && !x.ms_readonly) MeetingExtras.editor(body,x);
      if(id)CalendarActions.editor(body,x);
      EventTemplates.bind(body,x);
      if(MicrosoftCalendar.editor(body,x))return;
      CalendarShare.checkEditor(body,id);
      eventView222(body,x);
    }
    if (t === "events" && id) await MailTools.meetingControls(body, x);
  }
  const humanTable = I18n.table(() => ({
    contacts: I18n.translate("Kontakte"),
    tasks: I18n.translate("Aufgaben"),
    events: I18n.translate("Kalender"),
    message_templates: I18n.translate("Vorlagen"),
    rules: I18n.translate("Regeln"),
  }));
  function ruleScope(owner) {
    if (owner === -1) return I18n.translate("Alle Postfächer");
    return owner ? state.accounts.find(a => a.id === owner)?.email || I18n.translate("Entferntes Postfach") : I18n.translate("Lokale Ordner");
  }
  async function itemList(box, t, filter = "", onlyDate = "") {
    const all = await call("organizer", { table: t });
    assertConnected(box);
    const shown = all.filter(
      (v) =>
        (!filter ||
          [v.name, v.email, v.title, v.phone, v.company].some((x) =>
            x?.toLowerCase().includes(filter.toLowerCase()),
          )) &&
        (!onlyDate || (v.start || "").startsWith(onlyDate)),
    );
    if (!shown.length) {
      if(t==="message_templates" && box.querySelector("[data-oft-template]"))return;
      box.append(
        emptyState(
          t === "events" ? "calendar" : t === "contacts" ? "contacts" : "tasks",
          t === "events"
            ? I18n.translate("Keine Termine für diesen Zeitraum.")
            : I18n.translate("Keine Einträge."),
        ),
      );
      return;
    }
    for (const x of shown) {
      const title = x.title || x.name || x.email;
      const sub =
        t === "contacts"
          ? [x.email, x.phone, x.company].filter(Boolean).join(" · ")
          : t === "events"
            ? [dateTime(x.start), x.location].filter(Boolean).join(" · ")
            : t === "tasks"
              ? [x.due, x.done ? I18n.translate("Erledigt") : I18n.translate("Offen")]
                  .filter(Boolean)
                  .join(" · ")
              : t === "rules"
                ? [ruleScope(x.owner), x.enabled ? I18n.translate("Aktiv") : I18n.translate("Ausgeschaltet"),
                    x.exceptions?.length ? x.exceptions.length + (x.exceptions.length === 1 ? I18n.translate(" Ausnahme") : I18n.translate(" Ausnahmen")) : "",
                    ...(x.actions || []).filter(a => a.type === "forward").map(a => I18n.translate("Weiterleiten an") + " " + a.value),
                    x.unavailable ? "Zielordner prüfen" : ""].filter(Boolean).join(" · ")
                : x.subject || ComposeTools.readTemplate(x.body).text || "";
      async function manage25(){
        const copies=await call("studio16",{op:"copies24",id:x.id}),p=document.createElement("div");p.className="work19";
        if(!copies.length)p.textContent="Diese Vorlage enthält keine gespeicherten Anlagen.";
        for(const old of copies)p.append(button("Ersetzen · "+old.filename+" · "+old.size+" B","attachment",async()=>{
          const path=await pick("file","Anlage auswählen");if(!path)return;
          const [size]=await call("studio16",{op:"sizes24",paths:[path]});
          const backup=document.createElement("input");backup.placeholder=backup.ariaLabel="Optionaler Name für die Sicherung";backup.maxLength=80;
          p.replaceChildren(old.filename+" ("+old.size+" B) → "+path.split(/[\\/]/).pop()+" ("+size+" B)",backup);
          modal("Vorlagenanlage ersetzen",p,()=>call("studio16",{op:"replace25",id:x.id,old:old.copy24,files:[{path}],backup:backup.value.trim(),confirmed:true}),"Ersetzen")
        }));
        modal("Vorlagenanlagen",p)
      }
      const act = t === "rules" ? () => rule(x) : () => item(t, x.id);
      const line = entry(
        box,
        title,
        [sub, x.dav_name].filter(Boolean).join(" · "),
        [
          [I18n.translate("Bearbeiten"), "edit", act],
          ...(t==="message_templates" ? [["Anlagen verwalten …","attachment",manage25],[tr("Als OFT-Vorlage speichern …"),"download",()=>OutlookFiles.exportTemplate(x)]] : []),
          [
            I18n.translate("Löschen"),
            "trash",
            () =>
              confirmBox(
                I18n.translate("Eintrag löschen"),
                x.dav_name
                  ? title + " auch aus der Sammlung " + x.dav_name + I18n.translate(" löschen?")
                  : title,
                async () => {
                  await call("deleteItem", {
                    table: t,
                    id: x.id,
                    dav_etag: x.dav_etag,
                  });
                  await section(state.page);
                },
                I18n.translate("Löschen"),
              ),
          ],
        ],
      );
      if (t === "contacts" && x.email)
        line.append(
          ib(I18n.translate("Nachricht an ") + x.email, "mail", () =>
            call("window", {
              mode: "compose",
              seed: { type: "new", to: x.email, account: state.account },
            }),
          ),
        );
      if (t === "tasks") {
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.checked = !!x.done;
        cb.ariaLabel = I18n.translate("Erledigt");
        cb.onchange = wrap(() =>
          call("saveItem", { table: t, data: { ...x, done: cb.checked } }),
        );
        line.prepend(cb);
      }
      if (t === "rules") {
        line.dataset.ruleId = x.id;
        for (const [direction, label, ico] of [["up",I18n.translate("Regel nach oben"),"upload"],["down",I18n.translate("Regel nach unten"),"download"]]) {
          const move = ib(label, ico, async () => {
            await call("ruleOrder", {id:x.id,direction});
            await section("settings");
            document.querySelector('[data-rule-id="' + x.id + '"] button[title="' + label + '"]:not(:disabled)')?.focus();
          });
          move.disabled = x.id === (direction === "up" ? all[0].id : all[all.length-1].id);
          line.append(move);
        }
        line.append(button(I18n.translate("Vorschau"), "search", async () => {
          const result = await call("ruleRun", {id:x.id, apply:false});
          const content = "<p><strong>" + esc(x.name) + "</strong> · " + esc(ruleScope(x.owner)) + "</p><p>" +
            result.count + (result.count === 1 ? I18n.translate(" passende Nachricht.") : I18n.translate(" passende Nachrichten.")) + "</p>" +
            (result.examples.length ? "<ul>" + result.examples.map(m => "<li>" + esc(m.subject || I18n.translate("(Ohne Betreff)")) + (m.sender ? " · " + esc(m.sender) : "") + "</li>").join("") + "</ul>" : "") +
            (result.unknown ? I18n.html("<p>Bei ") + result.unknown + " weiteren Nachrichten fehlt der Mailtext für die Prüfung.</p>" : "");
          const forward = x.actions.some(a => a.type === "forward");
          const notice = forward ? "<p>" + esc(I18n.translate("Weiterleitungsregeln gelten nur für neu eingehende Nachrichten.")) + "</p>" : "";
          modal(I18n.translate("Regelvorschau"), content + notice, result.count && !forward ? async () => {
            const applied = await job("ruleRun", {id:x.id, apply:true}, I18n.translate("Regel anwenden"));
            if (applied.queued_ids?.length && !state.prefs.demo_mode) {
              await job("syncMarked", {ids:applied.queued_ids}, I18n.translate("Ordner abgleichen"));
            }
          } : null, I18n.translate("Anwenden"));
        }));
      }
      line.ondblclick = wrap(act);
    }
  }
  function assertConnected(box) {
    if (!box.isConnected) throw Error(I18n.translate("Ansicht wurde gewechselt."));
  }
  async function section(t) {
    const w = $(".workspace");
    if (!w) return;
    if (t === "contacts" && w.firstElementChild?.dataset.section === t)
      return ContactBook.refresh(w.firstElementChild);
    const view = document.createElement("section");
    view.className = "section";
    view.dataset.section = t;
    w.replaceChildren(view);
    const header = document.createElement("div");
    header.className = "section-header";
    header.innerHTML =
      "<h1>" + esc(modules.find((x) => x[0] === t)?.[1] || "") + "</h1>";
    if (t === "settings") {
      const h = header.querySelector("h1");
      h.innerHTML = icon("rules")+"<span>"+esc(h.textContent)+"</span>";
    }
    view.append(header);
    if (t === "help") return MailHelp.render(view, header);
    if (t === "feeds") return NewsFeeds.page(view, header);
    if (t === "attachments") return MailTools.attachmentPage(view, header);
    if(t==="contacts")return ContactBook.render(view,header);
    if(t==="events" || t==="tasks"){
      const event=t==="events";
      header.append(button(event?I18n.translate("Neuer Termin"):I18n.translate("Neue Aufgabe"),"plus",()=>item(t,0,event?{start:Planner.selectedDate(),...CalendarBooks.target()}:{dav_source:Planning.newSource()}),"primary"));
      if(event && typeof MailPolls!=="undefined") header.append(button(tr("Terminumfragen"),"calendar",()=>MailPolls.open(true)));
      return event?Planner.render(view):Planning.render(view);
    }
    if (t === "notes") return Notes15.render(view,header);
    if (t === "data") return renderData(view, header);
    if (t === "settings") {
      await settings(view);
      return;
    }
  }
  function renderData(view, header) {
    const title = header.querySelector("h1");
    title.insertAdjacentHTML("afterbegin", icon("data"));
    header.append(button(tr("RSS- und Atom-Feeds öffnen"), "rss", () => navigate("feeds"), "data-feeds"));

    const grid = document.createElement("div");
    grid.className = "data-grid";
    view.append(grid);

    function card(key, label, glyph) {
      const panel = document.createElement("section");
      panel.className = "data-card data-" + key;
      const heading = document.createElement("h2");
      heading.id = "data-heading-" + key;
      heading.innerHTML = '<span class="data-symbol">' + icon(glyph) + "</span>" + esc(tr(label));
      panel.setAttribute("aria-labelledby", heading.id);
      panel.append(heading);
      grid.append(panel);
      return panel;
    }

    function paragraph(parent, text, className = "data-note") {
      const p = document.createElement("p");
      p.className = className;
      p.textContent = text;
      parent.append(p);
      return p;
    }

    function lead(parent, label, glyph, detail, action) {
      const target = button(tr(label), glyph, action, "data-lead");
      const description = document.createElement("small");
      description.textContent = tr(detail);
      description.id = parent.getAttribute("aria-labelledby") + "-detail";
      target.setAttribute("aria-describedby", description.id);
      target.querySelector(".txt").append(description);
      target.insertAdjacentHTML("beforeend", icon("chevron_right"));
      parent.append(target);
    }

    function actions(parent, columns = false) {
      const list = document.createElement("div");
      list.className = "data-actions" + (columns ? " data-sources" : "");
      parent.append(list);
      return (label, glyph, fn, formats) => {
        const target = button(tr(label), glyph, fn);
        if (formats) {
          const hint = document.createElement("small");
          hint.className = "data-formats";
          hint.textContent = formats;
          hint.id = "data-format-" + glyph;
          target.setAttribute("aria-describedby", hint.id);
          target.append(hint);
        }
        list.append(target);
      };
    }

    const imports = card("import", "Daten übernehmen", "tray_in");
    lead(imports, "Datei wählen", "file", "Sioni-Paket, Maildatei, Kontakte oder Kalender importieren", chooseImportFile);
    const source = actions(imports, true);
    source("Profil- oder Mailordner wählen", "folder", async () => {
      const path = await pick("directory", tr("Thunderbird- oder Mailordner wählen"));
      if (path) await importPath(path, {directory: true});
    });
    source("EML-Datei öffnen …", "eye", ReaderTools.openEml);
    source("MSG- oder OFT-Datei öffnen …","eye",()=>OutlookFiles.choose());
    source("PST- oder MBOX-Dateien importieren", "files", chooseMailboxFiles);
    source("Thunderbird-Profile suchen", "search", async () => {
      const paths = await call("locations");
      if (!paths.length) return notify(tr("Kein Thunderbird-Profil im Standardordner gefunden."));
      menu(tr("Thunderbird-Profil"), paths.map(path => [displayPath(path), "folder", () => importPath(path, {directory: true})]));
    });
    source("Outlook-Postfächer wählen", "inbox", async () => {
      const choices = await call("outlookChoices");
      if (!choices.length) return notify(tr("Klassisches Outlook meldet keine geöffneten Postfächer."));
      await importPath("", {kind: "outlook", name: tr("Outlook-Archiv"), choices});
    });
    paragraph(imports, tr("Für PST-Dateien wird klassisches Outlook benötigt."), "data-footnote");

    const exports = card("export", "Exportieren", "tray_out");
    lead(exports, "Postfächer exportieren", "archive", "Ordner, Nachrichten und farbige Mail-Favoriten als Sioni-Paket sichern", exportBoxes);
    const format = actions(exports);
    format("Eine Outlook-Datei je Postfach", "folder", exportMailboxPsts, "PST");
    format("Nachrichten", "mail", () => exportMail([]), "EML · MBOX · PST");
    format("Kontakte", "contacts", () => menu(tr("Kontakte exportieren"), [
      ["CSV", "file", () => exportOther("csv")],
      ["vCard", "contacts", () => exportOther("vcf")],
    ]), "CSV · vCard");
    format("Kalender und Aufgaben", "calendar", () => exportOther("ics"), "ICS");

    const routing = card("mailboxes", "Postfächer verwalten", "folder_tree");
    const mailbox = actions(routing);
    mailbox("Lokales Archiv zuordnen", "link", () => ImportRouting.archives());
    if (state.accounts.length) {
      mailbox("Importordner zusammenführen", "merge", () => ImportRouting.mergeFolders());
    }
    if (state.accounts.some(a => a.protocol === "imap")) {
      mailbox("IMAP-Übertragungen", "transfer", () => ImportRouting.uploads());
    }
    if (state.accounts.some(a => a.protocol === "pop3")) {
      mailbox("POP3-Duplikate prüfen", "copy", () => ImportRouting.popDuplicates());
      mailbox("POP3-Postfächer lokal kopieren", "archive", async () => {
        const choices = await call("mailboxList", {pop: true});
        await importPath("", {kind: "pop", name: tr("POP3-Archiv"), choices});
      });
    }

    const backup = card("backup", "Sicherung und Gerätewechsel", "shield");
    paragraph(backup, tr("Konten, Einstellungen und gespeicherte Anmeldungen auf ein anderes Gerät mitnehmen."));
    const backupActions=StudioExtras.node("div",undefined,"data-actions");
    backup.append(backupActions);
    for(const [label,glyph,open,kind] of [
      ["Einrichtung sichern","download",()=>archive(false),"manual"],
      ["Sicherung importieren","restore",()=>archive(true)],
      ["Automatische Sicherungen","clock",()=>BackupSchedule.settings(),"automatic"]
    ]){
      const row=StudioExtras.node("div",undefined,"data-backup-row");
      row.append(button(tr(label),glyph,open));
      if(kind)row.append(BackupSchedule.protectionBadge(kind));
      backupActions.append(row);
    }
    const last=state.prefs.last_backup?.date;
    const backupDate=paragraph(backup,last?tr("Letzte Sicherung am {date}",{date:dateTime(last)}):"","data-footnote");
    backupDate.id="last-backup-date";backupDate.hidden=!last;

    const security=card("security","Datenschutz","lock");
    const facts=document.createElement("dl");facts.className="facts201";facts.textContent="Status wird geladen …";security.append(facts);
    const protectActions=actions(security);
    protectActions("Datenschutz und Verschlüsselung","settings",Work19.protection);
    protectActions("Dateischutz prüfen","shield",Work19.scan201);
    const storage = card("storage", "Postfachspeicher", "drive");
    grid.replaceChildren(backup,security,storage,imports,exports,routing);
    const summary=StudioExtras.node("div",undefined,"summary201");
    const top=(title,value,glyph)=>{const item=StudioExtras.node("div");item.innerHTML=icon(glyph);item.append(StudioExtras.node("span",title),StudioExtras.node("strong",value));summary.append(item);return item.lastChild};
    top("Postfächer",String(state.accounts.length),"inbox");
    top("Profil",state.portableLocation?"Portabel":"Lokal","folder");
    const stamp=top("Letzte Sicherung",last?dateTime(last):"Noch keine","clock");stamp.id="stamp201";
    const proof=top("Archivprüfung",state.prefs.last_backup?.verified201?"Bestanden":"Kein Prüfprotokoll","check");proof.id="proof201";
    view.insertBefore(summary,grid);
    Work19.draw201();
    const detail=paragraph(backup,"","data-footnote");detail.id="backup-info201";
    const saved=state.prefs.last_backup;
    detail.textContent=saved?.verified201?(saved.full201?"Vollsicherung":"Nur Einstellungen")+(saved.device201?" · Mit Kennwort übertragbar":" · Kontozugänge prüfen"):"";
    backupDate.hidden=true;
    
    actions(storage)("Speicher und Archivierung","folder",Studio16.storage);
    paragraph(storage, tr("Nachrichtenvolumen und lokal geladene Inhalte je Konto und Ordner."));
    actions(storage)("Speicherübersicht", "data", () => mailboxStats(-1));
    const location = document.createElement("div");
    location.className = "data-location";
    const folderTitle = document.createElement("h3");
    folderTitle.innerHTML = icon("folder") + esc(tr("Datenordner"));
    location.append(folderTitle);
    storage.append(location);
    const pathText = paragraph(location, displayPath(state.root), "data-path");
    pathText.dir = "auto";
    if(state.portableLocation) {
      const note=state.portableLocation==="root" ? "Deine Postfachdaten liegen direkt neben der portablen Programmdatei." :
        state.portableLocation==="legacy" ? "Diese portable Ausgabe verwendet deinen bisherigen Unterordner Daten." :
        "Diese portable Ausgabe verwendet den beim Start angegebenen Datenordner.";
      paragraph(location,tr(note),"data-footnote");
      return;
    }
    location.append(button(tr("Datenordner wechseln"), "folder_move", async () => {
      const path = await pick("directory", tr("Leeren Datenordner wählen"));
      if (!path) return;
      confirmBox(tr("Datenordner wechseln"), tr("Beim nächsten Start nach {path} kopieren?", {path: displayPath(path)}), async () => {
        await call("moveData", {path});
        notify(tr("Datenordnerwechsel für den nächsten Start vorgemerkt."));
      }, tr("Übernehmen"));
    }));
  }

  function mailboxPicker(body,choices) {
    const group=body.querySelector(".mailbox-select");
    if(!choices.length){group.remove();return ()=>undefined;}
    const master=group.querySelector(".scope-all input"),count=group.querySelector(".scope-count");
    const inputs=[];
    for(const box of choices){
      const label=document.createElement("label");label.className="scope-item";
      const input=document.createElement("input");input.type="checkbox";input.checked=true;input.value=box.key;
      label.append(input,document.createTextNode(box.key==="0" && box.name==="Lokale Ordner" ? tr("Lokale Ordner") : box.name));group.append(label);inputs.push(input);
    }
    function update(){
      const n=inputs.filter(i=>i.checked).length;
      master.checked=n===inputs.length;master.indeterminate=n>0 && n<inputs.length;
      count.textContent=tr(inputs.length===1?"{selected} von {total} Postfach ausgewählt":"{selected} von {total} Postfächern ausgewählt",
        {selected:I18n.number(n),total:I18n.number(inputs.length)});
      $("#dialog .submit").disabled=!n;
    }
    master.onchange=()=>{for(const input of inputs)input.checked=master.checked;update();};
    for(const input of inputs)input.onchange=update;
    update();
    return ()=>{const keys=inputs.filter(i=>i.checked).map(i=>i.value);if(!keys.length)throw Error(tr("Wähle mindestens ein Postfach."));return keys;};
  }
  function mailboxFields(){return I18n.html('<fieldset class="mailbox-select"><legend>Postfächer</legend><label class="scope-all"><input type="checkbox" checked>Alle Postfächer</label><small class="scope-count" aria-live="polite"></small></fieldset>');}
  async function exportMailboxPsts(){
    const info=await call("pstExportInfo");
    if(!info.available){
      modal(tr("Eine Outlook-Datei je Postfach"),"<p>"+esc(tr("Zum Erstellen und Prüfen der PST-Kopien benötigt Sioni klassisches Outlook für Windows mit einem eingerichteten Profil."))+"</p>");
      return;
    }
    let selection;
    const section=modal(tr("Eine Outlook-Datei je Postfach"),mailboxFields()+
      "<p>"+esc(tr("Wähle den Zielordner. Für jedes ausgewählte Postfach entsteht dort eine eigene PST mit seinen Unterordnern. Du kannst währenddessen weiterarbeiten."))+"</p>"+
      '<p class="dialog-detail" role="status"></p>',async()=>{
        const keys=selection();
        const path=await pick("directory",tr("Zielordner für die Postfachdateien"));
        if(!path)return false;
        formDone();
        const result=await job("exportMailboxes",{format:"pst",perMailbox:true,mailboxes:keys,path},tr("Postfachkopien erstellen"));
        ImportProgress.deliver(()=>showMailboxPsts(result));
      },tr("Zielordner wählen"));
    selection=mailboxPicker(section,info.mailboxes);
    const fields=section.querySelectorAll(".scope-item");
    info.mailboxes.forEach((box,i)=>{
      const amount=I18n.counted(box.count,"{count} Nachricht","{count} Nachrichten");
      const label=document.createElement("small");label.className="scope-count";label.textContent=amount;
      fields[i].append(label);
    });
    const feedback=section.querySelector(".dialog-detail");
    function update(){
      const selected=new Set(Array.from(section.querySelectorAll(".scope-item input:checked"),e=>e.value));
      const boxes=info.mailboxes.filter(b=>selected.has(b.key));
      const available=boxes.reduce((n,b)=>n+b.bytes,0);
      const missing=boxes.reduce((n,b)=>n+b.headers+b.unavailable,0);
      feedback.textContent=tr("Umfang der Originale: {size}",{size:ImportProgress.bytes(available)})+(missing?" · "+tr("{count} Originale sind noch nicht lokal verfügbar.",{count:I18n.number(missing)}):"");
    }
    section.addEventListener("change",update);
    update();
  }
  function showMailboxPsts(result){
    const files=result.files||[],issues=result.issues||[];
    const status=issues.length?"Postfachkopien mit Hinweisen":result.cancelled?"Export angehalten":"Postfachkopien gespeichert";
    const rows=files.map(f=>"<li><strong>"+esc(f.name)+"</strong> · "+
      esc(I18n.counted(f.count,"{count} Nachricht","{count} Nachrichten"))+"<br>"+esc(displayPath(f.path))+"</li>").join("");
    const details=issues.length?"<ul>"+issues.map(e=>"<li>"+esc(I18n.error(e))+"</li>").join("")+"</ul>":"";
    modal(tr(status),(rows?"<ul>"+rows+"</ul>":"<p>"+esc(tr("Es wurde keine neue PST fertiggestellt."))+"</p>")+details);
  }
  async function exportBoxes(){
    const choices=await call("mailboxList");
    let selection;
    const body=modal(I18n.translate("Postfächer exportieren"),mailboxFields()+
      I18n.html('<p>Das Postfachpaket sichert Ordner, Nachrichten, Anhänge und Mail-Favoriten mit ihren Farben. Beim Import kannst du einzelne Postfächer auswählen.</p>'),async()=>{
      const mailboxes=selection();
      const path=await pick("save",tr("Postfachpaket speichern"),["zip"],tr("Sioni_Postfaecher_{date}.zip",{date:localDate(new Date())}));
      if(!path)return false;
      formDone();
      const r=await job("exportMailboxes",{path,mailboxes},I18n.translate("Postfächer exportieren"));
      const count=I18n.counted(r.mailboxes,"{count} Postfach","{count} Postfächer")+" · "+I18n.counted(r.count,"{count} Nachricht","{count} Nachrichten");
      const issues=(r.issues||[]).map(x=>"<li>"+esc(x)+"</li>").join("");
      modal(tr(r.issueCount?"Export mit Hinweisen abgeschlossen":"Postfachpaket gespeichert"),
        '<p>'+count+'</p><p class="dialog-detail">'+esc(displayPath(path))+'</p>'+(r.issueCount?'<p>'+esc(I18n.counted(r.issueCount,"{count} Nachricht konnte nicht exportiert werden.","{count} Nachrichten konnten nicht exportiert werden."))+'</p><ul>'+issues+'</ul>':''));
    },I18n.translate("Speicherort wählen"));
    selection=mailboxPicker(body,choices);$("#dialog .cancel").textContent=I18n.translate("Abbrechen");
  }
  async function connectWithImport(body,args) {
    const dialog=$("#dialog"),submit=$("#dialog .submit"),cancel=$("#dialog .cancel"),close=$("#dialog .close");
    const waiting=document.createElement("p");waiting.id="account-import-progress";waiting.className="dialog-detail";waiting.setAttribute("role","status");
    body.after(waiting);body.inert=true;
    const owner=closingDialog;
    const release=()=>{
      if(closingDialog===owner && dialog.open){body.inert=false;waiting.remove();formDone();}
    };
    window.addEventListener("sioni-account-import-saved",release,{once:true});
    let started=false,cancelled=false,wake;
    const stop=()=>{
      cancelled=true;
      if(started)call("cancel").catch(showError);
      wake?.();
    };
    const escape=e=>{if(closingDialog===owner){e.preventDefault();stop();}};
    cancel.textContent=tr("Abbrechen");cancel.onclick=close.onclick=stop;dialog.addEventListener("cancel",escape);
    let acct;
    try {
      while(state.busy && !cancelled) {
        waiting.textContent=tr("Der Import beginnt nach der laufenden Hintergrundaufgabe.");
        await new Promise(resolve=>{
          wake=()=>{window.removeEventListener("sioni-job-idle",wake);resolve();};
          window.addEventListener("sioni-job-idle",wake,{once:true});
        });
        wake=null;
      }
      if(cancelled)return false;
      started=true;waiting.textContent=tr(args.authorize ? "Schließe die Anmeldung im Browser ab. Danach prüft Sioni die Verbindung zu deinem Postfach." : "Anmeldung beim Mailanbieter wird geprüft …");
      acct=await job("account",args,tr("Kontoverbindung"));
    } finally {
      window.removeEventListener("sioni-account-import-saved",release);
      dialog.removeEventListener("cancel",escape);
      body.inert=false;waiting.remove();
      if(closingDialog===owner){cancel.onclick=close.onclick=formDone;cancel.textContent=tr("Schließen");submit.disabled=false;}
    }
    release();return afterAccountImport(acct,args);
  }
  async function afterAccountImport(acct,args){
    await snap();folders();
    if(state.page==="settings" && !$("#dialog").open)await section("settings");
    const options={...args.initialImport,targetAccount:acct.id};
    const retry=()=>{formDone();return finishImport("import",options,tr("Datenübernahme"));};
    if(acct.initialImportError) {
      ImportProgress.deliver(()=>importProblem(new Error(acct.initialImportError),retry,displayPath(options.path||"")||acct.email,acct.id));
    } else {
      await ImportProgress.deliver(()=>importReport("import",options,tr("Datenübernahme"),acct.initialImportResult));
    }
    if(acct.enabled)await syncMail(false,acct.id);
  }

  function importIntoAccount(acct) {
    const panel=document.createElement("div");
    const heading=tr("Daten für {account} übernehmen",{account:acct.email});
    let choice;
    modal(heading,panel,async()=>{
      const options=choice.read();if(!options)return false;
      const dialog=closingDialog;
      const detached=await choice.beforeImport();
      if(!detached){if(closingDialog!==dialog || !$("#dialog").open)return false;formDone();}
      await finishImport("import",{...options,targetAccount:acct.id},tr("Datenübernahme"));
    },tr("Importieren"));
    $("#dialog .submit").disabled=true;
    choice=AccountImport.chooser(panel,()=>acct.email,()=>acct.protocol,valid=>{$("#dialog .submit").disabled=!valid;},false);
  }

  async function chooseImportFile() {
    const path=await pick("file",tr("Datei importieren"),[...AccountImport.mailFiles,"oft"],"",true);
    if(path) await importPath(path);
  }
  async function chooseMailboxFiles() {
    const paths=await pick("files",tr("Postfachdateien wählen"),["pst","mbox","mbx"]);
    if(!paths?.length) return;
    if(paths.length===1) return importPath(paths[0]);
    try {
      const {mailboxes}=await call("mailImportSources",{paths});
      await importPath("",{kind:"files",name:tr("Postfachdateien"),choices:mailboxes,paths});
    } catch(error) {
      importProblem(error,chooseMailboxFiles,paths.map(displayPath).join("\n"));
    }
  }
  function importProblem(error,retry,source,targetAccount=0) {
    const panel=document.createElement("div");
    panel.className="import-routing";
    const location=document.createElement("p"),reason=document.createElement("p");
    location.className="dialog-detail import-source-path";
    location.textContent=source;
    reason.textContent=I18n.error(error.message || String(error));
    const acct=state.accounts.find(account=>account.id===targetAccount);
    if(acct){const saved=document.createElement("p");saved.textContent=tr("Dein Postfach {account} ist eingerichtet.",{account:acct.email});panel.append(saved);}
    panel.append(location,reason,button(tr("Andere Datei wählen"),"folder",acct?()=>importIntoAccount(acct):chooseImportFile));
    modal(tr("Import nicht abgeschlossen"),panel,retry,tr("Erneut versuchen"));
  }
  async function importPath(path,source={}) {
    if(!source.directory && !source.kind && /\.oft$/i.test(path))return OutlookFiles.preview({path});
    if(!source.directory && !source.kind && /\.(ics|csv|vcf)$/i.test(path))return finishImport("import",{path},I18n.translate("Datenübernahme"));
    if(source.kind!=="pop") {
      try {await ImportRouting.open(path,source);}
      catch(error){importProblem(error,()=>importPath(path,source),source.name||displayPath(path));}
      return;
    }
    const data={mailboxes:source.choices};
    const choices=data.mailboxes;
    const base=(path||"").split(/[\\/]/).filter(Boolean).pop()||I18n.translate("Mailarchiv");
    const proposed=(source.name || (source.directory?base:base.replace(/\.(pst|mbox|mbx|eml|zip)$/i,"")) || I18n.translate("Mailarchiv")).replace(/[\\/]/g," ").slice(0,170);
    let selection;
    const body=modal(source.kind==="pop"?I18n.translate("POP3-Postfächer lokal kopieren"):I18n.translate("Lokales Mailarchiv importieren"),
      '<p class="dialog-detail" id="import-source"></p>'+mailboxFields()+
      fld(tr("Archivname unter „Lokale Ordner“"),"import-name",proposed,"text",'required maxlength="180"')+
      '<p class="dialog-detail" id="import-destination"></p>'+
      select(tr("Wenn eine Mail im Zielordner bereits vorhanden ist"),"duplicate-policy",[["skip",I18n.translate("Duplikate überspringen")],["replace",I18n.translate("Vorhandene Mails ersetzen")]],"skip")+
      '<p class="dialog-detail" id="duplicate-help"></p>',
      async()=>{
        const archive=val("import-name").trim();
        if(!archive || /[\\/\x00-\x1f]/.test(archive))throw Error(tr("Gib einen Archivnamen ohne Schrägstriche oder Steuerzeichen ein."));
        const args={path,paths:source.paths,archive,mailboxes:selection(),source:source.kind,duplicatePolicy:val("duplicate-policy")};
        formDone();
        await finishImport(source.kind==="pop"?"copyPopArchive":"import",args,tr("Mailarchiv übernehmen"));
      },I18n.translate("Importieren"));
    selection=mailboxPicker(body,choices);
    $("#import-source").textContent=source.name||displayPath(path);
    const input=$("#import-name"),dest=$("#import-destination"),policy=$("#duplicate-policy"),hint=$("#duplicate-help");
    function target(){dest.textContent=tr("Ziel: {target}",{target:tr("Lokale Ordner › ")+input.value.trim()});}
    function explain(){hint.textContent=policy.value==="skip"?I18n.translate("Die vorhandene Mail bleibt erhalten."):tr("Nachrichtentext und Anhänge werden aus der Quelle übernommen. Persönliche Zuordnungen bleiben erhalten.");}
    input.addEventListener("input",target);policy.onchange=explain;target();explain();
    $("#dialog .cancel").textContent=I18n.translate("Abbrechen");
  }
  async function finishImport(cmd,args,label){
    let result;
    try {result=await job(cmd,args,label);}
    catch(e){
      await snap();folders();
      if(cmd==="import") ImportProgress.deliver(()=>importProblem(e,()=>{formDone();return finishImport(cmd,args,label);},displayPath(args.path||"")||args.archive,args.targetAccount));
      else showError(e);
      return;
    }
    await snap();folders();
    return ImportProgress.deliver(()=>importReport(cmd,args,label,result));
  }
  async function importReport(cmd,args,label,result){
    const panel=document.createElement("div");panel.className="archive-result";
    function paragraph(text){const p=document.createElement("p");p.textContent=text;panel.append(p);}
    const destinations=result.destinations||[];
    if(!destinations.length && result.root)paragraph(I18n.translate("Lokale Ordner › ")+result.archive);
    const number=I18n.number;
    if(result.merged || result.cleaned)paragraph(tr("Einsortiert {count} · Duplikate zusammengeführt {duplicates}",
      {count:number(result.count),duplicates:number(result.duplicates)}));
    else if(result.assigned)paragraph(tr("Verschoben {count} · Bereits im Ziel vorhanden und im Quellarchiv belassen {duplicates}",
      {count:number(result.count),duplicates:number(result.duplicates)}));
    else {
      const counts=document.createElement("dl");counts.className="import-result-counts";
      for(const [label,value] of [["Neu übernommen",result.count],["Bereits vorhanden",result.duplicates],["Ersetzt",result.replaced],["Vom Virenschutz gesperrt",result.blocked],["Lesefehler",result.readErrors],["Bearbeitete Ordner",result.folders]]){
        const cell=document.createElement("div"),name=document.createElement("dt"),numberEl=document.createElement("dd");
        name.textContent=tr(label);numberEl.textContent=number(value||0);cell.append(name,numberEl);counts.append(cell);
      }
      panel.append(counts);
      if(result.readStatusRestored)paragraph(tr("Lesestatus bei {count} bereits vorhandenen Mails berichtigt.",{count:number(result.readStatusRestored)}));
    }
    if(result.blocked||result.readErrors) {
      const details=document.createElement("details"),title=document.createElement("summary"),items=document.createElement("ol");
      title.textContent=tr("Betroffene Nachrichten anzeigen");details.append(title,items);panel.append(details);
      let cursor=0,loading=false,loaded=false,more;
      function append(row){
        const item=document.createElement("li");
        const reason=I18n.error(row.reason||"");
        item.textContent=[row.folder,row.subject,tr(row.kind==="blocked"?"Vom Virenschutz gesperrt":"Lesefehler"),reason].filter(Boolean).join(" · ");
        items.append(item);
      }
      async function next(){
        if(loading)return;loading=true;
        try{
          const page=await call("importFindings",{run:result.reportId,after:cursor});
          if(!details.isConnected)return;
          if(!loaded)for(const row of result.unlogged||[])append(row);
          loaded=true;
          for(const row of page){append(row);cursor=row.seq;}
          more?.remove();
          if(cursor<(result.blocked+result.readErrors) && page.length===50){
            more=button(tr("Weitere Einträge anzeigen"),"down",next);details.append(more);
          }
        }finally{loading=false;}
      }
      details.ontoggle=wrap(async()=>{if(details.open&&!loaded)await next();});
    }
    if(result.issues?.length){
      const details=document.createElement("details"),title=document.createElement("summary");
      title.textContent=I18n.counted(result.issueCount-(result.blocked||0)-(result.readErrors||0),"{count} Hinweis zur Quelle","{count} Hinweise zur Quelle");details.append(title);
      const list=document.createElement("ul");
      details.open=false;
      const grouped=new Map();
      for(const issue of result.issues)grouped.set(issue,(grouped.get(issue)||0)+1);
      for(const [issue,occurrences] of grouped){
        const li=document.createElement("li"),split=issue.indexOf(" · ");
        li.textContent=split<0?I18n.error(issue):issue.slice(0,split+3)+I18n.error(issue.slice(split+3));
        if(occurrences>1)li.textContent=number(occurrences)+" × "+li.textContent;
        list.append(li);
      }
      paragraph(tr("Einige Einträge brauchen einen weiteren Versuch. Die übrigen sind im Ziel verfügbar."));
      details.append(list);panel.append(details);
    }
    async function viewDestination(account,id){
      const f=state.folders.find(f=>f.id===id);
      if(!f)return;
      const saved=new Set(state.prefs.collapsed_folders||[]);
      for(const key of ["a"+account,"f"+id]){saved.delete(key);saved.add("open:"+key);}
      await setPref("collapsed_folders",[...saved]);formDone();await navigate("mail");await FolderNav.open(f);
    }
    let openTarget=null;
    for(const d of destinations){
      const label=d.account?state.accounts.find(a=>a.id===d.account)?.email:I18n.translate("Lokale Ordner › ")+result.archive;
      if(label){panel.append(button(label,"folder",()=>viewDestination(d.account,d.folder),"import-destination"));openTarget=()=>viewDestination(d.account,d.folder);}
    }
    if(result.duplicates && !result.issueCount)paragraph(tr("Bereits vorhandene Nachrichten wurden nicht nochmals angelegt."));
    if(!destinations.length && result.root)openTarget=()=>viewDestination(0,result.root);
    const onlyBlocked=result.blocked>0 && result.issueCount===result.blocked && !result.cancelled;
    if(onlyBlocked)paragraph(tr("Gesperrte Nachrichten wurden ausgelassen. Die übrigen Einträge sind im Ziel verfügbar."));
    if(cmd==="import" && !onlyBlocked && (result.issueCount || result.cancelled)){
      const retry={...args};
      if(args.source==="files" && result.retrySources?.length){
        retry.mailboxes=result.retrySources;
        if(args.targets)retry.targets=Object.fromEntries(retry.mailboxes.map(key=>[key,args.targets[key]]));
      }
      paragraph(tr("Öffne das Postfach, um die übernommenen Daten zu sehen. Für die ausstehenden Einträge kannst du den Import erneut starten."));
      const acct=state.accounts.find(account=>account.id===args.targetAccount);
      panel.append(button(tr("Andere Datei wählen"),"folder",acct?()=>importIntoAccount(acct):chooseImportFile));
      const again=()=>{formDone();return finishImport(cmd,retry,label);};
      if(openTarget && destinations.length<=1 && (result.count||result.duplicates||result.replaced)){
        panel.append(button(tr("Erneut versuchen"),"refresh",again));
        modal(tr(importResultTitle(result)),panel,openTarget,tr("Ziel öffnen"));
      }else modal(tr(importResultTitle(result)),panel,again,tr("Erneut versuchen"));
    } else {
      modal(tr(result.issueCount?"Import mit Hinweisen abgeschlossen":result.assigned?"Archiv zugeordnet":"Import abgeschlossen"),panel,destinations.length<=1?openTarget:null,
        destinations.some(d=>d.account)?I18n.translate("Postfach öffnen"):I18n.translate("Archiv öffnen"));
    }
  }

  async function exportOther(fmt) {
    const path = await pick(
      "save",
      I18n.translate("Export speichern"),
      [fmt],
      (fmt === "ics" ? I18n.translate("Kalender") : I18n.translate("Kontakte")) + "." + fmt,
    );
    if (path) {
      await job("export", { format: fmt, ids: [], path }, I18n.translate("Export"));
      notify(tr("Export gespeichert."));
    }
  }
  function exportMail(ids) {
    menu(
      ids.length
        ? I18n.translate("Ausgewählte Nachrichten exportieren")
        : I18n.translate("Alle Nachrichten exportieren"),
      [
        [tr("EML-Dateien in einen Ordner"), "folder", () => run("eml")],
        [tr("MBOX-Datei"), "file", () => run("mbox")],
        [tr("Outlook-PST"), "file", () => run("pst")],
      ],
    );
    async function run(fmt) {
      if(fmt==="pst" && !ids.length)return exportMailboxPsts();
      if(!ids.length){
        const choices=await call("mailboxList");let selection;
        const body=modal(tr("Postfächer für den {format}-Export",{format:fmt.toUpperCase()}),mailboxFields()+
          (fmt==="mbox"?I18n.html("<p>Die gewählten Nachrichten werden in einer gemeinsamen MBOX-Datei gespeichert.</p>"):""),async()=>{
            const keys=selection();return save(fmt,keys);
          },tr("Ziel wählen"));
        selection=mailboxPicker(body,choices);$("#dialog .cancel").textContent=I18n.translate("Abbrechen");return;
      }
      return save(fmt);
    }
    async function save(fmt,selectedBoxes) {
      const path =
        fmt === "eml"
          ? await pick("directory", tr("EML-Zielordner wählen"))
          : await pick("save", I18n.translate("Export speichern"), [fmt], tr("Nachrichten") + "." + fmt);
      if (path) {
        if(selectedBoxes)formDone();
        const r = await job(selectedBoxes?"exportMailboxes":"export", { format: fmt, ids, path,mailboxes:selectedBoxes }, I18n.translate("Export"));
        const summary=I18n.counted(r.count,"{count} Nachricht exportiert.","{count} Nachrichten exportiert.");
        if(r.issues?.length)modal(tr("Export mit Hinweisen abgeschlossen"),"<p>"+esc(summary)+"</p><ul>"+r.issues.map(e=>"<li>"+esc(e)+"</li>").join("")+"</ul>");
        else notify(summary);
      } else return false;
    }
  }
  async function archive(restore) {
    const title = restore ? I18n.translate("Sicherung importieren") : I18n.translate("Einrichtung sichern");
    const path = await pick(restore ? "file" : "save", title,
      restore ? ["sionimail", "zip"] : ["sionimail"],
      restore ? "" : "Sioni_Mail_" + localDate(new Date()) + ".sionimail");
    if (!path) return;
    if(!restore){
      const panel=modal(title,'<p class="dialog-detail">'+esc(displayPath(path))+'</p>'+
        check(tr("E-Mails und Anhänge mitsichern"),"archive-mails",true)+
        check("Jahresarchive mitnehmen (nur mit Kennwort)","years22",false)+'<p id="cost22" class="dialog-detail"></p>'+
        check(tr("Sicherung mit Kennwort schützen"),"archive-protect",BackupSchedule.manualProtected())+
        '<p id="archive-local" class="dialog-detail">'+esc(tr(BackupSchedule.hint))+'</p>'+
        '<div id="archive-credentials" hidden>'+fld(tr("Sicherungskennwort"),"archive-pass","","password",'autocomplete="new-password"')+
        fld(tr("Sicherungskennwort wiederholen"),"archive-repeat","","password",'autocomplete="new-password"')+'</div>',
        async()=>{
          const protectedFile=checked("archive-protect");
          const password=protectedFile?val("archive-pass"):"";
          if(protectedFile && !password)throw Error(tr("Bitte ein Kennwort eingeben oder den Kennwortschutz ausschalten."));
          if(protectedFile && password!==val("archive-repeat"))throw Error(tr("Die Sicherungskennwörter stimmen nicht überein."));
          const owner=closingDialog;
          const args={path,password,configuration:!checked("archive-mails"),years22:checked("years22")};
          if(args.years22&&(!password||args.configuration||!estimate22))throw Error("Kennwort und vollständige Sicherung wählen und Platzbedarf prüfen.");
          await BackupSchedule.setManualProtection(protectedFile);
          if(closingDialog!==owner || !$("#dialog").open)return false;
          formDone();BackupSchedule.launch("exportProfile",args,path).catch(()=>{});
        },tr("Sichern"));
      let estimate22=false;
      const years=panel.querySelector("#years22"),cost=panel.querySelector("#cost22");
      years.onchange=wrap(async()=>{
        estimate22=false;cost.textContent="";if(!years.checked)return;
        cost.textContent="Platzbedarf wird ermittelt …";
        const v=await call("studio16",{op:"estimate22"});
        if(!years.checked)return;
        estimate22=v.count>0;cost.textContent=v.count?v.count+" Archivdateien · zusätzlich "+Math.ceil(v.bytes/1048576)+" MiB vor Kompression. Am Ziel muss der Ordner Jahresarchiv frei sein.":"Keine registrierten Archive."
      });
      const protect=panel.querySelector("#archive-protect");
      const showPasswordFields=()=>{panel.querySelector("#archive-credentials").hidden=!protect.checked;panel.querySelector("#archive-local").hidden=protect.checked;};
      protect.onchange=showPasswordFields;showPasswordFields();
      return;
    }
    let protectedFile = false;
    function retryDialog(error) {
      const panel = document.createElement("div");
      panel.className = "backup-summary";
      const reason = document.createElement("p");
      reason.textContent = error.message;
      panel.append(reason, button(tr("Andere Datei wählen"), "folder", () => { formDone(); return archive(true); }));
      return modal(tr(error.message === tr("Abgebrochen.") ? "Import angehalten" : "Import nicht abgeschlossen"),
        panel, () => { formDone(); return confirmImport(); }, tr("Erneut versuchen"));
    }
    function confirmImport() {
      const body = '<p class="dialog-detail">' + esc(displayPath(path)) + '</p>' +
        '<p>' + esc(tr("Sioni übernimmt die Sicherung und öffnet anschließend das wiederhergestellte Profil. Dein bisheriger Datenstand bleibt im Sicherheitsordner erhalten.")) + '</p>' +
        '<p class="dialog-detail">' + esc(tr("Eine reine Einrichtungssicherung enthält keine E-Mails.")) + '</p>' +
        (protectedFile ? fld(tr("Sicherungskennwort"), "archive-pass", "", "password", 'required autocomplete="off"') :
          '<p class="dialog-detail">' + esc(tr("Neue Sicherungen übernehmen auch die gespeicherten Postfachanmeldungen. Bei älteren Sicherungen ohne Kennwort können diese auf dem neuen Gerät fehlen.")) + '</p>');
      return modal(title, body, async () => {
        const password = protectedFile ? val("archive-pass") : "";
        formDone();
        try {
          await job("restore", {path, password}, title);
        } catch (error) {
          return ImportProgress.deliver(() => retryDialog(error));
        }
        return ImportProgress.openRestored();
      }, tr("Importieren"));
    }
    try {
      protectedFile = await call("backupProtection", {path});
    } catch (error) {
      return modal(title, "<p>" + esc(error.message) + "</p>", () => { formDone(); return archive(true); }, tr("Andere Datei wählen"));
    }
    return confirmImport();
  }
  function folderLabel(folder) {
    if (!folder) return I18n.translate("Zielordner fehlt");
    const account = state.accounts.find((a) => a.id === folder.account_id);
    return (account?.email || I18n.translate("Lokal")) + " / " + folder.name;
  }
  const followChoices = I18n.table(() => ([
    ...Workflows.presets,
    ["done", I18n.translate("Als erledigt markieren")],
    ["reopen", I18n.translate("Wieder öffnen")],
    ["clear", I18n.translate("Nachverfolgung entfernen")],
  ]));
  function stepDescription(a) {
    if(a.chain14?.length)return Mail14.describe(a);
    const labels = [];
    if(a.favorite14!=null)labels.push(tr(a.favorite14?"Zu Favoriten":"Aus Favoriten entfernen"));
    if (a.read != null) labels.push(a.read ? I18n.translate("Als gelesen") : I18n.translate("Als ungelesen"));
    if (a.star != null)
      labels.push(a.star ? tr("Markieren") : tr("Markierung entfernen"));
    if (a.category != null)
      labels.push(
        a.category ? I18n.translate("Kategorie ") + a.category : I18n.translate("Kategorie entfernen"),
      );
    if (a.followup)
      labels.push(
        I18n.translate("Nachverfolgung · ") +
          (followChoices.find(([k]) => k === a.followup)?.[1] || ""),
      );
    if (a.destination === "archive") labels.push(I18n.translate("Archivieren"));
    else if (a.destination === "inbox") labels.push(I18n.translate("In den Posteingang"));
    else if (a.destination?.folder)
      labels.push(
        folderLabel(state.folders.find((f) => f.id === a.destination.folder)),
      );
    return labels.join(" · ");
  }
  async function quickStepList(view, refresh) {
    const steps = await call("quickSteps");
    if (!view.isConnected) return;
    view.append(
      button(
        I18n.translate("Schnellschritt erstellen"),
        "plus",
        () => stepEditor(null, refresh),
        "primary",
      ),
    );
    view.append(button(tr("Aktionskette erstellen"),"plus",()=>Mail14.chain(null,refresh)));
    for (const step of steps) {
      entry(view, Workflows.stepName(step), stepDescription(step.actions), [
        [I18n.translate("Bearbeiten"), "edit", () => step.actions.chain14?.length?Mail14.chain(step,refresh):stepEditor(step, refresh)],
        [tr("Duplizieren"),"copy",()=>Mail14.chain({...step,id:0,name:step.name+" (Kopie)",actions:{...step.actions,key14:""}},refresh)],
        [tr("Als Aktionskette bearbeiten"),"rules",()=>Mail14.chain(step,refresh)],
        [
          I18n.translate("Entfernen"),
          "trash",
          () =>
            confirmBox(
              I18n.translate("Schnellschritt entfernen"),
              tr("„{title}“ löschen?", {title:Workflows.stepName(step)}),
              async () => {
                await call("deleteQuickStep", { id: step.id });
                await refresh();
              },
              I18n.translate("Entfernen"),
            ),
        ],
      ]);
    }
  }
  async function manageSteps() {
    if (mode === "main") {
      state.settingsTab = "Schnellschritte";
      return navigate("settings");
    }
    const body = modal(I18n.translate("Schnellschritte verwalten"), "");
    await quickStepList(body, manageSteps);
  }
  function stepEditor(step, refresh) {
    const a = step?.actions || {};
    const originalLabel = step ? Workflows.stepName(step) : "";
    const keep = ["", I18n.translate("Beibehalten")];
    const boolSelect = (value) => (value == null ? "" : String(value));
    const stringBool = (id) => (val(id) === "" ? null : val(id) === "true");
    const names = [
      ...new Set([...cats(), ...(a.category ? [a.category] : [])]),
    ];
    const folders = state.folders.map((f) => [
      "folder:" + f.id,
      folderLabel(f),
    ]);
    const currentDest = a.destination?.folder
      ? "folder:" + a.destination.folder
      : a.destination || "";
    if (a.destination?.folder && !folders.some(([id]) => id === currentDest)) {
      folders.push([currentDest, I18n.translate("Zielordner fehlt · bitte neu wählen")]);
    }
    modal(
      step ? I18n.translate("Schnellschritt bearbeiten") : I18n.translate("Schnellschritt erstellen"),
      fld(
        I18n.translate("Name"),
        "step-name",
        originalLabel,
        "text",
        'required maxlength="80"',
      ) +
        '<div class="fields2">' +
        select(
          I18n.translate("Lesestatus"),
          "step-read",
          [
            keep,
            ["true", I18n.translate("Bereits geöffnete Mails als gelesen markieren")],
            ["false", I18n.translate("Als ungelesen markieren")],
          ],
          boolSelect(a.read),
        ) +
        select(
          tr("Markierung"),
          "step-star",
          [keep, ["true", I18n.translate("Hinzufügen")], ["false", I18n.translate("Entfernen")]],
          boolSelect(a.star),
        ) +select(tr("Mail-Favorit"),"step-favorite",[keep,["true",tr("Hinzufügen")],["false",tr("Entfernen")]],boolSelect(a.favorite14))+
        "</div>" +
        select(
          I18n.translate("Kategorie"),
          "step-category",
          [
            keep,
            ["remove", I18n.translate("Kategorie entfernen")],
            ...names.map((n) => ["cat:" + n, n]),
          ],
          a.category == null
            ? ""
            : a.category === ""
              ? "remove"
              : "cat:" + a.category,
        ) +
        select(
          I18n.translate("Nachverfolgung"),
          "step-follow",
          [keep, ...followChoices],
          a.followup || "",
        ) +
        select(
          I18n.translate("Zielordner"),
          "step-folder",
          [
            keep,
            ["archive", I18n.translate("Archiv des jeweiligen Kontos")],
            ["inbox", I18n.translate("Posteingang des jeweiligen Kontos")],
            ...folders,
          ],
          currentDest,
        ),
      async () => {
        const category = val("step-category"),
          dest = val("step-folder");
        const actions = {
          read: stringBool("step-read"),
          star: stringBool("step-star"),favorite14:stringBool("step-favorite"),key14:a.key14||null,
          category:
            category === ""
              ? null
              : category === "remove"
                ? ""
                : category.slice(4),
          followup: val("step-follow") || null,
          destination: dest.startsWith("folder:")
            ? { folder: Number(dest.slice(7)) }
            : dest || null,
        };
        await call("saveQuickStep", {
          data: { id: step?.id || 0, name: step && val("step-name") === originalLabel ? step.name : val("step-name"), actions },
        });
        await refresh();
        notify(I18n.translate("Schnellschritt gespeichert."));
      },
    );
  }
  async function reviewServerReads(account) {
    const panel=document.createElement("div"), note=document.createElement("p");
    note.textContent=I18n.translate("Hier stehen frühere automatische Gelesen-Markierungen ohne aufgezeichnetes Öffnen. Wähle die Mails, die wieder ungelesen sein sollen.");
    const owners=[[-1,I18n.translate("Alle Postfächer")],...state.accounts.map(a=>[a.id,a.email]),[0,I18n.translate("Lokale Ordner")]];
    panel.insertAdjacentHTML("afterbegin",select(I18n.translate("Postfach"),"read-review-account",owners,account?.id??-1));
    const owner=panel.querySelector("#read-review-account");
    panel.append(note);
    panel.insertAdjacentHTML("beforeend",select("Markierung erfasst", "read-review-period", [
      [1,I18n.translate("Heute")], [7,I18n.translate("Letzte 7 Tage")], [30,I18n.translate("Letzte 30 Tage")], [0,I18n.translate("Gesamter Zeitraum")]
    ],1));
    const rows=document.createElement("div"), footer=document.createElement("div");
    const status=document.createElement("small");
    status.setAttribute("aria-live","polite");
    const picked=new Map();
    const period=panel.querySelector("#read-review-period");
    let generation=0, cursor=null;
    const more=button(I18n.translate("Weitere anzeigen"),"chevron_down",()=>load(false));
    footer.className="toolrow";footer.append(more,status);panel.append(rows,footer);
    modal(I18n.translate("Frühere Gelesen-Markierungen"),panel,async()=>{
      const count=await call("restoreServerReads",{id:Number(owner.value),items:[...picked.values()]});
      notify(count===1 ? I18n.translate("Eine Mail ist in Sioni wieder ungelesen.") : count+I18n.translate(" Mails auf diesem Gerät auf ungelesen gesetzt."));
    },I18n.translate("Auswahl auf ungelesen setzen"));
    const submit=$("#dialog .submit");
    function selection(){
      status.textContent=picked.size ? picked.size+I18n.translate(" ausgewählt") : "";
      submit.disabled=!picked.size;
    }
    async function load(reset){
      const request=++generation;
      if(reset){cursor=null;rows.replaceChildren();picked.clear();selection();}
      more.hidden=true;
      rows.setAttribute("aria-busy","true");
      try{
        const page=await call("recentServerReads",{id:Number(owner.value),days:Number(period.value),after:cursor});
        if(request!==generation || !panel.isConnected)return;
        if(reset && !page.length)rows.textContent=I18n.translate("Für diesen Zeitraum sind keine passenden Markierungen aufgezeichnet.");
        for(const row of page.slice(0,100)){
          const label=document.createElement("label"),input=document.createElement("input");
          label.className="check read-review-item";input.type="checkbox";
          label.append(input,document.createTextNode([row.sender_name || row.sender,row.subject || I18n.translate("(Ohne Betreff)"),row.mailbox || I18n.translate("Lokale Ordner"),dateTime(row.date)].filter(Boolean).join(" · ")));
          input.onchange=()=>{
            if(input.checked)picked.set(row.id,{id:row.id,read_revision:row.read_revision});
            else picked.delete(row.id);
            selection();
          };
          rows.append(label);cursor={at:row.read_origin_at,id:row.id};
        }
        more.hidden=page.length<=100;
      }finally{if(request===generation)rows.removeAttribute("aria-busy");}
    }
    period.onchange=owner.onchange=wrap(()=>load(true));
    selection();await load(true);
  }
  // The navigation owns no form values. Switching layouts only moves the live pane.
  function counterSettings(panel) {
    const grid=document.createElement("div"), preview=document.createElement("div");
    grid.className="pref-counts";preview.className="pref-sample";
    const choices=[["all","Alle","29.515"],["unread","Ungelesen","3"],["starred","Markiert","1"],["spam","Spam","2"]];
    const boxes=new Map();
    function refresh(){
      const prefs={spam:true,...state.prefs.options134};
      preview.replaceChildren();
      for(const [key,name,count] of choices){
        const box=boxes.get(key);
        box.checked=!!prefs[key];box.disabled=false;
        const span=document.createElement("span");
        span.textContent=tr(name)+(box.checked?" "+count:"");
        preview.append(span);
      }
    }
    for(const [key,name] of choices){
      const label=document.createElement("label"),box=document.createElement("input");
      box.type="checkbox";box.id="count137-"+key;boxes.set(key,box);
      label.append(tr(name),box);grid.append(label);
      box.onchange=wrap(async()=>{
        for(const input of boxes.values())input.disabled=true;
        try{await setPref("options134",{spam:true,...state.prefs.options134,[key]:box.checked});}
        finally{refresh();}
      });
    }
    const more=button(tr("Zähler und Autokorrektur"),"settings",()=>{
      Daily132.options();
      document.querySelector("dialog[open]")?.addEventListener("close",refresh,{once:true});
    });
    const sample=document.createElement("strong");sample.textContent=tr("Vorschau mit Beispielzahlen");
    panel.append(grid,document.createElement("br"),sample,preview,more);
    refresh();
  }

  let settingsLeaf = "Sprache";
  function settingsIndex() {
    const pages = [];
    function add(category, glyph, entries) {
      for (const [name, tab, topic, words=""] of entries) {
        pages.push({category,glyph,name,tab:tab||"Allgemein",topic:topic||"beginn",words});
      }
    }
    add("Allgemein","rules",[
      ["Sprache"],["Fenster und Start",null,null,"Startverhalten Taskleiste Papierkorb Spamordner Monitor"],
      ...(!state.prefs.demo_mode ? [["Profile"]] : []),["Updates","Updates","updates","Version"]]);
    add("Darstellung","layout",[
      ["Erscheinungsbild",null,null,"Design Theme Farbschema Vorschautext Lesebereich"],
      ["Ordneransicht",null,null,"Alle Ordner Seitenleiste Ordnerfilter Zuletzt aktiv"],
      ["Nachrichtenzähler",null,null,"Alle Ungelesen Markiert Spam Autokorrektur Anzahl"],
      ["Favoriten in der Nachrichtenliste",null,null,"Farbe Betreff Streifen"],["Kategorien"]]);
    add("Konten und Synchronisierung","mail",[
      ["Konten","Konten","konto","IMAP POP3 SMTP Standard-Absender Microsoft 365 Passwort Postfach"],
      ["Synchronisierung",null,"abruf","Intervall Abruf Lesebereich"],
      ...(state.accounts.some(a=>a.enabled&&!a.restore_pending)&&!state.prefs.demo_mode?[["Offlinezugriff",null,"abruf","Anhänge herunterladen"]]:[])]);
    add("Lesen und Organisieren","folder",[
      ["Lesestatus",null,null,"gelesen ungelesen"],["Suche"],["Wischgesten"],
      ["Regeln","Regeln","regeln"],["Schnellschritte","Schnellschritte","schnell"]]);
    add("Schreiben und Senden","edit",[
      ["Versand",null,null,"Senden rückgängig Format Anhänge Phishing Kontakte"],["Schreibhilfe",null,null,"Wörterbuch Rechtschreibung"],
      ["Signaturen","Signaturen","signatur"],["Vorlagen","Vorlagen","vorlagen","Outlook OFT"]]);
    add("Benachrichtigungen","bell",[["Desktop-Hinweise für neue E-Mails",null,null,"Toast Benachrichtigung Dauer"]]);
    add("Kalender und Aufgaben","calendar",[["Erinnerungen und Teilnahmeantworten",null,null,"Geburtstag Ton Termine"],["Onlinebesprechungen"]]);
    add("Kontakte und Adressbücher","contacts",[["Kalender & Adressbücher","Kalender & Adressbücher","dav","CardDAV CalDAV Kontakte Kalender"]]);
    add("Sicherheit und Datenschutz","shield",[
      ["Passwortschutz","Passwortschutz","appsperre","Sperre 2FA Passwort"],
      ["Spamfilter","Spamfilter","schutz","Phishing Virenschutz Zusatzfilter Anhänge"],
      ["Absender und Domains","Absender und Domains","spam","Sichere gesperrte"],
      ["Bilder","Bilder","bilder","Bildfreigabe Absender externe Bilder"],
      ["OpenPGP","OpenPGP","schluessel","Schlüssel Verschlüsselung"],["S/MIME","S/MIME","smime","Zertifikate Verschlüsselung"]]);
    add("Daten und Sicherung","data",[["Sicherung und Gerätewechsel","backup137",null,"Import Export Backup Automatische Sicherungen"]]);
    return pages;
  }

  async function settings(view) {
    const pages=settingsIndex();
    let active=pages.find(p=>p.tab===state.settingsTab && p.name===settingsLeaf)
      || pages.find(p=>p.tab===state.settingsTab) || pages[0];
    const tab=state.settingsTab=active.tab;
    settingsLeaf=active.name;
    DesktopOptions.viewChanged();
    const make=(tag,cls)=>Object.assign(document.createElement(tag),{className:cls});
    const header=view.querySelector(".section-header");
    const finder=make("div","pref-find"), search=make("input",""), results=make("div","pref-results");
    search.type="search";search.placeholder=search.ariaLabel=tr("Einstellungen durchsuchen");
    results.hidden=true;finder.append(search,results);
    const caption=make("label","pref-mode"), picker=make("select","");
    for(const [i,name] of ["Dreispaltig","Aufklappbare Gruppen","Baumansicht","Unterregister"].entries()){
      const code="ABCD"[i]; picker.add(new Option(code+" · "+tr(name),code));
    }
    picker.value=["A","B","C","D"].includes(state.prefs.settings_layout)?state.prefs.settings_layout:"D";
    caption.append(tr("Ansicht"),picker);header.append(finder,caption);
    const layout=make("div","settings-layout pref-grid"), nav=make("nav","pref-nav"),
      sub=make("nav","pref-sub"), pane=make("div","settings-pane"),
      title=make("div","settings-title");
    nav.ariaLabel=tr("Einstellungsbereiche");sub.ariaLabel=tr("Einstellungsbereich wählen");
    pane.append(title);layout.append(nav,sub,pane);view.append(layout);
    // Keep the shell, search field and group buttons mounted for the whole visit.
    const groups=new Map(), branch=make("div","pref-branch");
    let folded=false, treeClosed=false, renderedMode="", renderedCategory="";
    let current=null, general=null, cards=new Map(), currentCard=null;
    const pending=make("div","pref-loading");
    pending.setAttribute("role","status");pending.textContent=tr("Wird geladen …");
    pending.hidden=true;pane.append(pending);
    for(const p of pages){
      if(!groups.has(p.category)){
        const buttonNode=button(tr(p.category),p.glyph,()=>{
          if(active.category!==p.category)return go(p);
          if(picker.value==="C"){
            treeClosed=!treeClosed;
            paint();
          }else if(folded){folded=false;paint();}
        });
        nav.append(buttonNode);
        groups.set(p.category,{buttonNode,glyph:p.glyph,children:[]});
      }
      groups.get(p.category).children.push(p);
      p.node=button(tr(p.name),"",()=>{
        if(p===active&&picker.value==="B"){
          folded=!folded;paint();return;
        }
        return go(p);
      });
      p.node.dataset.leaf=p.name;
    }
    function glyph(node,name){
      if(node.dataset.glyph===name)return;
      node.dataset.glyph=name;
      node.querySelector(".ico")?.remove();
      if(name)node.insertAdjacentHTML("afterbegin",icon(name));
    }
    function reveal(scroller,node){
      const box=scroller.getBoundingClientRect(),r=node.getBoundingClientRect();
      if(r.top<box.top)scroller.scrollTop+=r.top-box.top-4;
      else if(r.bottom>box.bottom)scroller.scrollTop+=r.bottom-box.bottom+4;
    }
    function paint(reset=false){
      const mode=picker.value, changed=mode!==renderedMode, groupChanged=renderedCategory!==active.category;
      // Read the old scroll owner before changing grid tracks or moving the pane.
      let offset=0;
      if(changed&&!reset&&!pane.hidden&&renderedMode){
        offset=renderedMode==="B"?Math.max(0,sub.getBoundingClientRect().top-pane.getBoundingClientRect().top):pane.scrollTop;
      }
      if(changed||groupChanged){
        layout.dataset.mode=mode;
        if(pane.parentNode===sub)layout.append(pane);
        branch.remove();sub.replaceChildren();branch.replaceChildren();
        for(const [name,g] of groups){
          const selected=name===active.category;
          g.buttonNode.classList.toggle("current",selected);
          glyph(g.buttonNode,mode==="C"?(selected?"chevron_down":"chevron_right"):g.glyph);
          if(mode==="C")g.buttonNode.setAttribute("aria-expanded",String(selected));
          else g.buttonNode.removeAttribute("aria-expanded");
          if(!selected)continue;
          if(mode==="C")g.buttonNode.after(branch);
          for(const p of g.children)(mode==="C"?branch:sub).append(p.node);
        }
      }
      const g=groups.get(active.category);
      if(mode==="C"){
        branch.hidden=treeClosed;
        g.buttonNode.setAttribute("aria-expanded",String(!treeClosed));
        glyph(g.buttonNode,treeClosed?"chevron_right":"chevron_down");
      }
      for(const p of g.children){
        const selected=p===active;
        if(selected)p.node.setAttribute("aria-current","page");
        else p.node.removeAttribute("aria-current");
        glyph(p.node,mode==="B"?(selected&&!folded?"chevron_down":"chevron_right"):"");
        if(mode==="B")p.node.setAttribute("aria-expanded",String(selected&&!folded));
        else p.node.removeAttribute("aria-expanded");
      }
      if(mode==="B"&&active.node.nextElementSibling!==pane)active.node.after(pane);
      pane.hidden=mode==="B"&&folded;
      if(changed||reset){
        if(mode==="B"){
          pane.scrollTop=0;
          if(offset>0)sub.scrollTop+=pane.getBoundingClientRect().top-sub.getBoundingClientRect().top+offset;
          else if(active.node.getBoundingClientRect().bottom>sub.getBoundingClientRect().top+sub.clientHeight/2)
            sub.scrollTop+=active.node.getBoundingClientRect().top-sub.getBoundingClientRect().top-6;
        }else pane.scrollTop=offset;
      }
      if(mode==="C")reveal(nav,treeClosed?g.buttonNode:active.node);
      else {
        if(changed||groupChanged)reveal(nav,g.buttonNode);
        if(!offset)reveal(sub,active.node);
      }
      renderedMode=mode;renderedCategory=active.category;
    }

    async function present(){
      const page=active;
      const h=make("h2","");
      h.textContent=tr(page.name==="Spamfilter"?"Spam- und Phishingschutz":page.name);
      title.replaceChildren(h,button(tr("Hilfe zu diesem Bereich"),"help",()=>help(page.topic),"context-help"));
      const common=page.tab==="Allgemein";
      const target=common&&general?general:make("div","settings-content");
      const fresh=target!==general;
      if(target!==current){
        current?.remove();current=target;
        pending.hidden=true;pane.insertBefore(target,pending);
      }
      target.dataset.icon=page.glyph;
      if(common){
        if(fresh){
          // General forms are created synchronously; offline counts are requested on demand.
          await settingsBody(target,page.tab,state.prefs);
          if(!target.isConnected)return;
          general=target;
          for(const card of target.children){
            const heading=card.querySelector("h3")?.textContent.trim();
            const match=pages.find(p=>p.tab===page.tab&&tr(p.name)===heading);
            card.dataset.page=match?.name||"Sprache";
            cards.set(card.dataset.page,card);
            card.hidden=true;
            if(match)match.words+=" "+[...card.querySelectorAll("label,button")].map(e=>e.textContent).join(" ");
          }
        }
        if(currentCard)currentCard.hidden=true;
        currentCard=cards.get(page.name);
        if(currentCard)currentCard.hidden=false;
      }
      paint(true);
      if(common){
        if(currentCard?.loadOffline){
          const load=currentCard.loadOffline;
          delete currentCard.loadOffline;
          await load();
        }
        return;
      }
      if(page.tab==="backup137"){
        group(target,tr(page.name)).append(button(tr("Einrichtung sichern"),"download",()=>archive(false)),
          button(tr("Datenschutz und Verschlüsselung"),"lock",Work19.protection),
          button(tr("Sicherung importieren"),"restore",()=>archive(true)),
          button(tr("Automatische Sicherungen"),"clock",()=>BackupSchedule.settings()),
          button(tr("Daten"),"data",()=>navigate("data")));
        return;
      }
      // Only the active response may alter loading state or report an error.
      const timer=setTimeout(()=>{if(target.isConnected)pending.hidden=false;},120);
      target.setAttribute("aria-busy","true");
      try {await settingsBody(target,page.tab,state.prefs);}
      catch(error){if(target.isConnected)throw error;}
      finally {
        clearTimeout(timer);
        target.removeAttribute("aria-busy");
        if(current===target)pending.hidden=true;
      }
    }
    function go(p){
      results.hidden=true;search.value="";
      const same=p===active;
      folded=false;treeClosed=false;
      if(same){paint();return;}
      active=p;settingsLeaf=p.name;state.settingsTab=p.tab;
      DesktopOptions.viewChanged();
      return present();
    }
    // Preserve keyboard focus while serialising writes. Skip superseded requests.
    let saving=false, saved=picker.value;
    picker.onchange=wrap(async()=>{
      folded=false;treeClosed=false;paint();
      if(saving)return;
      saving=true;
      try{
        while(saved!==picker.value){
          const next=picker.value;
          try{await setPref("settings_layout",next);saved=next;}
          catch(error){
            if(picker.value!==next)continue;
            picker.value=saved;paint();throw error;
          }
        }
      }finally{saving=false;}
    });
    const normalize=s=>s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g,"").replace(/ß/g,"ss");
    function find(){
      const q=normalize(search.value.trim());
      results.replaceChildren();results.hidden=!q;
      if(!q)return;
      for(const p of pages){
        const text=normalize([tr(p.category),tr(p.name),p.name,p.words].join(" "));
        if(q.split(/\s+/).every(word=>text.includes(word)))
          results.append(button(tr(p.category)+" › "+tr(p.name),p.glyph,()=>go(p)));
      }
      if(!results.children.length)results.textContent=tr("Keine Treffer");
    }
    search.oninput=search.onfocus=find;
    finder.onfocusout=e=>{if(!finder.contains(e.relatedTarget))results.hidden=true;};
    finder.onkeydown=e=>{
      if(e.key==="Escape"){search.value="";results.hidden=true;e.stopPropagation();search.focus();}
      if(e.key==="Enter"&&e.target===search){e.preventDefault();results.firstElementChild?.click();}
      if(e.key==="ArrowDown"||e.key==="ArrowUp"){
        e.preventDefault();
        (e.target===search?results.firstElementChild:e.key==="ArrowDown"?e.target.nextElementSibling:e.target.previousElementSibling||search)?.focus();
      }
    };
    return present();
  }

  async function settingsBody(view,label,p) {
    if (label === "Updates") {
      AppUpdates.settings(view,group);
      if (typeof Profiles !== "undefined") group(view,tr("Version") + " " + state.version,"","info").append(Profiles.newsButton());
      return;
    }
    if (label === "Absender und Domains") return SenderDirectory.render(view);
    if (label === "Passwortschutz") return AppLock.settings(view,group);
    if (label === "S/MIME") return MailSecurity.smimeSettings(view,group);
    if (label === "OpenPGP") return MailSecurity.settings(view, group);
    if (label === "Kalender & Adressbücher") return collectionSettings(view);
    if (label === "Allgemein") {
      const language = group(view, I18n.translate("Sprache"));
      const counters=group(view,tr("Nachrichtenzähler"));
      counterSettings(counters);
      const folderView=group(view,tr("Ordneransicht"),tr("Ohne die Auswahl zeigt die Seitenleiste alle Ordner."),"folder");
      const row=document.createElement("label"),box=document.createElement("input");
      row.className="check";box.type="checkbox";box.id="folderPicker291";
      box.checked=state.prefs.options134?.folderPicker291===true;
      row.append(box,tr("Auswahl „Alle Ordner“ in der Seitenleiste anzeigen"));
      folderView.append(row);
      box.onchange=wrap(async()=>{
        box.disabled=true;
        try{
          await setPref("options134",{spam:true,...state.prefs.options134,folderPicker291:box.checked});
          if(!box.checked)sessionStorage.removeItem("folderMode27");
          folders();
        }finally{box.checked=state.prefs.options134?.folderPicker291===true;box.disabled=false}
      });
      I18n.chooser(language, async code => {
        const settings = [...view.querySelectorAll("input[id],select[id],textarea[id]")]
          .filter(el => el.id !== "ui-language" && !["password","file"].includes(el.type))
          .map(el => [el.id, el.value, el.checked]);
        const colours = [...view.querySelectorAll(".category-swatches input[type=color]")].map(el=>[el.parentElement.textContent,el.value]);
        const scrollPane = document.querySelector(".settings-pane");
        const scroll = scrollPane?.scrollTop || 0;
        const pack = await call("setting",{key:"ui_language",value:code});
        state.prefs.ui_language=code;
        const oldReady=tr("Bereit"), oldTitle=state.title;
        const selectedFolder=!state.searchActive && state.folders.find(f=>f.id===state.folder);
        let source="";
        if(!state.searchActive && !state.category && !state.filters.favorite_label && !state.folder){
          const names = ["Posteingang","Markierte E-Mails","Nachverfolgung","Entwürfe","Postausgang","Gesendet","Zurückgestellt","Archiv","Spam","Papierkorb","Alle Posteingänge","Alle Mail-Favoriten","Mails mit Anhang"];
          source=names.find(name=>tr(name)===oldTitle)||"";
        }
        if(!I18n.apply(pack))return;
        if(state.info===oldReady)state.info=tr("Bereit");
        if(selectedFolder)state.title=FolderNav.label(selectedFolder,true);
        else if(source)state.title=tr(source);
        shell();
        $("#search").value=state.query;
        await navigate("settings");
        for(const [id,value,checked] of settings){
          const field=document.getElementById(id);
          if(field){field.value=value;if(field.type==="checkbox"||field.type==="radio")field.checked=checked;}
        }
        const categories=document.getElementById("categories");
        if(categories){categories.dispatchEvent(new Event("input"));for(const field of view.ownerDocument.querySelectorAll(".category-swatches input[type=color]")){
          const color=colours.find(([label])=>label===field.parentElement.textContent);
          if(color){field.value=color[1];field.dispatchEvent(new Event("input"));}
        }}
        const pane=document.querySelector(".settings-pane");
        if(pane)pane.scrollTop=scroll;
        document.getElementById("ui-language")?.focus({preventScroll:true});
      });
      if (typeof Profiles !== "undefined" && !p.demo_mode) Profiles.settings(group(view,tr("Profile"),"","contacts"));
      const appearance = group(view, I18n.translate("Erscheinungsbild"));
      Appearance.choices(appearance, value => setPref("ui_theme", value));
      appearance.insertAdjacentHTML("beforeend", check(I18n.translate("Vorschautext unter dem Betreff anzeigen"),
        "g-mail-preview", p.mail_preview_text !== false));
      const preview = appearance.querySelector("#g-mail-preview");
      preview.onchange = wrap(async () => {
        preview.disabled = true;
        try {
          await setPref("mail_preview_text", preview.checked);
          if ($(".messages .rows")) drawRows();
        } finally {
          preview.checked = state.prefs.mail_preview_text !== false;
          preview.disabled = false;
        }
      });
      appearance.insertAdjacentHTML("beforeend",check(tr("Direkt im Lesebereich antworten"),"g-inline-reply",p.inline_reply!==false));
      const inlineToggle=appearance.querySelector("#g-inline-reply");
      inlineToggle.onchange=wrap(async()=>{
        inlineToggle.disabled=true;
        try {await setPref("inline_reply",inlineToggle.checked);}
        finally {inlineToggle.checked=state.prefs.inline_reply!==false;inlineToggle.disabled=false;}
      });
      DesktopOptions.settings(view,group,setPref);
      const g = group(view, I18n.translate("Synchronisierung"));
      g.insertAdjacentHTML(
        "beforeend",
        check(
          I18n.translate("Postfächer automatisch abrufen"),
          "g-sync",
          p.sync_enabled !== false,
        ) +
          fld(
            I18n.translate("Intervall in Minuten"),
            "g-min",
            p.sync_minutes || 5,
            "number",
            'min="1" max="120"',
          ) +
          check(
            I18n.translate("Nachrichten und freigegebene Bilder für den Offlinezugriff speichern"),
            "g-off",
            p.offline_bodies,
          ) +
          check(
            I18n.translate("Lesebereich anzeigen"),
            "g-pane",
            p.reading_pane_enabled !== false,
          ),
      );
      g.append(
        button(
          I18n.translate("Speichern"),
          "check",
          async () => {
            await setPref("sync_enabled", checked("g-sync"));
            await setPref(
              "sync_minutes",
              Math.max(1, Math.min(120, +val("g-min") || 5)),
            );
            await setPref("offline_bodies", checked("g-off"));
            await setPref("reading_pane_enabled", checked("g-pane"));
            notify(I18n.translate("Einstellungen gespeichert."));
          },
          "primary",
        ),
      );
      if (typeof MailFocus!=="undefined") MailFocus.settings(g,check,setPref);
      const offlineAccounts = state.accounts.filter(a=>a.enabled && !a.restore_pending);
      if (offlineAccounts.length && !p.demo_mode) {
        const panel = group(view, tr("Offlinezugriff"),
          tr("Nachrichten mit Anhängen einmalig oder automatisch herunterladen. Spam und Papierkorb bleiben ausgenommen. Bereits gespeicherte Inhalte bleiben erhalten."), "download");
        const selected = offlineAccounts.find(a=>a.id===state.account) || offlineAccounts[0];
        panel.loadOffline=()=>offlinePicker(panel,offlineAccounts,selected);
      }
      const reading = group(view, I18n.translate("Lesestatus"));
      reading.insertAdjacentHTML("beforeend", select(I18n.translate("Als gelesen markieren"), "g-read-mark", [
        ["open", I18n.translate("Sobald der Inhalt im eigenen Lesefenster sichtbar ist")], ["manual", I18n.translate("Nach dem Öffnen manuell markieren")]
      ], p.read_mark_mode || "open"));
      const markMode = $("#g-read-mark");
      markMode.onchange = wrap(async () => {
        markMode.disabled = true;
        try { await setPref("read_mark_mode", markMode.value); }
        finally { markMode.value = state.prefs.read_mark_mode || "open"; markMode.disabled = false; }
      });
      const readHint=document.createElement("small");
      readHint.textContent=I18n.translate("Für alle Postfächer, auch beim ersten Abruf. Doppelklick oder Eingabetaste öffnet die Mail. Beim Durchsehen der Liste und im Lesebereich bleibt sie ungelesen.");
      reading.append(readHint);
      const imap = state.accounts.filter(a => a.protocol === "imap");
      if (imap.length) {
        const selected = imap.find(a => a.id === state.account) || imap[0];
        reading.insertAdjacentHTML("beforeend", select(I18n.translate("IMAP-Postfach"), "g-read-account", imap.map(a => [a.id,a.email]), selected.id) +
          select(I18n.translate("Leseänderungen in Sioni"), "g-read-source", [
            ["send",I18n.translate("Diesem IMAP-Server mitteilen")], ["local",I18n.translate("Nur auf diesem Gerät führen")]
          ],"send"));
        const owner = $("#g-read-account"), source = $("#g-read-source");
        const active = () => state.accounts.find(a => a.id === Number(owner.value));
        function updateSource() {
          source.value = active()?.local_read_status ? "local" : "send";
        }
        owner.onchange = updateSource;
        source.onchange = wrap(async () => {
          const account = active(), mode = source.value;
          owner.disabled = source.disabled = true;
          try {
            await call("setImapReadMode", {id:account.id,mode});
            Object.assign(account,{local_read_status:Number(mode==="local"),protect_incoming:1});
            await snap();
          } finally {
            owner.disabled = source.disabled = false;
            updateSource();
          }
        });
        updateSource();
      }
      reading.append(button(I18n.translate("Frühere Gelesen-Markierungen prüfen"),"mail",()=>reviewServerReads(null)));
      const favoriteGroup = group(view, I18n.translate("Favoriten in der Nachrichtenliste"));
      favoriteGroup.insertAdjacentHTML("beforeend",
        check(I18n.translate("Farbstreifen am linken Rand anzeigen"), "g-favorite-stripe", p.favorite_row_stripe !== false) +
        select(I18n.translate("Betreff bei Favoriten"), "g-favorite-display",
          [["marker",I18n.translate("Normale Textfarbe")],["subject",I18n.translate("Favoritenfarbe")]], p.favorite_subject_color === true ? "subject" : "marker"));
      $("#g-favorite-stripe").onchange = wrap(async () => {
        await setPref("favorite_row_stripe", checked("g-favorite-stripe"));
      });
      $("#g-favorite-display").onchange = wrap(async () => {
        await setPref("favorite_subject_color", val("g-favorite-display") === "subject");
        notify(I18n.translate("Favoritenanzeige gespeichert."));
      });
      const sendGroup = group(
        view,
        I18n.translate("Versand"),
        I18n.translate("Geplante Mails werden gesendet, solange Sioni Mail Studio geöffnet ist. Verpasste Termine holt die App beim nächsten Start nach."),
      );
      sendGroup.insertAdjacentHTML(
        "beforeend",
        select(I18n.translate("Format für neue E-Mails"), "compose-format", [["html", "HTML"], ["plain", I18n.translate("Reiner Text")]], p.compose_format || "html") + select(
          I18n.translate("Senden rückgängig machen"),
          "undo-time",
          [
            [0, I18n.translate("Aus")],
            [5, I18n.translate("5 Sekunden")],
            [10, I18n.translate("10 Sekunden")],
            [20, I18n.translate("20 Sekunden")],
            [30, I18n.translate("30 Sekunden")],
          ],
          p.undo_seconds ?? 10,
        ) +
          check(
            I18n.translate("Beim Senden an erwähnte Anhänge erinnern"),
            "attachment-reminder",
            p.attachment_reminder !== false,
          ) + check(I18n.translate("Empfänger meiner Antworten aus An und Cc automatisch in Kontakte aufnehmen"),
            "auto-reply-contacts", p.auto_reply_contacts !== false),
      );
      const words25=document.createElement("input"),sample25=document.createElement("input"),tip25=document.createElement("small");
      words25.placeholder=words25.ariaLabel="Eigene Anhangshinweise, mit Komma trennen";words25.maxLength=1024;
      const key25="attachment25:"+state.root+":"+I18n.code;
      words25.value=localStorage.getItem(key25)||"";
      sample25.placeholder=sample25.ariaLabel="Beispieltext testen";
      words25.oninput=sample25.oninput=()=>tip25.textContent=WritingTools.mentionsAttachment(sample25.value,words25.value)?"Hinweis bei fehlender Anlage":"Kein Hinweis";
      sendGroup.append("Anhangswörter · "+I18n.code,words25,sample25,tip25);
      sendGroup.append(
        button(I18n.translate("Versandeinstellungen speichern"), "check", async () => {
          await setPref("compose_format", val("compose-format"));
          await setPref("undo_seconds", Number(val("undo-time")));
          await setPref("attachment_reminder", checked("attachment-reminder"));localStorage.setItem(key25,words25.value);
          await setPref("auto_reply_contacts", checked("auto-reply-contacts"));
          notify(I18n.translate("Versandeinstellungen gespeichert."));
        }),
      );
      if (typeof DispatchRules!=="undefined")
        sendGroup.append(button(tr("Versandregeln und Phishingmeldungen"),"clock",DispatchRules.settings));
      sendGroup.append(button(tr("Vertraulichkeit und Versandrichtlinien"),"shield",MailPolicy.settings));
      SearchOptions.settings(view,group,setPref,check,select);
      WritingAssist.settings(view, group, setPref, p, check, area);
      if(typeof MeetingExtras!=="undefined")MeetingExtras.settings(view,group,setPref);
      if(typeof SwipeMail!=="undefined")SwipeMail.settings(view,group,setPref);
      Planning.settings(view, group);
      const c = group(view, I18n.translate("Kategorien"));
      c.insertAdjacentHTML(
        "beforeend",
        fld(
          I18n.translate("Kategorien, durch Komma getrennt"),
          "categories",
          cats().join(", "),
        ),
      );
      const swatches=document.createElement("div"); swatches.className="category-swatches"; c.append(swatches);
      const colors=new Map(Object.entries(p.category_colors || {}));
      const names=()=>Array.from(new Set(val("categories").split(",").map(v=>v.trim()).filter(Boolean)));
      function renderColors(){
        swatches.replaceChildren();
        for(const name of names()){
          const l=document.createElement("label"), color=document.createElement("input");
          color.type="color"; color.value=colors.get(name)||categoryColor(name); color.ariaLabel=I18n.translate("Farbe für ")+name;
          color.oninput=()=>colors.set(name,color.value); l.append(color,document.createTextNode(name));swatches.append(l);
        }
      }
      renderColors(); $("#categories").oninput=renderColors;
      c.append(button(I18n.translate("Kategorien speichern"),"check",async()=>{
        const list=names(), chosen=Object.fromEntries(list.map(name=>[name,colors.get(name)||categoryColor(name)]));
        await setPref("categories",list);await setPref("category_colors",chosen);notify(I18n.translate("Kategorien und Farben gespeichert."));
      }));
      return;
    }
    if (label === "Konten") {
      if(typeof WorkGraph!=="undefined" && WorkGraph.hasAccounts()) WorkGraph.settings(group(view,tr("Microsoft 365"),"","contacts"));
      const sender=group(view,I18n.translate("Standard-Absender"),I18n.translate("Für neue E-Mails. Antworten verwenden weiterhin das Postfach der ursprünglichen Nachricht."));
      const mailboxes=state.accounts.filter(SharedAccounts.canSend);
      sender.insertAdjacentHTML("beforeend",select(I18n.translate("Standardpostfach für neue E-Mails"),"default-sender",[[0,I18n.translate("Automatisch nach geöffnetem Postfach")],...mailboxes.map(a=>[a.id,a.email])],mailboxes.some(a=>a.id===p.default_sender)?p.default_sender:0));
      const senderSelect = sender.querySelector("#default-sender");
      const marker = document.createElement("span");
      marker.className = "default-sender-mark";
      marker.title = I18n.translate("Standard-Absender für neue E-Mails");
      marker.setAttribute("role", "img");
      marker.setAttribute("aria-label", marker.title);
      marker.innerHTML = icon("check");
      function markDefault() {
        marker.remove();
        if (Number(senderSelect.value) > 0)
          view.querySelector(`[data-sender-id="${senderSelect.value}"] strong`)?.append(marker);
      }
      let savedSender = senderSelect.value;
      senderSelect.onchange = wrap(async () => {
        senderSelect.disabled = true;
        try {
          await setPref("default_sender", Number(senderSelect.value));
          savedSender = senderSelect.value;
          markDefault();
        } catch (err) {
          senderSelect.value = savedSender;
          markDefault();
          throw err;
        } finally { senderSelect.disabled = false; }
      });
      view.append(
        button(I18n.translate("Konto hinzufügen"), "plus", () => account(), "primary"),
        button(tr("Gemeinschaftspostfach verbinden"),"plus",()=>SharedAccounts.edit()),
      );
      for (const a of state.accounts) {
        const row = entry(view, a.name || a.email, SharedAccounts.label(a), [
          ...(!a.shared_parent?[[tr("Daten für dieses Postfach importieren"),"tray_in",()=>importIntoAccount(a)]]:
            SharedAccounts.active(a)?[[tr("Jetzt abrufen"),"refresh",()=>SharedAccounts.receive(a)]]:[]),
          [I18n.translate("Postfachfarbe"),"marker",()=>MailComfort.chooseColor(a.id)],
          [a.shared_parent&&!SharedAccounts.active(a)?tr("Zugriff erneut prüfen"):I18n.translate("Bearbeiten"),
            "edit", () => a.shared_parent?SharedAccounts.edit(a):account(a)],
          ...(a.protocol==="pop3" && a.pop_secret_key?[[I18n.translate("POP3-Zugang bearbeiten"),"edit",()=>PopSwitch.open(a)]]:[]),
          [
            I18n.translate("Konto entfernen"),
            "trash",
            () =>
              confirmBox(
                I18n.translate("Konto entfernen"),
                tr("Das Konto {address} mit seinen lokalen Nachrichten entfernen?", {address:a.email}),
                async () => {
                  await call("deleteAccount", { id: a.id });
                  await snap();
                  await section("settings");
                },
                I18n.translate("Entfernen"),
              ),
          ],
        ]);
        row.dataset.senderId = a.id;
        if(["imap","pop3"].includes(a.protocol)&&SharedAccounts.canSwitch(a)){
          const action=button(I18n.translate(a.protocol==="imap"?"Auf POP3 umstellen":"Auf IMAP umstellen"),"refresh",()=>ProtocolWizard.open(a),"switch-shortcut");
          row.querySelector(".spacer").after(action);
        }
        const name = row.querySelector("strong");
        name.insertAdjacentHTML("afterbegin", MailComfort.envelope(a.id));
        if (a.protocol === "imap" || a.protocol === "pop3") {
          const badge = document.createElement("abbr");
          badge.className = "account-protocol";
          badge.dataset.protocol = a.protocol;
          badge.textContent = a.protocol.toUpperCase();
          badge.title = tr("Empfangsprotokoll: {protocol}", {protocol:badge.textContent});
          badge.setAttribute("aria-label", badge.title);
          name.after(badge);
        }
      }
      markDefault();
      return;
    }
    if (label === "Bilder") {
      const g = group(
        view,
        I18n.translate("Externe Bilder"),
        tr("Sichere Absender und Domains dürfen Bilder automatisch laden. Im Papierkorb kannst du sie einzeln laden. In Spam sind externe Bilder gesperrt."),
      );
      g.insertAdjacentHTML(
        "beforeend",
        select(
          I18n.translate("Bilder beim Öffnen einer HTML-Mail"),
          "g-mode",
          [
            ["never", I18n.translate("Nur auf Nachfrage")],
            ["trusted", tr("Automatisch bei freigegebenen Absendern")],
            ["always", tr("Automatisch bei allen Absendern")],
          ],
          p.mail_image_mode || "trusted",
        ),
      );
      $("#g-mode").onchange = wrap(() =>
        setPref("mail_image_mode", val("g-mode")),
      );
      const trust = group(view, tr("Für Bilder freigegebene Absender"));
      trust.insertAdjacentHTML(
        "beforeend",
        fld(tr("Genaue E-Mail-Adresse"), "g-email", "", "email"),
      );
      trust.append(
        button(I18n.translate("Absender hinzufügen"), "plus", async () => {
          const email = val("g-email").trim();
          await call("trust", {email});
          await SenderDirectory.open(email);
          notify(tr("Bildfreigabe für {source} gespeichert.",{source:email}));
        }),
      );
      trust.append(button(tr("Absender und Domains verwalten"),"contacts",() => SenderDirectory.open()));
      return;
    }
    if (label === "Signaturen") {
      if (!state.accounts.length) {
        view.append(button(I18n.translate("Konto hinzufügen"), "plus", () => account()));
        return;
      }
      for (const a of state.accounts) {
        const signature=await ComposeTools.signatureFor(a.id);
        if(!view.isConnected)return;
        ComposeTools.signatureSettings(group(view,a.email),a,signature,(key,value)=>call("setting",{key,value}));
      }
      return;
    }
    if (label === "Schnellschritte") {
      await quickStepList(view, () => section("settings"));
      return;
    }
    if (label === "Vorlagen" || label === "Regeln") {
      const t = label === "Vorlagen" ? "message_templates" : "rules";
      if(t==="rules")view.append(button(tr("Bedingte Formatierung"),"brush",Organize.styles));
      view.append(
        button(
          label === "Vorlagen" ? I18n.translate("Vorlage hinzufügen") : I18n.translate("Regel hinzufügen"),
          "plus",
          () => (label === "Vorlagen" ? item(t) : rule()),
          "primary",
        ),
      );
      if(t==="rules")RuleFiles.install(view,()=>section("settings"));
      if(t==="message_templates")await OutlookFiles.settings(view,()=>section("settings"));
      await itemList(view, t);
      return;
    }
    if (label === "Spamfilter") {
      const directory = group(view,tr("Sichere und gesperrte Absender"),tr("Adressen, Domains und Bildfreigaben für alle Postfächer durchsuchen."),"contacts");
      directory.append(button(tr("Absender und Domains verwalten"),"contacts",() => SenderDirectory.open()));
      MailGuard.settings(view, group, setPref);
      const model = await call("spamInfo",{summary:true});
      if (!view.isConnected) return;
      const g = group(
        view,
        tr("Lokaler Spamfilter"),
        tr("Wortfilter · {spam} Spam, {ham} erwünscht. Ab zehn Beispielen je Gruppe wertet Sioni die Wörter aus.", {spam:I18n.number(model.spam), ham:I18n.number(model.ham)}),
      );
      const patterns = document.createElement("p");
      patterns.className = "dialog-detail";
      patterns.textContent = tr("Gespeicherte Spam-Muster · {patterns}. Sioni kann wiederkehrende Mails schon vorher erkennen.", {patterns:I18n.number(model.patterns)});
      g.append(patterns);
      g.insertAdjacentHTML(
        "beforeend",
        check(
          tr("Erlernte Einstufung beim Abruf anwenden"),
          "g-spam",
          p.spam_enabled !== false,
        ),
      );
      $("#g-spam").onchange = wrap(() =>
        setPref("spam_enabled", checked("g-spam")),
      );
      g.insertAdjacentHTML("beforeend",select(tr("Empfindlichkeit des lernenden Filters"),"spam-level",[
        ["low",tr("Zurückhaltend")],["normal",I18n.translate("Ausgewogen (Standard)")],["high",tr("Streng")]],p.spam_level || "normal"));
      $("#spam-level").onchange=wrap(()=>setPref("spam_level",val("spam-level")));

    }
  }

  async function syncCollections(owner = 0, kind = "") {
    const sources = owner
      ? state.davSources.filter((c) => c.id === owner)
      : state.davSources.filter(c=>!kind || c.kind===kind);
    let total = 0;
    const issues = [];
    for (const c of sources) {
      if (state.busy) break;
      try {
        let result;
        do {
          result = await job("syncDav", { id: c.id }, c.name + " abgleichen");
          total += result.count || 0;
          issues.push(...(result.issues || []));
        } while (
          result.remaining > 0 &&
          !result.cancelled &&
          !result.issues?.length
        );
      } catch (e) {
        issues.push(c.name + " · " + e.message);
      }
    }
    await snap();
    state.issues = issues;
    if (sources.length)
      state.info =
        total + I18n.translate(" Änderungen an Kalendern, Aufgaben und Adressbüchern übernommen.");
    status();
    if (
      mode === "main" &&
      state.page === "settings" &&
      state.settingsTab === "Kalender & Adressbücher"
    )
      await section("settings");
    if (issues.length) notify(issues[0]);
  }
  function editCollection(v = {}) {
    const html =
      (v.id
        ? '<p class="dialog-detail">' + esc(v.url) + "</p>"
        : select(
            I18n.translate("Typ"),
            "dav-kind",
            [
              ["events", I18n.translate("Kalender (CalDAV)")],
              ["tasks", I18n.translate("Aufgaben (CalDAV)")],
              ["contacts", I18n.translate("Adressbuch (CardDAV)")],
            ],
            v.kind || "events",
          ) +
          fld(I18n.translate("HTTPS-Adresse der Sammlung"), "dav-url", "", "url", "required")) +
      fld(I18n.translate("Name"), "dav-name", v.name, "text", "required") +
      fld(I18n.translate("Benutzername"), "dav-user", v.username) +
      fld(
        v.id ? I18n.translate("Neues Passwort (optional)") : I18n.translate("Passwort oder App-Passwort"),
        "dav-secret",
        "",
        "password",
      );
    modal(
      v.id ? I18n.translate("DAV-Verbindung bearbeiten") : I18n.translate("Kalender, Aufgaben oder Adressbuch verbinden"),
      html,
      async () => {
        const id = await call("saveDav", {
          data: {
            id: v.id || 0,
            kind: v.id ? v.kind : val("dav-kind"),
            name: val("dav-name"),
            url: v.url || val("dav-url"),
            username: val("dav-user"),
            password: val("dav-secret"),
          },
        });
        await snap();
        formDone();
        await syncCollections(id);
      },
      I18n.translate("Verbinden"),
    );
  }
  async function collectionSettings(view) {
    const box = group(
      view,
      I18n.translate("Kalender & Adressbücher"),
      I18n.translate("Verbinde Kalender, Aufgabenlisten oder Adressbücher über die HTTPS-Sammlungsadresse deines CalDAV- oder CardDAV-Anbieters. Änderungen an verbundenen Einträgen werden beim Speichern mit dem Server abgeglichen."),
    );
    MailFocus.calendarLink(box);
    const nav=group(view,tr("Kalendernavigation"),"","calendar");
    nav.innerHTML+=select(tr("Kleine Monatskalender"),"mini-count",[[0,tr("Ausblenden")],[1,tr("Ein Monat")],[2,tr("Zwei Monate")]],state.prefs.calendar_mini_months??2)+
      check(tr("Kalenderwochen im Minikalender"),"mini-weeks",state.prefs.calendar_mini_weeks===true)+
      check("Kalenderwochen in der Monatsansicht","kw27",!!state.prefs.month_kw27)+
      select("Wochenbeginn","week27",[1,2,3,4,5,6,0].map(d=>[d,new Date(2024,0,7+d).toLocaleDateString(I18n.locale,{weekday:"long"})]),state.prefs.week_start27??1);
    nav.querySelector("#kw27").onchange=wrap(e=>setPref("month_kw27",e.target.checked));
    nav.querySelector("#week27").onchange=wrap(e=>setPref("week_start27",+e.target.value));
    nav.querySelector("#mini-count").onchange=wrap(()=>setPref("calendar_mini_months",Number(val("mini-count"))));
    nav.querySelector("#mini-weeks").onchange=wrap(()=>setPref("calendar_mini_weeks",nav.querySelector("#mini-weeks").checked));
    box.append(button(tr("Microsoft 365 / Outlook.com"),"calendar",()=>MicrosoftCalendar.connect()),
      button(I18n.translate("Sammlung verbinden"), "plus", () => editCollection(), "primary"),
      button(tr("Adressbuch anlegen"),"contacts",()=>CardDavShare.create()),
    );
    for (const c of state.davSources) {
      entry(
        box,
        c.name,
        (c.ms_calendar ? tr("Microsoft 365 / Outlook.com") : c.kind === "events" ? I18n.translate("CalDAV · Kalender") : c.kind === "tasks" ? I18n.translate("CalDAV · Aufgaben") : "CardDAV") +
          " · " +
          (c.ms_calendar ? [c.ms_owner,tr(c.ms_editable?"Lesen und bearbeiten":"Nur lesen")].filter(Boolean).join(" · ") : c.url) +
          (c.last_sync ? " · " + dateTime(c.last_sync) : ""),
        [
          [I18n.translate("Jetzt abgleichen"), "refresh", () => syncCollections(c.id)],
          ...(c.kind==="contacts"?[[tr("Adressbuch freigeben"),"contacts",()=>CardDavShare.open(c)]]:[]),
          ["Verbindung bearbeiten", "edit", () => c.ms_calendar?MicrosoftCalendar.connect():editCollection(c)],
          [
            I18n.translate("Verbindung trennen"),
            "close",
            () =>
              confirmBox(
                I18n.translate("Verbindung trennen"),
                tr("Die lokalen Kopien von „{collection}“ werden entfernt. Die Sammlung bleibt auf dem Server bestehen.", {collection:c.name}),
                async () => {
                  await call("disconnectDav", { id: c.id });
                  await snap();
                  await section("settings");
                },
                I18n.translate("Trennen"),
              ),
          ],
        ],
      );
    }
  }
  function rule(x = null, m = null) {
    const conditions = x?.conditions?.length
      ? x.conditions
      : [
          {
            field: m ? "sender" : "subject",
            operator: m ? "equals" : "contains",
            value: m?.sender || "",
          },
        ];
    const actions = x?.actions?.length
      ? x.actions
      : [{ type: "category", value: I18n.translate("Geschäftlich") }];
    const b = modal(
      I18n.translate("Nachrichtenregel"),
      fld(
        I18n.translate("Name der Regel"),
        "rule-name",
        x?.name || (m ? I18n.translate("Nachrichten von ") + m.sender : ""),
        "text",
        "required",
      ) +
        select(I18n.translate("Postfach"), "rule-owner", [[-1, I18n.translate("Alle Postfächer")], [0, I18n.translate("Lokale Ordner")], ...state.accounts.map(a => [a.id,a.email])], x?.owner ?? (m ? (m.account_id || 0) : -1)) +
        check(I18n.translate("Regel aktiviert"), "rule-enabled", x ? x.enabled : true) +
        select(
          "Verknüpfung",
          "rule-match",
          [
            ["all", I18n.translate("Alle Bedingungen treffen zu")],
            ["any", I18n.translate("Mindestens eine Bedingung trifft zu")],
          ],
          x && !x.match_all ? "any" : "all",
        ) +
        I18n.html('<h3>Bedingungen</h3><div id="condition-rows"></div><div id="condition-add"></div><div class="spacer-y"></div><h3>Ausnahmen</h3><div id="exception-rows"></div><div id="exception-add"></div><div class="spacer-y"></div><h3>Aktionen</h3><div id="action-rows"></div><div id="action-add"></div>') +
        check(I18n.translate("Nachfolgende Regeln überspringen"), "rule-stop", x?.stop),
      async () => {
        const data = {
          id: x?.id || 0,
          name: val("rule-name"),
          enabled: checked("rule-enabled"),
          match_all: val("rule-match") === "all",
          stop: checked("rule-stop"),
          owner: Number(val("rule-owner")),
          conditions: readConditions("condition-rows"),
          exceptions: readConditions("exception-rows"),
          actions: [...$("#action-rows").children].map((row) => {
            const type = row.querySelector(".ra-type").value;
            const e = row.querySelector(".ra-value");
            return {
              type,
              value:
                type === "move" || type === "move_to"
                  ? Number(e.value)
                  : e.value,
            };
          }),
        };
        const moveCurrent = m && !moveChoice.hidden && moveChoice.querySelector("input").checked;
        const result = await call("saveItem", {table:"rules", data, ...(moveCurrent ? {moveMessage:m.id} : {})});
        if (moveCurrent) {
          const messages = {
            moved:"Regel gespeichert und Mail verschoben.", already:"Schon im Zielordner.",
            no_match:"Regel gespeichert. Diese Mail erfüllt die Bedingungen nicht.",
            protected:"Regel gespeichert. Der Schutz dieser Mail hat Vorrang.",
            needs_body:"Regel gespeichert. Zum Prüfen dieser Mail fehlt noch der Nachrichtentext.",
          };
          await MailComfort.finishFiling(result, I18n.translate(messages[result.status]));
        }
        if (state.page === "settings") await section("settings");
      },
    );
    const opts = (choices, value) =>
      choices
        .map(
          ([v, title]) =>
            '<option value="' +
            esc(v) +
            '"' +
            (v === value ? " selected" : "") +
            ">" +
            esc(title) +
            "</option>",
        )
        .join("");
    const fields = [
      ["sender", I18n.translate("Absenderadresse")],
      ["sender_key", I18n.translate("Reine Absenderadresse")],
      ["sender_name", I18n.translate("Absendername")],
      ["to", I18n.translate("Empfänger")],
      ["cc", I18n.translate("Cc")],
      ["subject", I18n.translate("Betreff")],
      ["body", I18n.translate("Inhalt")],
      ["category", I18n.translate("Kategorie")],
      ["has_attachments", I18n.translate("Mit Anhängen")],
      ["unread", I18n.translate("Ungelesen")],
      ["starred", I18n.translate("Markiert")],["favorite14",tr("Mail-Favorit")],
      ["date", I18n.translate("Datum")],
      ["size", I18n.translate("Größe")],
      ["all", I18n.translate("Alle Nachrichten")],
    ];
    const ops = [
      ["contains", I18n.translate("enthält")],
      ["not_contains", I18n.translate("enthält nicht")],
      ["equals", I18n.translate("ist gleich")],
      ["not_equals", I18n.translate("ist ungleich")],
      ["starts_with", I18n.translate("beginnt mit")],
      ["ends_with", I18n.translate("endet mit")],
      ["before", "vor"],
      ["after", "nach"],
      ["greater_than", I18n.translate("größer als")],
      ["less_than", I18n.translate("kleiner als")],
    ];
    function readConditions(id) {
      return [...document.getElementById(id).children].map(row => ({
        field: row.querySelector(".rc-field").value,
        operator: row.querySelector(".rc-op").value,
        value: row.querySelector(".rc-value").value,
      }));
    }
    function cond(c, target = "condition-rows") {
      const row = document.createElement("div");
      row.className = "rule-line";
      row.innerHTML =
        I18n.html('<select aria-label="Feld" class="rc-field">') +
        opts(
          fields,
          c.field === "body_text"
            ? "body"
            : c.field === "from"
              ? "sender"
              : c.field,
        ) +
        I18n.html('</select><select aria-label="Vergleich" class="rc-op">') +
        opts(
          ops,
          c.operator === "is"
            ? "equals"
            : c.operator === "is_not"
              ? "not_equals"
              : c.operator,
        ) +
        I18n.html('</select><input aria-label="Wert" class="rc-value" value="') +
        esc(c.value) +
        '">';
      const fld = row.querySelector(".rc-field");
      function valueField(value) {
        const flag = ["has_attachments","unread","starred","favorite14","all"].includes(fld.value);
        const input = document.createElement(flag ? "select" : "input");
        input.className = "rc-value"; input.ariaLabel = I18n.translate("Wert");
        if (flag) input.innerHTML = opts([["1",I18n.translate("Ja")],["0",I18n.translate("Nein")]], ["0","false","nein"].includes(String(value).toLowerCase()) ? "0" : "1");
        else input.value = value ?? "";
        row.querySelector(".rc-value").replaceWith(input);
      }
      valueField(c.value);
      fld.addEventListener("change", () => valueField(""));
      row.append(ib(target === "exception-rows" ? I18n.translate("Ausnahme entfernen") : I18n.translate("Bedingung entfernen"), "close", () => row.remove()));
      document.getElementById(target).append(row);
    }
    const types = [
      ["move", I18n.translate("Verschieben")],
      ["archive", I18n.translate("Archivieren")],
      ["trash", I18n.translate("In Papierkorb")],
      ["star", I18n.translate("Markieren")],
      ["unstar", I18n.translate("Markierung entfernen")],
      ["mark_read", I18n.translate("Als gelesen (frühere Aktion, deaktiviert)")],
      ["mark_unread", I18n.translate("Als ungelesen")],
      ["category", I18n.translate("Kategorie setzen")],
      ["forward", I18n.translate("Weiterleiten an")],
    ];
    function act(a) {
      const row = document.createElement("div");
      row.className = "rule-line";
      const sel = document.createElement("select");
      sel.ariaLabel = I18n.translate("Aktion");
      sel.className = "ra-type";
      sel.innerHTML = opts(
        a.type === "mark_read" ? types : types.filter(([key]) => key !== "mark_read"),
        { move_to: "move", set_category: "category", delete: "trash" }[
          a.type
        ] || a.type,
      );
      row.append(sel);
      const val = document.createElement("span");
      row.append(val);
      const draw = () => {
        if (sel.value === "move") {
          const scope = Number($("#rule-owner").value);
          const prior = val.querySelector("select")?.value || (["move","move_to"].includes(a.type) ? String(a.value) : "");
          val.innerHTML =
            I18n.html('<select aria-label="Zielordner" class="ra-value">') +
            opts(
              [["", I18n.translate("Bitte einen Zielordner auswählen.")]].concat(state.folders.filter(f =>
                !f.trash_root && (scope === -1 || (f.account_id || 0) === scope)).map((f) => [
                String(f.id),
                (state.accounts.find((k) => k.id === f.account_id)?.email ||
                  I18n.translate("Lokal")) +
                  " · " +
                  (f.path || f.name),
              ])),
              prior,
            ) +
            "</select>";
          const picker = val.querySelector("select");
          picker.required = true;
          picker.onchange = () => {
            if (Number($("#rule-owner").value) !== -1 || !picker.value) return;
            const folder = state.folders.find(f => f.id === Number(picker.value));
            if (folder) {
              $("#rule-owner").value = String(folder.account_id || 0);
              $("#rule-owner").dispatchEvent(new Event("change"));
            }
          };
        } else if (sel.value === "forward") {
          const input = document.createElement("input");
          input.type = "email";
          input.required = true;
          input.autocomplete = "off";
          input.className = "ra-value";
          input.ariaLabel = I18n.translate("Zieladresse");
          input.placeholder = I18n.translate("E-Mail-Adresse");
          input.value = a.type === "forward" ? a.value || "" : "";
          val.replaceChildren(input);
        } else if (sel.value === "category") {
          val.innerHTML =
            I18n.html('<input aria-label="Kategorie" class="ra-value" value="') +
            esc(["category","set_category"].includes(a.type) ? a.value || "" : "") +
            '">';
        } else val.innerHTML = '<input type="hidden" class="ra-value">';
      };
      draw();
      sel.onchange = () => { draw(); updateForwardHint(); };
      row.refreshTarget = () => {if (sel.value === "move") draw();};
      row.append(ib(I18n.translate("Aktion entfernen"), "close", () => { row.remove(); updateForwardHint(); }));
      $("#action-rows").append(row);
    }
    const forwardHint = document.createElement("p");
    forwardHint.className = "muted";
    forwardHint.textContent = I18n.translate("Neue Treffer werden beim Mailabruf mit Anhängen vom empfangenden Postfach weitergeleitet.");
    $("#action-add").after(forwardHint);
    const moveChoice = document.createElement("label");
    moveChoice.className = "check";
    const moveCurrent = document.createElement("input");
    moveCurrent.type = "checkbox";
    moveCurrent.checked = true;
    moveChoice.append(moveCurrent, I18n.translate("Diese Mail bei einem Treffer gleich verschieben"));
    forwardHint.after(moveChoice);
    function updateForwardHint() {
      const actions = [...$("#action-rows").querySelectorAll(".ra-type")].map(s => s.value);
      forwardHint.hidden = !actions.includes("forward");
      const filing = actions.filter(t => ["move","archive","trash"].includes(t));
      moveChoice.hidden = !m || !checked("rule-enabled") || filing.at(-1) !== "move";
    }
    $("#rule-enabled").addEventListener("change", updateForwardHint);
    conditions.forEach(c => cond(c));
    (x?.exceptions || []).forEach(c => cond(c, "exception-rows"));
    actions.forEach(act);
    updateForwardHint();
    $("#rule-owner").onchange = () => {for (const row of $("#action-rows").children) row.refreshTarget();};
    $("#exception-add").append(button(I18n.translate("Ausnahme hinzufügen"), "plus", () => cond({field:"subject",operator:"contains",value:""}, "exception-rows")));
    $("#condition-add").append(
      button(I18n.translate("Bedingung hinzufügen"), "plus", () =>
        cond({ field: "subject", operator: "contains", value: "" }),
      ),
    );
    $("#action-add").append(
      button(I18n.translate("Aktion hinzufügen"), "plus", () =>
        act({ type: "category", value: "" }),
      ),
    );
  }
  function collectForm() {
    if($("#c-edit")?.dataset.switching)throw Error(tr("Der Kontowechsel läuft noch."));
    const data = {
      ...composeForm,
      account_id: Number(val("c-account")) || 0,
      shared_send: SharedSend.selection(state.accounts.find(a=>a.id===Number(val("c-account")))),
      draft_id: currentDraft,
      to: addresses(val("c-to")).join(", "),
      cc: addresses(val("c-cc")).join(", "),
      bcc: addresses(val("c-bcc")).join(", "),
      subject: val("c-subject"),
      text: $("#c-edit").innerText,
      mail_format: $("#c-edit").dataset.mailFormat,
      ...($("#c-edit").dataset.mailFormat === "plain" ? {html:"",inline_images:[]} : RichMail.output($("#c-edit"))),
      files: fileList.slice(),
    };
    return data;
  }
  function composeStatus(text) {
    const status = $("#c-state");
    if (status && status.textContent !== text) { status.textContent = text; status.removeAttribute("title"); }
  }
  function draftChanged() {
    ++editRevision;
    state.composeDirty = true;
    composeStatus(tr("Ungespeicherte Änderungen"));
  }
  async function saveDraft(keep = true) {
    if (sending) throw Error(tr("Nachricht wird für den Versand vorbereitet …"));
    const requested = editRevision;
    while (pendingDraft) {
      await pendingDraft;
      if (savedRevision >= requested) return;
    }
    if (currentDraft && !state.composeDirty) {
      if (keep) notify(tr("Entwurf gespeichert."));
      return;
    }
    const revision = editRevision;
    const data = collectForm();
    composeStatus(tr("Der Entwurf wird gerade gespeichert."));
    pendingDraft = (async () => {
      const r = await call("draft", {...data,slots29:Availability.save29()});
      currentDraft = r.id;
      (r.file_refs || []).forEach((reference, index) => {
        const file = data.files[index];
        if (!file) return;
        for (const key of ["id", "path", "secure_message", "secure_part", "ink_png"])
          delete file[key];
        Object.assign(file, reference);
      });
      savedRevision = revision;
      state.composeDirty = revision !== editRevision;
      const message = state.composeDirty ? tr("Ungespeicherte Änderungen") : tr("Entwurf gespeichert.");
      const cleanup = r.cleanup ? " " + tr("Dateibereinigung ausstehend.") + " " + r.cleanup : "";
      composeStatus(message + cleanup);
      if (r.mime_bytes) $("#c-state").title = I18n.number(r.mime_bytes)+" Bytes";
      if ((keep && !state.composeDirty) || cleanup) notify(message + cleanup);
    })().catch(error => {
      composeStatus(error.message);
      throw error;
    }).finally(() => { pendingDraft = null; });
    return pendingDraft;
  }
  async function finishDraft() {
    if (sending) throw Error(tr("Nachricht wird für den Versand vorbereitet …"));
    if (pendingDraft) await pendingDraft;
    while (state.composeDirty) await saveDraft(false);
  }
  function mentionsAttachment(text) { return WritingTools.mentionsAttachment(text); }
  function addresses(text) {
    return RecipientPicker.spans(String(text || "")).map(p=>p.raw.trim()).filter(Boolean);
  }
  const emailOf = (x) =>
    (String(x).match(/<([^>]+)>/)?.[1] || x).trim().toLowerCase();
  function templateButton(editor,dirty) {
    const snippet = button(I18n.translate("Textbaustein"), "notes", async () => {
      const saved = window.getSelection();
      const range =
        saved?.rangeCount && editor.contains(saved.anchorNode)
          ? saved.getRangeAt(0).cloneRange()
          : null;
      const list = await call("organizer", { table: "message_templates" });
      menu(I18n.translate("Textbaustein einfügen"), [
        ...list.map((v) => [
          v.name,
          "notes",
          () => {
            ComposeTools.insertTemplate(editor,range,v);
            dirty();
          },
        ]),
        [
          tr("Neuen Textbaustein speichern"),
          "plus",
          () => item("message_templates", 0, { body: ComposeTools.selectionBody(editor,range,false) }),
        ],
      ]);
    });
    snippet.onmousedown = (e) => e.preventDefault();
    return snippet;
  }
  async function forwardContent(m, plain) {
    const cids = m.cids || {};
    const embedded = new Set();
    let body = null, notice = "", missing = false;
    if (m.body_html) {
      // Inspect only inert source nodes. Only the editor's allowlist may reach the draft.
      const source = document.createElement("template");
      source.innerHTML = m.body_html;
      const wanted = source.content.querySelectorAll("img").length;
      const raw = plain ? m.body_html : await MailPictures.resolve(m, seed);
      const clean = document.createElement("template");
      clean.innerHTML = RichMail.cleanMarkup(raw, cids);
      const images = clean.content.querySelectorAll("img");
      for (const image of images) embedded.add(image.getAttribute("src"));
      if (plain && wanted) {
        notice = tr("Reiner Text zeigt keine Bilder im Nachrichtentext. Prüfe die Anhänge.");
      } else if (!plain) {
        missing = images.length < wanted;
        if (m.links_blocked || m.folder_kind === "junk" || m.screening?.warn) {
          for (const link of clean.content.querySelectorAll("a[href]")) {
            link.removeAttribute("href");
            link.removeAttribute("title");
          }
        }
        if (images.length || clean.content.textContent.trim()) body = clean.content;
      }
    }
    const files = (m.attachments || []).filter(file => {
      if (!file.content_id) return true;
      const key = file.content_id.trim().replace(/^<|>$/g, "").toLowerCase();
      const src = Object.hasOwn(cids, key) && cids[key];
      // The backend exposes only approved raster images in cids. Never reattach
      // blocked, hidden or unreferenced inline resources as ordinary files.
      if (!src) {
        if (file.is_attachment && /^image\//i.test(file.content_type || "")) missing = true;
        return false;
      }
      if (embedded.has(src)) return plain;
      return !!file.is_attachment;
    });
    if (missing && !notice) notice = tr("Einige Bilder fehlen. Prüfe die Weiterleitung vor dem Senden.");
    return {body, files, notice};
  }
  async function compose() {
    let m = null;
    if (seed.id) {
      m = await call("message", { id: seed.id });
      if (m?.body_state === "headers") {
        try {
          await call("body", { id: seed.id });
          m = await call("message", { id: seed.id });
        } catch (e) {
          notify(e.message);
        }
      }
    }
    const {Smileys} = await import("./smileys.js");
    const type = seed.type || "new";
    if(seed.inlineSource && (seed.inlineSource!==m?.id || seed.account!==m.account_id ||
      !state.accounts.some(a=>a.id===seed.account)))
      throw Error(tr("Die Absenderadresse des Kontos hat sich geändert. Bitte den Entwurf prüfen."));
    const inline = seed.inlineSource ? await call("inlineRead",{id:seed.inlineSource,rich:true,options:true}) : null;
    const leadText = inline?.text ?? seed.text ?? "";
    const asNew = type === "editAsNew";
    if (asNew && (m?.folder_kind !== "sent" || m.body_state !== "full" || m.file_notices?.length))
      throw Error(tr("Diese E-Mail kann nicht vollständig übernommen werden. Prüfe die Nachricht und ihre Anhänge in „Gesendet“."));
    if (m?.smime_kind) m={...m,...await call("smimeRead",{id:m.id})};
    if (m?.pgp_kind === "encrypt")
      m = { ...m, ...(await call("pgpRead", { id: m.id })) };
    const format = (type === "draft" || asNew) && m
      ? (m.extra?.mail_format || (m.body_html ? "html" : "plain"))
      : inline?.html ? "html" : seed.inlineFormat || state.prefs.compose_format;
    const plain = format === "plain";
    if(!plain&&(type==="draft"||asNew))ComposeTools.verifyEmbedded(m);
    const quotePictures = !plain && m?.body_html && ["reply","replyAll"].includes(type)
      && /<img\b|\bbackground(?:-image)?\s*[:=]/i.test(m.body_html);
    const forward = m && (type==="forward" || quotePictures) ? await forwardContent(m, plain) : null;
    if (seed.calendar) composeForm.calendar = seed.calendar;
    if (seed.pgp) composeForm.pgp = seed.pgp;
    const opts = state.accounts
      .map(
        (x) =>
          '<option value="' +
          x.id +
          '">' +
          esc(SharedSend.label(x)) +
          "</option>",
      )
      .join("");
    const defaultSender=type==="new" && !seed.calendar && state.accounts.find(a=>a.enabled && a.id===state.prefs.default_sender);
    if (seed.dropAccount && !state.accounts.some(a=>a.id===seed.dropAccount && a.enabled))
      throw Error(tr("Bitte ein Absenderkonto einrichten."));
    const explicitShared=state.accounts.find(a=>a.id===seed.account&&a.shared_parent);
    const priorShared=type==="draft"?m?.extra?.shared_send:null;
    const account=asNew ? m.account_id : priorShared?.account || seed.dropAccount || explicitShared?.id || defaultSender?.id || seed.account || m?.account_id;
    if(priorShared && !state.accounts.some(a=>a.id===priorShared.account&&a.shared_parent))
      throw Error(tr("Die Versandrolle oder das Hauptkonto hat sich geändert. Bitte den Entwurf erneut prüfen."));
    // Do not expose a writable editor while asynchronous initialization
    // can still replace the subject, recipients or user-entered message.
    let signatureAccount=String(state.accounts.find(x=>String(x.id)===String(account))?.id??state.accounts[0]?.id??0);
    let signatureValue=await ComposeTools.signatureFor(signatureAccount);
    const checkedFiles=Array.isArray(seed.mailAttachments) && seed.mailAttachments.length
      ? await call("reuseAttachments",{ids:seed.mailAttachments}) : null;
    const checkedFile=seed.mailAttachment ? await call("reuseAttachment",{id:seed.mailAttachment,reviewed:true}) : null;
    if(AppLock.locked)return;
    const app = $("#app");
    app.innerHTML =
      I18n.html('<main class="compose-view"><div class="toolbar" id="c-tools"></div><div class="compose-meta"><label>Von<span class="compose-sender-field"><span id="compose-mail-color" hidden></span><select id="c-account" aria-label="Absenderkonto"></select></span></label><div class="recipient-row"><button type="button" class="recipient-field-name" data-recipient-field="c-to" title="Kontakte für An auswählen">An …</button><div class="recipient-input"><input id="c-to" type="text" aria-label="An"></div></div><div class="recipient-row"><button type="button" class="recipient-field-name" data-recipient-field="c-cc" title="Kontakte für Cc auswählen">Cc …</button><div class="recipient-input"><input id="c-cc" type="text" aria-label="Cc"></div></div><div class="recipient-row"><button type="button" class="recipient-field-name" data-recipient-field="c-bcc" title="Kontakte für Bcc auswählen">Bcc …</button><div class="recipient-input"><input id="c-bcc" type="text" aria-label="Bcc"></div></div><label>Betreff<input id="c-subject" type="text"></label></div><div class="toolbar" id="format"></div><div id="c-files" class="attachments" hidden></div><div class="edit" id="c-edit" contenteditable="true" role="textbox" aria-multiline="true" aria-label="Nachrichtentext" data-placeholder="Nachricht schreiben …"></div><footer><small id="c-state" role="status"></small></footer></main>');
    $("#c-account").innerHTML =
      opts || I18n.html('<option value="0">Lokaler Entwurf</option>');
    $("#c-account").value=signatureAccount;
    MailComfort.composeColor();
    const sig=()=>signatureValue;
    let oldSignature = "", signatureNode = null;
    let to = "",
      cc = "",
      bcc = "",
      subject = "",
      text = "";
    const editor = $("#c-edit");
    let quoteHeader = "";
    if ((type === "draft" || asNew) && m) {
      subject = m.subject;
      text = m.body_text;
    }
    // A copy must have its own draft ID and no recipients, thread or delivery options.
    if (type === "draft" && m) {
      currentDraft = m.id;
      to = m.recipient;
      cc = m.cc;
      bcc = m.extra?.bcc ?? m.bcc ?? "";
      composeForm = {
        is_reply: m.extra?.is_reply ?? !!(m.extra?.in_reply_to || m.in_reply_to),
        reply_check: m.extra?.reply_check,
        reply_name: m.extra?.reply_name,
        reply_name_address: m.extra?.reply_name_address,
        in_reply_to: m.extra?.in_reply_to || m.in_reply_to,
        references: m.extra?.references || m.references,
      };
      composeForm.reply_due=m.extra?.reply_due||"";
      composeForm.classification=m.extra?.classification||null;
      composeForm.policy_lists=m.extra?.policy_lists||[];
      composeForm.calendar = m.extra?.calendar || undefined;
      // A cancelled automatic reply is now a manually edited draft.
      if (composeForm.calendar?.auto_decline) composeForm.calendar = {...composeForm.calendar,auto_decline:false};
      composeForm.smime = m.extra?.smime || (m.smime_kind==="encrypted" ? "encrypt" : "");
      composeForm.pgp =
        m.extra?.pgp || (m.pgp_kind === "encrypt" ? "encrypt" : "");
      composeForm.importance = m.extra?.importance || "normal";
      composeForm.delivery16=m.extra?.delivery16===true; composeForm.expires16=m.extra?.expires16||"";
      composeForm.request_receipt = !!m.extra?.request_receipt;
    }
    if ((type === "draft" || asNew) && m) {
      fileList = (m.attachments || []).filter(
        (f) => (!composeForm.calendar || f.content_type !== "text/calendar") && !(f.content_id && !f.is_attachment && m.cids?.[f.content_id.toLowerCase().replace(/^<|>$/g,"")]),
      );
    } else if (m) {
      const reply = type === "reply" || type === "replyAll";
      subject = reply
        ? /^(re|aw):/i.test(m.subject)
          ? m.subject
          : "Re: " + m.subject
        : /^(fw|wg|fwd|rv|tr|i|enc):/i.test(m.subject)
          ? m.subject
          : tr("WG:") + " " + m.subject;
      if (reply) {
        const own = state.accounts.some(
          (a) => emailOf(a.email) === emailOf(m.sender),
        );
        to = own ? m.recipient : m.reply_to || m.sender;
        composeForm = {
          is_reply: true,
          reply_name: own ? "" : m.sender_name,
          reply_name_address: own ? "" : m.sender,
          in_reply_to: m.message_id,
          references: (
            (m.references || m.in_reply_to || "") +
            " " +
            (m.message_id || "")
          ).trim(),
        };
        if (type === "replyAll") {
          const self = new Set(state.accounts.map((a) => emailOf(a.email)));
          const seen = new Set([...self, ...addresses(to).map(emailOf)]);
          cc = [...addresses(m.recipient), ...addresses(m.cc)]
            .filter((a) => {
              const e = emailOf(a);
              if (seen.has(e)) return false;
              seen.add(e);
              return true;
            })
            .join(", ");
        }
      } else fileList = forward ? forward.files : (m.attachments || []).filter((a) => !a.content_id);
      const quote = forward?.body ? "" : m.body_text || documentPlain(m.body_html);
      quoteHeader = reply
        ? tr("Am {date} schrieb {sender}:", {date:dateTime(m.date),sender:m.sender_name || m.sender})
        : tr("Weitergeleitete Nachricht");
      if (reply) composeForm.reply_check=ReplyCheck.source(m,quoteHeader);
      const heading = reply ? quoteHeader : quoteHeader + "\n" + tr("Von") + ": " + m.sender + "\n" + tr("Betreff:") + " " + m.subject;
      text = "\n\n" + heading + "\n" +
        quote
          .split("\n")
          .map((l) => (reply ? "> " + l : l))
          .join("\n");
    }
    if(inline?.options){fileList=inline.options.files||[];composeForm.reply_due=inline.options.date||"";}
    if(checkedFiles) {
      const verified = checkedFiles;
      const approved = new Set(seed.reviewedAttachments || []);
      for (const file of verified) {
        if (file.review && !approved.has(file.id)) throw Error(file.filename+" · "+tr(file.review));
        fileList.push({id:file.id,filename:file.filename,sourceId:file.id});
      }
    }
    if(type==="new" && typeof seed.supportShot==="string" && /[.](png|jpg|jpeg|webp)$/i.test(seed.supportShot)){
      const path=seed.supportShot;
      fileList.push({path, filename:path.split(/[\\/]/).pop()});
    }
    if(checkedFile) {
      const file=checkedFile;
      fileList.push({id:file.id,filename:file.filename,sourceId:file.id});
    }
    if(m?.smime_kind==="encrypted" && type!=="draft") composeForm.smime="encrypt";
    if (m?.pgp_kind === "encrypt" && type !== "draft")
      composeForm.pgp = "encrypt";
    if (type !== "draft" && !asNew) {
      oldSignature = inline?.options?.signatureInserted ? null : ComposeTools.current(sig(),type==="new");
    }
    $("#c-to").value = asNew ? "" : to || seed.to || "";
    $("#c-cc").value = asNew ? "" : cc || seed.cc || "";
    $("#c-bcc").value = bcc || "";
    $("#c-subject").value = subject || seed.subject || "";
    editor.innerText = leadText + (text || "");
    editor.dataset.mailFormat = plain ? "plain" : "html";
    if (!plain && (type === "draft" || asNew) && m?.body_html) {
      RichMail.restoreDraft(editor,m.body_html,m.cids);
    } else if (oldSignature || (!plain && inline?.html) || forward?.body) {
      const lead=document.createElement("div");
      if (!plain && inline?.html) lead.innerHTML=RichMail.cleanMarkup(inline.html);
      else lead.innerText=leadText;
      if (!lead.hasChildNodes()) lead.append(document.createElement("br"));
      editor.replaceChildren(lead);
      if(oldSignature){signatureNode=ComposeTools.signatureNode(oldSignature,plain);editor.append(signatureNode);}
      if(text){const quote=document.createElement("div");quote.innerText=text;editor.append(quote);}
      if (forward?.body) {
        const content = document.createElement("div");
        content.append(forward.body);
        editor.append(content);
      }
    }
    $("#c-account").onchange = wrap(async () => {
      const account=val("c-account");
      const view=editor.closest(".compose-view");
      editor.dataset.switching="true";view.inert=true;
      try{
        const next=await ComposeTools.signatureFor(account);
        signatureAccount=account;signatureValue=next;
        if(type!=="draft"&&!asNew)ComposeTools.switchAccount(editor,ComposeTools.current(sig(),type==="new"),plain);
        draftChanged();
      }catch(e){$("#c-account").value=signatureAccount;throw e;}
      finally{delete editor.dataset.switching;view.inert=false;MailComfort.composeColor();}
    });
    const tool = $("#c-tools");
    const token = crypto.randomUUID();
    let archive26=false;
    const send = button(I18n.translate("Senden"), "send", () => startSend(), "primary");
    const view = app.querySelector(".compose-view");
    let committed = false, dropping = false;
    const canMerge = (type === "new" || type === "draft" || asNew) &&
      !composeForm.calendar && !composeForm.is_reply && !composeForm.in_reply_to && !composeForm.references;
    async function startMerge() {
      if (pendingDraft) await pendingDraft;
      if (sending || committed || dropping) return;
      const revision = editRevision;
      const source = collectForm();
      await MailMerge.open(source,async batch => {
        if (pendingDraft) await pendingDraft;
        if (sending || committed || dropping || revision !== editRevision)
          throw Error(tr("Die Nachricht wurde geändert. Bitte öffne die Vorschau erneut."));
        sending = true;
        view.inert = send.disabled = true;
        try {
          // Draft autosave can replace attachment IDs while preview is open.
          // Keep the source draft separate from the generated letters.
          const template = {...source, files:fileList.slice(), to:"", draft_id:0};
          if(batch.action==="queue" && !await SharedSend.review(template,priorShared))return false;
          await call("mailMerge",{...batch,template});
          if(batch.sample17){notify("Testmail im Postausgang.");return true}
          committed = true;
          state.composeDirty = false;
          await call("close");
        } finally {
          sending = false;
          view.inert = send.disabled = committed;
        }
      });
    }
    let conferenceReview;
    async function startSend(due = 0, confirmed = false, senderConfirmed = false, reviewedRecipients = "", reviewedReply = "", reviewedRoom = "", reviewedPolicy = "") {
      if (pendingDraft) await pendingDraft;
      if (sending || committed || dropping) return false;
      if (!state.accounts.length)
        throw Error(I18n.translate("Bitte zuerst ein E-Mail-Konto einrichten."));
      const data = collectForm();
      if (canMerge && MailMerge.hasFields(data)) {
        await startMerge();
        return false;
      }
      if (![data.to, data.cc, data.bcc].some(Boolean)) {
        const message = tr("Bitte einen Empfänger angeben.");
        composeStatus(message);
        formDone();
        $("#c-to").focus();
        return false;
      }
      const written = (quoteHeader ? data.text.split("\n" + quoteHeader)[0] : data.text)
        .split(/\n(?:>|Am .+ schrieb |Weitergeleitete Nachricht)/)[0];
      if (
        !confirmed &&
        state.prefs.attachment_reminder !== false &&
        !fileList.length &&
        (mentionsAttachment(written) ||
         (!data.is_reply && !data.calendar && (type==="new"||type==="draft"||asNew) &&
          !/^(?:re|aw|wg|fw|fwd|rv|tr|enc):/i.test(data.subject) && mentionsAttachment(data.subject)))
      ) {
        confirmBox(
          I18n.translate("Anhang erwähnst du im Text"),
          I18n.translate("Die Nachricht enthält noch keine Datei. Trotzdem senden?"),
          () => startSend(due, true),
          I18n.translate("Ohne Anhang senden"),
        );
        return false;
      }
      sending = true;
      send.disabled = true;
      view.inert = true;
      $("#c-state").textContent =
        I18n.translate("Nachricht wird für den Versand vorbereitet …");
      try {
        await Availability.recheck28();
        if (ReplyCheck.review(data,reviewedReply,stamp=>startSend(due,true,senderConfirmed,reviewedRecipients,stamp))) {
          composeStatus(tr("Antwort prüfen"));
          return false;
        }
        if (!senderConfirmed && state.accounts.length > 1 && data.to && !data.cc && !data.bcc && !data.calendar) {
          const suggested = await call("usualSender", {account_id:data.account_id, to:data.to});
          const current = state.accounts.find(a=>a.id===data.account_id);
          const other = state.accounts.find(a=>a.id===suggested && a.enabled);
          if (current && other && current.id !== other.id) {
            const panel = document.createElement("div"), note = document.createElement("p");
            note.textContent = tr("An {recipient} schreibst du sonst von {sender}.",{recipient:emailOf(data.to),sender:other.email});
            panel.append(note, menuItem([tr("Zu {email} wechseln",{email:other.email}), "mail", () => {
              const select=$("#c-account");
              select.value=String(other.id);
              select.dispatchEvent(new Event("change",{bubbles:true}));
              select.focus();
            }]));
            composeStatus(tr("Absenderkonto prüfen"));
            modal(tr("Absenderkonto prüfen"),panel,()=>startSend(due,true,true,reviewedRecipients,reviewedReply),
              tr("Mit {email} senden",{email:current.email}));
            return false;
          }
        }
        if(data.calendar?.room19){
          const {email,account}=data.calendar.room19;
          const ev=await call("eventById",{id:data.calendar.event});
          if(!ev||!String(data.to).toLowerCase().split(/[,;]/).some(x=>x.trim()===email.toLowerCase()))throw Error("Raumadresse oder Termin geändert. Raum erneut auswählen.");
          const auth=await WorkGraph.args("rooms18",account);if(!auth)return false;
          const r=await call("planning133",{...auth,op:"rooms18",addresses:[email],start:new Date(ev.start).toISOString(),end:new Date(ev.end).toISOString()});
          const v=r.value?.find(x=>x.scheduleId?.toLowerCase()===email.toLowerCase());
          if(!v||v.error||!/^0+$/.test(v.availabilityView||"")||v.scheduleItems?.some(x=>x.status!=="free"))throw Error("Raum belegt oder Verfügbarkeit unbekannt. Bitte erneut prüfen.");
          if(!await Planning133.confirmText("Raum anfragen",email+" · Erst die Zusage des Raums bestätigt die Buchung.","Einladung vorbereiten"))return false
        }
        if(!data.calendar)await MailReceipts.ready();
        if (MailReceipts.review(type,data,reviewedRecipients,stamp=>startSend(due,true,true,stamp,reviewedReply))) {
          composeStatus(tr("Empfänger prüfen"));
          return false;
        }
        if(conferenceReview && !await conferenceReview(reviewedRoom,stamp=>
          startSend(due,true,true,reviewedRecipients,reviewedReply,stamp)))return false;
        if(!await MailPolicy.review(data,reviewedPolicy,stamp=>
          startSend(due,true,true,reviewedRecipients,reviewedReply,reviewedRoom,stamp)))return false;
        if(!await SharedSend.review(data,priorShared)||!await Planning133.preflight(data,editor,due)){
          composeStatus(tr("Versand abgebrochen."));
          return false;
        }
        const delay = Number(state.prefs.undo_seconds ?? 10);
        if (archive26 || due || delay > 0 || data.calendar || (typeof MailFocus!=="undefined" && MailFocus.offline())) {
          await call("queueSend", {
            ...data, archive26:archive26?seed.id:0,
            token,
            manual_schedule: !!due,
            due: due || Math.floor(Date.now() / 1000) + delay,
          });
          committed = true;
          state.composeDirty = false;
          await call("close");
        } else {
          const chosen21=editor.querySelector("[data-editor-signature]")?.dataset.sig21;
          const r = await job("send", {...data,token}, I18n.translate("Versand"));
          committed = true;
          state.composeDirty = false;
          if(type==="new"&&!asNew&&!inline&&!editor.dataset.manual21&&signatureValue.rotate21&&chosen21&&chosen21===signatureValue.newId){
           try{await call("studio16",{op:"save21",key:"signature",id:+signatureAccount,data:chosen21})}catch{notify("Gesendet. Signaturfolge konnte nicht gespeichert werden.")}
          }
          if (r.warning) {
            $("#c-state").textContent = r.warning;
            modal(
              I18n.translate("Versendet"),
              "<p>" + esc(r.warning) + "</p>",
              () => call("close"),
              I18n.translate("Fenster schließen"),
            );
          } else await call("close");
        }
      } catch (e) {
        if (!committed && (data.inline_images?.length || data.files.length) && (!currentDraft || state.composeDirty)) {
          // A rejected or interrupted direct SMTP submission keeps an editable copy.
          // Never retry delivery automatically when the server outcome is unknown.
          sending=false;
          try { await saveDraft(false); }
          catch (saveError) { e=new Error(e.message+" · "+saveError.message); }
          finally { sending=true; }
        }
        composeStatus(e.message);
        if (!committed) {
          view.inert = false;
          const invalid = [
            ["#c-to", tr("Bitte prüfe die Adressen im Feld „An“.")],
            ["#c-cc", tr("Bitte prüfe die Adressen im Feld „Cc“.")],
            ["#c-bcc", tr("Bitte prüfe die Adressen im Feld „Bcc“.")],
          ].find(([, message]) => message === e.message);
          if (invalid) {
            formDone();
            const field = $(invalid[0]);
            field.setAttribute("aria-invalid","true");
            field.focus();
          }
        }
        throw e;
      } finally {
        sending = false;
        send.disabled = committed;
        view.inert = committed;
      }
    }
    const choosePolicy=MailPolicy.install(composeForm,draftChanged);
    const sendOptions = () =>
      menu(I18n.translate("Versandoptionen"), [
        [tr("Vertraulichkeit …"),"shield",choosePolicy],
        ...(canMerge ? [[tr("Serienmail …"), "contacts", startMerge]] : []),
        [
          I18n.translate("Später senden …"),
          "clock",
          () =>
            MailTools.timeDialog(I18n.translate("Später senden"), I18n.translate("Versand planen"), 0, (due) =>
              startSend(due),
            ),
        ],
        ["Zustellung, Ablauf und Briefpapier","mail",()=>Studio16.options(composeForm,editor,draftChanged)],
        [
          composeForm.request_receipt
            ? I18n.translate("Lesebestätigung abwählen")
            : I18n.translate("Lesebestätigung anfordern"),
          "mail",
          () => {
            composeForm.request_receipt = !composeForm.request_receipt;
            draftChanged();
            notify(
              composeForm.request_receipt
                ? I18n.translate("Lesebestätigung angefordert.")
                : I18n.translate("Lesebestätigung abgewählt."),
            );
          },
        ],
        [
          I18n.translate("Wichtigkeit festlegen …"),
          "flag",
          () =>
            menu(
              I18n.translate("Wichtigkeit"),
              [
                [I18n.translate("Niedrig"), "low"],
                [I18n.translate("Normal"), "normal"],
                [I18n.translate("Hoch"), "high"],
              ].map(([name, key]) => [
                name,
                key === (composeForm.importance || "normal") ? "check" : "flag",
                () => {
                  composeForm.importance = key;
                  draftChanged();
                  notify(I18n.translate("Wichtigkeit: ") + name);
                },
              ]),
            ),
        ],
      ]);
    tool.append(
      send,
      ...(["reply","replyAll"].includes(type)&&m?.folder_kind==="inbox"?[button("Senden und archivieren","archive",async()=>{
        if(sending||committed)return;archive26=true;
        try{return await startSend()}finally{archive26=false}
      })]:[]),
      ib(I18n.translate("Versandoptionen"), "chevron_down", sendOptions),
      MailDocuments.bindReminder(()=>composeForm.reply_due||"",date=>{composeForm.reply_due=date;draftChanged();}),
      MailSecurity.composer(composeForm),
      button(I18n.translate("Entwurf speichern"), "drafts", () => saveDraft(true)),
      button(I18n.translate("Anhang"), "attachment", async () => {
        const paths = await pick("files", I18n.translate("Dateien anhängen"));
        if (paths) addFiles(paths);
      }),
      button(tr("Aus meinen Mails"),"attachment",()=>MailDocuments.pickAttachment(file=>{
        if(!fileList.some(x=>x.id===file.id || x.sourceId===file.id)){fileList.push({...file,sourceId:file.id});draftChanged();files();}
      },currentDraft)),
      button(I18n.translate("Adressbuch"), "contacts", addressBook),
      button(tr("Gruppe …"), "contacts", RecipientPicker.groups),
      button(I18n.translate("Vorlagen"), "notes", templates),
    );
    RecipientPicker.install();
    if (["REQUEST","CANCEL"].includes(composeForm.calendar?.method)) {
      for (const [field,role,label] of [["c-to",tr("Erforderlich"),tr("An")],["c-cc",tr("Optional"),tr("Cc")]]) {
        const input = document.getElementById(field);
        const row = input.closest(".recipient-row");
        const pick = row.querySelector("[data-recipient-field]");
        input.dataset.roleLabel = role;
        input.setAttribute("aria-label",role);
        pick.textContent = role + " …";
        pick.title = role + " (" + label + ")";
        row.style.gridTemplateColumns = "9em minmax(0,1fr)";
      }
      if(composeForm.calendar.method==="REQUEST" && composeForm.calendar.event && typeof MeetingExtras!=="undefined"){
        send.disabled=true;
        const preflight=MeetingExtras.invitation(composeForm.calendar.event,editor,
          ()=>[...addresses(val("c-to")),...addresses(val("c-cc"))].map(emailOf),draftChanged);
        conferenceReview=async (...args)=>(await preflight)(...args);
        await preflight;
        send.disabled=false;
      }
      // Blind copies can receive the mail but are never entered as attendees.
      const hide = $("#c-hide-addresses");
      if (hide) hide.hidden = true;
    }
    for (const button of app.querySelectorAll("[data-recipient-field]")) {
      button.onclick = wrap(() => RecipientPicker.book(button.dataset.recipientField));
    }
    const fmt = $("#format");
    Availability.reset28();if(type==="draft")Availability.restore29(m?.extra?.slots29);
    RichMail.install(editor,fmt,templateButton(editor,draftChanged),sig,Smileys,plain,{
      attachCard(file){fileList.push(file);draftChanged();files()},
      attachDrawing(png) {
        const name=tr("Zeichnung");
        let index=1,filename=name+".png";
        while(fileList.some(file=>file.filename===filename))filename=name+" "+(++index)+".png";
        fileList.push({filename,ink_png:png});
        draftChanged();
        files();
      }
    });
    function addFiles(paths) {
      const before = fileList.length;
      for (const path of paths) {
        if (!fileList.some(file => file.path === path))
          fileList.push({path, filename:path.split(/[\\/]/).pop()});
      }
      if (fileList.length === before) return;
      draftChanged();
      files();
    }
    window.sioniComposeDrop = wrap(async data => {
      const ready = !AppLock.locked && !view.inert && !$("#dialog").open && !sending && !committed;
      view.classList.toggle("file-drop", ready && data === "enter");
      if (!ready || data === "enter" || data === "leave") return;
      dropping = true;
      view.inert = true;
      try {
        const paths = await call("composeDroppedFiles",{paths:data});
        if (!AppLock.locked) addFiles(paths);
      } finally {
        dropping = false;
        view.inert = committed;
      }
    });
    let sizeRun24=0;
    function files() {
      const box = $("#c-files"),generation=++sizeRun24;
      const local=fileList.filter(f=>f.path);
      if(local.length)call("studio16",{op:"sizes24",paths:local.map(f=>f.path)}).then(sizes=>{
        if(!box.isConnected||state.locked||sizeRun24!==generation)return;
        const limit=Number(localStorage.getItem("limit24:"+state.root)??10);
        if(limit>0&&sizes.some(n=>n>=limit*1048576)){
          const hint=document.createElement("small");
          hint.textContent="Große Anlage · OneDrive-Link bis 64 MiB möglich. Externe Empfänger haben meist keinen Zugriff. Ohne Bestätigung bleibt die Datei angehängt.";
          box.append(hint)
        }
      }).catch(()=>{});
      box.replaceChildren();
      box.hidden = !fileList.length;
      for (const f of fileList) {
        const b = button((f.filename || I18n.translate("Anhang")) + " ×", "attachment", () => {
          fileList = fileList.filter((a) => a !== f);
          draftChanged();
          files();
        });
        AttachmentPreview.bindDrag(b, f);
        box.append(b);
        if(f.path)box.append(button("Als Link …","link",()=>Comfort18.share(f,url=>{
          if(!editor.isConnected||!fileList.includes(f))throw Error("Entwurf geändert. Freigabe prüfen.");
          const line=document.createElement("div");line.textContent=f.filename+" · "+url;editor.append(line);
          fileList=fileList.filter(x=>x!==f);draftChanged();files()
        })));
      }
    }
    renderFiles24=files;files();
    if (forward?.notice) {
      composeStatus(forward.notice);
      notify(forward.notice);
    }
    app.addEventListener("input", event => {
      event.target.removeAttribute("aria-invalid");
      draftChanged();
    });
    if(type==="new" && seed.favoriteList) {
      const current=(await call("contactLists")).find(g=>g.id===seed.favoriteList && g.name===seed.listName);
      if(!current || AppLock.locked)notify(tr("Kontaktliste fehlt."));
      else RecipientPicker.insertGroup(current.members,seed.listVisibility!=="cc",true,current);
    } else if(inline && (inline.text || inline.html || Object.keys(inline.options||{}).length)){
      draftChanged();await saveDraft(false);
      await call("inlineWrite",{id:seed.inlineSource,before:inline.text,beforeHtml:inline.html,beforeOptions:inline.options,options:{},text:"",html:""}).catch(e=>notify(e.message));
      editor.focus();
    }else {if(asNew || seed.mailAttachment || seed.mailAttachments?.length){draftChanged();await saveDraft(false);} $("#c-to").focus();}
    await call("title", {
      title:
        (type === "draft"
          ? tr("Entwurf bearbeiten")
          : type === "new" || asNew
            ? I18n.translate("Neue E-Mail")
            : subject) + " · Sioni Mail Studio",
    });
  }
  function documentPlain(html) {
    if (!html) return "";
    const temp = document.createElement("template");
    temp.innerHTML = Reader.sanitize(html).markup;
    return temp.content.textContent || "";
  }
  function addressBook() { return RecipientPicker.book(); }
  let renderFiles24=()=>{};
  async function templates() {
    const list = await call("organizer", { table: "message_templates" });
    const outlookChoices = await OutlookFiles.choices();
    const sel=window.getSelection(),ed=$("#c-edit");
    const selection=sel?.rangeCount&&ed.contains(sel.anchorNode)&&ed.contains(sel.focusNode)?sel.getRangeAt(0).cloneRange():null;
    const choice = list.map((t) => [
      t.name,
      "notes",
      async () => {
        const copies=await call("studio16",{op:"copies24",id:t.id});
        if(copies.length&&!await Planning133.confirmText("Vorlagenanlagen übernehmen",copies.map(f=>f.filename+" · "+f.size+" B").join("\n"),"Einfügen"))return;
        if(!ed.isConnected||state.locked)return;
        ComposeTools.insertTemplate(ed,selection,t,true);
        if(copies.length){fileList.push(...copies);renderFiles24()}
        draftChanged();
      },
    ]);
    if(fileList.length)choice.push(["Vorlage mit Anlagen speichern …","attachment",()=>{
      const box=document.createElement("div"),name=document.createElement("input");name.required=true;name.placeholder=name.ariaLabel="Vorlagenname";box.className="work19";box.append(name);
      const files=[...fileList];for(const f of files)box.append(document.createTextNode(f.filename),document.createElement("br"));
      const body=ComposeTools.selectionBody(ed,selection,true);
      modal("Lokale Kopien in der Profildatenbank speichern",box,async()=>{
        await call("studio16",{op:"template24",files,data:{name:name.value.trim(),subject:val("c-subject"),body}});notify("Vorlage gespeichert.")
      })
    }]);
    choice.push(...outlookChoices, [tr("Als OFT-Vorlage speichern …"), "download", () => OutlookFiles.exportDraft(collectForm())]);
    choice.push([
      I18n.translate("Text als Vorlage speichern"),
      "plus",
      () =>
        item("message_templates", 0, {
          subject: val("c-subject"),
          body: ComposeTools.selectionBody(ed,selection,true),
        }),
    ]);
    menu(I18n.translate("Nachrichtenvorlagen"), choice);
  }
  return {
    mentionsAttachment, documentPlain, templateButton,
    section,
    importPath,
    finishImport,
    editCollection,
    manageSteps,
    archive,
    syncCollections,
    folderMenu,
    mailboxStats,
    account,
    folder,
    move,
    item,
    search,
    rule,
    exportMail,
    compose,
    saveDraft,
    finishDraft,
    draftChanged,
    get sending() { return sending; },
  };
})();
