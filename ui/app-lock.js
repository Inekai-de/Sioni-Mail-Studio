"use strict";
const AppLock = (() => {
  let access={enabled:false, locked:false, totp:false, epoch:-1};
  let ready, booting=false;
  const screen=()=>document.getElementById("app-lock-screen");
  function field(parent,label,name,opts={}) {
    const row=document.createElement("label");row.className="field";row.textContent=label;
    const input=document.createElement("input");input.name=name;input.type=opts.type || "text";
    input.autocomplete=opts.autocomplete || "off";input.spellcheck=false;
    if (opts.numeric) {input.inputMode="numeric";input.maxLength=6;}
    if (opts.readOnly) input.readOnly=true; else input.required=true;
    row.append(input);parent.append(row);return input;
  }
  function paragraph(parent,text) {const el=document.createElement("p");el.textContent=text;parent.append(el);return el;}
  function update(status) {
    if (!status || status.epoch<access.epoch) return;
    const wasLocked=access.locked;
    access=status;
    const dlg=screen(), form=dlg.querySelector("form");
    document.body.classList.toggle("app-is-locked",access.locked);
    $("#app").inert=access.locked;
    const shortcut=$(".controls .lock-now");
    if (shortcut) shortcut.hidden=!access.enabled;
    if (access.locked) {
      MailPictures.reset();
      if (typeof CalendarActions!=="undefined") CalendarActions.reset();
      SidebarOrder.cancel();
      AttachmentPreview.close();
      if ($("#dialog-body .lock-config, #dialog-body .mail-history")) {formDone();$("#dialog-body").replaceChildren();}
      $("#toast").hidden=true;
      form.elements.code.closest("label").hidden=!access.totp;
      form.elements.code.required=access.totp;
      dlg.querySelector(".lock-recovery-hint").hidden=!access.totp;
      if (!dlg.open) {form.reset();dlg.querySelector(".lock-error").textContent="";dlg.showModal();form.elements.password.focus();}
      if (mode==="main") call("appLockScreenReady").catch(()=>{});
    } else {
      if (dlg.open) {dlg.close();form.reset();dlg.querySelector(".lock-error").textContent="";}
      if (ready && !booting) {booting=true;ready().catch(e=>$("#app").replaceChildren(emptyState("info",e.message)));}
      else if (wasLocked && mode==="main") window.sioniChanged?.();
    }
  }
  async function lockNow() {await Notes15.save();update(await call("appLockNow"));}
  function control() {
    const btn=ib(I18n.translate("App sperren (Strg+Umschalt+L)"),"lock",lockNow);
    btn.classList.add("lock-now");btn.hidden=!access.enabled;return btn;
  }
  async function start(boot) {
    ready=boot;
    const dlg=screen(), form=dlg.querySelector("form"), submit=form.querySelector('button[type="submit"]');
    dlg.addEventListener("cancel",e=>e.preventDefault());
    form.onsubmit=async e=>{
      e.preventDefault();if (submit.disabled) return;submit.disabled=true;
      const error=dlg.querySelector(".lock-error");error.textContent="";
      try {
        const hadFactor=access.totp;
        const status=await call("appUnlock",{password:form.elements.password.value,code:form.elements.code.value});
        update(status);
        if (hadFactor && !status.totp && !status.locked) notify(I18n.translate("Authenticator entfernt. Unter Einstellungen → Passwortschutz kannst du einen neuen koppeln."));
      }
      catch(err){error.textContent=err.message;form.elements.password.select();}
      finally {submit.disabled=false;}
    };
    document.addEventListener("keydown",e=>{
      if (e.ctrlKey && e.shiftKey && !e.altKey && e.code==="KeyL" && access.enabled) {
        e.preventDefault();e.stopImmediatePropagation();
        if (!access.locked) lockNow().catch(showError);
      }
    },true);
    update(await call("appLockStatus"));
  }
  async function configure(target) {
    const existing=access.enabled, needSetup=target==="totp";
    const body=document.createElement("div");body.className="lock-config";
    const current=existing ? field(body,I18n.translate("Aktuelles Passwort"),"password",{type:"password",autocomplete:"current-password"}) : null;
    const oldCode=access.totp ? field(body,I18n.translate("Aktueller Authenticator- oder Wiederherstellungscode"),"code",{autocomplete:"one-time-code"}) : null;
    let first,confirm,verify;
    if (!existing || target==="change") {
      first=field(body,existing?I18n.translate("Neues Passwort"):I18n.translate("Passwort"),"newPassword",{type:"password",autocomplete:"new-password"});
      const tools=PasswordGuide.attach(body,first);
      confirm=field(body,I18n.translate("Passwort wiederholen"),"repeat",{type:"password",autocomplete:"new-password"});
      tools.onUse=()=>{confirm.value="";confirm.focus();};
    }
    if (needSetup) {
      const data=await call("appLockEnroll");
      if (access.locked) return;
      const setup=document.createElement("section");setup.className="auth-pair";
      const qr=document.createElement("canvas");qr.setAttribute("role","img");qr.setAttribute("aria-label",I18n.translate("QR-Code für die Authenticator-App"));
      AuthenticatorQR.draw(qr,data.secret);
      const instructions=document.createElement("div");
      const heading=document.createElement("h3");heading.textContent=I18n.translate("Authenticator koppeln");instructions.append(heading);
      paragraph(instructions,I18n.translate("Öffne deine Authenticator-App, füge ein Konto hinzu und scanne diesen QR-Code."));
      const manual=document.createElement("details"), summary=document.createElement("summary");
      summary.textContent=I18n.translate("Schlüssel manuell eingeben");manual.append(summary);
      field(manual,I18n.translate("Einrichtungsschlüssel"),"secret",{readOnly:true}).value=data.secret;
      instructions.append(manual);setup.append(qr,instructions);body.append(setup);
      field(body,I18n.translate("Einmaliger Wiederherstellungscode"),"recovery",{readOnly:true}).value=data.recovery;
      paragraph(body,I18n.translate("Bewahre den Wiederherstellungscode getrennt auf. Bei Verlust des Authenticators entsperrst du die App einmal mit Passwort und Wiederherstellungscode. Danach kannst du einen neuen Authenticator koppeln."));
      const ack=document.createElement("label");ack.className="check";
      const check=document.createElement("input");check.type="checkbox";check.required=true;
      ack.append(check,document.createTextNode(I18n.translate("Wiederherstellungscode gesichert")));body.append(ack);
      verify=field(body,I18n.translate("Sechsstelliger Bestätigungscode"),"enrollmentCode",{numeric:true,autocomplete:"one-time-code"});
    }
    const title=target==="off" ? I18n.translate("Passwortschutz ausschalten") : (target==="change" ? I18n.translate("Passwort ändern") : needSetup ? I18n.translate("Passwort und Authenticator einrichten") : existing ? I18n.translate("Zweiten Faktor ausschalten") : I18n.translate("App-Passwort einrichten"));
    modal(title,body,async()=>{
      if (first && first.value!==confirm.value) throw Error(I18n.translate("Die beiden Passwörter stimmen nicht überein."));
      const status=await call("appLockConfigure",{target,password:current?.value||"",code:oldCode?.value||"",
        newPassword:first?.value||"",enrollmentCode:verify?.value||""});
      update(status);
      body.replaceChildren();
      await Forms.section("settings");
      notify(target==="change" ? I18n.translate("Dein Passwort wurde geändert.") : status.enabled ? (status.totp ? I18n.translate("Passwort und Zwei-Faktor-Anmeldung sind aktiv.") : I18n.translate("Die Anmeldung mit Passwort ist aktiv.")) : I18n.translate("Der Passwortschutz ist ausgeschaltet."));
    },target==="off" ? I18n.translate("Passwortschutz ausschalten") : I18n.translate("Speichern"));
    $("#dialog .cancel").textContent=I18n.translate("Abbrechen");
    const modalDialog=$("#dialog");
    modalDialog.addEventListener("close",()=>{if(!body.isConnected || !modalDialog.open) body.replaceChildren();},{once:true});
  }
  function settings(view,group) {
    const item=group(view,I18n.translate("Anmeldung beim Öffnen"),access.enabled
      ? (access.totp ? I18n.translate("Passwort und Authenticator sind aktiv.") : I18n.translate("Die Anmeldung mit Passwort ist aktiv."))
      : I18n.translate("Der Passwortschutz ist ausgeschaltet. Du kannst für dieses Profil ein Passwort und auf Wunsch einen Authenticator einrichten."));
    const actions=document.createElement("div");actions.className="lock-actions";item.append(actions);
    if (access.enabled) {
      actions.append(button(I18n.translate("Jetzt sperren"),"lock",lockNow,"primary"),
        button(I18n.translate("Passwort ändern"),"edit",()=>configure("change")),
        button(access.totp?I18n.translate("Zweiten Faktor ausschalten"):I18n.translate("Authenticator hinzufügen"),"shield",()=>configure(access.totp?"password":"totp")),
        button(I18n.translate("Passwortschutz ausschalten"),"lock",()=>configure("off")));
    } else {
      actions.append(button(I18n.translate("Passwort einrichten"),"lock",()=>configure("password"),"primary"),
        button(I18n.translate("Passwort und Authenticator einrichten"),"shield",()=>configure("totp")));
    }
    paragraph(item,I18n.translate("Mit dem Schloss oben im Hauptfenster oder Strg+Umschalt+L sperrst du alle Sioni-Fenster. Offene Entwürfe stehen nach dem Entsperren wieder bereit."));
    paragraph(item,I18n.translate("Die Sperre schützt den Zugriff über die App. Für die Profildateien gelten die Zugriffsrechte deines Windows-Kontos."));
  }
  return {start,update,control,settings,get locked(){return access.locked;}};
})();
window.sioniAccess=status=>AppLock.update(status);

