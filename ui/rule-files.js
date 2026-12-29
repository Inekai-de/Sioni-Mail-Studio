"use strict";
const RuleFiles = (() => {
  function node(tag,text,cls) {
    const el=document.createElement(tag);
    if(text!==undefined)el.textContent=text;
    if(cls)el.className=cls;
    return el;
  }
  function toggle(parent,text,checked=false) {
    const label=node("label",undefined,"check"), input=node("input");
    input.type="checkbox";
    input.checked=checked;
    label.append(input,document.createTextNode(text));
    parent.append(label);
    return input;
  }
  function actionText(action) {
    const labels={move:"Verschieben",forward:"Weiterleiten an",category:"Kategorie setzen",
      archive:"Archivieren",trash:"In Papierkorb",star:"Markieren",unstar:"Markierung entfernen",
      mark_read:"Als gelesen (frühere Aktion, deaktiviert)",mark_unread:"Als ungelesen"};
    return [tr(labels[action.type]),action.folder || action.value].filter(Boolean).join(" → ");
  }
  function conditionText(c) {
    const fields={sender:"Absenderadresse",from:"Absenderadresse",sender_key:"Reine Absenderadresse",
      sender_name:"Absendername",recipient:"Empfänger",to:"Empfänger",cc:"Cc",subject:"Betreff",
      body_text:"Inhalt",body:"Inhalt",category:"Kategorie",has_attachments:"Mit Anhängen",unread:"Ungelesen",
      starred:"Markiert",date:"Datum",size:"Größe",all:"Alle Nachrichten"};
    const operators={contains:"enthält",not_contains:"enthält nicht",equals:"ist gleich",is:"ist gleich",
      not_equals:"ist ungleich",is_not:"ist ungleich",starts_with:"beginnt mit",ends_with:"endet mit",
      before:"vor",after:"nach",greater_than:"größer als",less_than:"kleiner als"};
    const flag=["all","has_attachments","unread","starred"].includes(c.field);
    const value=flag?(/^(1|true|yes|ja|on)$/i.test(String(c.value))?tr("Ja"):tr("Nein")):String(c.value);
    const op=flag?(c.field!=="all" && ["not_equals","is_not"].includes(c.operator)?"not_equals":"equals"):c.operator||"contains";
    return [tr(fields[c.field]),tr(operators[op]),value].join(" ");
  }
  function exportFile() {
    confirmBox(tr("Regeln exportieren"),
      tr("Die Datei enthält die Regeln aller Postfächer mit Adressen, Suchbegriffen und Zielordnern im Klartext. Bewahre sie geschützt auf."),
      async()=>{
        const path=await call("pick",{mode:"save",title:tr("Regeln exportieren"),name:"Sioni.sionirules",extensions:["sionirules"]});
        if(!path)return false;
        const result=await call("ruleFileExport",{path});
        notify(tr("{count} Regeln exportiert.",result));
      },tr("Datei wählen"));
  }
  async function importFile(refresh) {
    const path=await call("pick",{mode:"file",title:tr("Regeln importieren"),extensions:["sionirules"]});
    if(!path || AppLock.locked)return;
    const {entries,stamp}=await call("ruleFilePreview",{path});
    if(AppLock.locked)return;
    const body=node("div");
    body.append(node("p",tr("Ausgewählte Regeln werden in dieser Reihenfolge angehängt. Vorhandene Regeln und Nachrichten bleiben unverändert.")));
    const reasons={mailbox:tr("Postfach fehlt oder ist nicht eindeutig."),folder:tr("Zielordner fehlt oder ist nicht eindeutig."),
      duplicate:tr("Name in diesem Postfach schon vorhanden.")};
    const selectable=[], risk=[];
    for(const [index,{rule,issue}] of entries.entries()) {
      const row=node("section",undefined,"settingsrow");
      const address=rule.mailbox==="*"?tr("Alle Postfächer"):rule.mailbox==="local"?tr("Lokale Ordner"):rule.mailbox;
      const title=[rule.name,address,rule.enabled?tr("Aktiv"):tr("Ausgeschaltet")].join(" · ");
      const pick=toggle(row,title,!issue);
      pick.disabled=!!issue;
      if(issue)row.append(node("p",reasons[issue],"muted"));
      else {
        selectable.push({index,pick});
        if(rule.enabled && rule.actions.some(a=>a.type==="forward"))risk.push(pick);
      }
      row.append(node("p",rule.actions.map(actionText).join(" · ")));
      const details=node("details");
      details.append(node("summary",rule.match_all?tr("Alle Bedingungen treffen zu"):tr("Mindestens eine Bedingung trifft zu")));
      for(const c of rule.conditions)details.append(node("p",conditionText(c)));
      if(rule.exceptions.length)details.append(node("strong",tr("Ausnahmen")));
      for(const c of rule.exceptions)details.append(node("p",conditionText(c)));
      if(rule.stop)details.append(node("strong",tr("Nachfolgende Regeln überspringen")));
      row.append(details);
      body.append(row);
    }
    if(!selectable.length)return modal(tr("Regeln importieren"),body);
    const activation=toggle(body,tr("In der Datei aktive Regeln auch hier aktivieren"));
    const forwarding=toggle(body,tr("Auch die oben genannten automatischen Weiterleitungen aktivieren"));
    const note=node("p",tr("Ohne Freigabe bleiben importierte Regeln ausgeschaltet."),"muted");
    body.append(note);
    const selection=()=>selectable.filter(item=>item.pick.checked).map(item=>item.index);
    modal(tr("Regeln importieren"),body,async()=>{
      const selected=selection();
      if(!selected.length)return false;
      const result=await call("ruleFileImport",{path,stamp,confirmed:true,selected,
        activate:activation.checked,activateForwards:activation.checked && forwarding.checked});
      await refresh();
      notify(tr("{count} Regeln importiert, davon {active} aktiv.",result));
    },tr("Auswahl importieren"));
    function update(event) {
      if(event && risk.includes(event.target))forwarding.checked=false;
      forwarding.parentElement.hidden=!activation.checked || !risk.some(p=>p.checked);
      if(forwarding.parentElement.hidden)forwarding.checked=false;
      note.hidden=activation.checked;
      document.querySelector("#dialog .submit").disabled=!selection().length;
    }
    body.addEventListener("change",update);
    update();
  }
  function install(view,refresh) {
    view.append(button(tr("Regeln importieren"),"upload",()=>importFile(refresh)),
      button(tr("Regeln exportieren"),"download",exportFile));
  }
  return {install};
})();
