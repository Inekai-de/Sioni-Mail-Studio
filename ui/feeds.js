"use strict";
const NewsFeeds = (() => {
  let selected = 0,
    filter = "",
    query = "";
  async function sync(id = 0, quiet = false) {
    const ids = id ? [id] : state.feedIds.map((f) => f.id);
    let count = 0;
    const issues = [];
    for (const n of ids) {
      if (state.busy) break;
      try {
        const r = await job("syncFeed", { id: n }, I18n.translate("Newsfeed abrufen"));
        count += r.count || 0;
        if (r.cancelled) break;
      } catch (e) {
        issues.push(e.message);
      }
    }
    if (issues.length) {
      state.issues = issues;
      status();
      if (!quiet) notify(issues[0]);
    } else if (!quiet) notify(count + I18n.translate(" neue Beiträge."));
    if (state.page === "feeds") await Forms.section("feeds");
  }
  async function manage() {
    const list = await call("feeds");
    const options = [
      [
        "Newsfeed abonnieren",
        "plus",
        () => {
          modal(
            I18n.translate("Newsfeed abonnieren"),
            I18n.html('<label class="field">Feedadresse<input type="url" id="feed-url" required></label><label class="field">Name (optional)<input id="feed-name"></label>'),
            async () => {
              const id = await call("saveFeed", {
                name: $("#feed-name").value,
                url: $("#feed-url").value,
              });
              selected = id;
              formDone();
              await snap();
              await sync(id);
            },
            I18n.translate("Abonnieren"),
          );
        },
      ],
      [
        "Abonnements importieren (OPML)",
        "upload",
        async () => {
          const path = await pick("file", I18n.translate("OPML-Abonnements importieren"), [
            "opml",
            "xml",
          ]);
          if (!path) return;
          const n = await call("feedOpml", { path, import: true });
          notify(n + I18n.translate(" Abonnements übernommen."));
          await snap();
          await Forms.section("feeds");
        },
      ],
      [
        "Abonnements exportieren (OPML)",
        "download",
        async () => {
          const path = await pick(
            "save",
            I18n.translate("Abonnements speichern"),
            ["opml"],
            "Sioni-Newsfeeds.opml",
          );
          if (path) await call("feedOpml", { path, import: false });
        },
      ],
    ];
    for (const f of list)
      options.push([
        f.name,
        "rss",
        () =>
          menu(f.name, [
            [
              "Feed öffnen",
              "rss",
              () => {
                selected = f.id;
                return navigate("feeds");
              },
            ],
            [tr("Jetzt abrufen"), "refresh", () => sync(f.id)],
            [
              tr("Abonnement entfernen"),
              "trash",
              () =>
                confirmBox(
                  I18n.translate("Abonnement entfernen"),
                  tr("„{feed}“ und die lokal gespeicherten Beiträge entfernen?", {feed:f.name}),
                  async () => {
                    await call("removeFeed", { id: f.id });
                    selected = 0;
                    await snap();
                    await Forms.section("feeds");
                  },
                  I18n.translate("Entfernen"),
                ),
            ],
          ]),
      ]);
    menu(I18n.translate("Newsfeeds verwalten"), options);
  }
  async function open(id) {
    const item = await call("feedItem", { id });
    const panel = modal(
      item.title,
      I18n.html('<div class="toolrow feed-actions"></div><iframe class="feed-frame" sandbox="allow-same-origin" title="Feedbeitrag"></iframe>'),
    );
    const toolbar = $(".feed-actions", panel),
      frame = $(".feed-frame", panel);
    const clean = Reader.sanitize(item.body || "");
    frame.addEventListener("load", () => Appearance.syncDocument(frame), {once:true});
    frame.srcdoc = Reader.doc(clean, true);
    if (item.link)
      toolbar.append(
        button(I18n.translate("Original öffnen"), "external", () =>
          call("link", { url: item.link }),
        ),
      );
    toolbar.append(
      button(
        item.starred ? I18n.translate("Markierung entfernen") : I18n.translate("Beitrag merken"),
        "star",
        async () => {
          await call("markFeedItem", {
            id,
            flag: "star",
            value: !item.starred,
          });
          await open(id);
        },
      ),
    );
    if (item.unread)
      await call("markFeedItem", { id, flag: "unread", value: false });
    if (state.page === "feeds") await Forms.section("feeds");
  }
  async function page(view, head) {
    head.querySelector("h1").textContent = I18n.translate("Newsfeeds");
    head.append(
      button(I18n.translate("Abonnements"), "rss", manage),
      button(I18n.translate("Abrufen"), "refresh", () => sync(selected)),
    );
    const list = await call("feeds"),
      controls = document.createElement("div");
    controls.className = "file-filters toolrow";
    if (!view.isConnected) return;
    const feed = document.createElement("select");
    feed.ariaLabel = I18n.translate("Newsfeed wählen");
    feed.add(new Option(I18n.translate("Alle Feeds"), "0"));
    for (const f of list)
      feed.add(
        new Option(f.name + (f.unread ? " (" + f.unread + ")" : ""), f.id),
      );
    feed.value = String(selected);
    const scope = document.createElement("select");
    scope.ariaLabel = I18n.translate("Beitragsfilter");
    for (const [k, name] of [
      ["", I18n.translate("Alle Beiträge")],
      ["unread", I18n.translate("Ungelesen")],
      ["star", I18n.translate("Gemerkt")],
    ])
      scope.add(new Option(name, k));
    scope.value = filter;
    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = I18n.translate("Beiträge durchsuchen …");
    search.value = query;
    controls.append(feed, scope, search);
    view.append(controls);
    const box = document.createElement("div");
    view.append(box);
    let offset = 0,
      version = 0,
      delay;
    const next = button(I18n.translate("Weitere Beiträge"), "chevron_down", () => load(true));
    view.append(next);
    async function load(more = false) {
      const req = ++version;
      if (!more) offset = 0;
      const rows = await call("feedItems", {
        feed: selected,
        filter,
        query,
        offset,
      });
      if (req !== version || !view.isConnected) return;
      if (!more) box.replaceChildren();
      for (const i of rows) {
        const b = button(
          i.title,
          i.starred ? "star" : "rss",
          () => open(i.id),
          "menu-item thread-item",
        );
        const note = document.createElement("small");
        note.textContent =
          i.name + " · " + dateTime(i.date) + (i.unread ? I18n.translate(" · Ungelesen") : "");
        b.querySelector(".txt").append(note);
        box.append(b);
      }
      if (!rows.length && !more)
        box.append(
          emptyState(
            "rss",
            list.length
              ? I18n.translate("Keine passenden Beiträge.")
              : I18n.translate("Über Abonnements kannst du einen RSS- oder Atom-Feed hinzufügen."),
          ),
        );
      offset += rows.length;
      next.hidden = rows.length !== 100;
    }
    feed.onchange = wrap(() => {
      selected = +feed.value;
      return load();
    });
    scope.onchange = wrap(() => {
      filter = scope.value;
      return load();
    });
    search.oninput = () => {
      query = search.value;
      clearTimeout(delay);
      delay = setTimeout(
        wrap(() => load()),
        160,
      );
    };
    await load();
  }
  return { page, sync, manage };
})();
