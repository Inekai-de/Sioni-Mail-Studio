"use strict";
const MailFavorites = (() => {
  const gold = "#e7b859";
  const labels = () => state.favoriteLabels || [];
  function searchFilters(kind, filters) {
    if (kind !== "fav") return {};
    return filters.favorite_label ? {favorite_label: filters.favorite_label} : {favorites_only: true};
  }
  function tint(button, color) {
    button.style.setProperty("--favorite-color", color || gold);
    button.classList.add("favorite-key");
  }
  async function update() {
    await snap();
    if (mode === "main" && state.page === "mail") {
      const active = state.filters.favorite_label;
      if (state.kind === "fav" && active) {
        const label = labels().find(x=>x.id === active);
        if (!label) return openFolder("fav", I18n.translate("Alle Mail-Favoriten"));
        state.title = label.name;
        const title = $(".listhead h2");
        if (title) { title.textContent = label.name; title.title = label.name; }
      }
      folders();
      await loadList(false);
      Workflows.reconcileSelection();
    }
    await Workflows.refreshReader();
  }
  async function apply(choice, ids) {
    await call("action", {op:"favorite", value:choice, ids});
    await update();
  }
  function form(label = null, ids = []) {
    const html = I18n.html('<label class="field">Name<input id="favorite-name" maxlength="48" required autocomplete="off"></label>')+
      I18n.html('<label class="field">Farbe<input type="color" id="favorite-color"></label>');
    const body = modal(label ? I18n.translate("Favoritenfarbe bearbeiten") : I18n.translate("Neue Favoritenfarbe"),html,async () => {
      await call("favoriteLabel",{op:"save", id:label?.id || 0, name:$("#favorite-name").value, color:$("#favorite-color").value, ids});
      await update();
    },ids.length ? I18n.translate("Anlegen und zuweisen") : I18n.translate("Speichern"));
    $("#favorite-name").value=label?.name || "";
    $("#favorite-color").value=label?.color || "#65b5f8";
    const palette=document.createElement("div");palette.className="favorite-swatches";
    for (const [name,color] of [[I18n.translate("Rot"),"#ef827c"],[I18n.translate("Orange"),"#eda56b"],[I18n.translate("Gold"),gold],[I18n.translate("Grün"),"#68c59a"],[I18n.translate("Türkis"),"#60c6cf"],[I18n.translate("Blau"),"#65b5f8"],[I18n.translate("Violett"),"#b196f2"],[I18n.translate("Rosa"),"#e293bf"]]) {
      const sw=button(name,"",()=>{$("#favorite-color").value=color;},"color-swatch");
      sw.style.setProperty("--swatch",color);sw.querySelector("span").hidden=true;palette.append(sw);
    }
    body.append(palette);
    if (label) body.append(button(I18n.translate("Favoritenfarbe löschen"),"trash",()=>confirmBox(I18n.translate("Favoritenfarbe löschen"),
      tr("„{name}“ löschen? Die zugehörigen Favoriten erscheinen danach in Gold, auch bei neuen Mails zugeordneter Absender.",{name:label.name}),async()=>{
        await call("favoriteLabel",{op:"remove",id:label.id});await update();
      },I18n.translate("Löschen"))));
    $("#favorite-name").focus();
  }
  async function choose(ids) {
    if (!ids.length) return;
    const row = ids.length===1 ? await call("mailMarks",{id:ids[0]}) : null;
    if (ids.length===1 && !row) throw Error(I18n.translate("Diese Nachricht existiert nicht mehr."));
    const box=document.createElement("div");box.className="favorite-choices";
    const note=document.createElement("p");note.className="favorite-scope";
    if (row?.sender_key) {
      const address=document.createElement("strong");address.textContent=row.sender_key;
      note.append(address,document.createTextNode(I18n.translate("Die Farbe gilt für vorhandene und neue Mails dieser Adresse in allen Postfächern.")));
    } else {
      note.textContent=row ? I18n.translate("Diese Mail enthält keine eindeutige Absenderadresse. Die Farbe gilt für diese Nachricht.") :
        I18n.translate("Die Farbe gilt für vorhandene und neue Mails der ausgewählten Absender. Nachrichten ohne eindeutige Adresse werden einzeln markiert.");
    }
    box.append(note);
    function choice(label,color,key) {
      const b=button(label,"marker",async()=>{formDone();await apply(key,ids);},"menuitem");
      tint(b,color);b.dataset.choice=key;
      if (row?.favorite135 && key === (row.favorite_label || 0)) {
        b.setAttribute("aria-pressed","true"); b.insertAdjacentHTML("beforeend",icon("check"));
      }
      box.append(b);
    }
    choice(I18n.translate("Favorit (Gold)"),gold,0);
    for (const item of labels()) choice(item.name,item.color,item.id);
    box.append(button(I18n.translate("Neue Favoritenfarbe …"),"plus",()=>form(null,ids),"menuitem"));
    if (!row || row.favorite135) box.append(button(row?.favorite_sender ? I18n.translate("Absenderfavorit aufheben") : I18n.translate("Favorit entfernen"),"close",async()=>{formDone();await apply(-1,ids);},"menuitem"));
    modal(ids.length===1 ? (row.sender_key ? I18n.translate("Absenderfavorit") : I18n.translate("Nachrichtenfavorit")) : I18n.translate("Favoriten für die Auswahl"),box);
  }
  function nav(parent, section, row) {
    const active = state.kind === "fav" && !state.account && !state.localScope;
    const open = item => {
      state.account=0; state.localScope=false;
      return openFolder("fav",item?.name || I18n.translate("Alle Mail-Favoriten"),0,"","",item?.id || 0);
    };
    const part=section(parent,I18n.translate("Mail-Favoriten"),"mail-favorites",false,
      ib(I18n.translate("Neue Favoritenfarbe anlegen"),"plus",()=>form()));
    const all=row(part.body,I18n.translate("Alle Mail-Favoriten"),"marker",()=>open(null),active && !state.filters.favorite_label);
    tint(all,gold);
    SidebarOrder.tag(all, all, "labels", 0);
    for (const item of labels()) {
      const line=document.createElement("div");line.className="favorite-nav-line";
      const pick=row(line,item.name,"marker",()=>open(item),active && state.filters.favorite_label===item.id);
      tint(pick,item.color);pick.oncontextmenu=e=>{e.preventDefault();form(item);};
      line.append(ib(item.name+" bearbeiten","edit",()=>form(item)));
      SidebarOrder.tag(line, pick, "labels", item.id);
      part.body.append(line);
    }
    SidebarOrder.arrange(part.body, "labels");
  }
  return {choose,nav,tint,gold,searchFilters};
})();
