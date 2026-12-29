"use strict";
const SidebarOrder = (() => {
  let saved = {}, drag = null;
  let writes = Promise.resolve();
  const selector = "[data-sidebar-item]";
  const handleSelector = "[data-sidebar-handle]";

  function accept(next) {
    if (next && (next.revision || 0) >= (saved.revision || 0)) saved = next;
  }
  function tag(item, handle, group, id) {
    item.dataset.sidebarItem = String(id);
    item.dataset.sidebarGroup = group;
    handle.dataset.sidebarHandle = "";
    handle.draggable = true;
    handle.setAttribute("aria-keyshortcuts", "Alt+ArrowUp Alt+ArrowDown");
    handle.title += I18n.translate(" · Zum Sortieren ziehen (Alt+↑ / Alt+↓)");
  }
  function arrange(parent, group) {
    const order = saved[group];
    if (!Array.isArray(order) || !order.length) return;
    const items = new Map(Array.from(parent.children, el => [Number(el.dataset.sidebarItem), el]));
    const fragment = document.createDocumentFragment();
    for (const id of order) {
      const item = items.get(id);
      if (item) { fragment.append(item); items.delete(id); }
    }
    fragment.append(...items.values());
    parent.append(fragment);
  }
  function branch(group,items) {
    const order=saved.branches?.[group];
    if(!Array.isArray(order)||!order.length)return;
    const rank=new Map(order.map((id,i)=>[id,i]));
    items.sort((a,b)=>(rank.get(a.id)??order.length)-(rank.get(b.id)??order.length));
  }
  function customOrder(owner) {
    return Object.keys(saved.branches||{}).some(key=>key.startsWith("siblings/"+owner+"/"));
  }
  const hidden = key => saved[key] === true;
  async function configure(args) {
    accept(await call("folderPane",args));
    if (args.op==="contactList") await snap();
    if (AppLock.locked || state.page!=="mail") return;
    if (args.op==="hidePane") FolderNav.updatePane();
    else folders();
  }
  function defer(container) {
    if (!drag || !container.contains(drag.source)) return false;
    drag.refresh = true;
    return true;
  }
  function clearLine() {
    if (drag?.marked) drag.marked.classList.remove("nav-before", "nav-after");
    if (drag) drag.marked = null;
  }
  function finish() {
    if (!drag) return;
    cancelAnimationFrame(drag.frame);
    clearLine();
    drag.source.classList.remove("nav-dragging");
    const refresh = drag.refresh;
    drag = null;
    if (refresh) folders();
  }
  function move(group, id, target, side, keyboard=false) {
    const order=group.startsWith("siblings/") ?
      [...document.querySelectorAll('.folders [data-sidebar-group="'+group+'"]')].map(e=>Number(e.dataset.sidebarItem)) : undefined;
    const operation = async () => {
      try {
        accept(await call("reorderSidebar", {group, id, target, side, order}));
      } catch (error) {
        // Another window can remove a favorite or a mailbox while it is being dragged.
        if (!AppLock.locked) await snap();
        throw error;
      } finally {
        if (!AppLock.locked && state.page === "mail") {
          folders();
          if (keyboard) {
            const item = document.querySelector('.folders [data-sidebar-group="'+group+'"][data-sidebar-item="'+id+'"]');
            const handle = item?.matches(handleSelector) ? item : item?.querySelector(handleSelector);
            handle?.focus({preventScroll:true});
            handle?.scrollIntoView({block:"nearest"});
          }
        }
      }
    };
    writes = writes.then(operation).catch(showError);
  }
  function pick(element, y) {
    const group=drag.source.dataset.sidebarGroup;
    const target = element?.closest(group==="mailboxes" ? '[data-sidebar-group="mailboxes"]' : selector);
    if (!target || target === drag.source || target.dataset.sidebarGroup!==group ||
        target.parentElement !== drag.source.parentElement) {
      clearLine();
      return null;
    }
    const header = target.dataset.sidebarGroup === "mailboxes" ? target.firstElementChild : target;
    const rect = header.getBoundingClientRect();
    const side = y < rect.top + rect.height / 2 ? "before" : "after";
    const line = y <= rect.bottom ? header : target;
    if (drag.marked !== line || drag.side !== side) {
      clearLine();
      line.classList.add(side === "before" ? "nav-before" : "nav-after");
      drag.marked = line;
      drag.side = side;
    }
    return {target, side};
  }
  function scroll(time) {
    if (!drag) return;
    const d = drag, bounds = d.sc.getBoundingClientRect();
    const elapsed = Math.min(40, time - d.time);
    d.time = time;
    if (d.x >= bounds.left && d.x <= bounds.right && d.y >= bounds.top && d.y <= bounds.bottom) {
      const down = Math.max(0, 32 - (bounds.bottom - d.y));
      const up = Math.max(0, 32 - (d.y - bounds.top));
      if (up || down) {
        const prev = d.sc.scrollTop;
        d.sc.scrollTop += (down-up) * elapsed / 65;
        if (d.sc.scrollTop !== prev) pick(document.elementFromPoint(d.x,d.y), d.y);
      }
    }
    d.frame = requestAnimationFrame(scroll);
  }
  function listen(sc) {
    sc.addEventListener("dragstart", e => {
      const handle = e.target.closest(handleSelector), source = handle?.closest(selector);
      if (!source || !e.dataTransfer || AppLock.locked) return;
      if (drag) finish();
      drag = {source, sc, x:e.clientX, y:e.clientY, time:performance.now()};
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("application/x-sioni-sidebar", "move");
      source.classList.add("nav-dragging");
      drag.frame = requestAnimationFrame(scroll);
    });
    sc.addEventListener("dragover", e => {
      if (drag?.sc !== sc) return;
      e.preventDefault();
      drag.x = e.clientX;
      drag.y = e.clientY;
      const match = pick(e.target,e.clientY);
      e.dataTransfer.dropEffect = match ? "move" : "none";
    });
    sc.addEventListener("dragleave", e => {
      if (drag?.sc === sc && !sc.contains(e.relatedTarget)) {
        clearLine();
        drag.x = -1;
      }
    });
    sc.addEventListener("drop", e => {
      if (drag?.sc !== sc) return;
      e.preventDefault();
      const source = drag.source, hit = pick(e.target, e.clientY);
      finish();
      if (hit && !AppLock.locked) move(source.dataset.sidebarGroup, Number(source.dataset.sidebarItem),
        Number(hit.target.dataset.sidebarItem), hit.side);
    });
    sc.addEventListener("dragend", () => { if (drag?.sc === sc) finish(); });
    sc.addEventListener("keydown", e => {
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !["ArrowUp","ArrowDown"].includes(e.key)) return;
      const item = e.target.closest(handleSelector)?.closest(selector);
      if (!item || AppLock.locked) return;
      e.preventDefault();
      const up = e.key === "ArrowUp";
      let target = up ? item.previousElementSibling : item.nextElementSibling;
      if(item.dataset.sidebarGroup.startsWith("siblings/")){
        while(target && target.dataset.sidebarGroup!==item.dataset.sidebarGroup)
          target=up ? target.previousElementSibling : target.nextElementSibling;
      }
      if (target?.dataset.sidebarGroup === item.dataset.sidebarGroup) {
        move(item.dataset.sidebarGroup, Number(item.dataset.sidebarItem), Number(target.dataset.sidebarItem),
          up ? "before" : "after", true);
      }
    });
  }
  window.addEventListener("blur", finish);
  return {accept, tag, arrange, listen, defer, cancel:finish, branch, customOrder, hidden, configure};
})();
