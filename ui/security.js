"use strict";
const MailSecurity = (() => {
  let selectedAccount = 0;
  const modeLabels = I18n.table(() => ({
    sign: tr("Signieren"),
    encrypt: tr("Verschlüsseln"),
    both: tr("Signieren und verschlüsseln"),
  }));
  function exportName(key, secret = false) {
    const template = secret ? "Privater-Schluessel-{id}.asc" : "Oeffentlicher-Schluessel-{id}.asc";
    return tr(template, {id:key.slice(-12)});
  }
  const fingerprint = (f) =>
    String(f)
      .match(/.{1,4}/g)
      ?.join(" ") || "";
  async function guide(account,email) {
    let ring = await call("pgpKeys",{account});
    const reload = async () => {ring = await call("pgpKeys",{account});};
    function heading(step,title,explanation) {
      const progress = tr("Schritt {step} von {total} · {mailbox}", {step:I18n.number(step), total:I18n.number(3), mailbox:email});
      return '<div class="pg-guide"><p class="pg-step">' + esc(progress) + '</p><h3>' + esc(title) + '</h3><p>' + esc(explanation) + '</p></div>';
    }
    function own() {
      const mine = ring.keys.filter(k => k.secret && k.usable && k.can_sign && k.can_encrypt && k.emails.some(a=>a.toLowerCase()===email.toLowerCase()));
      const pinned = ring.pins.find(p=>p.address.toLowerCase()===email.toLowerCase());
      const defaultKey = mine.find(k=>k.fingerprint===pinned?.fingerprint) || mine[0];
      const html = heading(1,tr("Dein eigener Schlüssel"),tr("Deinen öffentlichen Schlüssel kannst du weitergeben. Mit deinem privaten Schlüssel liest du verschlüsselte Post und unterschreibst Nachrichten."));
      if (mine.length) {
        modal(I18n.translate("OpenPGP einrichten"),html+I18n.html('<label class="field">Vorhandenen eigenen Schlüssel verwenden<select id="guided-own"></select></label><p>Der vollständige Fingerabdruck unterscheidet Schlüssel mit derselben Adresse.</p>'),async () => {
          const chosen = $("#guided-own").value;
          if (chosen !== pinned?.fingerprint) await call("pgpBind",{account,address:email,fingerprint:chosen});
          share(chosen);
        },tr("Diesen Schlüssel verwenden"));
        for (const k of mine) $("#guided-own").add(new Option(fingerprint(k.fingerprint),k.fingerprint,false,k===defaultKey));
      } else {
        const body = modal(I18n.translate("OpenPGP einrichten"),html+I18n.html('<p>Wähle ein eigenes Schlüsselpasswort und bewahre es sicher auf. Du brauchst es später auch für die Wiederherstellung.</p><label class="field">Schlüsselpasswort<input id="guided-pass" type="password" autocomplete="new-password" required></label><label class="field">Passwort wiederholen<input id="guided-repeat" type="password" autocomplete="new-password" required></label>'), async () => {
          const pass=$("#guided-pass"), again=$("#guided-repeat");
          if (pass.value!==again.value) throw Error(tr("Die Passwörter stimmen nicht überein."));
          const task=call("pgpGenerate",{account,passphrase:pass.value});
          pass.value="";again.value="";
          const key=await task;
          if (!$("#dialog").open || !body.contains(pass)) return;
          await reload(); if ($("#dialog").open && body.contains(pass)) share(key);
        },tr("Schlüssel erstellen"));
        body.append(button(tr("Eigenen Schlüssel aus Sicherung importieren"),"upload",async () => {
          const path=await pick("file",tr("Eigenen Schlüssel importieren"),["asc","gpg","pgp"]);
          if (!path) return;
          await call("pgpImport",{path}); await reload(); own();
        }));
      }
    }
    function share(key) {
      const body=modal(I18n.translate("OpenPGP einrichten"),heading(2,tr("Öffentlichen Schlüssel weitergeben"),tr("Speichere die öffentliche Datei und schicke sie als Anhang an deine Kontaktperson. Damit kann sie dir verschlüsselt schreiben."))+I18n.html('<p>Dein Fingerabdruck</p><code class="full-fingerprint">')+esc(fingerprint(key))+'</code>',()=>contacts(key),tr("Weiter zum Kontakt"));
      body.append(button(tr("Öffentlichen Schlüssel speichern"),"download",async () => {
        const path=await pick("save",tr("Öffentlichen Schlüssel speichern"),["asc"],exportName(key));
        if (path) {await call("pgpExport",{fingerprint:key,secret:false,path}); notify(tr("Öffentlicher Schlüssel gespeichert."));}
      }),button(I18n.translate("Zurück"),"chevron_left",own));
    }
    function contacts(key) {
      const entries = ring.keys.filter(k=>k.usable && k.can_encrypt).flatMap(k=>(k.emails || []).filter(address=>address.toLowerCase()!==email.toLowerCase()).map(address=>({address,key:k.fingerprint})));
      const body=modal(I18n.translate("OpenPGP einrichten"),heading(3,tr("Schlüssel deiner Kontaktperson bestätigen"),tr("Öffne die öffentliche Schlüsseldatei deiner Kontaktperson. Vergleicht den vollständigen Fingerabdruck über einen zweiten Weg, zum Beispiel am Telefon.")),async () => {
        const select=$("#guided-contact");
        if (select) {
          const v=entries[Number(select.value)];
          if (!$("#guided-check").checked) throw Error(tr("Vergleiche zuerst den vollständigen Fingerabdruck und bestätige die Übereinstimmung."));
          await call("pgpBind",{account,address:v.address,fingerprint:v.key});
          notify(tr("Schlüssel für {address} bestätigt.",{address:v.address}));
        }
        await Forms.section("settings");
      },entries.length ? tr("Kontakt bestätigen") : tr("Später fortsetzen"));
      body.append(button(tr("Öffentlichen Kontaktschlüssel importieren"),"upload",async () => {
        const path=await pick("file",tr("Öffentlichen Kontaktschlüssel importieren"),["asc","gpg","pgp"]); if (!path) return;
        await call("pgpImport",{path});await reload();contacts(key);
      }));
      if (entries.length) {
        body.insertAdjacentHTML("beforeend",I18n.html('<label class="field">Adresse und Schlüssel<select id="guided-contact"></select></label><code class="full-fingerprint" id="guided-fingerprint"></code><p id="guided-prior"></p><label class="check"><input type="checkbox" id="guided-check">Ich habe den vollständigen Fingerabdruck auf einem zweiten Weg verglichen.</label>'));
        const sel=$("#guided-contact");
        for (const [i,v] of entries.entries()) sel.add(new Option(v.address+" · "+v.key.slice(-12),i));
        function show() {
          const v=entries[Number(sel.value)],old=ring.pins.find(p=>p.address===v.address);
          $("#guided-fingerprint").textContent=fingerprint(v.key);
          $("#guided-prior").textContent=old ? (old.fingerprint===v.key ? tr("Dieser Schlüssel ist für die Adresse bereits bestätigt.") : tr("Diese Auswahl ersetzt den bisher bestätigten Schlüssel für {address}.",{address:v.address})) : "";
          $("#guided-check").checked=false;
        }
        sel.onchange=show; show();
        body.append(button(tr("Ohne Kontakt beenden"),"check",async()=>{formDone(); await Forms.section("settings");}));
      } else body.append(document.createTextNode(tr("Du kannst die Kontaktperson später hinzufügen. Dein eigener Schlüssel bleibt eingerichtet.")));
      body.append(button(I18n.translate("Zurück"),"chevron_left",()=>share(key)));
    }
    own();
  }
  async function settings(view, group) {
    const box = group(
      view,
      tr("Verschlüsselte E-Mail einrichten"),
      tr("Wähle dein Postfach. Der Assistent begleitet dich vom eigenen Schlüssel bis zur ersten bestätigten Kontaktadresse."),
    );
    if (!state.accounts.length) {
      box.append(emptyState("mail", tr("Für deinen eigenen Schlüssel brauchst du ein Postfach.")),button(I18n.translate("Konto hinzufügen"),"plus",()=>Forms.account(),"primary"));
      return;
    }
    const pickAccount = document.createElement("select");
    pickAccount.ariaLabel = tr("Postfach für OpenPGP");
    for (const a of state.accounts) pickAccount.add(new Option(a.email, a.id));
    if (state.accounts.some((a) => a.id === selectedAccount))
      pickAccount.value = String(selectedAccount);
    const account = (selectedAccount = Number(pickAccount.value));
    const name = state.accounts.find((a) => a.id === account).email;
    pickAccount.onchange = wrap(() => {
      selectedAccount = +pickAccount.value;
      return Forms.section("settings");
    });
    const tools = document.createElement("div");
    tools.className = "toolrow";
    const field=document.createElement("label"); field.className="field"; field.append(document.createTextNode(I18n.translate("Postfach")),pickAccount);
    box.append(field,button(tr("Geführt einrichten"),"lock",()=>guide(account,name),"primary"));
    const advanced=document.createElement("details"); advanced.className="provider-detail";
    advanced.innerHTML=I18n.html("<summary>Schlüssel manuell erstellen oder importieren</summary>"); advanced.append(tools); box.append(advanced);
    async function refresh() {
      if (state.page === "settings") await Forms.section("settings");
    }
    tools.append(
      button(tr("Eigenen Schlüssel erstellen"), "plus", () => {
        modal(
          tr("OpenPGP-Schlüssel erstellen"),
          "<p>" +
            esc(name) +
            I18n.html('</p><label class="field">Schlüsselpasswort<input id="pg-pass" type="password" autocomplete="new-password" required></label><label class="field">Passwort wiederholen<input id="pg-confirm" type="password" autocomplete="new-password" required></label>'),
          async () => {
            const first = $("#pg-pass"),
              second = $("#pg-confirm");
            if (first.value !== second.value)
              throw Error(tr("Die Passwörter stimmen nicht überein."));
            const task = call("pgpGenerate", {
              account,
              passphrase: first.value,
            });
            first.value = "";
            second.value = "";
            const key = await task;
            notify(tr("Eigener Schlüssel erstellt · {fingerprint}",{fingerprint:fingerprint(key)}));
            await refresh();
          },
          tr("Schlüssel erstellen"),
        );
      }),
      button(tr("Schlüssel importieren"), "upload", async () => {
        const path = await pick("file", tr("OpenPGP-Schlüssel importieren"), [
          "asc",
          "gpg",
          "pgp",
        ]);
        if (path) {
          await call("pgpImport", { path });
          await refresh();
          notify(tr("Schlüssel importiert."));
        }
      }),
    );
    const keyring = await call("pgpKeys", { account });
    if (!box.isConnected) return;
    const list = group(view, tr("Schlüssel und bestätigte Adressen"));
    if (!keyring.keys.length) {
      list.append(
        emptyState("shield", tr("Noch keine OpenPGP-Schlüssel vorhanden.")),
      );
      return;
    }
    for (const k of keyring.keys) {
      const row = document.createElement("section");
      row.className = "settingsrow key-row";
      const title = document.createElement("h3");
      const identity = (k.emails || []).join(", ") || tr("Schlüssel ohne E-Mail-Adresse");
      title.innerHTML = icon("lock")+"<span>"+esc(identity)+"</span>";
      const fp = document.createElement("code");
      fp.textContent = fingerprint(k.fingerprint);
      const detail = document.createElement("small");
      const assigned = keyring.pins
        .filter((p) => p.fingerprint === k.fingerprint)
        .map((p) => p.address);
      detail.textContent = [
        k.secret ? tr("Eigener Schlüssel") : tr("Öffentlicher Schlüssel"),
        !k.usable ? tr("Abgelaufen oder gesperrt") : "",
        assigned.length ? tr("Bestätigt für {addresses}",{addresses:assigned.join(", ")}) : "",
      ]
        .filter(Boolean)
        .join(" · ");
      const bar = document.createElement("div");
      bar.className = "toolrow";
      row.append(title, fp, detail, bar);
      list.append(row);
      if (k.usable)
        for (const address of k.emails) {
          const confirmed = assigned.includes(address);
          bar.append(
            button(
              confirmed
                ? tr("Zuordnung für {address} lösen",{address})
                : tr("{address} bestätigen",{address}),
              "shield",
              () => {
                const previous = keyring.pins.find(
                  (p) => p.address === address,
                );
                const info = confirmed ? tr("Die Zuordnung für {address} aufheben?",{address}) : [
                  address+" · "+fingerprint(k.fingerprint),
                  previous ? tr("Diese Auswahl ersetzt den bisher bestätigten Schlüssel.") : "",
                  tr("Vergleiche den Fingerabdruck mit dem deiner Kontaktperson."),
                ].filter(Boolean).join(" ");
                confirmBox(
                  confirmed
                    ? tr("Schlüsselzuordnung lösen")
                    : tr("Fingerabdruck bestätigen"),
                  info,
                  async () => {
                    await call("pgpBind", {
                      account,
                      address,
                      fingerprint: confirmed ? "" : k.fingerprint,
                    });
                    await refresh();
                  },
                  confirmed ? tr("Zuordnung lösen") : tr("Fingerabdruck bestätigt"),
                );
              },
            ),
          );
        }
      async function save(secret) {
        const path = await pick(
          "save",
          secret
            ? tr("Privaten Schlüssel sichern")
            : tr("Öffentlichen Schlüssel speichern"),
          ["asc"],
          exportName(k.fingerprint,secret),
        );
        if (path) {
          await call("pgpExport", { fingerprint: k.fingerprint, secret, path });
          notify(tr("Schlüssel gespeichert."));
        }
      }
      bar.append(
        button(tr("Öffentlichen Schlüssel exportieren"), "download", () =>
          save(false),
        ),
      );
      if (k.secret)
        bar.append(
          button(tr("Privaten Schlüssel sichern"), "download", () =>
            confirmBox(
              tr("Privaten Schlüssel sichern"),
              tr("Bewahre diese Datei zusammen mit deinem Schlüsselpasswort an einem geschützten Ort auf."),
              () => save(true),
              I18n.translate("Speicherort wählen"),
            ),
          ),
        );
    }
  }
  async function smimeSettings(view, group) {
    const box=group(view,tr("S/MIME-Zertifikate"),tr("Wähle für jedes Postfach ein eigenes Zertifikat mit privatem Schlüssel. Windows verwaltet den Schlüssel. Für verschlüsselte Mails braucht Sioni zusätzlich das öffentliche Zertifikat des Empfängers."));
    const acct=document.createElement("select"); acct.ariaLabel=tr("S/MIME-Postfach");
    for(const a of state.accounts)acct.add(new Option(a.email,a.id));
    box.append(acct);
    const own=document.createElement("div"), peers=document.createElement("div"); box.append(own);
    const personal=button(tr("Eigenes Zertifikat importieren …"),"upload",async()=>{
      const path=await pick("file",tr("Eigenes Zertifikat importieren"),["pfx","p12"]);
      if(path){await call("smimeOwnImport",{path});await refresh();}
    });
    box.append(personal);
    const to=group(view,tr("Empfängerzertifikate"),tr("Vergleiche beim manuellen Import den SHA-256-Fingerabdruck mit der Kontaktperson. Beim Prüfen einer signierten Mail kann Sioni ein von Windows bestätigtes Zertifikat automatisch übernehmen."));
    to.append(button(tr("Empfängerzertifikat importieren …"),"upload",async()=>{
      const path=await pick("file",tr("Öffentliches S/MIME-Zertifikat"),["cer","crt","pem","der"]);
      if(!path)return;
      const cert=await call("smimeCertInfo",{path});
      const body=document.createElement("div"), address=document.createElement("strong"), key=document.createElement("p");
      address.textContent=cert.email; key.textContent=fingerprint(cert.fingerprint); key.className="fingerprint";
      body.append(address,key,document.createTextNode(tr("Stimmt dieser Fingerabdruck mit dem der Kontaktperson überein?")));
      modal(tr("Empfängerzertifikat bestätigen"),body,async()=>{await call("smimeCertSave",{path,fingerprint:cert.fingerprint});await refresh();},tr("Zertifikat übernehmen"));
    }),peers);
    async function refresh(){
      const account=Number(acct.value);
      let keys;
      try {keys=await call("smimeKeys",{account});}
      catch(e){
        if (box.isConnected && account===Number(acct.value)) own.textContent=e.message;
        return;
      }
      if(!box.isConnected || account!==Number(acct.value))return;
      own.replaceChildren();peers.replaceChildren();
      if(!keys.own.length) own.textContent=tr("Für dieses Postfach ist noch kein eigenes Zertifikat mit privatem Schlüssel verfügbar.");
      else {
        const choose=document.createElement("select");choose.ariaLabel=tr("Eigenes Zertifikat");
        if(keys.own.length>1&&!keys.selected)choose.add(new Option(tr("Zertifikat auswählen"),""));
        for(const c of keys.own)choose.add(new Option(c.email+" · "+fingerprint(c.fingerprint),c.fingerprint));
        if(keys.selected)choose.value=keys.selected;
        choose.onchange=wrap(async()=>{await call("smimeBind",{account,fingerprint:choose.value});notify(tr("Zertifikat zugeordnet."));});own.append(choose);
      }
      if(!keys.peers.length)peers.textContent=tr("Noch keine Empfängerzertifikate gespeichert.");
      for(const c of keys.peers){const row=document.createElement("div"), label=document.createElement("span");row.className="provider-line";
        label.textContent=c.email+" · "+fingerprint(c.fingerprint);row.append(label,button(I18n.translate("Entfernen"),"trash",()=>confirmBox(tr("Zertifikat entfernen"),c.email,async()=>{await call("smimeForget",{email:c.email});await refresh();},I18n.translate("Entfernen"))));peers.append(row);}
    }
    acct.onchange=wrap(refresh);await refresh();
  }
  function composer(form) {
    const b=button("OpenPGP / S/MIME","shield",()=>{
      const items=[[tr("Ohne Nachrichtenschutz"),!form.pgp&&!form.smime?"check":"mail",()=>apply("","")]];
      for(const [field,title] of [["pgp","OpenPGP"],["smime","S/MIME"]])
        for(const [value,label] of Object.entries(modeLabels))
          items.push([title+" · "+label,form[field]===value?"check":"shield",()=>apply(field,value)]);
      menu(tr("Nachrichtenschutz"),items);
    });
    function apply(field,value){form.pgp=field==="pgp"?value:"";form.smime=field==="smime"?value:"";Forms.draftChanged();render();}
    function render(){
      const mode=form.smime||form.pgp;
      const title=mode ? (form.smime?"S/MIME":"OpenPGP")+" · "+modeLabels[mode] : "OpenPGP / S/MIME";
      b.querySelector(".txt").textContent=title;b.title=title;b.setAttribute("aria-label",title);b.setAttribute("aria-pressed",String(!!mode));
    }
    render();return b;
  }
  function smimeBanner(m,refresh){
    const box=document.createElement("div"),info=document.createElement("span");box.className="image-tools crypto-status";
    const sig=m.smime_signature;
    info.textContent=sig ? (sig.trusted ? tr("S/MIME-Signatur und Absenderzertifikat bestätigt") : tr("S/MIME-Signatur korrekt · Absender oder Zertifikatskette unbestätigt")) :
       m.smime_opened ? tr("S/MIME entschlüsselt · ohne Signatur") : m.smime_kind==="encrypted" ? tr("S/MIME-verschlüsselte Nachricht") : tr("S/MIME-signierte Nachricht");
    if(sig)info.title=sig.email+" · "+fingerprint(sig.fingerprint);
    box.append(info);
    if(!m.smime_opened){
      const read=button(m.smime_kind==="encrypted"?tr("Entschlüsseln"):tr("Signatur prüfen"),"shield",async()=>{
        read.disabled=true;try{const detail=await call("smimeRead",{id:m.id});await refresh({...m,...detail});}
        finally{read.disabled=false;}
      });box.append(read);
    }return box;
  }
  const signatureLabels = {
    unsigned: "Ohne Signatur",
    trusted: "Signatur gültig · Schlüssel für diese Absenderadresse bestätigt",
    unconfirmed: "Signatur gültig · Schlüssel für diese Adresse noch unbestätigt",
    mismatch: "Signierschlüssel weicht vom bestätigten Schlüssel dieses Absenders ab",
    unknown: "Signatur ungeprüft · öffentlicher Schlüssel fehlt",
    invalid: "Signatur ungültig oder Schlüssel nicht mehr gültig",
  };
  function banner(m, refresh) {
    const encrypted = m.pgp_kind === "encrypt",
      box = document.createElement("div");
    box.className = "image-tools crypto-status";
    const info = document.createElement("span");
    if (m.signature) {
      const verdict = tr(signatureLabels[m.signature.state] || "Signatur ungeprüft");
      info.textContent = encrypted ? tr("Entschlüsselt · {signature}",{signature:verdict}) : verdict;
      box.dataset.verdict = m.signature.state;
      info.title = fingerprint(m.signature.fingerprint || "");
    } else {
      info.textContent = encrypted ? tr("OpenPGP-verschlüsselte Nachricht") : tr("OpenPGP-signierte Nachricht");
    }
    box.append(info);
    if (!m.signature) {
      const buttonRead = button(
        encrypted ? tr("Entschlüsseln") : tr("Signatur prüfen"),
        "shield",
        async () => {
          buttonRead.disabled = true;
          try {
            const detail = await call("pgpRead", { id: m.id });
            await refresh({ ...m, ...detail, pgp_opened: encrypted });
          } finally {
            buttonRead.disabled = false;
          }
        },
      );
      box.append(buttonRead);
    }
    return box;
  }
  return { settings, composer, banner, smimeSettings, smimeBanner };
})();
