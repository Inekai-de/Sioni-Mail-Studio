"use strict";
// A shared mailbox owns its folder tree. Only its linked Microsoft 365 principal
// can sign in. The separate IMAP folder picker remains available on regular accounts.
const SharedAccounts=(()=>{
  function element(tag,text="",cls=""){
    const node=document.createElement(tag);
    node.textContent=text;
    if(cls)node.className=cls;
    return node;
  }
  const eligible=a=>a.enabled && !a.restore_pending && !a.shared_parent &&
    a.auth_type==="oauth2" && a.protocol==="imap" && !a.imap_secret_key &&
    a.imap_security==="ssl" && Number(a.imap_port)===993 &&
    a.imap_host?.toLowerCase()==="outlook.office365.com" &&
    ["smtp.office365.com","smtp-mail.outlook.com"].includes(a.smtp_host?.toLowerCase());
  const canSwitch=a=>!a.shared_parent&&!state.accounts.some(c=>c.shared_parent===a.id);
  const owner=a=>state.accounts.find(p=>p.id===a.shared_parent&&eligible(p)&&
    p.email.toLowerCase()===a.shared_actor.toLowerCase());
  const active=a=>!!(a.enabled&&!a.restore_pending&&!a.shared_revoked&&!a.shared_paused&&owner(a));
  const canSend=a=>a.enabled && (!a.shared_parent || (active(a)&&["as","behalf"].includes(a.shared_send_mode)));
  function label(a){
    if(!a.shared_parent)return a.email+" · "+a.imap_host;
    return [tr("Gemeinschaftspostfach"),a.shared_actor,!owner(a)?tr("Hauptkonto inaktiv"):
      !active(a)?tr("Zugriff erneut prüfen"):!a.shared_auto_sync?tr("Nur manueller Abruf"):""].filter(Boolean).join(" · ");
  }
  function field(panel,title,kind,id){
    const wrapper=element("label",title,"field");
    const control=element(kind);
    control.id=id;
    wrapper.append(control);
    panel.append(wrapper);
    return control;
  }
  function option(panel,text,id,checked){
    const wrapper=element("label","","check");
    const input=element("input");
    input.type="checkbox";
    input.checked=!!checked;
    input.id=id;
    wrapper.append(input,document.createTextNode(text));
    panel.append(wrapper);
    return input;
  }
  async function refresh(){
    if(AppLock.locked)return;
    await snap();
    if(state.page==="settings"&&state.settingsTab==="Konten")await Forms.section("settings");
    else if(state.page==="mail")folders();
  }
  async function receive(a){
    await syncMail(false,a.id);
    if(state.page==="settings"&&state.settingsTab==="Konten")await Forms.section("settings");
  }
  function edit(a=null,preferred=null){
    const title=a?tr("Gemeinschaftspostfach"):tr("Gemeinschaftspostfach verbinden");
    const sources=a?[owner(a)].filter(Boolean):state.accounts.filter(eligible);
    if(!sources.length){
      modal(title,element("p",tr("Bitte ein aktives Microsoft-365-Hauptkonto mit IMAP und Browseranmeldung auswählen."),"dialog-detail"));
      return;
    }
    const panel=element("div","","import-routing");
    const principal=field(panel,tr("Hauptkonto"),"select","shared-principal");
    for(const source of sources)principal.add(new Option(source.email,String(source.id)));
    if(preferred)principal.value=String(preferred.id);
    principal.disabled=!!a;
    const target=field(panel,tr("Adresse des Gemeinschaftspostfachs"),"input","shared-target");
    target.type="email";
    target.required=true;
    target.value=a?.email||"";
    target.disabled=!!a;
    const recheck=!!a&&!active(a);
    if(recheck)panel.append(element("p",tr("Der Abruf ist angehalten. Gespeicherte Nachrichten bleiben lokal verfügbar."),"dialog-detail"));
    const auto=option(panel,tr("Automatisch synchronisieren"),"shared-auto",a?.shared_auto_sync??true);
    const notify=option(panel,tr("Neue Nachrichten auf dem Desktop melden"),"shared-notify",a?.shared_notify??true);
    const mode=field(panel,tr("Versandberechtigung"),"select","shared-mode");
    mode.add(new Option(tr("Kein Versand"),"none"));
    mode.add(new Option(tr("Senden als"),"as"));
    mode.add(new Option(tr("Senden im Auftrag von"),"behalf"));
    mode.value=a?.shared_send_mode||"none";
    panel.append(element("p",tr("Zum Abrufen braucht das Hauptkonto Vollzugriff. Die Einstellungen erteilen keine Rechte in Exchange."),"dialog-detail"));
    const caution=element("p",tr("Exchange bestimmt den angezeigten Absender. Bei beiden Rechten hat „Senden als“ Vorrang. Für den Versand ist eine zusätzliche Microsoft-Freigabe erforderlich."),"dialog-detail");
    panel.append(caution);
    mode.onchange=()=>{caution.hidden=mode.value==="none";};
    mode.onchange();
    const confirm=recheck?tr("Zugriff erneut prüfen"):a?tr("Speichern"):tr("Prüfen und verbinden");
    modal(title,panel,async()=>{
      const selected=sources.find(p=>p.id===Number(principal.value));
      if(!selected)return false;
      const args={op:!a?"link":recheck?"recheck":"update",id:a?.id||0,revision:a?.shared_revision||0,
        target:target.value.trim(),parent:selected.id,actor:selected.email,auto_sync:auto.checked,
        notify:notify.checked,send_mode:mode.value,confirmed:true};
      const current=closingDialog;
      let result;
      try{result=await job("sharedAccount",args,title);}
      catch(error){
        if(a)await refresh();
        throw error;
      }
      if(!result||result.cancelled||AppLock.locked)return false;
      if(current===closingDialog)formDone();
      await refresh();
      if(result.verified&&args.auto_sync&&!AppLock.locked)await receive(result);
    },confirm);
  }
  function actions(a){
    if(!a.shared_parent)return eligible(a)?[[tr("Gemeinschaftspostfach verbinden"),"plus",()=>edit(null,a)]]:[];
    return [[active(a)?tr("Gemeinschaftspostfach"):tr("Zugriff erneut prüfen"),"edit",()=>edit(a)],
      ...(active(a)?[[tr("Jetzt abrufen"),"refresh",()=>receive(a)]]:[])];
  }
  return {edit,eligible,active,canSwitch,canSend,receive,label,actions};
})();
