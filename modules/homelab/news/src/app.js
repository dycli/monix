(() => {
  "use strict";

  const state = {
    nav: "situation", // situation | newsletters | wire | reader | sources
    theme: localStorage.getItem("news_theme") || "paper",
    font: localStorage.getItem("news_font") || "serif",
    fontSize: Number(localStorage.getItem("news_fs") || 17.5),
    counts: {},
    sources: [],
    watches: [],
    situation: null,
    frontArchive: [],
    fpBeat: "all",
    // Reader filter
    rView: "unread",
    rKind: null,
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
    $("editionDate").textContent = d.toLocaleDateString([], {
      weekday: "long", month: "long", day: "numeric", year: "numeric",
    });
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
    if (nav === "situation") loadFrontPage();
    else if (nav === "newsletters") loadNewsletters();
    else if (nav === "wire") loadWire();
    else if (nav === "reader") loadReaderStream();
    else if (nav === "sources") renderSourcesView();
  }

  function updateCountsUI(c) {
    if (!c) return;
    state.counts = c;
    $("cntUnread").textContent = c.unread || "";
    $("cntNewsletters").textContent = c.newsletters_unread || "";
    $("cntWire").textContent = c.wire_unread || "";

    const activeSrcCount = state.sources.filter((s) => s.enabled && s.poll_minutes > 0).length;
    $("mhStat").textContent = `${c.unread || 0} unread · ${c.today || 0} today · ${activeSrcCount || 24} sources`;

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

  function renderWatchTags(watches) {
    if (!watches || !watches.length) return "";
    return watches.slice(0, 2).map((w) =>
      `<span class="wtag" style="border-left-color:${esc(w.color)}">${esc(w.name)}</span>`
    ).join("");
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

  // ---------- View 1: Front Page Broadsheet ----------
  async function loadFrontPage() {
    try {
      const [sit, arch] = await Promise.all([
        api("/api/situation"),
        api("/api/items?limit=120"),
      ]);
      state.situation = sit;
      state.frontArchive = arch.items || [];
      state.watches = sit.watches || state.watches;
      updateCountsUI(sit.counts);
      renderFrontPage(sit, state.frontArchive);
    } catch (e) {
      toast(`Front page load failed: ${e.message}`);
    }
  }

  function renderFrontPage(d, archive) {
    const tel = d.telemetry || {};
    const markets = (tel.markets && tel.markets.data) || [];
    const alerts = (tel.nh_alerts && tel.nh_alerts.data) || [];
    const quakes = (tel.quakes && tel.quakes.data) || [];
    const hn = (tel.hn_top && tel.hn_top.data) || [];

    // Hairline Edition Ribbon (Markets + NH Weather)
    const rWx = $("ribbonWx");
    if (alerts.length) {
      rWx.className = "er-wx alert";
      rWx.textContent = `NH NWS: ${alerts.length} Active (${alerts[0].event})`;
    } else {
      rWx.className = "er-wx ok";
      rWx.textContent = "NH · NWS All Clear";
    }
    $("ribbonMarkets").innerHTML = markets.length
      ? markets.map((q) => {
          const up = q.change_pct >= 0;
          return `<span class="mk-item">
            <span class="mk-lbl">${esc(q.label)}</span>
            <span class="mk-px">${esc(fmtCompactQuote(q))}</span>
            <span class="mk-chg ${up ? "up" : "down"}">${up ? "+" : ""}${q.change_pct.toFixed(1)}%</span>
          </span>`;
        }).join("")
      : `<span class="meta-note">Markets warming up…</span>`;

    // Newsletter confirmation banner
    const conf = d.confirmations || [];
    const banner = $("confirmBanner");
    if (conf.length) {
      banner.hidden = false;
      banner.innerHTML = `
        <div><b>${conf.length} Newsletter Confirmation${conf.length > 1 ? "s" : ""}</b> waiting — open to confirm subscription.</div>
        <button class="util-btn" id="openConfirmBtn">Review</button>`;
      $("openConfirmBtn").onclick = () => openDrawerItem(conf[0].id);
    } else {
      banner.hidden = true;
    }

    // Select Lead Dispatch + 2 Sub-Leads (prefer briefings/newsletters with rich editorial copy/photo)
    const editorialPool = [...(d.briefings || []), ...(d.newsletters || []), ...archive.filter((x) => x.item_kind === "feed")];
    const usedIds = new Set();
    const lead = editorialPool.find((x) => x.image_url) || editorialPool[0] || archive[0] || null;
    if (lead) usedIds.add(lead.id);

    const subleads = [];
    for (const cand of editorialPool) {
      if (subleads.length >= 2) break;
      if (!usedIds.has(cand.id)) {
        usedIds.add(cand.id);
        subleads.push(cand);
      }
    }

    // Center Column: Lead Dispatch
    const clusters = d.clusters || [];
    const leadCluster = lead ? clusters.find((c) => c.items.some((x) => x.id === lead.id)) : null;
    if (lead) {
      const rel = leadCluster
        ? leadCluster.items.filter((x) => x.id !== lead.id).slice(0, 3)
        : [];
      $("fpLead").innerHTML = `
        <article class="lead-story" data-iid="${lead.id}">
          <div class="lead-kicker-row">
            <span class="kicker">${esc(lead.category)}</span>
            <span class="meta-note">·</span>
            <span class="kicker pub">${esc(lead.source_title)}</span>
            ${renderWatchTags(lead.watches)}
          </div>
          <h1 class="lead-hed">${esc(lead.title)}</h1>
          <p class="lead-deck">${esc(lead.summary)}</p>
          ${lead.image_url ? `<img class="lead-img" src="${esc(lead.image_url)}" alt="" onerror="this.remove()">` : ""}
          <div class="lead-byline">
            ${lead.author ? `<span>By <b>${esc(lead.author)}</b></span><span>·</span>` : ""}
            <span>${relTime(lead.published_at)}</span>
            <span>·</span>
            <span>${lead.reading_mins} min read</span>
          </div>
        </article>
        ${rel.length ? `
          <div class="lead-related">
            ${rel.map((r) => `
              <button class="rel-item" data-iid="${r.id}">
                ▸ <b>${esc(r.source_title)}:</b> ${esc(r.title)}
              </button>`).join("")}
          </div>` : ""}`;
      $("fpLead").querySelectorAll("[data-iid]").forEach((el) => {
        el.onclick = () => openDrawerItem(Number(el.dataset.iid));
      });
    } else {
      $("fpLead").innerHTML = `<p class="meta-note">Polling edition… click ↻ in a moment.</p>`;
    }

    // Center Column: Sub-Lead Pair
    $("fpSubleads").innerHTML = subleads.map((it) => `
      <article class="sublead" data-iid="${it.id}">
        <div class="lead-kicker-row">
          <span class="kicker pub">${esc(it.source_title)}</span>
        </div>
        <h2 class="sl-hed">${esc(it.title)}</h2>
        <p class="sl-deck">${esc(it.summary)}</p>
        <div class="meta-note">${relTime(it.published_at)} · ${it.reading_mins} min</div>
      </article>`).join("");
    $("fpSubleads").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // Center Column: Developing Situations (Clean 2-col broadsheet index)
    $("clusterMeta").textContent = clusters.length ? `${clusters.length} active threads` : "Quiet";
    $("fpClusters").innerHTML = clusters.length
      ? clusters.slice(0, 6).map((c) => `
          <div class="cl-block">
            <div class="cl-top">
              <span class="cl-topic">${esc(c.topic)}</span>
              <span class="meta-note">${c.source_count} sources · ${relTime(c.latest_at)}</span>
            </div>
            ${c.items.slice(0, 3).map((it) => `
              <button class="cl-item" data-iid="${it.id}">
                <span class="cl-t">${esc(it.title)}</span>
                <span class="cl-s">${esc(it.source_title)} · ${relTime(it.published_at)}</span>
              </button>`).join("")}
          </div>`).join("")
      : `<div class="meta-note">No multi-source convergence in the last 72 hours.</div>`;
    $("fpClusters").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // Left Column: The Wire (12 tight dispatches)
    const wire = d.wire || [];
    $("fpWire").innerHTML = wire.length
      ? wire.slice(0, 12).map((it) => `
          <div class="w-entry ${it.is_read ? "read" : ""}" data-iid="${it.id}">
            <div class="w-meta">
              <span class="w-src">${esc(it.source_title)}</span>
              <span class="w-age">${relTime(it.published_at)}</span>
            </div>
            <div class="w-hed">${esc(it.title)}</div>
          </div>`).join("")
      : `<div class="meta-note">Wire quiet.</div>`;
    $("fpWire").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // Left Column: On the Radar (Watchlists)
    $("fpRadar").innerHTML = state.watches.length
      ? state.watches.map((w) => `
          <button class="radar-row" data-wid="${w.id}">
            <span class="rr-left">
              <span class="rr-swatch" style="background:${esc(w.color)}"></span>
              <span class="rr-name">${esc(w.name)}</span>
            </span>
            <span class="rr-cnt">${w.unread_hits} new</span>
          </button>`).join("")
      : `<div class="meta-note">No watchlists set.</div>`;
    $("fpRadar").querySelectorAll("[data-wid]").forEach((b) => {
      b.onclick = () => {
        state.rView = "all";
        state.rKind = null;
        state.rSourceId = null;
        state.rWatchId = Number(b.dataset.wid);
        state.searchQ = "";
        $("globalSearch").value = "";
        setNav("reader");
      };
    });

    // Right Column: Newsletters & Essays (excluding lead & subleads)
    const essays = (d.newsletters || []).filter((x) => !usedIds.has(x.id)).slice(0, 6);
    $("fpEssays").innerHTML = essays.length
      ? essays.map((it) => `
          <article class="e-entry ${it.is_read ? "read" : ""}" data-iid="${it.id}">
            <div class="w-meta">
              <span class="kicker pub">${esc(it.source_title)}</span>
              <span class="w-age">${it.reading_mins}m · ${relTime(it.published_at)}</span>
            </div>
            <h3 class="e-hed">${esc(it.title)}</h3>
            <p class="e-deck">${esc(it.summary)}</p>
          </article>`).join("")
      : `<div class="meta-note">All caught up on essays.</div>`;
    $("fpEssays").querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });

    // Right Column: Tech & HN Pulse
    $("fpHn").innerHTML = hn.length
      ? hn.slice(0, 7).map((s) => `
          <div class="hn-row">
            <span class="hn-pts">▲${s.score}</span>
            <a class="hn-a" href="${esc(s.url)}" target="_blank" rel="noopener">${esc(s.title)}</a>
            <a class="hn-c" href="${esc(s.hn_url)}" target="_blank" rel="noopener">${s.comments}</a>
          </div>`).join("")
      : `<div class="meta-note">Loading HN…</div>`;

    // Right Column: NWS Alerts & USGS Quakes
    $("fpAlerts").innerHTML = alerts.length
      ? alerts.map((a) => `
          <div class="wx-alert-item">
            <b>${esc(a.event)}</b> · ${esc(a.severity)}<br>
            <span>${esc(a.headline || a.area)}</span>
          </div>`).join("")
      : `<div class="wx-ok">NH Weather: No active NWS advisories</div>`;

    $("fpQuakes").innerHTML = quakes.length
      ? quakes.slice(0, 5).map((q) => `
          <div class="q-row">
            <span class="q-mag ${q.mag >= 6.0 ? "high" : ""}">M${q.mag.toFixed(1)}</span>
            <a class="q-place" href="${esc(q.url)}" target="_blank" rel="noopener">${esc(q.place)}</a>
            <span class="q-time">${relTime(new Date(q.time_ms).toISOString())}</span>
          </div>`).join("")
      : `<div class="meta-note">No M4.8+ quakes in last 24h.</div>`;

    // Below the Fold: Interactive 4-Column Sections Broadsheet
    renderFrontSections(archive);
  }

  function renderFrontSections(archive) {
    const beats = ["all", ...new Set(archive.map((x) => x.category).filter(Boolean))];
    const tabs = $("fpBeatTabs");
    tabs.innerHTML = beats.map((b) => `
      <button class="beat-tab ${state.fpBeat === b ? "on" : ""}" data-beat="${esc(b)}">
        ${b === "all" ? "All Sections" : esc(b)}
      </button>`).join("");
    tabs.querySelectorAll(".beat-tab").forEach((btn) => {
      btn.onclick = () => {
        state.fpBeat = btn.dataset.beat;
        renderFrontSections(archive);
      };
    });

    const filtered = state.fpBeat === "all"
      ? archive
      : archive.filter((x) => x.category === state.fpBeat);

    const grid = $("fpSectionGrid");
    grid.innerHTML = filtered.slice(0, 20).map((it) => `
      <article class="bg-cell ${it.is_read ? "read" : ""}" data-iid="${it.id}">
        <div class="w-meta">
          <span class="kicker pub">${esc(it.source_title)}</span>
          <span class="w-age">${relTime(it.published_at)}</span>
        </div>
        <h3 class="bg-hed">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</h3>
        <p class="bg-deck">${esc(it.summary)}</p>
        <div class="bg-foot">
          <span>${esc(it.category)}</span>
          <span>·</span>
          <span>${it.reading_mins}m</span>
          ${renderWatchTags(it.watches)}
        </div>
      </article>`).join("");
    grid.querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });
  }

  // ---------- View 2: Newsletters Magazine ("The Review") ----------
  async function loadNewsletters() {
    const nlSources = state.sources.filter((s) => s.kind === "newsletter" && s.enabled);
    const chips = $("nlFilterChips");
    chips.innerHTML = `<button class="beat-tab ${!state.nlSourceId ? "on" : ""}" data-sid="">All (${nlSources.length})</button>` +
      nlSources.map((s) => `<button class="beat-tab ${state.nlSourceId === s.id ? "on" : ""}" data-sid="${s.id}">${esc(s.title)}${s.unread_count ? ` (${s.unread_count})` : ""}</button>`).join("");
    chips.querySelectorAll(".beat-tab").forEach((c) => {
      c.onclick = () => {
        state.nlSourceId = c.dataset.sid ? Number(c.dataset.sid) : null;
        loadNewsletters();
      };
    });

    const params = new URLSearchParams({ kind: "newsletter", limit: "120" });
    if (state.nlSourceId) params.set("source_id", String(state.nlSourceId));
    if (state.nlUnreadOnly) params.set("unread_only", "true");
    const data = await api(`/api/items?${params}`);
    const list = data.items || [];

    const now = Date.now();
    const groups = { "Last 24 Hours": [], "This Week": [], "Earlier": [] };
    for (const it of list) {
      const ageH = (now - new Date(it.published_at).getTime()) / 3600000;
      if (ageH <= 24) groups["Last 24 Hours"].push(it);
      else if (ageH <= 168) groups["This Week"].push(it);
      else groups["Earlier"].push(it);
    }

    const body = $("magBody");
    body.innerHTML = Object.entries(groups)
      .filter(([, arr]) => arr.length)
      .map(([lbl, arr]) => `
        <section class="mag-group">
          <h3>${lbl} · ${arr.length}</h3>
          <div class="mag-grid">
            ${arr.map((it) => `
              <article class="mag-cell ${it.is_read ? "read" : ""}" data-iid="${it.id}">
                ${it.image_url ? `<img class="mag-img" src="${esc(it.image_url)}" alt="" loading="lazy" onerror="this.remove()">` : ""}
                <div class="w-meta">
                  <span class="kicker pub">${esc(it.source_title)}</span>
                  <span class="w-age">${it.reading_mins}m · ${relTime(it.published_at)}</span>
                </div>
                <h2 class="mag-hed">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</h2>
                <p class="mag-deck">${esc(it.summary)}</p>
                ${it.watches && it.watches.length ? `<div class="bg-foot">${renderWatchTags(it.watches)}</div>` : ""}
              </article>`).join("")}
          </div>
        </section>`).join("") || `<p class="meta-note">No newsletters match this filter.</p>`;

    body.querySelectorAll("[data-iid]").forEach((el) => {
      el.onclick = () => openDrawerItem(Number(el.dataset.iid));
    });
  }

  // ---------- View 3: The Wire Ledger ----------
  async function loadWire() {
    const wireSources = state.sources.filter((s) => s.kind === "wire");
    const cats = ["all", ...new Set(wireSources.map((s) => s.category))];
    const chips = $("wireCatChips");
    chips.innerHTML = cats.map((c) => `<button class="beat-tab ${state.wireCat === c ? "on" : ""}" data-cat="${esc(c)}">${c === "all" ? "All Wire" : esc(c)}</button>`).join("");
    chips.querySelectorAll(".beat-tab").forEach((b) => {
      b.onclick = () => { state.wireCat = b.dataset.cat; loadWire(); };
    });

    const params = new URLSearchParams({ kind: "wire", limit: "150" });
    if (state.wireCat !== "all") params.set("category", state.wireCat);
    const data = await api(`/api/items?${params}`);
    const list = data.items || [];

    const el = $("wireList");
    el.innerHTML = list.length
      ? list.map((it) => `
          <div class="wt-row ${it.is_read ? "read" : ""}" data-iid="${it.id}">
            <span class="wt-age">${relTime(it.published_at)}</span>
            <span class="wt-src">${esc(it.source_title)}</span>
            <div>
              <div class="wt-title">${!it.is_read ? '<span class="udot"></span>' : ""}${esc(it.title)}</div>
              ${it.watches && it.watches.length ? `<div class="si-foot">${renderWatchTags(it.watches)}</div>` : ""}
            </div>
            <div class="wt-acts">
              <button class="util-btn" data-wstar="${it.id}">${it.is_starred ? "★" : "☆"}</button>
              ${it.url ? `<a class="util-btn" href="${esc(it.url)}" target="_blank" rel="noopener" onclick="event.stopPropagation()">↗</a>` : ""}
            </div>
          </div>`).join("")
      : `<p class="meta-note" style="padding:18px 0">Wire is quiet.</p>`;

    el.querySelectorAll(".wt-row").forEach((r) => {
      r.onclick = () => openDrawerItem(Number(r.dataset.iid));
    });
    el.querySelectorAll("[data-wstar]").forEach((b) => {
      b.onclick = async (e) => {
        e.stopPropagation();
        const id = Number(b.dataset.wstar);
        const cur = b.textContent === "★";
        const res = await api(`/api/items/${id}/state`, {
          method: "PATCH", body: JSON.stringify({ is_starred: !cur }),
        });
        updateCountsUI(res.counts);
        b.textContent = !cur ? "★" : "☆";
      };
    });
  }

  // ---------- View 4: 3-Pane Reader ----------
  function renderRail() {
    $("railWatches").innerHTML = state.watches.map((w) => `
      <button class="rail-item ${state.rWatchId === w.id ? "on" : ""}" data-rwatch="${w.id}">
        <span><span class="rr-swatch" style="display:inline-block;margin-right:6px;background:${esc(w.color)}"></span>${esc(w.name)}</span>
        <b>${w.unread_hits || w.hit_count}</b>
      </button>`).join("");

    const activeSources = state.sources.filter((s) => (s.enabled && s.total_count > 0) || s.poll_minutes > 0);
    $("railSources").innerHTML = activeSources.map((s) => `
      <button class="rail-item ${state.rSourceId === s.id ? "on" : ""}" data-rsrc="${s.id}">
        <span>${esc(s.title)}</span>
        <b>${s.unread_count || ""}</b>
      </button>`).join("");

    document.querySelectorAll("#readerRail .rail-item").forEach((b) => {
      b.onclick = () => {
        $("readerRail").classList.remove("open");
        state.rView = null;
        state.rKind = null;
        state.rSourceId = null;
        state.rWatchId = null;
        if (b.dataset.rview) state.rView = b.dataset.rview;
        else if (b.dataset.rkind) state.rKind = b.dataset.rkind;
        else if (b.dataset.rwatch) state.rWatchId = Number(b.dataset.rwatch);
        else if (b.dataset.rsrc) state.rSourceId = Number(b.dataset.rsrc);
        loadReaderStream();
      };
    });
  }

  function syncRailSelection() {
    document.querySelectorAll("#readerRail .rail-item").forEach((b) => {
      const on =
        (b.dataset.rview && b.dataset.rview === state.rView && !state.rKind && !state.rSourceId && !state.rWatchId) ||
        (b.dataset.rkind && b.dataset.rkind === state.rKind) ||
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
              <div class="hl-foot">
                <span>${esc(h.source_title)} · ${esc(h.item_title)}</span>
                <span>${relTime(h.created_at)}</span>
              </div>
            </div>`).join("")
        : `<p class="meta-note" style="padding:18px">No highlights yet. Select a passage in any article and click Highlight.</p>`;
      $("streamList").querySelectorAll("[data-iid]").forEach((el) => {
        el.onclick = () => selectInlineItem(Number(el.dataset.iid));
      });
      return;
    }

    const params = new URLSearchParams();
    if (state.rView) params.set("view", state.rView);
    if (state.rKind) params.set("kind", state.rKind);
    if (state.rSourceId) params.set("source_id", String(state.rSourceId));
    if (state.rWatchId) params.set("watch_id", String(state.rWatchId));
    if (state.rUnreadOnly) params.set("unread_only", "true");
    if (state.searchQ) params.set("q", state.searchQ);
    params.set("sort", state.rSort);
    params.set("limit", "150");

    let title = "Stream";
    if (state.searchQ) title = `Search: “${state.searchQ}”`;
    else if (state.rWatchId) {
      const w = state.watches.find((x) => x.id === state.rWatchId);
      title = w ? w.name : "Watch";
    } else if (state.rSourceId) {
      const s = state.sources.find((x) => x.id === state.rSourceId);
      title = s ? s.title : "Publication";
    } else if (state.rKind) {
      title = ({ newsletter: "Newsletters", wire: "The Wire", feed: "Feeds & Blogs", briefing: "Briefings" })[state.rKind] || state.rKind;
    } else if (state.rView) {
      title = ({ unread: "Unread", today: "Last 24 Hours", starred: "Starred", saved: "Saved Links", all: "Archive" })[state.rView] || "Stream";
    }
    $("streamTitle").textContent = title;

    const data = await api(`/api/items?${params}`);
    state.items = data.items || [];
    $("streamCount").textContent = `${state.items.length}`;
    renderStreamList();
  }

  function renderStreamList() {
    const el = $("streamList");
    if (!state.items.length) {
      el.innerHTML = `<p class="meta-note" style="padding:24px;text-align:center">Nothing here. Caught up.</p>`;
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
        <div class="si-foot">
          <span>${it.reading_mins}m</span>
          ${it.highlight_count ? `<span>✦ ${it.highlight_count}</span>` : ""}
          ${renderWatchTags(it.watches)}
        </div>
      </div>`).join("");

    el.querySelectorAll(".s-item").forEach((row) => {
      row.onclick = () => {
        const idx = Number(row.dataset.idx);
        state.selectedIdx = idx;
        renderStreamList();
        const id = Number(row.dataset.iid);
        if (window.innerWidth <= 760) openDrawerItem(id);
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
    } catch (e) {
      toast(`Failed to open: ${e.message}`);
    }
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
    } catch (e) {
      toast(`Failed to open: ${e.message}`);
    }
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
              <div class="hl-foot">
                <span>${relTime(h.created_at)}</span>
                <button class="util-btn" data-del-hl="${h.id}">Delete</button>
              </div>
            </div>`).join("")}
        </div>`
      : "";

    container.innerHTML = `
      <div class="reader-progress"><div class="rp-fill"></div></div>
      <div class="reader-bar">
        <div class="rb-group">
          ${isDrawer ? `<button class="rb-btn" data-act="close">✕ Close</button>` : ""}
          <button class="rb-btn ${item.is_starred ? "on" : ""}" data-act="star">${item.is_starred ? "★ Starred" : "☆ Star"}</button>
          <button class="rb-btn" data-act="unread">${item.is_read ? "Keep Unread" : "Mark Read"}</button>
          ${item.url ? `<button class="rb-btn" data-act="full">${item.full_fetched ? "↻ Re-fetch" : "⬇ Full Article"}</button>` : ""}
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
          <span class="kicker pub">${esc(item.source_title)}</span>
          <span>·</span>
          <span>${esc(item.category)}</span>
          <span>·</span>
          <span>${item.reading_mins} min read</span>
          ${renderWatchTags(item.watches)}
        </div>
        <h1 class="art-title">${esc(item.title)}</h1>
        <div class="art-byline">
          ${item.author ? `<span>By <b>${esc(item.author)}</b></span>` : ""}
          <span>${exactTime(item.published_at)}</span>
        </div>
        ${hero}
        ${media}
        <div class="article-content">
          ${item.content_html || `<p>${esc(item.summary || "No preview text in feed — click Full Article above.")}</p>`}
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
      const res = await api(`/api/items/${item.id}/state`, {
        method: "PATCH", body: JSON.stringify({ is_starred: next }),
      });
      item.is_starred = next;
      updateCountsUI(res.counts);
      syncLocalItem(item.id, { is_starred: next });
      renderArticleInto(container, item, isDrawer);
      toast(next ? "Starred" : "Removed star");
    } else if (act === "unread") {
      const next = !item.is_read;
      await setItemReadState(item.id, next, true);
      item.is_read = next;
      renderArticleInto(container, item, isDrawer);
    } else if (act === "full") {
      toast("Extracting full readable article…");
      try {
        const fresh = await api(`/api/items/${item.id}/fetch-full`, { method: "POST" });
        state.activeItem = fresh;
        renderArticleInto(container, fresh, isDrawer);
        toast("Full article extracted");
      } catch (e) {
        toast(`Extract failed: ${e.message}`);
      }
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
      state.fontSize = Math.max(14, Math.min(23, state.fontSize + (act === "fs-up" ? 1 : -1)));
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
      "---",
      "",
      `# ${item.title}`,
      item.url ? `[Original link](${item.url})` : "",
      "",
      hls ? `## Highlights\n\n${hls}\n` : "",
      item.summary ? `## Summary\n\n${item.summary}\n` : "",
    ].filter((x) => x !== null).join("\n");
  }

  async function setItemReadState(id, isRead, notify) {
    const res = await api(`/api/items/${id}/state`, {
      method: "PATCH", body: JSON.stringify({ is_read: isRead }),
    });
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

  // ---------- View 5: Sources & Desk ----------
  function renderSourcesView() {
    $("watchManageList").innerHTML = state.watches.map((w) => `
      <div class="wm-row">
        <div>
          <div class="wm-name">
            <span class="rr-swatch" style="background:${esc(w.color)}"></span>
            <span>${esc(w.name)}</span>
            <span class="meta-note">${w.hit_count} hits · ${w.unread_hits} unread</span>
          </div>
          <div class="wm-terms">${esc(w.terms)}</div>
        </div>
        <div class="rb-group">
          <button class="util-btn" data-wedit="${w.id}">Edit</button>
          <button class="util-btn" data-wdel="${w.id}">Delete</button>
        </div>
      </div>`).join("");

    $("watchManageList").querySelectorAll("[data-wedit]").forEach((b) => {
      b.onclick = () => {
        const w = state.watches.find((x) => x.id === Number(b.dataset.wedit));
        if (!w) return;
        $("watchIdInput").value = w.id;
        $("watchNameInput").value = w.name;
        $("watchTermsInput").value = w.terms;
        $("watchColorInput").value = w.color;
        $("watchNameInput").focus();
      };
    });
    $("watchManageList").querySelectorAll("[data-wdel]").forEach((b) => {
      b.onclick = async () => {
        await api(`/api/watches/${b.dataset.wdel}`, { method: "DELETE" });
        await bootstrap();
        renderSourcesView();
        toast("Watch deleted");
      };
    });

    const realSources = state.sources.filter((s) => !s.url.startsWith("clip://") && !s.url.startsWith("briefing://"));
    $("sourcesMeta").textContent = `${realSources.length} active · background polling`;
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
        <span class="meta-note">${s.unread_count}u / ${s.total_count}</span>
        <button class="util-btn" data-sdel="${s.id}">Remove</button>
      </div>`).join("");

    st.querySelectorAll("[data-skind]").forEach((sel) => {
      sel.onchange = async () => {
        await api(`/api/sources/${sel.dataset.skind}`, {
          method: "PATCH", body: JSON.stringify({ kind: sel.value }),
        });
        await bootstrap();
        toast("Updated format");
      };
    });
    st.querySelectorAll("[data-scat]").forEach((inp) => {
      inp.onchange = async () => {
        await api(`/api/sources/${inp.dataset.scat}`, {
          method: "PATCH", body: JSON.stringify({ category: inp.value }),
        });
        await bootstrap();
        toast("Updated section");
      };
    });
    st.querySelectorAll("[data-sdel]").forEach((btn) => {
      btn.onclick = async () => {
        await api(`/api/sources/${btn.dataset.sdel}`, { method: "DELETE" });
        await bootstrap();
        renderSourcesView();
        toast("Source removed");
      };
    });
  }

  // ---------- Modals ----------
  function openModal(html) {
    $("modalBox").innerHTML = html;
    $("modalBackdrop").hidden = false;
  }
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
            <option value="feed">Feed / Blog</option>
          </select>
          <input type="text" id="qaCat" placeholder="Section" value="General">
        </div>
        <div class="form-row end" style="margin-top:6px">
          <button type="button" class="util-btn" id="qaCancel">Cancel</button>
          <button type="button" class="util-btn" id="qaSaveArticle">Save Read-It-Later</button>
          <button type="button" class="util-btn primary" id="qaSubscribe">Subscribe</button>
        </div>
      </div>`);
    $("qaCancel").onclick = closeModal;
    $("qaSubscribe").onclick = async () => {
      const url = $("qaUrl").value.trim();
      if (!url) return;
      toast("Discovering & subscribing…");
      try {
        const res = await api("/api/sources", {
          method: "POST",
          body: JSON.stringify({ url, kind: $("qaKind").value || null, category: $("qaCat").value.trim() || "General" }),
        });
        closeModal();
        await bootstrap();
        toast(`Subscribed · pulled ${res.inserted} items`);
        if (state.nav === "sources") renderSourcesView();
      } catch (e) { toast(e.message); }
    };
    $("qaSaveArticle").onclick = async () => {
      const url = $("qaUrl").value.trim();
      if (!url) return;
      toast("Extracting readable article…");
      try {
        const res = await api("/api/save-url", { method: "POST", body: JSON.stringify({ url }) });
        closeModal();
        await bootstrap();
        toast(`Saved: ${res.title}`);
        openDrawerItem(res.id);
      } catch (e) { toast(e.message); }
    };
  }

  function openHighlightModal(item, initialQuote, container, isDrawer) {
    openModal(`
      <h3>Save Highlight</h3>
      <div class="add-form">
        <textarea id="hlQuote" rows="4" placeholder="Paste or edit passage…" style="width:100%;padding:8px;border-radius:3px;border:1px solid var(--rule);background:var(--lift)">${esc(initialQuote)}</textarea>
        <input type="text" id="hlNote" placeholder="Optional margin note">
        <div class="form-row end">
          <button type="button" class="util-btn" id="hlCancel">Cancel</button>
          <button type="button" class="util-btn primary" id="hlSave">Save Highlight</button>
        </div>
      </div>`);
    $("hlCancel").onclick = closeModal;
    $("hlSave").onclick = async () => {
      const quote = $("hlQuote").value.trim();
      if (!quote) return;
      await api("/api/highlights", {
        method: "POST",
        body: JSON.stringify({ item_id: item.id, quote, note: $("hlNote").value.trim() }),
      });
      closeModal();
      const fresh = await api(`/api/items/${item.id}`);
      state.activeItem = fresh;
      renderArticleInto(container, fresh, isDrawer);
      await bootstrap();
      toast("Highlight saved");
    };
  }

  function openHelpModal() {
    openModal(`
      <h3>Keyboard Shortcuts</h3>
      <div class="kbd-grid">
        <kbd>1</kbd><span>Front Page</span>
        <kbd>2</kbd><span>Newsletters</span>
        <kbd>3</kbd><span>The Wire</span>
        <kbd>4</kbd><span>3-Pane Reader</span>
        <kbd>5</kbd><span>Sources &amp; Desk</span>
        <kbd>j / k</kbd><span>Next / Previous dispatch in Reader</span>
        <kbd>s</kbd><span>Star / Unstar active dispatch</span>
        <kbd>m</kbd><span>Toggle Read / Unread</span>
        <kbd>f</kbd><span>Fetch Full Article</span>
        <kbd>v</kbd><span>Open original link</span>
        <kbd>/</kbd><span>Search full archive</span>
        <kbd>r</kbd><span>Refresh edition</span>
        <kbd>t</kbd><span>Toggle Paper / Ink Dark</span>
        <kbd>Esc</kbd><span>Close reader drawer / modal</span>
      </div>
      <div class="form-row end"><button class="util-btn primary" id="helpClose">Done</button></div>`);
    $("helpClose").onclick = closeModal;
  }

  // ---------- Refresh & Event Wiring ----------
  async function refreshAll() {
    $("liveDot").classList.add("busy");
    toast("Polling feeds & markets…");
    try {
      const res = await api("/api/sources/refresh", { method: "POST" });
      await bootstrap();
      if (state.nav === "situation") await loadFrontPage();
      else if (state.nav === "newsletters") await loadNewsletters();
      else if (state.nav === "wire") await loadWire();
      else if (state.nav === "reader") await loadReaderStream();
      else if (state.nav === "sources") renderSourcesView();
      toast(`Polled ${res.polled} sources · ${res.inserted} new`);
    } catch (e) {
      toast(`Refresh error: ${e.message}`);
    } finally {
      $("liveDot").classList.remove("busy");
    }
  }

  function wireEvents() {
    $("brandBtn").onclick = () => setNav("situation");
    document.querySelectorAll("#mainNav button").forEach((b) => {
      b.onclick = () => setNav(b.dataset.nav);
    });
    document.querySelectorAll("[data-jump]").forEach((b) => {
      b.onclick = () => setNav(b.dataset.jump);
    });
    $("manageWatchesBtn").onclick = () => setNav("sources");
    $("quickAddBtn").onclick = openQuickAddModal;
    $("refreshBtn").onclick = refreshAll;
    $("refreshSourcesBtn").onclick = refreshAll;
    $("themeBtn").onclick = toggleTheme;
    $("helpBtn").onclick = openHelpModal;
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
          state.rView = "all";
          state.rKind = null;
          state.rSourceId = null;
          state.rWatchId = null;
          if (state.nav !== "reader") setNav("reader");
          else loadReaderStream();
        } else if (state.nav === "reader") {
          loadReaderStream();
        }
      }, 220);
    };
    $("searchClear").onclick = () => {
      gs.value = "";
      $("searchClear").hidden = true;
      state.searchQ = "";
      if (state.nav === "reader") loadReaderStream();
    };

    $("unreadOnlyChk").onchange = () => { state.rUnreadOnly = $("unreadOnlyChk").checked; loadReaderStream(); };
    $("sortSel").onchange = () => { state.rSort = $("sortSel").value; loadReaderStream(); };
    $("markScopeReadBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST",
        body: JSON.stringify({ kind: state.rKind, source_id: state.rSourceId, watch_id: state.rWatchId }),
      });
      updateCountsUI(res.counts);
      await bootstrap();
      await loadReaderStream();
      toast(`Marked ${res.updated} read`);
    };

    $("nlUnreadChk").onchange = () => { state.nlUnreadOnly = $("nlUnreadChk").checked; loadNewsletters(); };
    $("nlMarkReadBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST",
        body: JSON.stringify({ kind: "newsletter", source_id: state.nlSourceId }),
      });
      updateCountsUI(res.counts);
      await bootstrap();
      loadNewsletters();
      toast(`Marked ${res.updated} read`);
    };

    $("wireClear24Btn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST",
        body: JSON.stringify({ kind: "wire", category: state.wireCat === "all" ? null : state.wireCat, older_than_hours: 24 }),
      });
      updateCountsUI(res.counts);
      await bootstrap();
      loadWire();
      toast(`Cleared ${res.updated} items >24h`);
    };
    $("wireMarkAllBtn").onclick = async () => {
      const res = await api("/api/items/mark-read", {
        method: "POST",
        body: JSON.stringify({ kind: "wire", category: state.wireCat === "all" ? null : state.wireCat }),
      });
      updateCountsUI(res.counts);
      await bootstrap();
      loadWire();
      toast(`Marked ${res.updated} read`);
    };

    $("discoverBtn").onclick = async () => {
      const url = $("addUrlInput").value.trim();
      if (!url) return;
      toast("Discovering feed…");
      try {
        const d = await api("/api/sources/discover", { method: "POST", body: JSON.stringify({ url }) });
        const pv = $("discoverPreview");
        pv.hidden = false;
        pv.innerHTML = `Found <b>${esc(d.title)}</b> (${d.item_count} entries) · <code>${esc(d.feed_url)}</code>`;
        if (!$("addTitleInput").value) $("addTitleInput").value = d.title;
        if (!$("addKindSel").value) $("addKindSel").value = d.suggested_kind;
      } catch (e) { toast(e.message); }
    };

    $("addSourceForm").onsubmit = async (e) => {
      e.preventDefault();
      toast("Subscribing & fetching…");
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
        $("addUrlInput").value = "";
        $("addTitleInput").value = "";
        $("discoverPreview").hidden = true;
        await bootstrap();
        renderSourcesView();
        toast(`Subscribed · pulled ${res.inserted} items`);
      } catch (err) { toast(err.message); }
    };

    $("saveUrlForm").onsubmit = async (e) => {
      e.preventDefault();
      const url = $("saveUrlInput").value.trim();
      if (!url) return;
      toast("Saving & extracting article…");
      try {
        const res = await api("/api/save-url", { method: "POST", body: JSON.stringify({ url }) });
        $("saveUrlInput").value = "";
        await bootstrap();
        toast(`Saved: ${res.title}`);
        openDrawerItem(res.id);
      } catch (err) { toast(err.message); }
    };

    $("opmlFileInput").onchange = async (e) => {
      const file = e.target.files[0];
      if (!file) return;
      const xml = await file.text();
      const res = await api("/api/opml/import", { method: "POST", body: JSON.stringify({ xml }) });
      await bootstrap();
      renderSourcesView();
      toast(`Imported ${res.imported} feeds`);
      e.target.value = "";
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
      $("watchIdInput").value = "";
      $("watchNameInput").value = "";
      $("watchTermsInput").value = "";
      await bootstrap();
      renderSourcesView();
      toast("Watch saved & applied");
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
      if (e.key === "?") { e.preventDefault(); openHelpModal(); return; }
      if (e.key === "t") { toggleTheme(); return; }
      if (e.key === "r") { refreshAll(); return; }
      if (e.key === "1") { setNav("situation"); return; }
      if (e.key === "2") { setNav("newsletters"); return; }
      if (e.key === "3") { setNav("wire"); return; }
      if (e.key === "4") { setNav("reader"); return; }
      if (e.key === "5") { setNav("sources"); return; }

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
    await loadFrontPage();
    setInterval(async () => {
      try {
        await bootstrap();
        if (state.nav === "situation") await loadFrontPage();
      } catch { /* silent */ }
    }, 180000);
  }

  boot();
})();
