(() => {
  "use strict";

  const state = {
    nav: "front", // front | newsletters | wire | situation | reader | sources
    theme: localStorage.getItem("news_theme") || "paper",
    font: localStorage.getItem("news_font") || "serif",
    fontSize: Number(localStorage.getItem("news_fs") || 18.5),
    counts: {},
    sources: [],
    watches: [],
    situation: null,
    // Reader filter
    rView: "unread",
    rKind: null,
    rCategory: null,
    rSourceId: null,
    rWatchId: null,
    rUnreadOnly: false,
    rSort: "newest",
    searchQ: "",
    items: [],
    selectedIdx: -1,
    activeItem: null,
    drawerOpen: false,
    // Newsletters & Wire subfilters
    nlSourceId: null,
    nlUnreadOnly: false,
    wireCat: "all",
  };

  const $ = (id) => document.getElementById(id);

  function esc(s) {
    return String(s == null ? "" : s).replace(/[&<>"]/g, (c) => ({
      "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;",
    }[c]));
  }

  function relTime(iso) {
    if (!iso) return "";
    const d = new Date(iso);
    const sec = Math.max(0, Math.floor((Date.now() - d.getTime()) / 1000));
    if (sec < 60) return "now";
    if (sec < 3600) return `${Math.floor(sec / 60)}m`;
    if (sec < 86400) return `${Math.floor(sec / 3600)}h`;
    const days = Math.floor(sec / 86400);
    if (days < 14) return `${days}d`;
    return d.toLocaleDateString([], { month: "short", day: "numeric" });
  }

  function exactTime(iso) {
    if (!iso) return "";
    const d = new Date(iso);
    return d.toLocaleString([], {
      month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit",
    });
  }

  function setEditionDate() {
    const d = new Date();
    const str = d.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
    $("editionDate").textContent = str;
  }

  let toastTimer = null;
  function toast(msg) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove("show"), 2600);
  }

  async function api(url, opts = {}) {
    const res = await fetch(url, {
      headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
      ...opts,
    });
    const text = await res.text();
    let data = {};
    try { data = text ? JSON.parse(text) : {}; } catch { data = { raw: text }; }
    if (!res.ok) throw new Error(data.error || `HTTP ${res.status}`);
    return data;
  }

  function applyTheme() {
    document.documentElement.dataset.theme = state.theme;
    $("themeBtn").textContent = state.theme === "paper" ? "☾" : "☀";
    localStorage.setItem("news_theme", state.theme);
  }

  function toggleTheme() {
    state.theme = state.theme === "paper" ? "obsidian" : "paper";
    applyTheme();
  }

  // ---------- Editorial Curation Engine ----------
  function isPromo(it) {
    const s = `${it.title || ""} ${it.summary || ""}`.toLowerCase();
    return /\b(last day|30% off|40% off|50% off|sale ends|black friday|cyber monday|for \$\d|promo code|discount ends|limited time offer)\b/.test(s);
  }

  function editorialScore(it, wantImage = false) {
    let score = 0;
    if (!it.is_read) score += 22;
    if (it.item_kind === "briefing") score += 35;
    if (it.item_kind === "newsletter") score += 16;
    if (it.reading_mins >= 4) score += 14;
    else if (it.reading_mins >= 2) score += 6;
    if ((it.summary || "").length > 90) score += 8;
    if (it.watches && it.watches.length) score += Math.min(24, it.watches.length * 12);
    if (wantImage && it.image_url) score += 18;
    const ageH = Math.max(0, (Date.now() - new Date(it.published_at).getTime()) / 3600000);
    if (ageH <= 18) score += 24;
    else if (ageH <= 48) score += 16;
    else if (ageH <= 120) score += 8;
    else score -= Math.min(20, (ageH - 120) / 24);
    if (isPromo(it)) score -= 70;
    return score;
  }

  function pickTop(candidates, usedIds, usedSources, wantImage = false) {
    const ranked = candidates
      .filter((x) => !usedIds.has(x.id))
      .map((x) => ({
        item: x,
        score: editorialScore(x, wantImage) - (usedSources && usedSources.has(x.source_id) ? 28 : 0),
      }))
      .sort((a, b) => b.score - a.score);
    return ranked.length ? ranked[0].item : null;
  }

  function fmtCompactQuote(q) {
    const p = q.price;
    let num;
    if (p >= 10000) num = `${(p / 1000).toFixed(1)}k`;
    else if (p >= 1000) num = p.toLocaleString(undefined, { maximumFractionDigits: 0 });
    else if (p >= 100) num = p.toLocaleString(undefined, { maximumFractionDigits: 1 });
    else num = p.toFixed(2);
    return `${q.prefix || ""}${num}${q.suffix || ""}`;
  }

  function sparkSvg(vals, up, darkBg = false) {
    if (!vals || vals.length < 2) return "";
    const min = Math.min(...vals);
    const max = Math.max(...vals);
    const span = max - min || 1;
    const w = 38, h = 16;
    const pts = vals.map((v, i) => {
      const x = (i / (vals.length - 1)) * w;
      const y = h - 2 - ((v - min) / span) * (h - 4);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    }).join(" ");
    const stroke = darkBg
      ? (up ? "var(--pulse-up)" : "var(--pulse-down)")
      : (up ? "var(--up)" : "var(--down)");
    return `<svg class="pm-spark" viewBox="0 0 ${w} ${h}"><polyline fill="none" stroke="${stroke}" stroke-width="1.5" stroke-linecap="round" points="${pts}"/></svg>`;
  }

  function monogramInitial(title) {
    const clean = (title || "D").replace(/^The\s+/i, "").trim();
    return (clean[0] || "D").toUpperCase();
  }

  // ---------- Navigation ----------
  function setNav(nav) {
    state.nav = nav;
    document.querySelectorAll("#mainNav button").forEach((b) => {
      b.classList.toggle("on", b.dataset.nav === nav);
    });
    document.querySelectorAll("main.view").forEach((v) => {
      v.classList.toggle("active", v.id === `view-${nav}`);
    });
    closeDrawer();
    if (nav === "front") loadEdition();
    else if (nav === "newsletters") loadNewsletters();
    else if (nav === "wire") loadWire();
    else if (nav === "situation") loadSituation();
    else if (nav === "reader") loadReaderStream();
    else if (nav === "sources") renderSourcesView();
  }

  function jumpToCategory(cat) {
    state.rView = "all";
    state.rKind = null;
    state.rCategory = cat;
    state.rSourceId = null;
    state.rWatchId = null;
    state.searchQ = "";
    $("globalSearch").value = "";
    setNav("reader");
  }

  function updateCountsUI(c) {
    if (!c) return;
    state.counts = c;
    $("cntUnread").textContent = c.unread || "";
    $("cntNewsletters").textContent = c.newsletters_unread || "";
    $("cntWire").textContent = c.wire_unread || "";

    $("rcUnread").textContent = c.unread || 0;
    $("rcToday").textContent = c.today || 0;
    $("rcStarred").textContent = c.starred || 0;
    $("rcSaved").textContent = c.saved || 0;
    $("rcHighlights").textContent = c.highlights || 0;
    $("rcTotal").textContent = c.total || 0;
    $("rcNl").textContent = c.newsletters_unread || 0;
    $("rcWire").textContent = c.wire_unread || 0;
    $("rcFeeds").textContent = c.feeds_unread || 0;
    $("rcBriefings").textContent = c.briefings_unread || 0;
  }

  async function bootstrap() {
    const data = await api("/api/bootstrap");
    state.sources = data.sources || [];
    state.watches = data.watches || [];
    updateCountsUI(data.counts);
    renderRail();
  }

  // =========================================================================
  // VIEW 1: CURATED EDITION
  // =========================================================================
  async function loadEdition() {
    try {
      const d = await api("/api/situation");
      state.situation = d;
      state.watches = d.watches || state.watches;
      updateCountsUI(d.counts);
      renderEdition(d);
    } catch (e) {
      toast(`Edition load failed: ${e.message}`);
    }
  }

  function renderEdition(d) {
    const byCat = d.by_category || {};
    const allItems = Object.values(byCat).flat();
    const tel = d.telemetry || {};
    const markets = (tel.markets && tel.markets.data) || [];
    const alerts = (tel.nh_alerts && tel.nh_alerts.data) || [];

    // Masthead NH alert pill (silent when clear)
    const mhAlert = $("mhAlert");
    if (alerts.length) {
      mhAlert.hidden = false;
      mhAlert.textContent = `NH: ${alerts[0].event}`;
      mhAlert.onclick = () => setNav("situation");
    } else {
      mhAlert.hidden = true;
    }

    // Opt-in confirmation banner
    const conf = d.confirmations || [];
    if (conf.length) {
      $("confirmWrap").hidden = false;
      $("confirmBanner").innerHTML = `
        <div><b>${conf.length} Newsletter Confirmation${conf.length > 1 ? "s" : ""}</b> ready to verify.</div>
        <button class="u-btn" id="openConfirmBtn">Open</button>`;
      $("openConfirmBtn").onclick = () => openDrawerItem(conf[0].id);
    } else {
      $("confirmWrap").hidden = true;
    }

    const usedIds = new Set();
    const usedSources = new Set();

    // 1. COVER STORY: highest editorial-score longform essay or briefing
    const coverPool = [
      ...(d.briefings || []),
      ...(d.newsletters || []),
      ...(byCat["AI & Chips"] || []),
      ...(byCat["Tech & Strategy"] || []),
      ...(byCat["Geopolitics"] || []),
      ...(byCat["Ideas & Research"] || []),
    ];
    const cover = pickTop(coverPool, usedIds, null, true) || allItems[0] || null;
    if (cover) {
      usedIds.add(cover.id);
      usedSources.add(cover.source_id);
      $("fpCover").innerHTML = `
        <article class="cover-story" data-iid="${cover.id}">
          <div class="cover-kicker">
            <span class="eyebrow">${esc(cover.category)}</span>
            <span class="eyebrow-note">·</span>
            <span class="eyebrow pub">${esc(cover.source_title)}</span>
          </div>
          <h1 class="cover-hed">${esc(cover.title)}</h1>
          <p class="cover-deck">${esc(cover.summary)}</p>
          ${cover.image_url ? `<div class="cover-frame"><img src="${esc(cover.image_url)}" alt="" onerror="this.parentElement.remove()"></div>` : ""}
          <div class="cover-byline">
            ${cover.author ? `<span>By <b>${esc(cover.author)}</b></span><span>·</span>` : ""}
            <span>${relTime(cover.published_at)}</span>
            <span>·</span>
            <span>${cover.reading_mins} min read</span>
          </div>
        </article>`;
      $("fpCover").querySelector("[data-iid]").onclick = () => openDrawerItem(cover.id);
    } else {
      $("fpCover").innerHTML = `<p class="eyebrow-note">Polling today’s edition…</p>`;
    }

    // 2. THE BRIEFING (01–05): 1 curated pick per core beat
    const briefingBeats = [
      { label: "AI & Silicon", cats: ["AI & Chips", "Tech & Strategy"] },
      { label: "World & Geopolitics", cats: ["Geopolitics", "World Wire"] },
      { label: "New Hampshire", cats: ["NH & Liberty"] },
      { label: "Ideas & Research", cats: ["Ideas & Research", "Ideas & Liberty"] },
      { label: "Systems & Security", cats: ["Systems & Security", "Tech Wire"] },
    ];
    const briefingRows = [];
    for (const beat of briefingBeats) {
      const pool = beat.cats.flatMap((c) => byCat[c] || []);
      const pick = pickTop(pool, usedIds, usedSources, false);
      if (pick) {
        usedIds.add(pick.id);
        usedSources.add(pick.source_id);
        briefingRows.push({ label: beat.label, item: pick });
      }
    }
    $("fpBriefing").innerHTML = briefingRows.map((row, idx) => `
      <li class="br-row ${row.item.is_read ? "read" : ""}" data-iid="${row.item.id}">
        <span class="br-num">0${idx + 1}</span>
        <div>
          <div class="br-beat">
            <span class="eyebrow">${esc(row.label)}</span>
            <span class="eyebrow-note">${relTime(row.item.published_at)}</span>
          </div>
          <div class="br-title">${esc(row.item.title)}</div>
          <div class="br-meta">${esc(row.item.source_title)} · ${row.item.reading_mins}m</div>
        </div>
      </li>`).join("");
    $("fpBriefing").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // 3. OBSIDIAN LIVE PULSE BAND (Markets + NH Status + Top 3 Converging Threads)
    const pWx = $("pulseWx");
    if (alerts.length) {
      pWx.className = "pulse-wx alert";
      pWx.textContent = `NH Alert: ${alerts[0].event}`;
    } else {
      pWx.className = "pulse-wx";
      pWx.textContent = "NH Weather · Clear";
    }

    $("pulseMarkets").innerHTML = markets.slice(0, 6).map((q) => {
      const up = q.change_pct >= 0;
      return `<div class="pm-item">
        <span class="pm-lbl">${esc(q.label)}</span>
        <span class="pm-px">${esc(fmtCompactQuote(q))}</span>
        <span class="pm-chg ${up ? "up" : "down"}">${up ? "+" : ""}${q.change_pct.toFixed(1)}%</span>
        ${sparkSvg(q.spark, up, true)}
      </div>`;
    }).join("");

    const clusters = (d.clusters || []).slice(0, 3);
    $("pulseThreads").innerHTML = clusters.map((c) => `
      <div class="pt-col">
        <div class="pt-topic">
          <span class="pt-name">${esc(c.topic)}</span>
          <span class="pt-vel">${c.source_count} sources</span>
        </div>
        ${c.items.slice(0, 2).map((it) => `
          <button class="pt-btn" data-iid="${it.id}">
            ${esc(it.title)}
            <span class="pt-src">${esc(it.source_title)} · ${relTime(it.published_at)}</span>
          </button>`).join("")}
      </div>`).join("");
    $("pulseThreads").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // 4. THE READING TABLE (4 Distinct Unread Longform Newsletters)
    const nlPool = [
      ...(d.newsletters || []),
      ...allItems.filter((x) => x.item_kind === "newsletter"),
    ];
    const plateUsedSrc = new Set(cover ? [cover.source_id] : []);
    const plateUsedIds = new Set(cover ? [cover.id] : []);
    const plates = [];
    for (let k = 0; k < 4; k++) {
      const pick = pickTop(nlPool, plateUsedIds, plateUsedSrc, true);
      if (!pick) break;
      plateUsedIds.add(pick.id);
      plateUsedSrc.add(pick.source_id);
      plates.push(pick);
    }

    $("fpPlates").innerHTML = plates.map((it, i) => {
      const art = it.image_url
        ? `<img src="${esc(it.image_url)}" alt="" loading="lazy" onerror="this.replaceWith(Object.assign(document.createElement('div'),{className:'plate-mono t${i % 4}',innerHTML:'<span class=pm-glyph>${esc(monogramInitial(it.source_title))}</span><span class=pm-pub>${esc(it.source_title)}</span>'}))">`
        : `<div class="plate-mono t${i % 4}"><span class="pm-glyph">${esc(monogramInitial(it.source_title))}</span><span class="pm-pub">${esc(it.source_title)}</span></div>`;
      return `
        <article class="plate ${it.is_read ? "read" : ""}" data-iid="${it.id}">
          <div class="plate-art">${art}</div>
          <div class="plate-meta">
            <span class="eyebrow pub">${esc(it.source_title)}</span>
            <span class="eyebrow-note">${it.reading_mins}m</span>
          </div>
          <h3 class="plate-hed">${esc(it.title)}</h3>
          <p class="plate-deck">${esc(it.summary)}</p>
        </article>`;
    }).join("");
    $("fpPlates").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // 5. CURATED SHELVES BY BEAT (6 focused shelves, strictly 3 picks each + View all)
    const shelfDefs = [
      { title: "AI & Chips", cat: "AI & Chips", extra: ["Tech & Strategy"] },
      { title: "Geopolitics", cat: "Geopolitics", extra: [] },
      { title: "World Wire", cat: "World Wire", extra: [] },
      { title: "New Hampshire", cat: "NH & Liberty", extra: [] },
      { title: "Ideas & Research", cat: "Ideas & Research", extra: ["Ideas & Liberty"] },
      { title: "Systems & Security", cat: "Systems & Security", extra: ["Tech Wire"] },
    ];

    $("fpShelves").innerHTML = shelfDefs.map((s) => {
      const pool = [
        ...(byCat[s.cat] || []),
        ...s.extra.flatMap((c) => byCat[c] || []),
      ];
      const picks = [];
      const seen = new Set();
      const srcCnt = new Map();
      const ranked = [...pool].sort((a, b) => editorialScore(b, false) - editorialScore(a, false));
      for (const it of ranked) {
        if (picks.length >= 3) break;
        if (seen.has(it.id)) continue;
        const sc = srcCnt.get(it.source_id) || 0;
        if (sc >= 2 && ranked.length > 4) continue;
        seen.add(it.id);
        srcCnt.set(it.source_id, sc + 1);
        picks.push(it);
      }
      if (!picks.length) return "";
      return `
        <section class="shelf">
          <div class="shelf-hdr">
            <span class="shelf-title">${esc(s.title)}</span>
            <span class="eyebrow-note">${pool.length}+</span>
          </div>
          <div class="shelf-items">
            ${picks.map((it) => `
              <div class="sh-item ${it.is_read ? "read" : ""}" data-iid="${it.id}">
                <div class="sh-hed">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</div>
                <div class="sh-meta">${esc(it.source_title)} · ${relTime(it.published_at)}</div>
              </div>`).join("")}
          </div>
          <button class="shelf-foot" data-cat-jump="${esc(s.cat)}">Explore ${esc(s.title)} →</button>
        </section>`;
    }).join("");

    $("fpShelves").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });
    $("fpShelves").querySelectorAll("[data-cat-jump]").forEach((btn) => {
      btn.onclick = () => jumpToCategory(btn.dataset.catJump);
    });
  }

  // =========================================================================
  // VIEW 2: NEWSLETTERS
  // =========================================================================
  async function loadNewsletters() {
    const nlSources = state.sources.filter((s) => s.kind === "newsletter" && s.enabled);
    const chips = $("nlFilterChips");
    chips.innerHTML = `<button class="pill-btn ${!state.nlSourceId ? "on" : ""}" data-sid="">All (${nlSources.length})</button>` +
      nlSources.map((s) => `<button class="pill-btn ${state.nlSourceId === s.id ? "on" : ""}" data-sid="${s.id}">${esc(s.title)}${s.unread_count ? ` · ${s.unread_count}` : ""}</button>`).join("");
    chips.querySelectorAll(".pill-btn").forEach((c) => {
      c.onclick = () => { state.nlSourceId = c.dataset.sid ? Number(c.dataset.sid) : null; loadNewsletters(); };
    });

    const params = new URLSearchParams({ kind: "newsletter", limit: "100" });
    if (state.nlSourceId) params.set("source_id", String(state.nlSourceId));
    if (state.nlUnreadOnly) params.set("unread_only", "true");
    const data = await api(`/api/items?${params}`);
    const list = data.items || [];

    const now = Date.now();
    const groups = { "Today": [], "This Week": [], "Earlier": [] };
    for (const it of list) {
      const ageH = (now - new Date(it.published_at).getTime()) / 3600000;
      if (ageH <= 24) groups["Today"].push(it);
      else if (ageH <= 168) groups["This Week"].push(it);
      else groups["Earlier"].push(it);
    }

    const body = $("magBody");
    body.innerHTML = Object.entries(groups)
      .filter(([, arr]) => arr.length)
      .map(([lbl, arr]) => `
        <section class="mag-group">
          <h3>${lbl}</h3>
          <div class="nl-list">
            ${arr.map((it) => `
              <article class="nl-entry ${it.is_read ? "read" : ""} ${it.image_url ? "" : "no-img"}" data-iid="${it.id}">
                <div>
                  <div class="plate-meta">
                    <span class="eyebrow pub">${esc(it.source_title)}</span>
                    <span class="eyebrow-note">${it.reading_mins} min · ${relTime(it.published_at)}</span>
                  </div>
                  <h2 class="nl-hed">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</h2>
                  <p class="nl-deck">${esc(it.summary)}</p>
                </div>
                ${it.image_url ? `<img class="nl-img" src="${esc(it.image_url)}" alt="" loading="lazy" onerror="this.remove()">` : ""}
              </article>`).join("")}
          </div>
        </section>`).join("") || `<p class="eyebrow-note">No newsletters match this filter.</p>`;

    body.querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });
  }

  // =========================================================================
  // VIEW 3: THE WIRE
  // =========================================================================
  async function loadWire() {
    const wireSources = state.sources.filter((s) => s.kind === "wire");
    const cats = ["all", ...new Set(wireSources.map((s) => s.category))];
    const chips = $("wireCatChips");
    chips.innerHTML = cats.map((c) => `<button class="pill-btn ${state.wireCat === c ? "on" : ""}" data-cat="${esc(c)}">${c === "all" ? "All Wire" : esc(c)}</button>`).join("");
    chips.querySelectorAll(".pill-btn").forEach((b) => {
      b.onclick = () => { state.wireCat = b.dataset.cat; loadWire(); };
    });

    const params = new URLSearchParams({ kind: "wire", limit: "120" });
    if (state.wireCat !== "all") params.set("category", state.wireCat);
    const data = await api(`/api/items?${params}`);
    const list = data.items || [];

    const el = $("wireList");
    el.innerHTML = list.length
      ? list.map((it) => `
          <div class="wt-row ${it.is_read ? "read" : ""}" data-iid="${it.id}">
            <span class="wt-age">${relTime(it.published_at)}</span>
            <span class="wt-src">${esc(it.source_title)}</span>
            <div class="wt-title">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</div>
            <div class="wt-acts">
              <button class="u-btn icon" data-wstar="${it.id}">${it.is_starred ? "★" : "☆"}</button>
              ${it.url ? `<a class="u-btn icon" href="${esc(it.url)}" target="_blank" rel="noopener" onclick="event.stopPropagation()">↗</a>` : ""}
            </div>
          </div>`).join("")
      : `<p class="eyebrow-note" style="padding:18px 0">Wire is quiet.</p>`;

    el.querySelectorAll(".wt-row").forEach((r) => { r.onclick = () => openDrawerItem(Number(r.dataset.iid)); });
    el.querySelectorAll("[data-wstar]").forEach((b) => {
      b.onclick = async (e) => {
        e.stopPropagation();
        const id = Number(b.dataset.wstar);
        const cur = b.textContent === "★";
        const res = await api(`/api/items/${id}/state`, { method: "PATCH", body: JSON.stringify({ is_starred: !cur }) });
        updateCountsUI(res.counts);
        b.textContent = !cur ? "★" : "☆";
      };
    });
  }

  // =========================================================================
  // VIEW 4: SITUATION ROOM
  // =========================================================================
  async function loadSituation() {
    try {
      const d = await api("/api/situation");
      state.situation = d;
      state.watches = d.watches || state.watches;
      updateCountsUI(d.counts);
      renderSituation(d);
    } catch (e) { toast(`Situation load failed: ${e.message}`); }
  }

  function renderSituation(d) {
    const tel = d.telemetry || {};
    const markets = (tel.markets && tel.markets.data) || [];
    const alerts = (tel.nh_alerts && tel.nh_alerts.data) || [];
    const quakes = (tel.quakes && tel.quakes.data) || [];
    const hn = (tel.hn_top && tel.hn_top.data) || [];

    $("sitMarkets").innerHTML = markets.map((q) => {
      const up = q.change_pct >= 0;
      return `<div class="sm-card">
        <div>
          <span class="sm-lbl">${esc(q.label)}</span>
          <span class="sm-px">${esc(fmtCompactQuote(q))}</span>
          <span class="sm-chg ${up ? "up" : "down"}">${up ? "+" : ""}${q.change_pct.toFixed(2)}%</span>
        </div>
        ${sparkSvg(q.spark, up, false)}
      </div>`;
    }).join("");

    const clusters = d.clusters || [];
    $("clusterMeta").textContent = clusters.length ? `${clusters.length} active` : "Quiet";
    $("sitClusters").innerHTML = clusters.length
      ? clusters.slice(0, 6).map((c) => `
          <div class="cl-block">
            <div class="cl-top">
              <span class="eyebrow">${esc(c.topic)}</span>
              <span class="eyebrow-note">${c.source_count} sources · ${relTime(c.latest_at)}</span>
            </div>
            ${c.items.slice(0, 3).map((it) => `
              <button class="cl-item" data-iid="${it.id}">
                <span class="cl-t">${esc(it.title)}</span>
                <span class="cl-s">${esc(it.source_title)} · ${relTime(it.published_at)}</span>
              </button>`).join("")}
          </div>`).join("")
      : `<p class="eyebrow-note">No multi-source convergence in the last 72h.</p>`;
    $("sitClusters").querySelectorAll("[data-iid]").forEach((el) => { el.onclick = () => openDrawerItem(Number(el.dataset.iid)); });

    $("sitRadar").innerHTML = state.watches.map((w) => `
      <button class="radar-row" data-wid="${w.id}">
        <span class="rr-left">
          <span class="rr-swatch" style="background:${esc(w.color)}"></span>
          <span class="rr-name">${esc(w.name)}</span>
        </span>
        <span class="rr-cnt">${w.unread_hits} new / ${w.hit_count}</span>
      </button>`).join("");
    $("sitRadar").querySelectorAll("[data-wid]").forEach((b) => {
      b.onclick = () => {
        state.rView = "all"; state.rKind = null; state.rCategory = null; state.rSourceId = null;
        state.rWatchId = Number(b.dataset.wid); state.searchQ = ""; $("globalSearch").value = "";
        setNav("reader");
      };
    });

    $("sitAlerts").innerHTML = alerts.length
      ? alerts.map((a) => `<div class="wx-alert-item"><b>${esc(a.event)}</b> (${esc(a.severity)})<br><span>${esc(a.headline || a.area)}</span></div>`).join("")
      : `<div class="wx-ok">NH Weather (NWS) · All Clear</div>`;

    $("sitQuakes").innerHTML = quakes.length
      ? quakes.slice(0, 6).map((q) => `
          <div class="lc-row">
            <span class="lc-num ${q.mag >= 6.0 ? "" : "muted"}">M${q.mag.toFixed(1)}</span>
            <a class="lc-a" href="${esc(q.url)}" target="_blank" rel="noopener">${esc(q.place)}</a>
            <span class="lc-end">${relTime(new Date(q.time_ms).toISOString())}</span>
          </div>`).join("")
      : `<p class="eyebrow-note">No M4.8+ seismic events in last 24h.</p>`;

    $("sitHn").innerHTML = hn.length
      ? hn.slice(0, 8).map((s) => `
          <div class="lc-row">
            <span class="lc-num">▲${s.score}</span>
            <a class="lc-a" href="${esc(s.url)}" target="_blank" rel="noopener">${esc(s.title)}</a>
            <a class="lc-end" href="${esc(s.hn_url)}" target="_blank" rel="noopener">${s.comments}</a>
          </div>`).join("")
      : `<p class="eyebrow-note">Loading HN…</p>`;
  }

  // =========================================================================
  // VIEW 5: 3-PANE READER
  // =========================================================================
  function renderRail() {
    $("railWatches").innerHTML = state.watches.map((w) => `
      <button class="rail-item ${state.rWatchId === w.id ? "on" : ""}" data-rwatch="${w.id}">
        <span><span class="rr-swatch" style="display:inline-block;margin-right:6px;background:${esc(w.color)}"></span>${esc(w.name)}</span>
        <b>${w.unread_hits || w.hit_count}</b>
      </button>`).join("");

    const cats = [...new Set(state.sources.filter((s) => s.poll_minutes > 0 && s.enabled).map((s) => s.category))].sort();
    $("railCategories").innerHTML = cats.map((cat) => {
      const u = state.sources.filter((s) => s.category === cat).reduce((a, s) => a + s.unread_count, 0);
      return `<button class="rail-item ${state.rCategory === cat ? "on" : ""}" data-rcat="${esc(cat)}">
        <span>${esc(cat)}</span>
        <b>${u || ""}</b>
      </button>`;
    }).join("");

    const activeSources = state.sources.filter((s) => (s.enabled && s.total_count > 0) || s.poll_minutes > 0);
    $("railSources").innerHTML = activeSources.map((s) => `
      <button class="rail-item ${state.rSourceId === s.id ? "on" : ""}" data-rsrc="${s.id}">
        <span>${esc(s.title)}</span>
        <b>${s.unread_count || ""}</b>
      </button>`).join("");

    document.querySelectorAll("#readerRail .rail-item").forEach((b) => {
      b.onclick = () => {
        $("readerRail").classList.remove("open");
        state.rView = null; state.rKind = null; state.rCategory = null; state.rSourceId = null; state.rWatchId = null;
        if (b.dataset.rview) state.rView = b.dataset.rview;
        else if (b.dataset.rkind) state.rKind = b.dataset.rkind;
        else if (b.dataset.rcat) state.rCategory = b.dataset.rcat;
        else if (b.dataset.rwatch) state.rWatchId = Number(b.dataset.rwatch);
        else if (b.dataset.rsrc) state.rSourceId = Number(b.dataset.rsrc);
        loadReaderStream();
      };
    });
  }

  function syncRailSelection() {
    document.querySelectorAll("#readerRail .rail-item").forEach((b) => {
      const on =
        (b.dataset.rview && b.dataset.rview === state.rView && !state.rKind && !state.rCategory && !state.rSourceId && !state.rWatchId) ||
        (b.dataset.rkind && b.dataset.rkind === state.rKind) ||
        (b.dataset.rcat && b.dataset.rcat === state.rCategory) ||
        (b.dataset.rwatch && Number(b.dataset.rwatch) === state.rWatchId) ||
        (b.dataset.rsrc && Number(b.dataset.rsrc) === state.rSourceId);
      b.classList.toggle("on", Boolean(on));
    });
  }

  async function loadReaderStream() {
    syncRailSelection();
    if (state.rView === "highlights") {
      $("streamTitle").textContent = "Highlights";
      const data = await api("/api/highlights");
      const hls = data.highlights || [];
      $("streamCount").textContent = `${hls.length}`;
      $("streamList").innerHTML = hls.length
        ? hls.map((h) => `
            <div class="s-item" data-iid="${h.item_id}">
              <div class="hl-quote">“${esc(h.quote)}”</div>
              ${h.note ? `<div class="hl-note">${esc(h.note)}</div>` : ""}
              <div class="hl-foot"><span>${esc(h.source_title)} · ${esc(h.item_title)}</span><span>${relTime(h.created_at)}</span></div>
            </div>`).join("")
        : `<p class="eyebrow-note" style="padding:18px">No highlights saved yet.</p>`;
      $("streamList").querySelectorAll("[data-iid]").forEach((el) => { el.onclick = () => selectInlineItem(Number(el.dataset.iid)); });
      return;
    }

    const params = new URLSearchParams();
    if (state.rView) params.set("view", state.rView);
    if (state.rKind) params.set("kind", state.rKind);
    if (state.rCategory) params.set("category", state.rCategory);
    if (state.rSourceId) params.set("source_id", String(state.rSourceId));
    if (state.rWatchId) params.set("watch_id", String(state.rWatchId));
    if (state.rUnreadOnly) params.set("unread_only", "true");
    if (state.searchQ) params.set("q", state.searchQ);
    params.set("sort", state.rSort);
    params.set("limit", "150");

    let title = "Stream";
    if (state.searchQ) title = `“${state.searchQ}”`;
    else if (state.rWatchId) title = (state.watches.find((x) => x.id === state.rWatchId) || {}).name || "Watch";
    else if (state.rCategory) title = state.rCategory;
    else if (state.rSourceId) title = (state.sources.find((x) => x.id === state.rSourceId) || {}).title || "Publication";
    else if (state.rKind) title = ({ newsletter: "Newsletters", wire: "Wire", feed: "Feeds", briefing: "Briefings" })[state.rKind] || state.rKind;
    else if (state.rView) title = ({ unread: "Unread", today: "Last 24h", starred: "Starred", saved: "Saved Links", all: "Archive" })[state.rView] || "Stream";
    $("streamTitle").textContent = title;

    const data = await api(`/api/items?${params}`);
    state.items = data.items || [];
    $("streamCount").textContent = `${state.items.length}`;
    renderStreamList();
  }

  function renderStreamList() {
    const el = $("streamList");
    if (!state.items.length) {
      el.innerHTML = `<p class="eyebrow-note" style="padding:24px;text-align:center">Caught up.</p>`;
      return;
    }
    el.innerHTML = state.items.map((it, idx) => `
      <div class="s-item ${it.is_read ? "read" : ""} ${idx === state.selectedIdx ? "sel" : ""}" data-idx="${idx}" data-iid="${it.id}">
        <div class="si-top">
          <span class="si-src">${esc(it.source_title)}</span>
          <span>${it.is_starred ? "★ " : ""}${relTime(it.published_at)}</span>
        </div>
        <div class="si-title">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</div>
        <div class="si-sum">${esc(it.summary)}</div>
      </div>`).join("");

    el.querySelectorAll(".s-item").forEach((row) => {
      row.onclick = () => {
        state.selectedIdx = Number(row.dataset.idx);
        renderStreamList();
        const id = Number(row.dataset.iid);
        if (window.innerWidth <= 720) openDrawerItem(id);
        else selectInlineItem(id);
      };
    });
  }

  // ---------- Editorial Reader & Slide-Over Drawer ----------
  async function selectInlineItem(id) {
    try {
      const item = await api(`/api/items/${id}`);
      state.activeItem = item;
      renderArticleInto($("inlineReaderPane"), item, false);
      if (!item.is_read) await setItemReadState(id, true, false);
    } catch (e) { toast(`Open failed: ${e.message}`); }
  }

  async function openDrawerItem(id) {
    try {
      const item = await api(`/api/items/${id}`);
      state.activeItem = item;
      renderArticleInto($("drawerReaderBody"), item, true);
      $("drawerBackdrop").hidden = false;
      $("readerDrawer").classList.add("open");
      $("readerDrawer").setAttribute("aria-hidden", "false");
      state.drawerOpen = true;
      if (!item.is_read) await setItemReadState(id, true, false);
    } catch (e) { toast(`Open failed: ${e.message}`); }
  }

  function closeDrawer() {
    $("drawerBackdrop").hidden = true;
    $("readerDrawer").classList.remove("open");
    $("readerDrawer").setAttribute("aria-hidden", "true");
    state.drawerOpen = false;
  }

  function renderArticleInto(container, item, isDrawer) {
    const hero = item.image_url && !item.content_html.includes(item.image_url)
      ? `<img class="art-hero" src="${esc(item.image_url)}" alt="" onerror="this.remove()">`
      : "";
    const media = item.media_url
      ? `<audio class="art-audio" controls preload="none" src="${esc(item.media_url)}"></audio>`
      : "";
    const hlHtml = (item.highlights && item.highlights.length)
      ? `<div class="art-highlights">
          <h4>Highlights (${item.highlights.length})</h4>
          ${item.highlights.map((h) => `
            <div class="hl-card">
              <div class="hl-quote">“${esc(h.quote)}”</div>
              ${h.note ? `<div class="hl-note">${esc(h.note)}</div>` : ""}
              <div class="hl-foot"><span>${relTime(h.created_at)}</span><button class="u-btn" data-del-hl="${h.id}">Delete</button></div>
            </div>`).join("")}
        </div>`
      : "";

    container.innerHTML = `
      <div class="reader-progress"><div class="rp-fill"></div></div>
      <div class="reader-bar">
        <div class="rb-group">
          ${isDrawer ? `<button class="rb-btn" data-act="close">✕ Close</button>` : ""}
          <button class="rb-btn ${item.is_starred ? "on" : ""}" data-act="star">${item.is_starred ? "★ Starred" : "☆ Star"}</button>
          <button class="rb-btn" data-act="unread">${item.is_read ? "Unread" : "Mark Read"}</button>
          ${item.url ? `<button class="rb-btn" data-act="full">${item.full_fetched ? "↻ Re-fetch" : "⬇ Full Text"}</button>` : ""}
          <button class="rb-btn" data-act="highlight">✦ Highlight</button>
          <button class="rb-btn" data-act="md">Copy MD</button>
        </div>
        <div class="rb-group">
          <button class="rb-btn" data-act="font">${state.font === "serif" ? "Sans" : "Serif"}</button>
          <button class="rb-btn" data-act="fs-down">A−</button>
          <button class="rb-btn" data-act="fs-up">A+</button>
          ${item.url ? `<a class="rb-btn" href="${esc(item.url)}" target="_blank" rel="noopener">Original ↗</a>` : ""}
        </div>
      </div>
      <div class="article-wrap ${state.font}" style="--art-fs:${state.fontSize}px">
        <div class="art-kicker">
          <span class="eyebrow pub">${esc(item.source_title)}</span>
          <span>·</span>
          <span>${esc(item.category)}</span>
          <span>·</span>
          <span>${item.reading_mins} min read</span>
        </div>
        <h1 class="art-title">${esc(item.title)}</h1>
        <div class="art-byline">
          ${item.author ? `<span>By <b>${esc(item.author)}</b></span>` : ""}
          <span>${exactTime(item.published_at)}</span>
        </div>
        ${hero}
        ${media}
        <div class="article-content">
          ${item.content_html || `<p>${esc(item.summary || "No preview text — click Full Text above.")}</p>`}
        </div>
        ${hlHtml}
      </div>`;

    const scroller = isDrawer ? $("readerDrawer") : container;
    scroller.scrollTop = 0;
    const fill = container.querySelector(".rp-fill");
    scroller.onscroll = () => {
      const max = scroller.scrollHeight - scroller.clientHeight;
      const pct = max > 0 ? Math.min(100, (scroller.scrollTop / max) * 100) : 0;
      if (fill) fill.style.width = `${pct.toFixed(1)}%`;
    };

    container.querySelectorAll("[data-act]").forEach((btn) => {
      btn.onclick = () => handleReaderAction(btn.dataset.act, item, container, isDrawer);
    });
    container.querySelectorAll("[data-del-hl]").forEach((btn) => {
      btn.onclick = async () => {
        await api(`/api/highlights/${btn.dataset.delHl}`, { method: "DELETE" });
        const fresh = await api(`/api/items/${item.id}`);
        state.activeItem = fresh;
        renderArticleInto(container, fresh, isDrawer);
        bootstrap();
        toast("Highlight deleted");
      };
    });
  }

  async function handleReaderAction(act, item, container, isDrawer) {
    if (act === "close") closeDrawer();
    else if (act === "star") {
      const next = !item.is_starred;
      const res = await api(`/api/items/${item.id}/state`, { method: "PATCH", body: JSON.stringify({ is_starred: next }) });
      item.is_starred = next; updateCountsUI(res.counts); syncLocalItem(item.id, { is_starred: next });
      renderArticleInto(container, item, isDrawer);
      toast(next ? "Starred" : "Unstarred");
    } else if (act === "unread") {
      const next = !item.is_read;
      await setItemReadState(item.id, next, true);
      item.is_read = next;
      renderArticleInto(container, item, isDrawer);
    } else if (act === "full") {
      toast("Extracting full article…");
      try {
        const fresh = await api(`/api/items/${item.id}/fetch-full`, { method: "POST" });
        state.activeItem = fresh;
        renderArticleInto(container, fresh, isDrawer);
        toast("Full article extracted");
      } catch (e) { toast(`Extract failed: ${e.message}`); }
    } else if (act === "highlight") {
      const sel = window.getSelection ? window.getSelection().toString().trim() : "";
      openHighlightModal(item, sel, container, isDrawer);
    } else if (act === "md") {
      await navigator.clipboard.writeText(buildObsidianMarkdown(item));
      toast("Copied Obsidian Markdown");
    } else if (act === "font") {
      state.font = state.font === "serif" ? "sans" : "serif";
      localStorage.setItem("news_font", state.font);
      renderArticleInto(container, item, isDrawer);
    } else if (act === "fs-up" || act === "fs-down") {
      state.fontSize = Math.max(14.5, Math.min(24, state.fontSize + (act === "fs-up" ? 1 : -1)));
      localStorage.setItem("news_fs", String(state.fontSize));
      renderArticleInto(container, item, isDrawer);
    }
  }

  function buildObsidianMarkdown(item) {
    const hls = (item.highlights || []).map((h) => `> ${h.quote}${h.note ? `\n> — *${h.note}*` : ""}`).join("\n\n");
    return [
      "---",
      `title: "${item.title.replace(/"/g, '\\"')}"`,
      `source: "${item.source_title.replace(/"/g, '\\"')}"`,
      item.author ? `author: "${item.author.replace(/"/g, '\\"')}"` : null,
      item.url ? `url: ${item.url}` : null,
      `published: ${item.published_at.slice(0, 10)}`,
      `tags: [reading, ${item.item_kind}]`,
      "---", "", `# ${item.title}`,
      item.url ? `[Original link](${item.url})` : "", "",
      hls ? `## Highlights\n\n${hls}\n` : "",
      item.summary ? `## Summary\n\n${item.summary}\n` : "",
    ].filter((x) => x !== null).join("\n");
  }

  async function setItemReadState(id, isRead, notify) {
    const res = await api(`/api/items/${id}/state`, { method: "PATCH", body: JSON.stringify({ is_read: isRead }) });
    updateCountsUI(res.counts);
    syncLocalItem(id, { is_read: isRead });
    if (notify) toast(isRead ? "Marked read" : "Kept unread");
  }

  function syncLocalItem(id, patch) {
    const it = state.items.find((x) => x.id === id);
    if (it) Object.assign(it, patch);
    if (state.nav === "reader") renderStreamList();
    document.querySelectorAll(`[data-iid="${id}"]`).forEach((el) => {
      if ("is_read" in patch) el.classList.toggle("read", patch.is_read);
    });
  }

  // ---------- VIEW 6: SOURCES ----------
  function renderSourcesView() {
    $("watchManageList").innerHTML = state.watches.map((w) => `
      <div class="wm-row">
        <div>
          <div class="wm-name">
            <span class="rr-swatch" style="background:${esc(w.color)}"></span>
            <span>${esc(w.name)}</span>
            <span class="eyebrow-note">${w.hit_count} hits</span>
          </div>
          <div class="wm-terms">${esc(w.terms)}</div>
        </div>
        <div class="rb-group">
          <button class="u-btn" data-wedit="${w.id}">Edit</button>
          <button class="u-btn" data-wdel="${w.id}">Delete</button>
        </div>
      </div>`).join("");

    $("watchManageList").querySelectorAll("[data-wedit]").forEach((b) => {
      b.onclick = () => {
        const w = state.watches.find((x) => x.id === Number(b.dataset.wedit));
        if (!w) return;
        $("watchIdInput").value = w.id; $("watchNameInput").value = w.name;
        $("watchTermsInput").value = w.terms; $("watchColorInput").value = w.color;
        $("watchNameInput").focus();
      };
    });
    $("watchManageList").querySelectorAll("[data-wdel]").forEach((b) => {
      b.onclick = async () => {
        await api(`/api/watches/${b.dataset.wdel}`, { method: "DELETE" });
        await bootstrap(); renderSourcesView(); toast("Watch deleted");
      };
    });

    const realSources = state.sources.filter((s) => !s.url.startsWith("clip://") && !s.url.startsWith("briefing://"));
    $("sourcesMeta").textContent = `${realSources.length} active`;
    const st = $("sourcesTable");
    st.innerHTML = realSources.map((s) => `
      <div class="st-row">
        <div style="min-width:0">
          <div class="st-title">${esc(s.title)}</div>
          <div class="st-url">${esc(s.url)}</div>
          ${s.last_error ? `<div class="st-err">Error: ${esc(s.last_error)}</div>` : ""}
        </div>
        <select data-skind="${s.id}">
          ${["newsletter", "wire", "feed"].map((k) => `<option value="${k}" ${s.kind === k ? "selected" : ""}>${k}</option>`).join("")}
        </select>
        <input type="text" data-scat="${s.id}" value="${esc(s.category)}">
        <span class="eyebrow-note">${s.unread_count}u / ${s.total_count}</span>
        <button class="u-btn" data-sdel="${s.id}">Remove</button>
      </div>`).join("");

    st.querySelectorAll("[data-skind]").forEach((sel) => {
      sel.onchange = async () => {
        await api(`/api/sources/${sel.dataset.skind}`, { method: "PATCH", body: JSON.stringify({ kind: sel.value }) });
        await bootstrap(); toast("Updated format");
      };
    });
    st.querySelectorAll("[data-scat]").forEach((inp) => {
      inp.onchange = async () => {
        await api(`/api/sources/${inp.dataset.scat}`, { method: "PATCH", body: JSON.stringify({ category: inp.value }) });
        await bootstrap(); toast("Updated section");
      };
    });
    st.querySelectorAll("[data-sdel]").forEach((btn) => {
      btn.onclick = async () => {
        await api(`/api/sources/${btn.dataset.sdel}`, { method: "DELETE" });
        await bootstrap(); renderSourcesView(); toast("Removed");
      };
    });
  }

  // ---------- Modals ----------
  function openModal(html) { $("modalBox").innerHTML = html; $("modalBackdrop").hidden = false; }
  function closeModal() { $("modalBackdrop").hidden = true; }

  function openQuickAddModal() {
    openModal(`
      <h3>Add Publication or Save Article</h3>
      <div class="add-form">
        <input type="url" id="qaUrl" placeholder="Paste any site, Substack, RSS feed, or article URL" autofocus>
        <div class="form-row">
          <select id="qaKind">
            <option value="">Auto format</option>
            <option value="newsletter">Newsletter</option>
            <option value="wire">Wire</option>
            <option value="feed">Feed</option>
          </select>
          <input type="text" id="qaCat" placeholder="Section" value="General">
        </div>
        <div class="form-row end" style="margin-top:6px">
          <button type="button" class="u-btn" id="qaCancel">Cancel</button>
          <button type="button" class="u-btn" id="qaSaveArticle">Save Article</button>
          <button type="button" class="u-btn solid" id="qaSubscribe">Subscribe</button>
        </div>
      </div>`);
    $("qaCancel").onclick = closeModal;
    $("qaSubscribe").onclick = async () => {
      const url = $("qaUrl").value.trim(); if (!url) return;
      toast("Subscribing…");
      try {
        const res = await api("/api/sources", {
          method: "POST",
          body: JSON.stringify({ url, kind: $("qaKind").value || null, category: $("qaCat").value.trim() || "General" }),
        });
        closeModal(); await bootstrap(); toast(`Subscribed · ${res.inserted} items`);
      } catch (e) { toast(e.message); }
    };
    $("qaSaveArticle").onclick = async () => {
      const url = $("qaUrl").value.trim(); if (!url) return;
      toast("Extracting…");
      try {
        const res = await api("/api/save-url", { method: "POST", body: JSON.stringify({ url }) });
        closeModal(); await bootstrap(); toast(`Saved: ${res.title}`); openDrawerItem(res.id);
      } catch (e) { toast(e.message); }
    };
  }

  function openHighlightModal(item, initialQuote, container, isDrawer) {
    openModal(`
      <h3>Save Highlight</h3>
      <div class="add-form">
        <textarea id="hlQuote" rows="4" style="width:100%;padding:9px;border-radius:6px;border:1px solid var(--rule);background:var(--sheet)">${esc(initialQuote)}</textarea>
        <input type="text" id="hlNote" placeholder="Optional margin note">
        <div class="form-row end">
          <button type="button" class="u-btn" id="hlCancel">Cancel</button>
          <button type="button" class="u-btn solid" id="hlSave">Save</button>
        </div>
      </div>`);
    $("hlCancel").onclick = closeModal;
    $("hlSave").onclick = async () => {
      const quote = $("hlQuote").value.trim(); if (!quote) return;
      await api("/api/highlights", { method: "POST", body: JSON.stringify({ item_id: item.id, quote, note: $("hlNote").value.trim() }) });
      closeModal();
      const fresh = await api(`/api/items/${item.id}`);
      state.activeItem = fresh; renderArticleInto(container, fresh, isDrawer);
      await bootstrap(); toast("Highlight saved");
    };
  }

  // ---------- Refresh & Event Wiring ----------
  async function refreshAll() {
    $("liveDot").classList.add("busy");
    toast("Refreshing edition…");
    try {
      const res = await api("/api/sources/refresh", { method: "POST" });
      await bootstrap();
      if (state.nav === "front") await loadEdition();
      else if (state.nav === "newsletters") await loadNewsletters();
      else if (state.nav === "wire") await loadWire();
      else if (state.nav === "situation") await loadSituation();
      else if (state.nav === "reader") await loadReaderStream();
      else if (state.nav === "sources") renderSourcesView();
      toast(`Updated · ${res.inserted} new`);
    } catch (e) { toast(`Refresh error: ${e.message}`); }
    finally { $("liveDot").classList.remove("busy"); }
  }

  function wireEvents() {
    $("brandBtn").onclick = () => setNav("front");
    $("sourcesBtn").onclick = () => setNav("sources");
    $("sitEditWatchesBtn").onclick = () => setNav("sources");
    document.querySelectorAll("#mainNav button").forEach((b) => { b.onclick = () => setNav(b.dataset.nav); });
    document.querySelectorAll("[data-jump]").forEach((b) => { b.onclick = () => setNav(b.dataset.jump); });
    $("quickAddBtn").onclick = openQuickAddModal;
    $("refreshBtn").onclick = refreshAll;
    $("refreshSourcesBtn").onclick = refreshAll;
    $("themeBtn").onclick = toggleTheme;
    $("drawerBackdrop").onclick = closeDrawer;
    $("modalBackdrop").onclick = (e) => { if (e.target === $("modalBackdrop")) closeModal(); };
    $("railToggleBtn").onclick = () => $("readerRail").classList.toggle("open");

    let searchTimer = null;
    const gs = $("globalSearch");
    gs.oninput = () => {
      $("searchClear").hidden = !gs.value;
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => {
        state.searchQ = gs.value.trim();
        if (state.searchQ) {
          state.rView = "all"; state.rKind = null; state.rCategory = null; state.rSourceId = null; state.rWatchId = null;
          if (state.nav !== "reader") setNav("reader");
          else loadReaderStream();
        } else if (state.nav === "reader") {
          loadReaderStream();
        }
      }, 220);
    };
    $("searchClear").onclick = () => {
      gs.value = ""; $("searchClear").hidden = true; state.searchQ = "";
      if (state.nav === "reader") loadReaderStream();
    };

    $("unreadOnlyChk").onchange = () => { state.rUnreadOnly = $("unreadOnlyChk").checked; loadReaderStream(); };
    $("sortSel").onchange = () => { state.rSort = $("sortSel").value; loadReaderStream(); };
    $("markScopeReadBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST",
        body: JSON.stringify({ kind: state.rKind, category: state.rCategory, source_id: state.rSourceId, watch_id: state.rWatchId }),
      });
      updateCountsUI(res.counts); await bootstrap(); await loadReaderStream();
      toast(`Marked ${res.updated} read`);
    };

    $("nlUnreadChk").onchange = () => { state.nlUnreadOnly = $("nlUnreadChk").checked; loadNewsletters(); };
    $("nlMarkReadBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", { method: "POST", body: JSON.stringify({ kind: "newsletter", source_id: state.nlSourceId }) });
      updateCountsUI(res.counts); await bootstrap(); loadNewsletters(); toast(`Marked ${res.updated} read`);
    };

    $("wireClear24Btn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST", body: JSON.stringify({ kind: "wire", category: state.wireCat === "all" ? null : state.wireCat, older_than_hours: 24 }),
      });
      updateCountsUI(res.counts); await bootstrap(); loadWire(); toast(`Cleared ${res.updated} items >24h`);
    };
    $("wireMarkAllBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST", body: JSON.stringify({ kind: "wire", category: state.wireCat === "all" ? null : state.wireCat }),
      });
      updateCountsUI(res.counts); await bootstrap(); loadWire(); toast(`Marked ${res.updated} read`);
    };

    $("discoverBtn").onclick = async () => {
      const url = $("addUrlInput").value.trim(); if (!url) return;
      try {
        const d = await api("/api/sources/discover", { method: "POST", body: JSON.stringify({ url }) });
        const pv = $("discoverPreview"); pv.hidden = false;
        pv.innerHTML = `Found <b>${esc(d.title)}</b> (${d.item_count} entries)`;
        if (!$("addTitleInput").value) $("addTitleInput").value = d.title;
        if (!$("addKindSel").value) $("addKindSel").value = d.suggested_kind;
      } catch (e) { toast(e.message); }
    };

    $("addSourceForm").onsubmit = async (e) => {
      e.preventDefault();
      try {
        const res = await api("/api/sources", {
          method: "POST",
          body: JSON.stringify({
            url: $("addUrlInput").value.trim(),
            title: $("addTitleInput").value.trim() || null,
            kind: $("addKindSel").value || null,
            category: $("addCatInput").value.trim() || "General",
          }),
        });
        $("addUrlInput").value = ""; $("addTitleInput").value = ""; $("discoverPreview").hidden = true;
        await bootstrap(); renderSourcesView(); toast(`Subscribed · ${res.inserted} items`);
      } catch (err) { toast(err.message); }
    };

    $("saveUrlForm").onsubmit = async (e) => {
      e.preventDefault();
      const url = $("saveUrlInput").value.trim(); if (!url) return;
      try {
        const res = await api("/api/save-url", { method: "POST", body: JSON.stringify({ url }) });
        $("saveUrlInput").value = ""; await bootstrap(); toast(`Saved: ${res.title}`); openDrawerItem(res.id);
      } catch (err) { toast(err.message); }
    };

    $("opmlFileInput").onchange = async (e) => {
      const file = e.target.files[0]; if (!file) return;
      const res = await api("/api/opml/import", { method: "POST", body: JSON.stringify({ xml: await file.text() }) });
      await bootstrap(); renderSourcesView(); toast(`Imported ${res.imported} feeds`); e.target.value = "";
    };

    $("watchForm").onsubmit = async (e) => {
      e.preventDefault();
      const idVal = $("watchIdInput").value;
      await api("/api/watches", {
        method: "POST",
        body: JSON.stringify({
          id: idVal ? Number(idVal) : null,
          name: $("watchNameInput").value.trim(),
          terms: $("watchTermsInput").value.trim(),
          color: $("watchColorInput").value,
        }),
      });
      $("watchIdInput").value = ""; $("watchNameInput").value = ""; $("watchTermsInput").value = "";
      await bootstrap(); renderSourcesView(); toast("Watch saved");
    };

    document.addEventListener("keydown", (e) => {
      const tag = (e.target.tagName || "").toLowerCase();
      if (tag === "input" || tag === "textarea" || tag === "select") {
        if (e.key === "Escape") e.target.blur();
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "Escape") { closeModal(); closeDrawer(); return; }
      if (e.key === "/") { e.preventDefault(); $("globalSearch").focus(); return; }
      if (e.key === "t") { toggleTheme(); return; }
      if (e.key === "r") { refreshAll(); return; }
      if (e.key === "1") { setNav("front"); return; }
      if (e.key === "2") { setNav("newsletters"); return; }
      if (e.key === "3") { setNav("wire"); return; }
      if (e.key === "4") { setNav("situation"); return; }
      if (e.key === "5") { setNav("reader"); return; }
      if (e.key === "6") { setNav("sources"); return; }

      if (state.nav === "reader" && (e.key === "j" || e.key === "k")) {
        if (!state.items.length) return;
        state.selectedIdx = e.key === "j"
          ? Math.min(state.items.length - 1, state.selectedIdx + 1)
          : Math.max(0, state.selectedIdx - 1);
        renderStreamList();
        const row = $("streamList").querySelector(`[data-idx="${state.selectedIdx}"]`);
        if (row) row.scrollIntoView({ block: "nearest" });
        selectInlineItem(state.items[state.selectedIdx].id);
        return;
      }
      if (state.activeItem) {
        const container = state.drawerOpen ? $("drawerReaderBody") : $("inlineReaderPane");
        if (e.key === "s") handleReaderAction("star", state.activeItem, container, state.drawerOpen);
        else if (e.key === "m") handleReaderAction("unread", state.activeItem, container, state.drawerOpen);
        else if (e.key === "f" && state.activeItem.url) handleReaderAction("full", state.activeItem, container, state.drawerOpen);
        else if (e.key === "v" && state.activeItem.url) window.open(state.activeItem.url, "_blank", "noopener");
      }
    });
  }

  async function boot() {
    setEditionDate();
    applyTheme();
    wireEvents();
    await bootstrap();
    await loadEdition();
    setInterval(async () => {
      try {
        await bootstrap();
        if (state.nav === "front") await loadEdition();
        else if (state.nav === "situation") await loadSituation();
      } catch { /* silent */ }
    }, 180000);
  }

  boot();
})();
