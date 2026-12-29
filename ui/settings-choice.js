"use strict";

// Keep the field in the tab order while the list is open. The highlighted option
// is a preview until the user confirms it; Escape never writes a preference.
const SettingsChoice = (() => {
  const refreshers = new WeakMap();

  function create(parent, {id, label, hint, items, current, save, preview}) {
    const field = document.createElement("div");
    field.className = "field settings-choice";
    const caption = document.createElement("label");
    caption.id = id + "-label";
    caption.htmlFor = id;
    caption.textContent = label;
    const button = document.createElement("button");
    button.type = "button";
    button.id = id;
    button.className = "choice-trigger";
    button.setAttribute("role", "combobox");
    button.setAttribute("aria-labelledby", caption.id);
    button.setAttribute("aria-haspopup", "listbox");
    button.setAttribute("aria-expanded", "false");
    const selected = document.createElement("span");
    selected.className = "choice-value";
    button.append(selected);
    button.insertAdjacentHTML("beforeend", icon("chevron_down"));

    const list = document.createElement("div");
    list.id = id + "-list";
    list.className = "choice-list";
    list.hidden = true;
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-labelledby", caption.id);
    button.setAttribute("aria-controls", list.id);
    const note = document.createElement("p");
    note.id = id + "-hint";
    note.textContent = hint;
    button.setAttribute("aria-describedby", note.id);
    field.append(caption, button, list);
    parent.append(field, note);

    function contents(item) {
      const mark = preview(item);
      mark.setAttribute("aria-hidden", "true");
      const name = document.createElement("span");
      name.className = "choice-name";
      name.textContent = item.name;
      if (item.lang) name.lang = item.lang;
      const nodes = [mark, name];
      if (item.detail) {
        const country = document.createElement("span");
        country.className = "choice-detail";
        country.textContent = item.detail;
        nodes.push(country);
      }
      return nodes;
    }

    const rows = items.map(item => {
      const row = document.createElement("div");
      row.id = id + "-option-" + item.value;
      row.className = "choice-option";
      row.setAttribute("role", "option");
      row.append(...contents(item));
      row.insertAdjacentHTML("beforeend", icon("check"));
      list.append(row);
      return row;
    });

    let active = 0;
    let listeners;
    let search = "";
    let typedAt = 0;
    let saving = false;
    function refresh() {
      const value = current();
      const item = items.find(entry => entry.value === value);
      if (!item) return;
      button.value = value;
      selected.replaceChildren(...contents(item));
      rows.forEach((row, i) => row.setAttribute("aria-selected", String(items[i].value === value)));
    }

    function highlight(index) {
      active = index;
      rows.forEach((row, i) => row.classList.toggle("choice-highlight", i === index));
      const row = rows[index];
      button.setAttribute("aria-activedescendant", row.id);
      if (row.offsetTop < list.scrollTop) list.scrollTop = row.offsetTop;
      else if (row.offsetTop + row.offsetHeight > list.scrollTop + list.clientHeight)
        list.scrollTop = row.offsetTop + row.offsetHeight - list.clientHeight;
    }

    function close() {
      list.hidden = true;
      button.setAttribute("aria-expanded", "false");
      button.removeAttribute("aria-activedescendant");
      listeners?.abort();
      listeners = undefined;
      search = "";
    }

    function open() {
      if (saving || !list.hidden) return;
      const rect = button.getBoundingClientRect();
      const gap = 4;
      const below = document.documentElement.clientHeight - rect.bottom - gap - 8;
      const above = rect.top - gap - 8;
      list.hidden = false;
      list.style.width = rect.width + "px";
      list.style.left = rect.left + "px";
      const useAbove = list.scrollHeight + 2 > below && above > below;
      const space = Math.max(0, useAbove ? above : below);
      list.style.maxHeight = Math.min(space, 340) + "px";
      list.style.top = (useAbove ? rect.top - gap - list.offsetHeight : rect.bottom + gap) + "px";
      button.setAttribute("aria-expanded", "true");
      highlight(Math.max(0, items.findIndex(item => item.value === current())));
      listeners = new AbortController();
      const options = {capture:true, signal:listeners.signal};
      document.addEventListener("pointerdown", event => {
        if (!field.contains(event.target)) close();
      }, options);
      document.addEventListener("scroll", event => {
        // Focusing this combobox can queue a scroll event before the list opens.
        // Only dismiss the popup if the anchor actually moved.
        if (list.contains(event.target)) return;
        const now = button.getBoundingClientRect();
        if (now.top !== rect.top || now.left !== rect.left) close();
      }, options);
      window.addEventListener("resize", close, options);
      window.addEventListener("blur", close, options);
    }

    async function choose(index) {
      close();
      const value = items[index].value;
      if (saving || value === current()) return;
      saving = true;
      button.setAttribute("aria-disabled", "true");
      try {
        await save(value);
      } catch (error) {
        showError(error);
      } finally {
        saving = false;
        button.removeAttribute("aria-disabled");
        if (button.isConnected) refresh();
      }
    }

    button.addEventListener("click", () => list.hidden ? open() : close());
    button.addEventListener("blur", close);
    list.addEventListener("mousedown", event => event.preventDefault());
    rows.forEach((row, index) => row.addEventListener("click", () => choose(index)));
    button.addEventListener("keydown", event => {
      if (event.isComposing || event.ctrlKey || event.metaKey || saving) return;
      const key = event.key;
      if (key === "Tab") { close(); return; }
      if (key === "Escape" && list.hidden) return;
      if (key === "Escape" || (key === "ArrowUp" && event.altKey)) close();
      else if (key === "Enter" || key === " ") {
        if (list.hidden) open(); else choose(active);
      } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(key)) {
        const wasClosed = list.hidden;
        open();
        if (key === "Home") highlight(0);
        else if (key === "End") highlight(items.length - 1);
        else if (!wasClosed) highlight(Math.max(0, Math.min(items.length - 1, active + (key === "ArrowDown" ? 1 : -1))));
      } else if (key.length === 1 && !event.altKey) {
        if (list.hidden) open();
        const now = performance.now();
        search = (now - typedAt < 750 ? search : "") + key.toLocaleLowerCase();
        typedAt = now;
        const index = items.findIndex(item => item.name.toLocaleLowerCase().startsWith(search));
        if (index >= 0) highlight(index);
      } else return;
      event.preventDefault();
      event.stopPropagation();
    });

    refreshers.set(button, refresh);
    refresh();
  }

  function refresh(id) {
    refreshers.get(document.getElementById(id))?.();
  }
  return {create, refresh};
})();
