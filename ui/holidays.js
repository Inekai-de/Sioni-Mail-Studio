"use strict";
const Holidays = (() => {
  function node(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text) el.textContent = text;
    return el;
  }

  async function open() {
    const title = tr("Feiertage importieren …");
    const path = await pick("file", title, ["hol"]);
    if (!path) return;
    const [data] = await Promise.all([call("holidayPreview", {path}), CalendarBooks.load()]);
    if (AppLock.locked) return;
    const panel = node("div"), book = node("select"), hint = node("p","dialog-detail");
    const label = node("label","field",tr("Zielkalender"));
    book.id = "hol-calendar";
    const local = CalendarBooks.all().filter(b => b.key === "main" || b.local);
    for (const b of local) book.add(new Option(b.name,b.key));
    const selected = CalendarBooks.target().local_calendar;
    book.value = selected && local.some(b => b.local === selected) ? "local:" + selected : "main";
    label.append(book);
    book.onchange = () => CalendarBooks.moveHint(hint,book.value,true);
    book.onchange();
    const search = node("input");
    search.type = "search";
    search.placeholder = tr("Land oder Bundesland suchen");
    search.setAttribute("aria-label",search.placeholder);
    const list = node("div","recipient-book-options");
    list.id = "hol-regions";
    list.setAttribute("role","group");
    list.setAttribute("aria-label",tr("Länder und Regionen"));
    const status = node("p","dialog-detail");
    status.setAttribute("role","status");
    panel.append(label,hint,node("h3","",tr("Länder und Regionen")),search,list,status);
    const valid = data.regions.filter(r => r.count);
    const entries = data.regions.map(r => {
      const row = node("label","check"), check = node("input");
      check.type = "checkbox";
      check.disabled = !r.count;
      check.checked = !!r.count && valid.length === 1;
      const years = !r.first ? "" : r.first === r.last ? r.first : r.first + "–" + r.last;
      const captions = [r.name, years, r.count === 1 ? tr("1 Feiertag") : tr("{count} Feiertage",{count:r.count})];
      if (r.invalid) captions.push(tr("{count} ungültig",{count:r.invalid}));
      if (r.mismatch) captions.push(tr("Anzahl weicht von der Datei ab"));
      row.append(check,node("span","",captions.filter(Boolean).join(" · ")));
      list.append(row);
      return {row, check, r};
    });
    const selection = () => entries.filter(e => e.check.checked).map(e => e.r);
    function refresh() {
      const current = selection();
      status.textContent = tr("Ausgewählte Regionen · {regions} · Feiertage vor Abzug der Duplikate · {count}",
        {regions: current.length, count: current.reduce((sum,r) => sum + r.count,0)});
      $("#dialog .submit").disabled = !current.length;
    }
    const empty = node("p","dialog-detail",tr("Keine passende Region gefunden."));
    list.append(empty);
    search.oninput = () => {
      const key = search.value.trim().toLocaleLowerCase();
      for (const {r,row} of entries) row.hidden = !r.name.toLocaleLowerCase().includes(key);
      empty.hidden = entries.some(e => !e.row.hidden);
    };
    list.onchange = refresh;
    panel.append(node("small","",tr("Ganztägige Feiertage bleiben in der Verfügbarkeitsanzeige frei. Gleiche Namen am selben Tag sowie ungültige Daten werden übersprungen.")));
    modal(title,panel,async () => {
      const regions = selection().map(r => r.name);
      if (!regions.length) throw Error(tr("Bitte eine Region mit gültigen Feiertagen auswählen."));
      const result = await call("holidayImport", {
        path, regions, fingerprint: data.fingerprint, target:book.value,
        audience: CalendarBooks.audience(book.value),
      });
      if (panel.isConnected && $("#dialog").open) formDone();
      if (state.page === "events" && !AppLock.locked) await Forms.section("events");
      notify(tr("Feiertage · {added} übernommen · {duplicates} doppelt · {invalid} ungültig",result));
    },tr("Importieren"));
    search.oninput();
    refresh();
  }
  return {open};
})();
