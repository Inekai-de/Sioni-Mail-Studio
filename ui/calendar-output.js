"use strict";
const CalendarOutput = (() => {
  // Snapshot only the expanded, visible occurrences. Never hand a calendar's private
  // records, notes, attendee list or original iCalendar data to another window.
  function print({mode, days, byDay, cursor, shown, issues = []}) {
    if (AppLock.locked || !days.length) return;
    const items = [], indices = new Map();
    function index(row) {
      if (!indices.has(row)) {
        indices.set(row,items.length);
        items.push({
          title:row.title, begin:row.begin, end:row.end, allDay:row.allDay,
          location:row.location, source:row.source, color:EventEditor.eventColor(row),
          category:row.shared ? "" : row.category, priority:row.shared ? 0 : row.priority
        });
      }
      return indices.get(row);
    }
    const dates = days.map(day => {
      const key = Planner.iso(day);
      const outside = mode === "Monat" && day.getMonth() !== cursor.getMonth();
      return {key, outside, rows:outside ? [] : (byDay.get(key) || []).map(index)};
    });
    const calendar = {mode, dates, items, issues, books:shown.map(book => book.name)};
    return call("window",{mode:"print",seed:{calendar}});
  }
  const styles = `
    @page {
      size: A4 portrait;
      margin: 14mm 15mm 16mm;
      @bottom-right { content: counter(page) " / " counter(pages); font: 9pt sans-serif; color: #48566c; }
      @bottom-left { content: "Sioni Mail Studio"; font: 9pt sans-serif; color: #48566c; }
    }
    * { box-sizing:border-box; print-color-adjust:exact; -webkit-print-color-adjust:exact }
    body { font:10pt/1.35 "Segoe UI", Arial, sans-serif; margin:0; color:#152b45; background:white }
    header { border-top:3px solid #146391; padding:3mm 0 3.5mm; break-inside:avoid; break-after:avoid }
    h1 { font-size:19pt; margin:1.5mm 0 0; line-height:1.15 }
    .brand { display:flex; justify-content:space-between; color:#186593; font-size:9pt; font-weight:600 }
    .books { font-size:9pt; color:#455a70; margin-top:1.5mm; overflow-wrap:anywhere }
    h2 { margin:2mm 0 0; font-size:11pt; padding:1.8mm 2mm; background:#e9f1f7;
         color:#114e71; border-bottom:.25mm solid #adc1d1; break-after:avoid }
    .day { width:100%; table-layout:fixed; border-spacing:0; text-align:left }
    .day th,.day td { padding:0; font-weight:normal; text-align:left }
    .day thead { display:table-header-group; break-inside:avoid; break-after:avoid }
    .day tr { break-inside:avoid }
    .entry { display:flex; align-items:flex-start; gap:3mm; padding:2.2mm 1mm;
             border-bottom:.2mm solid #d5e0e9; break-inside:avoid }
    .period { flex:0 0 34mm; color:#254a6a; font-size:9.5pt; font-weight:600; font-variant-numeric:tabular-nums }
    .entry .details { border-left:1mm solid; padding-left:2.6mm; min-width:0; overflow-wrap:anywhere }
    .title { font-weight:600; font-size:10.5pt }
    .meta { font-size:9pt; color:#41576b; margin-top:.5mm }
    .empty { color:#53687d; padding:2mm; font-size:9pt }
    .warning { color:#753300; font-weight:600; padding:2mm; overflow-wrap:anywhere }
    .month { width:100%; table-layout:fixed; border-collapse:collapse; margin-bottom:2mm }
    .month th { background:#e6eff6; color:#124f72; text-align:left; font-size:9pt }
    .month td, .month th { vertical-align:top; border:.2mm solid #bbcbd9; padding:1.2mm }
    .month tr { break-inside:avoid }
    .month td { height:37mm }
    .month .off { background:#f7f9fc }
    .month .num { font-weight:600; margin-bottom:1mm }
    .month .summary { border-left:.7mm solid; padding-left:1mm; font-size:8.5pt; margin:.8mm 0;
                      white-space:nowrap; text-overflow:ellipsis; overflow:hidden }
    .month time { display:block; font-size:7.5pt; color:#41576b; font-variant-numeric:tabular-nums }
    .month .more { color:#204f72; font-weight:600; font-size:8pt }
    .details-page { break-before:page }
    @media screen {
      html { background:#e2e8ee; padding:14px }
      body { max-width:210mm; margin:auto; padding:5%; box-shadow:0 1px 6px #0002 }
      .details-page { margin-top:12mm }
    }
    @media screen and (max-width:640px) {
      html { padding:0 } body { padding:3% } .period { flex-basis:27mm }
      .month td,.month th { padding:.6mm } .month .summary { padding:0; font-size:7.5pt }
    }
  `;
  function documentFor({mode, dates, items, books, issues}) {
    const month = mode === "Monat", shown = dates.filter(d => !d.outside);
    const localDate = day => new Date(day.key + "T00:00:00");
    const fmt = options => new Intl.DateTimeFormat(I18n.locale,options);
    const full = fmt({dateStyle:"full"}), weekday = fmt({weekday:"short"});
    const clock = fmt({hour:"2-digit",minute:"2-digit",hourCycle:"h23"});
    const start = localDate(shown[0]), last = localDate(shown.at(-1));
    const label = month ? fmt({month:"long",year:"numeric"}).format(start) :
      mode === "Tag" ? full.format(start) : fmt({dateStyle:"long"}).formatRange(start,last);
    function period(row,day) {
      if (row.allDay) return tr("Ganztägig");
      const a = localDate(day), b = new Date(a);
      b.setDate(b.getDate()+1); // Midnight is a civil boundary, including the two DST transitions.
      const begin = row.begin < +a ? "00:00" : clock.format(row.begin);
      if (row.end <= row.begin) return begin;
      const end = row.end >= +b ? "24:00" : clock.format(row.end);
      if (row.begin >= +a && row.end < +b &&
          new Date(row.begin).getTimezoneOffset() !== new Date(row.end).getTimezoneOffset()) {
        const zoned = fmt({timeStyle:"long",hourCycle:"h23"});
        return zoned.format(row.begin) + " – " + zoned.format(row.end);
      }
      return begin + " – " + end;
    }
    const color = r => /^#[0-9a-f]{6}$/i.test(r.color) ? r.color : "#3985ff";
    const text = parts => parts.filter(Boolean).map(esc).join(" · ");
    function header(name) {
      return '<header><div class="brand"><span>' + text([tr("Kalender"),name]) +
         '</span><span>' + esc(clock.resolvedOptions().timeZone) + '</span></div><h1>' + esc(label) + '</h1></header>';
    }
    function grid() {
      let out = '<table class="month"><thead><tr>';
      for (const day of dates.slice(0,7)) out += "<th>" + esc(weekday.format(localDate(day))) + "</th>";
      out += "</tr></thead><tbody>";
      dates.forEach((day,i) => {
        if (i%7 === 0) out += "<tr>";
        if (day.outside) out += '<td class="off"></td>';
        else {
          out += '<td><div class="num">' + localDate(day).getDate() + "</div>";
          // The overview is compact. A full, paginated list always follows it.
          for (const index of day.rows.slice(0,3)) {
            const row = items[index];
            const time = row.allDay ? "" : row.begin < +localDate(day) ? "00:00" : clock.format(row.begin);
            const stamp = time ? "<time>" + esc(time) + "</time>" : "";
            out += '<div class="summary" style="border-color:' + color(row) + '">' + stamp + esc(row.title) + '</div>';
          }
          if (day.rows.length > 3) out += '<div class="more">+' + (day.rows.length-3) + '</div>';
          out += "</td>";
        }
        if (i%7 === 6) out += "</tr>";
      });
      return out + "</tbody></table>";
    }
    function agenda(day) {
      const date = full.format(localDate(day));
      const heading = mode === "Tag" ? header(tr(mode)) : "<h2>" + esc(date) + "</h2>";
      const note = mode === "Tag" ? description : "";
      if (!day.rows.length) return heading + note + '<div class="empty">' + esc(tr("An diesem Tag sind keine Termine eingetragen.")) + '</div>';
      // Repeating headers keep dates on continuation pages for busy days.
      let out = '<table class="day"><thead><tr><th>' + heading + '</th></tr></thead><tbody>';
      if (note) out += '<tr><td>' + note + '</td></tr>';
      for (const index of day.rows) {
        const row = items[index], priority = EventEditor.level(row.priority);
        const info = text([row.location,row.category,row.source,priority.style !== "normal" && priority.label]);
        out += '<tr><td><div class="entry"><div class="period">' + esc(period(row,day)) +
          '</div><div class="details" style="border-color:' + color(row) + '"><div class="title">' +
          esc(row.title) + '</div><div class="meta">' + info + '</div></div></div></td></tr>';
      }
      return out + '</tbody></table>';
    }
    const listing = shown.filter(day => !month || day.rows.length);
    let description = '<div class="books">' + text(books) + '</div>';
    for (const issue of issues) description += '<div class="warning">' + esc(issue) + '</div>';
    let body = mode === "Tag" ? "" : header(tr(mode));
    if (month) body += grid();
    if (month && listing.length) body += '<div class="details-page">' + header(tr("Terminübersicht"));
    if (mode !== "Tag") body += description;
    body += listing.map(agenda).join("");
    if (month && listing.length) body += '</div>';
    return '<!doctype html><html lang="' + esc(I18n.code) + '"><head><meta charset="utf-8">' +
      '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; base-uri \'none\'; form-action \'none\'">' +
      '<title>' + text([tr("Kalender"),label]) + '</title><style>' + styles + '</style></head><body>' + body + '</body></html>';
  }
  async function preview(calendar) {
    if (AppLock.locked) return;
    const minutes = typeof calendar.minutesText==="string";
    const html = minutes ? Minutes125.documentFor(calendar.minutesText) : documentFor(calendar);
    const panel = document.createElement("div"), tools = document.createElement("div");
    panel.className = "print-preview"; tools.className = "toolbar";
    const frame = document.createElement("iframe");
    frame.className = "print-frame"; frame.title = minutes?tr("Ergebnisprotokoll"):tr("Kalender drucken");
    frame.setAttribute("sandbox","allow-same-origin allow-modals");
    frame.referrerPolicy = "no-referrer";
    const active = () => frame.isConnected && !AppLock.locked;
    const send = button(tr("Drucken …"),"print",() => {
      if (!active() || send.disabled) return;
      frame.contentWindow.focus();
      frame.contentWindow.print();
    },"primary");
    const pdf = button(tr("Als PDF speichern …"),"download",async () => {
      if (!active() || pdf.disabled) return;
      pdf.disabled = true;
      try {
        const name = minutes?"Sioni-"+tr("Ergebnisprotokoll")+".pdf":tr("Kalender") + "-" + calendar.dates.find(day => !day.outside).key + ".pdf";
        const path = await pick("save",minutes?tr("Als PDF speichern …"):tr("Kalender als PDF speichern"),["pdf"],name);
        if (!path || !active()) return;
        await call("pdfExport",{path,html});
        if (active()) notify(tr("PDF gespeichert."));
      } finally { pdf.disabled = false; }
    });
    const shortcut = e => {
      if (e.ctrlKey && e.key.toLowerCase() === "p" && active()) {
        e.preventDefault(); send.click();
      }
    };
    send.disabled = pdf.disabled = true;
    frame.onload = () => {
      const doc = frame.contentDocument;
      if (!doc || doc.URL === "about:blank" || !active()) return;
      frame.onload = null;
      doc.addEventListener("keydown",shortcut);
      send.disabled = pdf.disabled = false;
    };
    document.addEventListener("keydown",shortcut);
    frame.srcdoc = html;
    tools.append(send,pdf,button(tr("Schließen"),"close",() => call("close")));
    panel.append(tools,frame);
    $("#app").replaceChildren(panel);
    await call("title",{title:tr("Kalender drucken") + " · Sioni Mail Studio"});
  }
  return {print,preview};
})();
