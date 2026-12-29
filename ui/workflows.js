"use strict";
const Workflows = (() => {
  const presets = I18n.table(() => ([
    ["today", I18n.translate("Heute")],
    ["tomorrow", I18n.translate("Morgen")],
    ["next_week", I18n.translate("Nächsten Montag")],
  ]));
  function localDay(date = new Date()) {
    return [
      date.getFullYear(),
      String(date.getMonth() + 1).padStart(2, "0"),
      String(date.getDate()).padStart(2, "0"),
    ].join("-");
  }
  function flagInfo(m) {
    if (!m?.followup_due) return null;
    const [year, month, day] = m.followup_due.split("-");
    const due = new Date(Number(year),Number(month)-1,Number(day)).toLocaleDateString(I18n.locale,{day:"2-digit",month:"2-digit",year:"numeric"});
    if (m.followup_done)
      return { label: I18n.translate("Erledigt · ") + due, style: "done", icon: "check" };
    const today = localDay();
    if (m.followup_due < today)
      return {
        label: I18n.translate("Überfällig seit ") + due,
        style: "overdue",
        icon: "flag",
      };
    if (m.followup_due === today)
      return { label: I18n.translate("Heute fällig"), style: "today", icon: "flag" };
    return { label: I18n.translate("Fällig am ") + due, style: "upcoming", icon: "flag" };
  }
  function flagMarkup(info, withLabel) {
    if (!info) return "";
    return (
      '<span class="follow-mark ' +
      info.style +
      '" title="' +
      esc(info.label) +
      '">' +
      icon(info.icon) +
      (withLabel
        ? esc(info.label)
        : '<span class="sr-only">' + esc(info.label) + "</span>") +
      "</span>"
    );
  }
  function styleReader(b, flag) {
    const info = flagInfo(flag);
    const label = info?.label || I18n.translate("Nachverfolgung");
    b.className = "follow-control" + (info ? " " + info.style : "");
    b.innerHTML =
      icon(info?.icon || "flag") +
      '<span class="txt">' +
      esc(label) +
      "</span>";
    b.title = info ? I18n.translate("Nachverfolgung bearbeiten · ") + label : I18n.translate("Nachverfolgung");
    b.setAttribute("aria-label", b.title);
  }
  function readerButton(m) {
    const b = button(I18n.translate("Nachverfolgung"), "flag", () => chooseFlag([m.id]));
    b.dataset.followId = String(m.id);
    styleReader(b, m);
    return b;
  }
  function setStar(b, active, color) {
    MailFavorites.tint(b,color);
    const name = active ? I18n.translate("Markierung entfernen") : I18n.translate("Markieren");
    b.title = name;
    b.setAttribute("aria-label", name);
    b.setAttribute("aria-pressed", String(active));
    b.querySelector(".txt").textContent = name;
  }
  function starButton(m) {
    const b = ib(I18n.translate("Markieren"), "marker", async () => {
      await mailAction("star", b.getAttribute("aria-pressed") !== "true", [
        m.id,
      ]);
      await refreshReader();
    });
    b.dataset.starId = String(m.id);
    setStar(b, Boolean(m.marked135),m.favorite_color);
    return b;
  }
  function spamButton(b, kind) {
    const undo = kind === "junk";
    const name = undo ? I18n.translate("Kein Spam") : I18n.translate("Als Spam markieren");
    b.dataset.spam = undo ? "undo" : "mark";
    b.title = name;
    b.setAttribute("aria-label", name);
    b.innerHTML =
      icon(undo ? "check" : "spam") +
      '<span class="txt">' +
      (undo ? I18n.translate("Kein Spam") : I18n.translate("Spam")) +
      "</span>";
  }
  let readerRequest = 0;
  async function refreshReader() {
    const request = ++readerRequest;
    const b = document.querySelector("[data-follow-id]");
    if (!b) return;
    const flag = await call("mailMarks", { id: +b.dataset.followId });
    if (request !== readerRequest || !b.isConnected) return;
    b.disabled = !flag;
    styleReader(b, flag);
    Deletion.updateReaderActions(b.parentElement,flag);
    const spam = b.parentElement.querySelector("[data-spam]");
    if (spam) {
      spam.disabled = !flag;
      if (flag) spamButton(spam, flag.folder_kind);
    }
    const star = b.parentElement.querySelector("[data-star-id]");
    if (star) {
      star.disabled = !flag;
      setStar(star, Boolean(flag?.marked135),flag?.favorite_color);
    }
    if (flag) await Reader.refreshPolicy();
  }
  async function afterChange() {
    if (mode === "main" && state.page === "mail") {
      await loadList(false);
      reconcileSelection();
      day();
    }
    await refreshReader();
  }
  function reconcileSelection() {
    const visible = new Set(state.list.map((m) => m.id));
    if (!Deletion.active) {
      for (const id of state.checked) if (!visible.has(id)) state.checked.delete(id);
    }
    if (state.selected && !visible.has(state.selected)) {
      state.selected = 0;
      if ($("#reader")) Reader.show($("#reader"), 0).catch(showError);
    }
  }
  async function chooseFlag(ids) {
    if (!ids.length) return;
    const marks =
      ids.length === 1 ? await call("mailMarks", { id: ids[0] }) : null;
    if (ids.length === 1 && !marks)
      throw Error(I18n.translate("Diese Nachricht existiert nicht mehr."));
    const current = marks?.followup_due ? marks : null;
    const save = async (value, label) => {
      await call("action", { ids, op: "followup", value });
      await afterChange();
      notify(label);
    };
    const choices = presets.map(([code, label]) => [
      label,
      "calendar",
      () => save(code, I18n.translate("Fälligkeit gespeichert.")),
    ]);
    choices.push([
      I18n.translate("Datum wählen …"),
      "calendar",
      () => {
        const root = modal(
          I18n.translate("Fälligkeitsdatum"),
          I18n.html('<label class="field">Fällig am<input type="date" id="follow-date" min="0001-01-01" max="9999-12-31" required></label>'),
          () =>
            save({ date: $("#follow-date").value }, I18n.translate("Fälligkeit gespeichert.")),
        );
        root.querySelector("input").value = current?.followup_due || localDay();
      },
    ]);
    if (ids.length > 1 || (current && !current.followup_done))
      choices.push([
        I18n.translate("Als erledigt markieren"),
        "check",
        () => save("done", I18n.translate("Nachverfolgung abgeschlossen.")),
      ]);
    if (ids.length > 1 || current?.followup_done)
      choices.push([
        I18n.translate("Wieder öffnen"),
        "restore",
        () => save("reopen", I18n.translate("Nachverfolgung wieder geöffnet.")),
      ]);
    if (ids.length > 1 || current)
      choices.push([
        I18n.translate("Nachverfolgung entfernen"),
        "close",
        () => save("clear", I18n.translate("Nachverfolgung entfernt.")),
      ]);
    menu(I18n.translate("Nachverfolgung"), choices);
    const hint = current ? flagInfo(current).label : "";
    if (hint || ids.length > 1) {
      const detail = document.createElement("p");
      detail.className = "dialog-detail";
      detail.textContent = hint || ids.length + I18n.translate(" Nachrichten ausgewählt");
      $("#dialog-body").prepend(detail);
    }
  }
  let dayRequest = 0;
  async function dayItems(container) {
    const request = ++dayRequest;
    if (container.hidden) return;
    const rows = await call("followupDay", { account: state.account });
    if (request !== dayRequest || !container.isConnected || !rows.length)
      return;
    const section = daySection(tr("Fällige E-Mails"), "flag");
    container.append(section);
    for (const m of rows) {
      const info = flagInfo(m);
      const b = button(
        m.subject || I18n.translate("(Ohne Betreff)"),
        info.icon,
        () => openMessage(m),
        "dayitem due-mail " + info.style,
      );
      const detail = document.createElement("span");
      detail.className = "due-detail";
      detail.textContent = info.label;
      b.querySelector(".txt").append(detail);
      section.append(b);
    }
    section.append(
      button(
        I18n.translate("Alle fälligen E-Mails"),
        "chevron_right",
        () => openFolder("followup", I18n.translate("Nachverfolgung"), 0, "", "due"),
        "all-due",
      ),
    );
  }
  function stepName(step) {
    return step.preset_label ? I18n.translate(step.name) : step.name;
  }
  async function quickMenu(ids) {
    const steps = await call("quickSteps");
    const choices = ids.length
      ? steps.map((step) => [
          stepName(step),
          "quick",
          async () => {
            return Mail14.run(step,ids);
          },
        ])
      : [];
    if(ids.length)choices.push([tr("Schnellschritt simulieren"),"search",()=>menu(tr("Simulation"),steps.map(step=>[stepName(step),"quick",()=>Mail14.simulate(step,ids)]))]);
    choices.push([I18n.translate("Schnellschritte verwalten"), "rules", Forms.manageSteps]);
    menu(I18n.translate("Schnellschritte"), choices);
    if (!ids.length || ids.length > 1) {
      const detail = document.createElement("p");
      detail.className = "dialog-detail";
      detail.textContent = ids.length
        ? ids.length + I18n.translate(" Nachrichten ausgewählt")
        : I18n.translate("Wähle zum Ausführen eine oder mehrere Nachrichten aus.");
      $("#dialog-body").prepend(detail);
    }
  }
  function watchDate() {
    let date = localDay();
    const update = () => {
      const next = localDay();
      if (next === date) return;
      date = next;
      if (mode === "main" && state.page === "mail") {
        day();
        if (state.kind === "followup" || MailList.enabled()) loadList(false).catch(showError);
        else drawRows();
      }
      refreshReader().catch(showError);
    };
    setInterval(update, 60000);
    window.addEventListener("focus", update);
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) update();
    });
  }
  return {
    stepName,
    presets,
    flagInfo,
    flagMarkup,
    readerButton,
    starButton,
    spamButton,
    refreshReader,
    reconcileSelection,
    chooseFlag,
    dayItems,
    quickMenu,
    watchDate,
  };
})();
