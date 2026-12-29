"use strict";
const Profiles = (() => {
  const request = (op,args={}) => call("profileControl",{op,...args});
  function el(tag,text="",cls="") {
    const node=document.createElement(tag);
    if(cls)node.className=cls;
    node.textContent=text;
    return node;
  }
  function field(name,input) {
    const label=el("label",name,"field");
    input.setAttribute("aria-label",name);
    label.append(input);
    return label;
  }
  function settings(parent) {
    if (state.prefs.demo_mode) return;
    const caption=el("p",displayPath(state.root),"data-path");
    const open=button(tr("Profile verwalten"),"contacts",()=>manage());
    open.id="profile-manager";
    parent.append(caption,open);
    request("list").then(result=>{
      const active=result.profiles.find(p=>p.id===result.active);
      if (parent.isConnected && active) caption.textContent=active.name+" · "+displayPath(state.root);
    }).catch(()=>{}); // The management dialog reports a malformed catalog without breaking other settings.
  }
  async function manage(data,selected) {
    const info=data||await request("list");
    const panel=el("div"), pickProfile=el("select"), folder=el("p","","data-path");
    pickProfile.id="profile-choice";folder.dir="auto";
    for (const p of info.profiles) {
      const flags=[p.id===info.active&&tr("Geöffnet"),p.id===info.preferred&&tr("Standard")].filter(Boolean);
      pickProfile.add(new Option([p.name,...flags].join(" · "),p.id));
    }
    pickProfile.value=selected||info.active||info.preferred;
    const current=()=>info.profiles.find(p=>p.id===pickProfile.value);
    const buttons=el("div","","toolrow");
    buttons.style.flexWrap="wrap";
    const change=button(tr("Profil wechseln"),"folder",()=>switchTo(current()),"primary");
    change.id="profile-switch";
    const rename=button(tr("Umbenennen"),"edit",()=>edit(current()));
    const remove=button(tr("Aus Liste entfernen"),"trash",()=>{
      const p=current();
      confirmBox(tr("Aus Liste entfernen"),tr("„{name}“ aus der Liste entfernen? Alle Daten auf dem Gerät bleiben erhalten.",{name:p.name}),
        async()=>manage(await request("remove",{id:p.id})),tr("Entfernen"));
    });
    remove.id="profile-remove";
    buttons.append(change,rename,remove);
    const add=el("div","","toolrow");add.style.flexWrap="wrap";
    add.append(button(tr("Neues Profil"),"plus",()=>edit(null)),
      button(tr("Vorhandenes Profil hinzufügen"),"folder",()=>edit(null,true)));
    const ask=el("input"), caption=el("label","","check");
    ask.type="checkbox";ask.id="profile-ask";ask.checked=info.ask;
    caption.append(ask,tr("Beim Start zwischen mehreren Profilen wählen"));
    const save=button(tr("Auswahl als Startprofil speichern"),"check",async()=>{
      const id=pickProfile.value;
      const updated=await request("startup",{id,ask:ask.checked});
      await manage(updated,id);
      notify(tr("Startprofil gespeichert."));
    });
    panel.append(field(tr("Profil auswählen"),pickProfile),folder,buttons,el("hr"),add,
      el("p",tr("Jedes Profil hat eigene Konten, Anmeldedaten, Nachrichten und Einstellungen."),"dialog-detail"),
      el("hr"),caption,save);
    function refresh(){
      const entry=current();
      folder.textContent=displayPath(entry.path);
      change.disabled=entry.id===info.active;
      remove.disabled=change.disabled||entry.id==="main";
    }
    pickProfile.onchange=refresh;refresh();
    modal(tr("Profile verwalten"),panel);
    pickProfile.focus();
  }
  function edit(profile,existing=false) {
    const name=el("input");name.id="profile-name";name.required=true;
    name.value=profile?.name||"";
    const panel=el("div");panel.append(field(tr("Profilname"),name));
    const action=profile?tr("Profil umbenennen"):existing?tr("Vorhandenes Profil hinzufügen"):tr("Neues Profil");
    const title=existing?tr("Vorhandenen Sioni-Datenordner wählen"):tr("Leeren Datenordner wählen");
    const path=el("p","","data-path");path.dir="auto";let folder;
    if(!profile) {
      panel.append(button(title,"folder",async()=>{
        const result=await pick("directory",title);
        if(result) {folder=result;path.textContent=displayPath(result);}
      }),path,el("p",existing?tr("Wähle den Ordner mit der Datei mail.sqlite3."):tr("Sioni legt ein leeres Profil an. Das aktuelle Profil bleibt geöffnet."),"dialog-detail"));
    }
    modal(action,panel,async()=>{
      if (!profile && !folder) throw Error(title);
      const result=profile ? await request("rename",{id:profile.id,name:name.value}) :
        await request("add",{path:folder,existing,name:name.value});
      await manage(result,profile?.id||result.created);
      if(result.active===profile?.id && profile && state.page==="settings")await Forms.section("settings");
    });
    name.focus();name.select();
  }
  function switchTo(profile) {
    const panel=el("div");
    panel.append(el("p",tr("Zu „{name}“ wechseln?",{name:profile.name})),el("p",displayPath(profile.path),"data-path"),
      el("p",tr("Sioni speichert Entwürfe, schließt alle Fenster dieses Profils und startet mit dem gewählten Profil neu.")));
    if (state.busy) panel.append(el("p",tr("Beim Beenden wird die laufende Hintergrundaufgabe angehalten.")));
    modal(tr("Profil wechseln"),panel,async()=>{
      await request("check",{id:profile.id});
      await InlineReply.flushAll();
      if (AppLock.locked) throw Error(tr("Die App ist gesperrt."));
      formDone();
      // The desktop close handler saves all composer windows and drains accepted writes.
      call("close",{switchProfile:profile.id}).catch(showError);
    },tr("Speichern und wechseln"));
  }
  const highlights = [
  [
    "Kalender und Zusammenarbeit",
    [
      "Zusatzzeiten, Sperrzeiten und eine zweite Zeitzone helfen bei der Planung.",
      "Terminumfragen unterstützen optionale Teilnehmer und Reservierungen.",
      "Microsoft 365 verbindet OneNote-Entwürfe und Teams-Chats."
    ]
  ]
];
  async function news() {
    const panel=el("div");panel.id="version-news";
    for(const [section,items] of highlights) {
      const list=el("ul");
      for(const item of items) list.append(el("li",tr(item)));
      panel.append(el("h3",tr(section)),list);
    }
    modal(tr("Neu in Version {version}",{version:state.version}),panel);
    $("#dialog-body").scrollTop=0;
    if (state.prefs.release_news_seen!==state.version) {
      state.prefs.release_news_seen=await request("news");
    }
  }
  function onLaunch() {
    if (!Object.hasOwn(state.prefs,"release_news_seen")||state.prefs.release_news_seen===state.version) return;
    if (AppLock.locked || $("dialog[open]")) return;
    news().catch(showError);
  }
  function newsButton() {return button(tr("Was ist neu?"),"info",news);}
  return {settings,onLaunch,newsButton};
})();
