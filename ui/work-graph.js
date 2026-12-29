"use strict";
// Keep the mail, calendar and collaborative permissions independent. The login
// has its own dialog so an address book or draft beneath it stays intact.
const WorkGraph=(()=>{
  const names={edit18:"Serverregeln bearbeiten",rooms18:"Freie Räume",away17:"Abwesenheit",rules17:"Serverregeln",recovery17:"Wiederherstellung",todo134:"Microsoft To Do",
    notesRead133:"OneNote als Entwurf",presence133:"Teams-Anwesenheit",share133:"In Teams teilen",
    notes132:"OneNote",report132:"Spam und Phishing melden",
    sharedSend:"Versand aus Gemeinschaftspostfächern",
    files:"Dateifreigaben",directory:"Firmenverzeichnis",tips:"Empfängerhinweise",recall:"Nachrichtenrückruf (Beta)",delegates:"Kalendervertretung",chat:"Besprechungschat"
  };
  const hints={edit18:"Serverregeln schreiben · MailboxSettings.ReadWrite",rooms18:"Firmenräume und Verfügbarkeit · Place.Read.All und Calendars.ReadBasic",away17:"Abwesenheitsantworten lesen und ändern · MailboxSettings.ReadWrite",rules17:"Posteingangsregeln lesen · MailboxSettings.Read",recovery17:"Gelöschte Mails lesen und nach Bestätigung zurückholen · Mail.ReadWrite",todo134:"To Do · Tasks.ReadWrite",
    notesRead133:"OneNote · Notes.Read",presence133:"Teams · Presence.Read.All + User.ReadBasic.All",share133:"Teams · Chat.Read + ChatMessage.Send",
    notes132:"Neue Seiten in deinem OneNote-Standardnotizbuch erstellen (Notes.Create).",
    report132:"Microsoft benötigt zum Melden einer Nachricht Lese- und Schreibzugriff (Mail.ReadWrite).",
    sharedSend:"Sioni darf mit deinem Geschäftskonto über Microsoft Graph aus freigegebenen Postfächern senden (Mail.Send.Shared). Die Postfachrechte vergibt deine Organisation.",
    delegates:"Freigaben deines Microsoft-Hauptkalenders anzeigen und nach Bestätigung ändern.",
    chat:"Über den Teams-Link die zugehörige Besprechung nachschlagen. Nachrichten werden dabei nicht gelesen.",
    files:"Verlinkte Dateien und sichtbare Rechte lesen. Eine Freigabe erfordert deine Bestätigung.",
    directory:"Personen und Gruppen im Firmenverzeichnis nachschlagen. Verteileränderungen erfordern zusätzlich eine Exchange-Anmeldung.",
    tips:"Ausgewählte Empfänger an Microsoft übermitteln und verfügbare Zustellhinweise abrufen.",
    recall:"Die Testschnittstelle benötigt Lese- und Schreibzugriff auf das Postfach. Der Erfolg eines Rückrufs ist nicht garantiert."
  };
  const accounts=()=> (state.accounts||[]).filter(a=>a.enabled&&!a.shared_parent&&!a.restore_pending&&
    ["outlook.office365.com","imap-mail.outlook.com"].includes(String(a.imap_host||"").toLowerCase())&&
    ["smtp.office365.com","smtp-mail.outlook.com"].includes(String(a.smtp_host||"").toLowerCase()));
  function available(id){return accounts().some(a=>a.id===Number(id));}
  function hasAccounts(){return accounts().length>0;}
  const node=(tag,cls="",label="")=>{const el=document.createElement(tag);el.className=cls;el.textContent=label;return el;};
  const get=(account,feature)=>call("workGraph",{op:"status",account,feature});
  async function args(feature,account=0,manage=false){
    if(!Object.hasOwn(names,feature))throw Error(tr("Ungültige Auswahl."));
    if(!manage && state.prefs?.work_offline)throw Error(tr("Du arbeitest offline. Wechsle für diese Aktion wieder in den Onlinemodus."));
    const list=accounts().filter(a=>!account||a.id===Number(account));
    if(!list.length)throw Error(tr("Bitte ein Microsoft-365-Geschäfts- oder Schulkonto einrichten."));
    if(!manage&&list.length===1 && (await get(list[0].id,feature)).connected) return {account:list[0].id};
    return new Promise((resolve,reject)=>{
      const dlg=node("dialog","work-grant"), form=node("form"), head=node("header"), body=node("div","work-grant-body"),
        info=node("p","dialog-detail"),status=node("p","dialog-detail"),error=node("p","work-grant-error"), foot=node("footer");
      dlg.setAttribute("aria-label",tr("Microsoft 365"));
      head.append(node("h2","",tr("Microsoft 365")));
      let busy=false,version=0,linked=false,result=null,ready=false;
      const exit=button(tr("Abbrechen"),"",()=>{if(busy){call("cancel").catch(()=>{});return;}dlg.close();});
      const ok=node("button","primary",tr("Anmelden"));ok.type="submit";ok.disabled=true;
      const disconnect=button(tr("Verbindung trennen"),"",async()=>{
        const v=++version;
        await call("workGraph",{op:"disconnect",account:+mailbox.value,feature:tool.value});
        if(v===version&&dlg.open){await refresh();status.textContent=tr("Zugang aus diesem Sioni-Profil entfernt.");}
      });
      disconnect.hidden=true;
      function field(label,tag="input"){
        const row=node("label","field",tr(label)),input=node(tag);
        input.ariaLabel=tr(label);input.autocomplete="off";input.spellcheck=false;row.append(input);body.append(row);return input;
      }
      const mailbox=field("Postfach","select");
      for(const a of list)mailbox.add(new Option(a.email,a.id));
      const tool=field("Funktion","select");
      for(const [k,v] of Object.entries(names))if(manage||k===feature)tool.add(new Option(tr(v),k));
      tool.value=feature;tool.disabled=!manage;
      body.append(info,status);
      const client=field("Anwendungs-ID (Client-ID)"), tenant=field("Mandanten-ID (optional)");
      const hint=node("p","dialog-detail",tr("Verwende die Desktop-App deiner Organisation mit der Umleitungsadresse http://localhost. Die Anmeldung öffnet sich im Browser."));
      const idPattern="[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}";
      client.pattern=tenant.pattern=idPattern;client.required=true;
      error.setAttribute("role","alert");body.append(hint,error);
      foot.append(disconnect,exit,ok);form.append(head,body,foot);dlg.append(form);
      function controls(){
        mailbox.disabled=busy||list.length===1;tool.disabled=busy||!manage;
        client.disabled=tenant.disabled=busy||linked;
        client.parentElement.hidden=tenant.parentElement.hidden=hint.hidden=linked;
        disconnect.hidden=!linked||!manage;disconnect.disabled=busy;
        ok.disabled=busy||!ready;ok.textContent=tr(linked?(manage?"Schließen":"Weiter"):"Mit Microsoft anmelden");
      }
      async function refresh(){
        const v=++version;
        error.textContent=status.textContent="";ready=linked=false;controls();
        info.textContent=tr(hints[tool.value]);
        try{
          const data=await get(+mailbox.value,tool.value);
          if(v!==version||!dlg.open)return;
          linked=data.connected;client.value=data.clientId||"";tenant.value=data.tenant||"";
          status.textContent=linked?tr("Verbunden"):"";ready=true;
        }catch(e){if(v===version)error.textContent=e.message;}
        controls();
      }
      mailbox.onchange=tool.onchange=refresh;
      form.onsubmit=async ev=>{
        ev.preventDefault();if(!ready||busy)return;
        const chosen={account:+mailbox.value};
        try{
          if(!linked){
            busy=true;controls();error.textContent="";status.textContent=tr("Anmeldung im Browser abschließen.");
            await job("workGraph",{...chosen,feature:tool.value,op:"connect",clientId:client.value.trim(),tenant:tenant.value.trim(),confirmed:true},tr("Mit Microsoft anmelden"));
            if(!dlg.open)return;
            if(manage){await refresh();return;}
          }
          result=chosen;dlg.close();
        }catch(e){error.textContent=e.message;status.textContent="";}
        finally{busy=false;controls();}
      };
      dlg.oncancel=ev=>{if(busy){ev.preventDefault();call("cancel").catch(()=>{});}};
      dlg.onclose=()=>{++version;dlg.remove();resolve(result);};
      if(document.querySelector("dialog.work-grant[open]")){resolve(null);return;}
      document.body.append(dlg);try{dlg.showModal();refresh();}catch(e){dlg.remove();reject(e);}
    });
  }
  function settings(parent){
    parent.append(button(tr("Microsoft-Zugänge verwalten"),"contacts",()=>args("directory",0,true)));
  }
  return {args,available,hasAccounts,settings};
})();
