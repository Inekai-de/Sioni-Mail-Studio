"use strict";
const SentTools = (() => {
  function element(tag,text,css="") {
    const node=document.createElement(tag);
    if(css)node.className=css;
    if(text)node.textContent=text;
    return node;
  }
  const panel=()=>element("div","","sent-tools");
  const local=(id,op="preview")=>call("sentTools",{id,op});
  const web=()=>button(tr("Gesendet in Outlook im Web öffnen"),"external",
    ()=>call("link",{url:"https://outlook.office.com/mail/sentitems"}),"sent-web");
  function summary(box,data) {
    box.append(element("strong",data.subject||tr("(Ohne Betreff)")));
    if(data.to)box.append(element("p",tr("An")+" · "+data.to));
    if(data.cc)box.append(element("p",tr("Cc")+" · "+data.cc));
  }
  async function correct(id) {
    const data=await local(id);
    const box=panel();
    summary(box,data);
    const accounts=state.accounts.filter(a=>a.enabled&&!a.restore_pending);
    if(!accounts.length)throw Error(tr("Bitte ein Absenderkonto einrichten."));
    const sender=element("select"),label=element("label",tr("Von"),"field");
    sender.id="correction-account";
    for(const a of accounts)sender.add(new Option(a.email,String(a.id)));
    if(accounts.some(a=>a.id===data.account))sender.value=String(data.account);
    else sender.add(new Option(tr("Bitte ein Absenderkonto wählen."),"",true,true),0);
    label.append(sender);box.append(label);
    const cc=element("input");
    cc.type="checkbox";cc.id="correction-cc";
    if(data.cc){
      const include=element("label","","check");
      include.append(cc,tr("Cc-Empfänger übernehmen"));box.append(include);
    }
    box.append(element("p",tr("Es öffnet sich ein neuer Entwurf ohne Bcc, alte Anhänge und ursprünglichen Nachrichtentext."),"dialog-detail"));
    modal(tr("Korrektur senden"),box,async()=>{
      if(!sender.value)throw Error(tr("Bitte ein Absenderkonto wählen."));
      const current=await local(id);
      if(!box.closest("dialog[open]") || AppLock.locked)return;
      if(["account","email","subject","to","cc"].some(k=>data[k]!==current[k]))
        throw Error(tr("Die Nachricht wurde geändert. Bitte öffne die Vorschau erneut."));
      const account=Number(sender.value);
      await call("window",{mode:"compose",seed:{type:"new",account,dropAccount:account,
        to:data.to||"",cc:cc.checked?data.cc:"",
        subject:tr("Korrektur · {subject}",{subject:data.subject||tr("(Ohne Betreff)")})}});
    },tr("Entwurf öffnen"));
  }
  async function teams(id) {
    const data=await local(id,"chat");
    const box=panel();
    box.append(element("strong",data.address),
      element("p",tr("Nur diese Absenderadresse wird an Teams übergeben. Ob ein Chat möglich ist, hängt vom Teams-Konto ab.")));
    modal(tr("Teams-Chat mit Absender"),box,async()=>{
      const current=await local(id,"chat");
      if(!box.closest("dialog[open]") || AppLock.locked)return;
      if(data.url!==current.url)throw Error(tr("Die Nachricht wurde geändert. Bitte öffne die Vorschau erneut."));
      await call("link",{url:current.url});
    },tr("Teams öffnen"));
    document.querySelector("#dialog .cancel").focus();
  }
  function report(status,id) {
    const box=panel();
    box.append(element("strong",tr("Rückruf angefordert")),
      element("p",tr("Microsoft hat die Anfrage angenommen. Ob die Nachricht entfernt wurde, erfährst du im Rückrufbericht.")));
    if(status.at)box.append(element("p",dateTime(new Date(status.at*1000).toISOString()),"dialog-detail"));
    box.append(web());
    modal(tr("Nachrichtenrückruf"),box);Comfort28.reports(id,box).catch(showError);
  }
  function problem(error) {
    const box=panel();
    box.append(element("p",error.message),web());
    modal(tr("Nachrichtenrückruf"),box);
  }
  async function inspect(id,data) {
    let pending;
    const active=()=>!AppLock.locked && (pending ? !!pending.closest("dialog[open]") : !document.querySelector("#dialog[open]"));
    try {
      if(MailFocus.offline())throw Error(tr("Für diese Aktion brauchst du eine Internetverbindung."));
      const auth=await WorkGraph.args("recall",data.account);
      if(!auth || !active())return;
      pending=panel();
      pending.setAttribute("role","status");
      pending.append(element("p",tr("Postfach wird geprüft …")));
      modal(tr("Nachrichtenrückruf"),pending);
      const link={...auth,id,confirmed:true};
      const found=await call("sentTools",{...link,op:"inspect"});
      if(!active())return;
      const updated=await local(id);
      if(!active())return;
      if(["account","email","subject","to","cc"].some(k=>updated[k]!==data[k]))
        throw Error(tr("Die Rückrufprüfung ist nicht mehr aktuell. Bitte prüfe die Nachricht erneut."));
      const box=panel();summary(box,updated);
      box.append(element("p",tr("Rückruf für diese Nachricht über {email} beantragen?",{email:updated.email})),
        element("p",tr("Die Anfrage kann nicht rückgängig gemacht werden. Die Zustellung des Rückrufs ist nicht garantiert."),"dialog-detail"));
      modal(tr("Rückruf bestätigen"),box,async()=>{
        if(!box.closest("dialog[open]") || AppLock.locked)return;
        try {
          const status=await call("sentTools",{...link,op:"request",token:found.token});
          if(!box.closest("dialog[open]") || AppLock.locked)return;
          if(status.state!=="requested")throw Error(tr("Microsoft hat die Anfrage nicht bestätigt. Bitte vor einem neuen Versuch den Rückrufbericht prüfen."));
          report(status,id);
        } catch(e) { if(box.closest("dialog[open]") && !AppLock.locked)problem(e); }
      },tr("Rückruf anfordern"));
      document.querySelector("#dialog .cancel").focus();
    }catch(error){if(active())problem(error);}
  }
  async function recall(id) {
    const data=await local(id);
    if(data.status?.state==="requested")return report(data.status,id);
    const box=panel();summary(box,data);
    if(!data.eligible){
      box.append(element("p",tr("Die lokale Kopie kann keinem eigenen gesendeten Original sicher zugeordnet werden.")),web());
      modal(tr("Nachrichtenrückruf"),box);return;
    }
    box.append(element("p",tr("Funktion in Erprobung für Microsoft 365. Ein Rückruf ist nur innerhalb derselben Organisation möglich.")));
    if(data.status?.state==="unknown")box.append(element("strong",
      tr("Microsoft hat die Anfrage nicht bestätigt. Bitte vor einem neuen Versuch den Rückrufbericht prüfen.")));
    const enable=element("input");enable.type="checkbox";enable.id="recall-opt-in";
    const consent=element("label","","check");
    consent.append(enable,tr("Die Nachricht über Microsoft Graph (Beta) im Konto {email} suchen.",{email:data.email}));
    box.append(consent,element("p",tr("Erst im nächsten Schritt bestätigst du den Rückruf."),"dialog-detail"),web());
    modal(tr("Nachrichtenrückruf"),box,async()=>{
      if(!enable.checked || AppLock.locked)return false;
      formDone();
      await inspect(id,data);
    },tr("Bei Microsoft prüfen"));
    const submit=document.querySelector("#dialog .submit");
    submit.disabled=true;
    enable.addEventListener("change",()=>{submit.disabled=!enable.checked;});
    document.querySelector("#dialog .cancel").focus();
  }
  function actions(m) {
    if(m.folder_kind==="sent") {
      const out=[[tr("Korrektur senden"),"edit",()=>correct(m.id)]];
      const account=state.accounts.find(a=>a.id===m.account_id);
      if(account && WorkGraph.available(account.id) && /^smtp\.office365\.com$/i.test(account.smtp_host))
        out.push([tr("Nachricht zurückrufen …"),"restore",()=>recall(m.id)]);
      return out;
    }
    if(["inbox","archive","custom"].includes(m.folder_kind) && m.sender)
      return [[tr("Teams-Chat mit Absender"),"conversation",()=>teams(m.id)]];
    return [];
  }
  return {actions};
})();
