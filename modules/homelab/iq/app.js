import {
  eapEstimate,
  selectNextAdaptiveItem,
  generateMatrixItem,
  renderMatrixCellSVG,
  generateRotationItem,
  renderPolycubeSVG,
  generateDigitSequence,
  expectedDigitAnswer,
  scoreDigitSpan,
  generateSymbolSearchRow,
  renderSymbolGlyphSVG,
  scoreSymbolSearch,
  scoreBFAS,
  generateCRTBattery,
  scoreAOT,
  scoreVIQT,
  scoreMaRsIB,
  computeMasterComposite,
  CHC_DOMAINS,
  CHC_META,
  EXTERNAL_BENCHMARKS,
  zToPercentile,
} from "/psychometrics.js";
import {
  deriveVaultCredentials,
  encryptVaultObject,
  decryptVaultObject,
} from "/crypto.js";

// ============================================================================
// APPLICATION STATE (decrypted vault lives ONLY in closure memory, never window)
// ============================================================================

const appRoot = document.getElementById("app");

const state = {
  unlocked: false,
  ephemeral: false,
  creds: null,       // { vaultId, authToken, vaultKey }
  vaultVersion: 0,
  vault: null,       // decrypted profile object
  saving: false,
  saveError: null,

  // Lock screen state
  lockStep: "enter", // "enter" | "confirm_new"
  pendingPass: "",
  pendingCreds: null,
  lockBusy: false,
  lockError: "",

  // Navigation & active runner
  tab: "overview",   // "overview" | "cognitive" | "personality" | "calibration"
  runner: null,      // active test session object
  modal: null,       // "share" | "wipe" | null

  // Cached public banks
  banks: {
    vocab: null,
    viqt: null,
    marsib: null,
    bfas: null,
    rationality: null,
  },
};

function emptyVault(ageBand = "25-34") {
  return {
    schema: 1,
    ageBand,
    seenVocab: [],
    sessions: [],       // cognitive test runs
    externals: [],      // logged external benchmark scores
    bfas: null,         // latest BFAS-100 result
    bfasHistory: [],
    crt: null,          // latest CRT-7 result
    aot: null,          // latest AOT-13 result
  };
}

// ============================================================================
// VAULT API (Zero-Knowledge AES-256-GCM Sync)
// ============================================================================

async function apiJson(method, url, body) {
  const res = await fetch(url, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
    cache: "no-store",
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

async function saveVault() {
  if (state.ephemeral || !state.creds || !state.vault) return;
  state.saving = true;
  state.saveError = null;
  try {
    const ciphertext = await encryptVaultObject(state.creds.vaultKey, state.vault);
    const res = await apiJson("PUT", "/api/vault", {
      vault_id: state.creds.vaultId,
      auth_token: state.creds.authToken,
      ciphertext,
      expected_version: state.vaultVersion,
    });
    if (!res.ok) {
      if (res.status === 409) {
        // Reload remote version info and retry once cleanly
        const got = await apiJson("POST", "/api/vault/get", {
          vault_id: state.creds.vaultId,
          auth_token: state.creds.authToken,
        });
        if (got.ok) {
          state.vaultVersion = got.data.version;
          const retry = await apiJson("PUT", "/api/vault", {
            vault_id: state.creds.vaultId,
            auth_token: state.creds.authToken,
            ciphertext,
            expected_version: state.vaultVersion,
          });
          if (retry.ok) {
            state.vaultVersion = retry.data.version;
            return;
          }
        }
      }
      state.saveError = res.data.error || `Save failed (${res.status})`;
    } else {
      state.vaultVersion = res.data.version;
    }
  } catch (err) {
    state.saveError = err.message || "Encryption/save error";
  } finally {
    state.saving = false;
    render();
  }
}

async function loadBank(name) {
  if (state.banks[name]) return state.banks[name];
  const res = await fetch(`/banks/${name}.json`);
  if (!res.ok) throw new Error(`Failed to load ${name} bank`);
  const data = await res.json();
  state.banks[name] = data;
  return data;
}

function lockVault() {
  stopRunnerTimers();
  state.unlocked = false;
  state.ephemeral = false;
  state.creds = null;
  state.vault = null;
  state.vaultVersion = 0;
  state.runner = null;
  state.modal = null;
  state.lockStep = "enter";
  state.pendingPass = "";
  state.pendingCreds = null;
  state.lockError = "";
  render();
}

function stopRunnerTimers() {
  if (state.runner && state.runner.timers) {
    for (const id of state.runner.timers) {
      clearTimeout(id);
      clearInterval(id);
    }
    state.runner.timers = [];
  }
}

// ============================================================================
// HTML ESCAPING & FORMATTING HELPERS
// ============================================================================

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function fmtDate(ts) {
  if (!ts) return "—";
  return new Date(ts).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

function ordinal(n) {
  const r = Math.round(n);
  const s = ["th", "st", "nd", "rd"];
  const v = r % 100;
  return r + (s[(v - 20) % 10] || s[v] || s[0]);
}

function iqBarPct(iq) {
  // Map IQ 65..155 onto 0..100% (100 sits at 38.9%, 110 at 50%)
  return Math.max(4, Math.min(100, ((iq - 65) / 90) * 100));
}

// ============================================================================
// RENDER DISPATCH
// ============================================================================

function render() {
  if (!state.unlocked) {
    renderLockScreen();
    return;
  }
  if (state.runner) {
    renderRunnerShell();
    return;
  }
  renderDashboardShell();
}

// ============================================================================
// LOCK SCREEN (Zero-Knowledge Passphrase)
// ============================================================================

function renderLockScreen() {
  const isConfirm = state.lockStep === "confirm_new";
  appRoot.innerHTML = `
    <div class="lock-wrap">
      <div class="lock-card stack">
        <div>
          <div class="row-between">
            <span class="brand-name">iq.su.is</span>
            <span class="pill pill-accent">AES-256-GCM</span>
          </div>
          <p class="card-sub" style="margin-top:6px;">
            Private psychometric &amp; personality calibration studio.
          </p>
        </div>

        <div class="privacy-box">
          <strong>Private from Bridge &amp; server:</strong> Your passphrase derives an AES-256-GCM key strictly inside your browser. The server only stores opaque ciphertext in a root/service-isolated <code>0700 iq:iq</code> directory. Bridge cannot read your scores unless you explicitly copy and share them.
        </div>

        ${state.lockError ? `<div class="error-msg">${esc(state.lockError)}</div>` : ""}

        ${isConfirm ? `
          <form id="confirm-form" class="stack">
            <div class="pill pill-good" style="align-self:flex-start;">New encrypted vault</div>
            <p class="small muted" style="margin:0;">
              No existing vault matches this passphrase. Confirm it below to create your private synced vault across Water, Earth, and mobile.
            </p>
            <div class="field">
              <label for="confirm-pass">Confirm passphrase</label>
              <input id="confirm-pass" class="input" type="password" autocomplete="new-password" required autofocus />
            </div>
            <div class="field">
              <label for="age-band">Age band (for clinical WAIS-IV Digit Span &amp; Symbol Search norms)</label>
              <select id="age-band" class="input">
                <option value="18-24">18–24</option>
                <option value="25-34" selected>25–34</option>
                <option value="35-44">35–44</option>
                <option value="45-54">45–54</option>
                <option value="55+">55+</option>
              </select>
            </div>
            <div class="row">
              <button class="btn btn-primary" type="submit" style="flex:1;" ${state.lockBusy ? "disabled" : ""}>
                ${state.lockBusy ? "Creating encrypted vault..." : "Create Private Vault"}
              </button>
              <button class="btn btn-ghost" type="button" id="cancel-confirm">Back</button>
            </div>
          </form>
        ` : `
          <form id="unlock-form" class="stack">
            <div class="field">
              <label for="vault-pass">Private passphrase</label>
              <input id="vault-pass" class="input" type="password" autocomplete="current-password" placeholder="Enter passphrase to unlock or create vault" required autofocus />
            </div>
            <button class="btn btn-primary btn-lg" type="submit" ${state.lockBusy ? "disabled" : ""}>
              ${state.lockBusy ? "Deriving key (PBKDF2)..." : "Unlock Vault"}
            </button>
          </form>
          <div style="border-top:1px solid var(--border); padding-top:14px; display:flex; justify-content:space-between; align-items:center; gap:10px;">
            <span class="xsmall muted">Just exploring?</span>
            <button class="btn btn-ghost btn-sm" id="btn-ephemeral">Ephemeral Preview (no save)</button>
          </div>
        `}
      </div>
    </div>
  `;

  if (isConfirm) {
    document.getElementById("cancel-confirm").onclick = () => {
      state.lockStep = "enter";
      state.pendingPass = "";
      state.pendingCreds = null;
      state.lockError = "";
      render();
    };
    document.getElementById("confirm-form").onsubmit = async (e) => {
      e.preventDefault();
      const conf = document.getElementById("confirm-pass").value;
      const ageBand = document.getElementById("age-band").value;
      if (conf !== state.pendingPass) {
        state.lockError = "Passphrases do not match.";
        render();
        return;
      }
      state.lockBusy = true;
      state.lockError = "";
      render();
      try {
        const vault = emptyVault(ageBand);
        const ciphertext = await encryptVaultObject(state.pendingCreds.vaultKey, vault);
        const res = await apiJson("POST", "/api/vault/create", {
          vault_id: state.pendingCreds.vaultId,
          auth_token: state.pendingCreds.authToken,
          ciphertext,
        });
        if (!res.ok) throw new Error(res.data.error || `Create failed (${res.status})`);
        state.creds = state.pendingCreds;
        state.pendingCreds = null;
        state.pendingPass = "";
        state.vault = vault;
        state.vaultVersion = res.data.version;
        state.unlocked = true;
        state.ephemeral = false;
        state.lockStep = "enter";
      } catch (err) {
        state.lockError = err.message || "Failed to create vault.";
      } finally {
        state.lockBusy = false;
        render();
      }
    };
  } else {
    document.getElementById("btn-ephemeral").onclick = () => {
      state.unlocked = true;
      state.ephemeral = true;
      state.vault = emptyVault("25-34");
      state.creds = null;
      render();
    };
    document.getElementById("unlock-form").onsubmit = async (e) => {
      e.preventDefault();
      const pass = document.getElementById("vault-pass").value;
      if (pass.length < 6) {
        state.lockError = "Use at least 6 characters for your private passphrase.";
        render();
        return;
      }
      state.lockBusy = true;
      state.lockError = "";
      render();
      try {
        const creds = await deriveVaultCredentials(pass);
        const chk = await apiJson("POST", "/api/vault/check", { vault_id: creds.vaultId });
        if (!chk.ok) throw new Error(chk.data.error || "Server check failed");
        if (!chk.data.exists) {
          state.pendingPass = pass;
          state.pendingCreds = creds;
          state.lockStep = "confirm_new";
          state.lockBusy = false;
          render();
          return;
        }
        const got = await apiJson("POST", "/api/vault/get", {
          vault_id: creds.vaultId,
          auth_token: creds.authToken,
        });
        if (!got.ok) throw new Error(got.data.error || "Failed to unlock vault");
        const vault = await decryptVaultObject(creds.vaultKey, got.data.ciphertext);
        state.creds = creds;
        state.vault = Object.assign(emptyVault(), vault);
        state.vaultVersion = got.data.version;
        state.unlocked = true;
        state.ephemeral = false;
      } catch (err) {
        state.lockError = err.message || "Unlock failed.";
      } finally {
        state.lockBusy = false;
        render();
      }
    };
  }
}

// ============================================================================
// MAIN DASHBOARD SHELL
// ============================================================================

function renderDashboardShell() {
  const tabs = [
    ["overview", "Overview"],
    ["cognitive", "Cognitive Tests"],
    ["personality", "Personality & Rationality"],
    ["calibration", "External Calibration"],
  ];

  let bodyHtml = "";
  if (state.tab === "overview") bodyHtml = buildOverviewHtml();
  else if (state.tab === "cognitive") bodyHtml = buildCognitiveTabHtml();
  else if (state.tab === "personality") bodyHtml = buildPersonalityTabHtml();
  else if (state.tab === "calibration") bodyHtml = buildCalibrationTabHtml();

  appRoot.innerHTML = `
    <div class="shell">
      <header class="topbar">
        <div class="brand">
          <span class="brand-name">iq.su.is</span>
          ${state.ephemeral
            ? `<span class="pill pill-warn">Ephemeral Preview</span>`
            : `<span class="pill pill-good">${state.saving ? "Encrypting..." : "Encrypted Sync"}</span>`}
        </div>
        <nav class="nav">
          ${tabs.map(([id, label]) => `
            <button class="nav-btn ${state.tab === id ? "active" : ""}" data-tab="${id}">${label}</button>
          `).join("")}
        </nav>
        <div class="topbar-actions">
          <select id="top-age-band" class="input" style="width:auto; padding:5px 9px; font-size:13px;" title="Age band for WAIS-IV norms">
            ${["18-24", "25-34", "35-44", "45-54", "55+"].map(b =>
              `<option value="${b}" ${state.vault.ageBand === b ? "selected" : ""}>Age ${b}</option>`
            ).join("")}
          </select>
          <button class="btn btn-sm" id="btn-share">Share Summary</button>
          <button class="btn btn-ghost btn-sm" id="btn-lock">Lock</button>
        </div>
      </header>
      ${state.saveError ? `<div class="error-msg" style="margin-bottom:16px;">Sync warning: ${esc(state.saveError)}</div>` : ""}
      <main>${bodyHtml}</main>
      ${state.modal ? buildModalHtml() : ""}
    </div>
  `;

  for (const btn of appRoot.querySelectorAll("[data-tab]")) {
    btn.onclick = () => {
      state.tab = btn.dataset.tab;
      render();
    };
  }
  document.getElementById("top-age-band").onchange = async (e) => {
    state.vault.ageBand = e.target.value;
    await saveVault();
    render();
  };
  document.getElementById("btn-share").onclick = () => {
    state.modal = "share";
    render();
  };
  document.getElementById("btn-lock").onclick = lockVault;

  bindDashboardEvents();
}

function buildOverviewHtml() {
  const comp = computeMasterComposite(state.vault);
  const seenCount = (state.vault.seenVocab || []).length;
  const bfas = state.vault.bfas;
  const crt = state.vault.crt;
  const aot = state.vault.aot;

  return `
    <div class="stack">
      <div class="card hero-iq">
        <div>
          <div class="small muted" style="text-transform:uppercase; letter-spacing:0.06em; font-weight:600;">
            CHC g-Weighted Composite Estimate
          </div>
          ${comp.hasData ? `
            <div class="row" style="align-items:baseline; margin-top:8px;">
              <span class="iq-number">${comp.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(comp.percentile)} percentile</span>
              <span class="pill">g-load ≈ ${comp.gLoading.toFixed(2)}</span>
            </div>
            <div class="iq-ci">
              95% CI: <strong>${comp.ci95[0]} – ${comp.ci95[1]}</strong>
              &nbsp;·&nbsp; SE ±${comp.seIQ} IQ
              &nbsp;·&nbsp; ${comp.obsCount} calibrated source${comp.obsCount === 1 ? "" : "s"}
            </div>
          ` : `
            <div style="margin-top:8px;">
              <div style="font-size:24px; font-weight:600;">No cognitive baseline yet</div>
              <p class="small muted" style="margin:4px 0 0;">
                Complete subtests across multiple CHC domains and log external normed benchmarks to narrow your true IQ confidence interval.
              </p>
            </div>
          `}
        </div>
        ${comp.nextRecommendation ? `
          <div style="max-width:360px; background:var(--bg); border:1px solid var(--border); border-radius:10px; padding:14px;">
            <div class="xsmall muted" style="text-transform:uppercase; letter-spacing:0.05em;">Highest-Value Next Step</div>
            <div style="font-weight:600; margin:4px 0;">${esc(comp.nextRecommendation.title)}</div>
            <div class="xsmall muted" style="margin-bottom:10px;">${esc(comp.nextRecommendation.reason)}</div>
            ${comp.nextRecommendation.external ? `
              <button class="btn btn-primary btn-sm" data-goto="calibration">Open Calibration Protocol</button>
            ` : `
              <button class="btn btn-primary btn-sm" data-start="${esc(comp.nextRecommendation.id)}">Start Now</button>
            `}
          </div>
        ` : ""}
      </div>

      <div class="grid-2">
        <div class="card stack">
          <div class="row-between">
            <div>
              <h3 class="card-title">CHC 5-Domain Cognitive Profile</h3>
              <p class="card-sub">First-attempt baselines prevent practice inflation (Verbal pools fresh unseen runs).</p>
            </div>
            <button class="btn btn-sm" data-goto="cognitive">All Tests</button>
          </div>
          <div class="stack" style="gap:12px;">
            ${CHC_DOMAINS.map(dom => {
              const ds = comp.domainScores[dom];
              const meta = CHC_META[dom];
              const testId = { VCI: "viqt", FRI: "marsib", VSI: "rotation", WMI: "digit_span", PSI: "symbol_search" }[dom];
              return `
                <div class="bar-row">
                  <div class="row-between small">
                    <span><strong>${dom}</strong> <span class="muted">${meta.short} (g=${meta.gLoad})</span></span>
                    ${ds
                      ? `<span class="mono"><strong>${ds.iq.toFixed(1)}</strong> <span class="muted xsmall">(${ds.ci95[0]}–${ds.ci95[1]})</span></span>`
                      : `<button class="btn btn-ghost btn-sm" style="padding:2px 8px; font-size:12px;" data-start="${testId}">Take</button>`}
                  </div>
                  <div class="bar-track">
                    <div class="bar-mid" title="IQ 110"></div>
                    <div class="bar-fill" style="width:${ds ? iqBarPct(ds.iq) : 0}%; opacity:${ds ? 1 : 0.15};"></div>
                  </div>
                  ${ds ? `<div class="xsmall dim">${esc(ds.practiceNote)}</div>` : ""}
                </div>
              `;
            }).join("")}
          </div>
          <div class="xsmall muted">
            Verbal bank used: <span class="mono">${seenCount}</span> / 942 unseen Brysbaert-calibrated items.
          </div>
        </div>

        <div class="card stack">
          <div class="row-between">
            <div>
              <h3 class="card-title">Personality &amp; Rationality</h3>
              <p class="card-sub">BFAS-100 (DeYoung, Quilty &amp; Peterson 2007) + CRT-7 + AOT-13.</p>
            </div>
            <button class="btn btn-sm" data-goto="personality">Open Suite</button>
          </div>

          ${bfas ? `
            <div class="stack" style="gap:10px;">
              ${Object.entries(bfas.domains).map(([dom, d]) => `
                <div class="bar-row">
                  <div class="row-between small">
                    <span><strong>${esc(dom)}</strong></span>
                    <span class="mono">${ordinal(d.percentile)} <span class="muted xsmall">(${d.mean.toFixed(2)}/5)</span></span>
                  </div>
                  <div class="bar-track">
                    <div class="bar-mid"></div>
                    <div class="bar-fill" style="width:${d.percentile}%;"></div>
                  </div>
                </div>
              `).join("")}
            </div>
          ` : `
            <div style="padding:14px; background:var(--bg); border:1px solid var(--border); border-radius:8px;">
              <div style="font-weight:600; margin-bottom:4px;">Big Five Aspect Scales (BFAS-100)</div>
              <p class="xsmall muted" style="margin:0 0 10px;">
                The exact 100-item public-domain instrument behind Peterson's <em>Understand Myself</em>, mapping all 5 traits and 10 aspects.
              </p>
              <button class="btn btn-sm" data-start="bfas">Start BFAS-100 (~7 min)</button>
            </div>
          `}

          <div class="grid-2" style="gap:10px;">
            <div style="padding:12px; background:var(--bg); border:1px solid var(--border); border-radius:8px;">
              <div class="xsmall muted">Cognitive Reflection (CRT-7)</div>
              ${crt
                ? `<div class="mono" style="font-size:20px; font-weight:700; margin-top:2px;">${crt.score} / 7</div><div class="xsmall muted">${crt.lures} intuitive lure${crt.lures === 1 ? "" : "s"}</div>`
                : `<div style="margin-top:6px;"><button class="btn btn-ghost btn-sm" data-start="crt">Take CRT-7</button></div>`}
            </div>
            <div style="padding:12px; background:var(--bg); border:1px solid var(--border); border-radius:8px;">
              <div class="xsmall muted">Open-Minded Thinking (AOT-13)</div>
              ${aot
                ? `<div class="mono" style="font-size:20px; font-weight:700; margin-top:2px;">${ordinal(aot.percentile)}</div><div class="xsmall muted">Mean ${aot.mean.toFixed(2)} / 5</div>`
                : `<div style="margin-top:6px;"><button class="btn btn-ghost btn-sm" data-start="aot">Take AOT-13</button></div>`}
            </div>
          </div>
        </div>
      </div>

      ${renderHistoryCard()}
    </div>
  `;
}

function renderHistoryCard() {
  const all = [
    ...(state.vault.sessions || []).map((s, idx) => ({
      kind: "local",
      idx,
      ts: s.ts,
      name: s.label || s.test,
      domain: s.domain || "",
      iq: s.iq,
      detail: s.detail || "",
    })),
    ...(state.vault.externals || []).map(e => ({
      kind: "external",
      id: e.id,
      ts: e.ts,
      name: e.name,
      domain: "External",
      iq: e.iq,
      detail: e.notes || "",
    })),
  ].sort((a, b) => (b.ts || 0) - (a.ts || 0));

  if (all.length === 0) return "";
  return `
    <div class="card">
      <div class="row-between" style="margin-bottom:10px;">
        <h3 class="card-title" style="margin:0;">Session &amp; Benchmark Log</h3>
        <span class="xsmall muted">${all.length} recorded</span>
      </div>
      <table class="table">
        <thead>
          <tr><th>Date</th><th>Assessment</th><th>Domain</th><th>IQ</th><th>Details</th></tr>
        </thead>
        <tbody>
          ${all.slice(0, 20).map(r => `
            <tr>
              <td class="muted xsmall">${fmtDate(r.ts)}</td>
              <td><strong>${esc(r.name)}</strong></td>
              <td><span class="pill">${esc(r.domain)}</span></td>
              <td class="mono"><strong>${typeof r.iq === "number" ? r.iq.toFixed(1) : "—"}</strong></td>
              <td class="xsmall muted">${esc(r.detail)}</td>
            </tr>
          `).join("")}
        </tbody>
      </table>
    </div>
  `;
}

function buildCognitiveTabHtml() {
  const seenVocab = (state.vault.seenVocab || []).length;
  const remainingVocab = Math.max(0, 942 - seenVocab);
  const runsBy = {};
  for (const s of state.vault.sessions || []) {
    runsBy[s.test] = (runsBy[s.test] || 0) + 1;
  }

  const normedCards = [
    {
      id: "viqt",
      domain: "VCI · Gc",
      title: "OpenPsychometrics VIQT-45",
      badge: "Human-Normed · N=8,368",
      desc: "The exact 45-item 5-word pick-2 vocabulary test, scored directly against 8,368 native English adults post-stratified to US Census adult education (authentic −0.35 wrong-guess penalty + Skip option).",
      meta: "45 fixed items · ~8 min · Exact human CDF",
    },
    {
      id: "marsib",
      domain: "FRI · Gf",
      title: "MaRs-IB Fluid Reasoning (UCL)",
      badge: "Peer-Reviewed · N=659",
      desc: "Chierchia et al. (2019, Royal Society Open Science) 3×3 color matrix reasoning bank (minimal-difference distractors, 8-minute timed protocol) with empirical adult item accuracies & throughput norms.",
      meta: "48 progressive items · 8 min timed · CC-BY-NC",
    },
    {
      id: "vocab",
      domain: "VCI · Gc",
      title: "Verbal Synonyms CAT (Fresh)",
      badge: `${remainingVocab} fresh · Calibrated`,
      desc: "Zero-repeat 5-word pick-2 adaptive test across 942 unique items, empirically calibrated onto the 8,368-adult VIQT × 221,268-speaker Brysbaert (2019) curve. Matched distractor prevalence eliminates rarity-guessing.",
      meta: "25 adaptive items · ~5 min · Zero repeats",
    },
    {
      id: "digit_span",
      domain: "WMI · Gsm",
      title: "WAIS-IV Digit Span",
      badge: `Clinical · Age ${state.vault.ageBand}`,
      desc: "Exact clinical 3-stage administration: Forward (2–9), Backward (2–8), and Ascending Sequencing (2–9) at 1 digit/sec with clinical discontinue rules (2 misses at same length). Scaled Score (1–19) & WMI IQ.",
      meta: "3 stages · ~6–8 min · Fresh sequences",
    },
    {
      id: "symbol_search",
      domain: "PSI · Gs",
      title: "WAIS-IV Symbol Search",
      badge: "Clinical · 120s timed",
      desc: "Clinical visual discrimination speed test: scan 2 target glyphs against 5 search glyphs and hit Match (Y/1) or No Match (N/2). Scored as net (correct − incorrect) against age-adjusted adult norms.",
      meta: "3 practice + 120s sprint · Keyboard-first",
    },
  ];

  const proceduralCards = [
    {
      id: "rotation",
      domain: "VSI · Gv",
      title: "3D Mental Rotation CAT",
      badge: "Infinite chiral 3D",
      desc: "Shepard-Metzler / ICAR-3D style polycube assemblies mathematically verified strictly chiral under all 24 proper 3D cube rotations; distractors are mirror enantiomorphs and structural mutations.",
      meta: "16 adaptive items · Untimed (~8–12 min)",
    },
    {
      id: "matrices",
      domain: "FRI · Gf",
      title: "Procedural Matrices CAT",
      badge: "Infinite procedural",
      desc: "Unlimited vector 3×3 matrices (8 choices, c=0.125) adapting across 6 rule tiers up to row/column bitwise XOR segment cancellation. Great untimed supplement alongside human-normed MaRs-IB.",
      meta: "18 adaptive items · Untimed (~12–20 min)",
    },
  ];

  const renderCard = (c, highlight = false) => `
    <div class="card stack" style="justify-content:space-between;">
      <div class="stack" style="gap:8px;">
        <div class="row-between">
          <span class="pill pill-accent">${c.domain}</span>
          <span class="pill ${highlight ? "pill-good" : ""}">${c.badge}</span>
        </div>
        <h3 class="card-title" style="margin-top:2px;">${c.title}</h3>
        <p class="small muted" style="margin:0;">${c.desc}</p>
      </div>
      <div class="row-between" style="padding-top:12px; border-top:1px solid var(--border);">
        <span class="xsmall dim">${c.meta}${runsBy[c.id] ? ` · ${runsBy[c.id]} run${runsBy[c.id] === 1 ? "" : "s"}` : ""}</span>
        <button class="btn btn-primary btn-sm" data-start="${c.id}">Start Test</button>
      </div>
    </div>
  `;

  return `
    <div class="stack">
      <div>
        <h2 style="margin:0 0 4px; font-size:20px;">Empirically Human-Normed In-House Tests</h2>
        <p class="small muted" style="margin:0;">
          Anchored directly to published human norm datasets &amp; clinical protocols inside <code>iq.su.is</code>. Take rested; first attempts anchor your Master IQ.
        </p>
      </div>
      <div class="grid-2">${normedCards.map(c => renderCard(c, true)).join("")}</div>

      <div style="margin-top:8px;">
        <h3 style="margin:0 0 4px; font-size:17px;">Infinite Procedural Spatial &amp; Fluid Supplements</h3>
        <p class="small muted" style="margin:0;">
          Mathematically verified novel generators for VSI coverage and unlimited untimed fluid reasoning (lower composite weight than human-normed tests).
        </p>
      </div>
      <div class="grid-2">${proceduralCards.map(c => renderCard(c, false)).join("")}</div>
    </div>
  `;
}

function buildPersonalityTabHtml() {
  const bfas = state.vault.bfas;
  const crt = state.vault.crt;
  const aot = state.vault.aot;

  return `
    <div class="stack">
      <div>
        <h2 style="margin:0 0 4px; font-size:20px;">Validated Personality &amp; Rationality Instruments</h2>
        <p class="small muted" style="margin:0;">
          Empirically validated, high-reproducibility psychological instruments only (no MBTI or Enneagram).
        </p>
      </div>

      <div class="grid-3">
        <div class="card stack" style="justify-content:space-between;">
          <div class="stack" style="gap:8px;">
            <span class="pill pill-accent" style="align-self:flex-start;">Big Five + 10 Aspects</span>
            <h3 class="card-title">BFAS-100 (Peterson / DeYoung)</h3>
            <p class="small muted" style="margin:0;">
              The exact canonical 100-item public-domain scale (DeYoung, Quilty, &amp; Peterson, 2007) used by <em>Understand Myself</em>. Splits each Big Five trait into two distinct neurological/behavioral aspects.
            </p>
          </div>
          <div class="row-between" style="padding-top:10px; border-top:1px solid var(--border);">
            <span class="xsmall dim">100 items · ~7 min · Keys 1–5</span>
            <button class="btn btn-primary btn-sm" data-start="bfas">${bfas ? "Retake" : "Start"}</button>
          </div>
        </div>

        <div class="card stack" style="justify-content:space-between;">
          <div class="stack" style="gap:8px;">
            <span class="pill pill-accent" style="align-self:flex-start;">System-2 Override</span>
            <h3 class="card-title">Cognitive Reflection (CRT-7)</h3>
            <p class="small muted" style="margin:0;">
              Expanded Frederick (2005) + Thomson &amp; Oppenheimer (2016) + Toplak (2014) test with fresh randomized numbers. Measures resistance to intuitive cognitive traps independently of raw IQ.
            </p>
          </div>
          <div class="row-between" style="padding-top:10px; border-top:1px solid var(--border);">
            <span class="xsmall dim">7 problems · ~5 min</span>
            <button class="btn btn-primary btn-sm" data-start="crt">${crt ? "Fresh Run" : "Start"}</button>
          </div>
        </div>

        <div class="card stack" style="justify-content:space-between;">
          <div class="stack" style="gap:8px;">
            <span class="pill pill-accent" style="align-self:flex-start;">Forecasting / Bias</span>
            <h3 class="card-title">Actively Open-Minded Thinking</h3>
            <p class="small muted" style="margin:0;">
              AOT-13 (Baron / Haran et al., 2013 / Stanovich). Measures willingness to update beliefs on counter-evidence — one of the strongest predictors of superforecasting accuracy beyond IQ.
            </p>
          </div>
          <div class="row-between" style="padding-top:10px; border-top:1px solid var(--border);">
            <span class="xsmall dim">13 items · ~2 min · Keys 1–5</span>
            <button class="btn btn-primary btn-sm" data-start="aot">${aot ? "Retake" : "Start"}</button>
          </div>
        </div>
      </div>

      ${bfas ? `
        <div class="card stack">
          <div class="row-between">
            <div>
              <h3 class="card-title">Your BFAS-100 Profile (10 Aspects)</h3>
              <p class="card-sub">Percentiles normed against adult community sample (DeYoung, Quilty, &amp; Peterson, 2007). Taken ${fmtDate(bfas.ts)}.</p>
            </div>
          </div>
          <div class="grid-2" style="gap:18px;">
            ${Object.entries(bfas.domains).map(([dom, d]) => {
              const childAspects = Object.entries(bfas.aspects).filter(([, a]) => a.domain === dom);
              return `
                <div style="background:var(--bg); border:1px solid var(--border); border-radius:10px; padding:14px;" class="stack">
                  <div>
                    <div class="row-between">
                      <strong>${esc(dom)}</strong>
                      <span class="mono pill pill-accent">${ordinal(d.percentile)} · T=${d.tScore}</span>
                    </div>
                    <div class="bar-track" style="margin-top:7px;">
                      <div class="bar-mid"></div>
                      <div class="bar-fill" style="width:${d.percentile}%;"></div>
                    </div>
                    <div class="xsmall dim" style="margin-top:5px;">${esc(d.desc)}</div>
                  </div>
                  ${childAspects.map(([asp, a]) => `
                    <div style="padding-top:8px; border-top:1px solid var(--border);">
                      <div class="row-between small">
                        <span><strong>${esc(asp)}</strong></span>
                        <span class="mono">${ordinal(a.percentile)} <span class="xsmall muted">(${a.mean.toFixed(2)}/5)</span></span>
                      </div>
                      <div class="bar-track" style="height:7px; margin:5px 0;">
                        <div class="bar-mid"></div>
                        <div class="bar-fill" style="width:${a.percentile}%; opacity:0.85;"></div>
                      </div>
                      <div class="xsmall muted">${esc(a.percentile >= 50 ? a.high : a.low)}</div>
                    </div>
                  `).join("")}
                </div>
              `;
            }).join("")}
          </div>
        </div>
      ` : ""}
    </div>
  `;
}

function buildCalibrationTabHtml() {
  const externals = state.vault.externals || [];
  return `
    <div class="stack">
      <div class="card stack">
        <div>
          <h2 style="margin:0 0 6px; font-size:20px;">Dialing In Your True IQ: Gold-Standard Calibration Protocol</h2>
          <p class="small muted" style="margin:0;">
            No single online test has a 95% CI tighter than ±8–10 IQ points. The statistically optimal way to measure true general intelligence (<em>g</em>) online is to combine <strong>first-attempt multi-domain scores</strong> across distinct human-normed instruments using correlation-adjusted g-weighting (exact math built into your Overview tab).
          </p>
        </div>
        <div class="grid-3">
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall pill pill-accent" style="margin-bottom:6px;">Step 1 · Broad Baseline</div>
            <div class="small">Complete all 5 fresh CHC subtests here on <code>iq.su.is</code> (<strong>VCI, FRI, VSI, WMI, PSI</strong>) + take <strong>CAIT</strong> (r ≈ 0.85–0.90 with clinical WAIS-IV).</div>
          </div>
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall pill pill-accent" style="margin-bottom:6px;">Step 2 · High-Ceiling Check</div>
            <div class="small">Take untimed <strong>JCTI / TRI-52</strong> (high ceiling up to ~150 without speed noise) + timed <strong>AGCT</strong> (40-min historic military norm on millions).</div>
          </div>
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall pill pill-accent" style="margin-bottom:6px;">Step 3 · Anti-Inflation Rule</div>
            <div class="small">Log <strong>first attempts only</strong>. Retaking the same matrix test inflates scores by +5 to +12 pts without raising <em>g</em>. Use fresh Verbal Synonyms here for clean repeated measurement.</div>
          </div>
        </div>
      </div>

      <div class="card stack">
        <h3 class="card-title">Log an External Normed Benchmark</h3>
        <form id="ext-form" class="row" style="align-items:flex-end;">
          <div class="field" style="flex:2; min-width:210px;">
            <label for="ext-bench">Benchmark</label>
            <select id="ext-bench" class="input">
              ${EXTERNAL_BENCHMARKS.map(b => `<option value="${b.id}">${esc(b.name)} (g≈${b.gLoad})</option>`).join("")}
            </select>
          </div>
          <div class="field" style="flex:1; min-width:110px;">
            <label for="ext-iq">IQ Score (SD 15)</label>
            <input id="ext-iq" class="input mono" type="number" step="0.5" min="55" max="175" placeholder="e.g. 128" required />
          </div>
          <div class="field" style="flex:2; min-width:180px;">
            <label for="ext-notes">Subscores / Notes (optional)</label>
            <input id="ext-notes" class="input" type="text" placeholder="e.g. VCI 134, PRI 126, 1st attempt" />
          </div>
          <button class="btn btn-primary" type="submit">Add to Composite</button>
        </form>

        ${externals.length > 0 ? `
          <table class="table" style="margin-top:8px;">
            <thead><tr><th>Benchmark</th><th>IQ (SD 15)</th><th>Notes</th><th></th></tr></thead>
            <tbody>
              ${externals.map(e => `
                <tr>
                  <td><strong>${esc(e.name)}</strong></td>
                  <td class="mono"><strong>${e.iq.toFixed(1)}</strong></td>
                  <td class="xsmall muted">${esc(e.notes)}</td>
                  <td style="text-align:right;"><button class="btn btn-ghost btn-sm" data-del-ext="${esc(e.id)}">Remove</button></td>
                </tr>
              `).join("")}
            </tbody>
          </table>
        ` : ""}
      </div>

      <div class="card stack">
        <h3 class="card-title">Recommended External Human-Normed Tests (Ranked by Validity)</h3>
        <div class="stack" style="gap:10px;">
          ${EXTERNAL_BENCHMARKS.map(b => `
            <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:13px;" class="row-between">
              <div style="max-width:680px;">
                <div class="row" style="gap:8px; margin-bottom:4px;">
                  <strong>#${b.priority} ${esc(b.name)}</strong>
                  <span class="pill pill-accent">g ≈ ${b.gLoad}</span>
                  <span class="pill">${esc(b.type)}</span>
                  <span class="xsmall muted">${esc(b.time)} · ${esc(b.cost)}</span>
                </div>
                <div class="xsmall muted">${esc(b.notes)}</div>
              </div>
              ${b.url ? `<a class="btn btn-sm" href="${esc(b.url)}" target="_blank" rel="noopener noreferrer">Open Test ↗</a>` : `<span class="xsmall dim">Historical / Clinical</span>`}
            </div>
          `).join("")}
        </div>
      </div>
    </div>
  `;
}

function buildModalHtml() {
  if (state.modal === "share") {
    const summary = buildShareText({ iq: true, domains: true, bfas: true, rationality: true });
    return `
      <div class="modal-backdrop" id="modal-bg">
        <div class="modal stack">
          <div class="row-between">
            <h3 class="card-title" style="margin:0;">Explicit Share Summary</h3>
            <button class="btn btn-ghost btn-sm" id="modal-close">Close</button>
          </div>
          <p class="xsmall muted" style="margin:0;">
            Nothing is shared automatically. Choose what to include below, copy it, and paste it wherever you choose.
          </p>
          <div class="row">
            <label class="small"><input type="checkbox" id="sh-iq" checked /> Master IQ &amp; CI</label>
            <label class="small"><input type="checkbox" id="sh-dom" checked /> CHC Domains</label>
            <label class="small"><input type="checkbox" id="sh-bfas" checked /> BFAS-100</label>
            <label class="small"><input type="checkbox" id="sh-rat" checked /> CRT / AOT</label>
          </div>
          <textarea id="share-text" class="copy-box" readonly>${esc(summary)}</textarea>
          <div class="row-between">
            <span id="copy-status" class="xsmall muted"></span>
            <div class="row">
              ${!state.ephemeral ? `<button class="btn btn-danger btn-sm" id="btn-open-wipe">Wipe Vault</button>` : ""}
              <button class="btn btn-primary" id="btn-copy-share">Copy to Clipboard</button>
            </div>
          </div>
        </div>
      </div>
    `;
  }
  if (state.modal === "wipe") {
    return `
      <div class="modal-backdrop" id="modal-bg">
        <div class="modal stack">
          <h3 class="card-title" style="margin:0; color:var(--bad);">Permanently Delete Encrypted Vault?</h3>
          <p class="small muted" style="margin:0;">
            This permanently deletes your ciphertext row from <code>/var/lib/iq/iq.db</code>. This cannot be undone.
          </p>
          <div class="row-between">
            <button class="btn btn-ghost" id="modal-close">Cancel</button>
            <button class="btn btn-danger" id="btn-confirm-wipe">Delete Forever</button>
          </div>
        </div>
      </div>
    `;
  }
  return "";
}

function buildShareText(opts) {
  const lines = ["iq.su.is Psychometric Summary", "----------------------------"];
  const comp = computeMasterComposite(state.vault);
  if (opts.iq) {
    if (comp.hasData) {
      lines.push(`Master CHC Composite IQ: ${comp.iq.toFixed(1)} (95% CI: ${comp.ci95[0]}–${comp.ci95[1]}, ${ordinal(comp.percentile)} pct, g≈${comp.gLoading})`);
    } else {
      lines.push("Master CHC Composite IQ: No cognitive scores recorded yet");
    }
  }
  if (opts.domains && Object.keys(comp.domainScores).length > 0) {
    lines.push("");
    lines.push("CHC Domains:");
    for (const dom of CHC_DOMAINS) {
      const ds = comp.domainScores[dom];
      if (ds) lines.push(`  ${dom} (${ds.short}): ${ds.iq.toFixed(1)} (${ds.ci95[0]}–${ds.ci95[1]}, ${ordinal(ds.percentile)} pct)`);
    }
  }
  if (opts.bfas && state.vault.bfas) {
    lines.push("");
    lines.push("BFAS-100 (Big Five + 10 Aspects, adult percentiles):");
    for (const [dom, d] of Object.entries(state.vault.bfas.domains)) {
      const kids = Object.entries(state.vault.bfas.aspects)
        .filter(([, a]) => a.domain === dom)
        .map(([k, a]) => `${k} ${ordinal(a.percentile)}`)
        .join(", ");
      lines.push(`  ${dom}: ${ordinal(d.percentile)} (${kids})`);
    }
  }
  if (opts.rationality && (state.vault.crt || state.vault.aot)) {
    lines.push("");
    if (state.vault.crt) lines.push(`CRT-7 Rationality: ${state.vault.crt.score}/7 (${state.vault.crt.lures} intuitive lures)`);
    if (state.vault.aot) lines.push(`AOT-13 Open-Minded Thinking: ${ordinal(state.vault.aot.percentile)} pct (mean ${state.vault.aot.mean.toFixed(2)}/5)`);
  }
  return lines.join("\n");
}

function bindDashboardEvents() {
  for (const el of appRoot.querySelectorAll("[data-goto]")) {
    el.onclick = () => { state.tab = el.dataset.goto; render(); };
  }
  for (const el of appRoot.querySelectorAll("[data-start]")) {
    el.onclick = () => startTest(el.dataset.start);
  }
  const extForm = document.getElementById("ext-form");
  if (extForm) {
    extForm.onsubmit = async (e) => {
      e.preventDefault();
      const bid = document.getElementById("ext-bench").value;
      const iqVal = parseFloat(document.getElementById("ext-iq").value);
      const notes = document.getElementById("ext-notes").value.trim();
      if (!Number.isFinite(iqVal)) return;
      const spec = EXTERNAL_BENCHMARKS.find(b => b.id === bid);
      state.vault.externals.push({
        id: `ext_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
        benchmarkId: bid,
        name: spec ? spec.name : bid,
        iq: iqVal,
        notes,
        ts: Date.now(),
      });
      await saveVault();
      render();
    };
  }
  for (const btn of appRoot.querySelectorAll("[data-del-ext]")) {
    btn.onclick = async () => {
      const id = btn.dataset.delExt;
      state.vault.externals = state.vault.externals.filter(e => e.id !== id);
      await saveVault();
      render();
    };
  }

  // Modal bindings
  const bg = document.getElementById("modal-bg");
  if (bg) {
    bg.onclick = (e) => { if (e.target === bg) { state.modal = null; render(); } };
  }
  const closeBtn = document.getElementById("modal-close");
  if (closeBtn) closeBtn.onclick = () => { state.modal = null; render(); };

  if (state.modal === "share") {
    const updateTxt = () => {
      document.getElementById("share-text").value = buildShareText({
        iq: document.getElementById("sh-iq").checked,
        domains: document.getElementById("sh-dom").checked,
        bfas: document.getElementById("sh-bfas").checked,
        rationality: document.getElementById("sh-rat").checked,
      });
    };
    ["sh-iq", "sh-dom", "sh-bfas", "sh-rat"].forEach(id => {
      document.getElementById(id).onchange = updateTxt;
    });
    document.getElementById("btn-copy-share").onclick = async () => {
      const txt = document.getElementById("share-text").value;
      try {
        await navigator.clipboard.writeText(txt);
        document.getElementById("copy-status").textContent = "Copied to clipboard.";
      } catch {
        document.getElementById("share-text").select();
        document.getElementById("copy-status").textContent = "Selected text — press Ctrl+C.";
      }
    };
    const wipeOpen = document.getElementById("btn-open-wipe");
    if (wipeOpen) wipeOpen.onclick = () => { state.modal = "wipe"; render(); };
  }
  if (state.modal === "wipe") {
    document.getElementById("btn-confirm-wipe").onclick = async () => {
      if (state.creds) {
        await apiJson("DELETE", "/api/vault", {
          vault_id: state.creds.vaultId,
          auth_token: state.creds.authToken,
        });
      }
      lockVault();
    };
  }
}

// ============================================================================
// TEST RUNNER ORCHESTRATION
// ============================================================================

async function startTest(testId) {
  stopRunnerTimers();
  if (testId === "viqt") {
    const bank = await loadBank("viqt");
    state.runner = {
      type: "viqt",
      title: "OpenPsychometrics VIQT-45 (Human-Normed VCI)",
      bank,
      idx: 0,
      selected: [],
      responses: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "marsib") {
    const bank = await loadBank("marsib");
    // Shuffle the 4 options for each item at runtime so T1 is never fixed in slot 1
    const prepared = bank.items.map(it => {
      const perm = [0, 1, 2, 3].sort(() => Math.random() - 0.5);
      return {
        ...it,
        shuffledOpts: perm.map(i => it.options[i]),
        correctIndex: perm.indexOf(0),
      };
    });
    state.runner = {
      type: "marsib",
      title: "MaRs-IB Fluid Reasoning (UCL · Human-Normed FRI)",
      meta: bank.meta,
      items: prepared,
      phase: "intro", // "intro" | "active"
      idx: 0,
      selected: null,
      secondsLeft: bank.meta.timed_seconds || 480,
      responses: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "vocab") {
    const bank = await loadBank("vocab");
    const seen = new Set(state.vault.seenVocab || []);
    const total = 25;
    // If fewer than 25 unseen items left, allow wrap with clear notice
    const effectiveSeen = (bank.items.length - seen.size) >= total ? seen : new Set();
    const firstItem = selectNextAdaptiveItem(bank.items, effectiveSeen, []);
    state.runner = {
      type: "vocab",
      title: "Verbal Synonyms CAT (VCI)",
      bank: bank.items,
      seenRun: new Set(effectiveSeen),
      total,
      current: firstItem,
      selected: [],
      responses: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "matrices") {
    const seed0 = (Date.now() ^ Math.floor(Math.random() * 1e9)) >>> 0;
    state.runner = {
      type: "matrices",
      title: "Progressive Matrices CAT (FRI)",
      total: 18,
      current: generateMatrixItem(0.2, seed0),
      selected: null,
      responses: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "rotation") {
    const seed0 = (Date.now() ^ Math.floor(Math.random() * 1e9)) >>> 0;
    state.runner = {
      type: "rotation",
      title: "3D Mental Rotation CAT (VSI)",
      total: 16,
      current: generateRotationItem(0.1, seed0),
      selected: null,
      responses: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "digit_span") {
    // Clinical WAIS-IV stages: Forward (2..9), Backward (2,2,3..8), Sequencing (2..9)
    state.runner = {
      type: "digit_span",
      title: "WAIS-IV Digit Span (WMI)",
      stages: [
        { key: "forward", label: "Part 1: Forward", desc: "Type the digits in the EXACT order shown.", lengths: [2, 3, 4, 5, 6, 7, 8, 9] },
        { key: "backward", label: "Part 2: Backward", desc: "Type the digits in REVERSE order.", lengths: [2, 2, 3, 4, 5, 6, 7, 8] },
        { key: "sequencing", label: "Part 3: Sequencing", desc: "Type the digits in ASCENDING numerical order (smallest to largest).", lengths: [2, 3, 4, 5, 6, 7, 8, 9] },
      ],
      stageIdx: 0,
      lenIdx: 0,
      trialIdx: 0,        // 0 or 1 per length
      trialHitsAtLen: 0,
      phase: "intro",     // "intro" | "showing" | "input" | "feedback"
      seq: [],
      showPos: -1,
      showBlank: false,
      lastFeedback: null,
      scores: { forward: 0, backward: 0, sequencing: 0 },
      maxSpan: { forward: 0, backward: 0, sequencing: 0 },
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "symbol_search") {
    state.runner = {
      type: "symbol_search",
      title: "WAIS-IV Symbol Search (PSI)",
      phase: "practice",  // "practice" | "active"
      practiceLeft: 3,
      row: generateSymbolSearchRow(),
      secondsLeft: 120,
      correct: 0,
      incorrect: 0,
      lastFlash: "",
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "bfas") {
    const bank = await loadBank("bfas");
    state.runner = {
      type: "bfas",
      title: "Big Five Aspect Scales (BFAS-100)",
      bank,
      idx: 0,
      answers: {},
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "crt") {
    const seed0 = (Date.now() ^ Math.floor(Math.random() * 1e9)) >>> 0;
    state.runner = {
      type: "crt",
      title: "Cognitive Reflection Test (CRT-7)",
      items: generateCRTBattery(seed0),
      idx: 0,
      answers: [],
      done: false,
      result: null,
      timers: [],
    };
  } else if (testId === "aot") {
    const bank = await loadBank("rationality");
    state.runner = {
      type: "aot",
      title: "Actively Open-Minded Thinking (AOT-13)",
      bank,
      idx: 0,
      answers: {},
      done: false,
      result: null,
      timers: [],
    };
  }
  render();
}

function renderRunnerShell() {
  const r = state.runner;
  let inner = "";
  if (r.type === "viqt") inner = renderVIQTRunner(r);
  else if (r.type === "marsib") inner = renderMaRsIBRunner(r);
  else if (r.type === "vocab") inner = renderVocabRunner(r);
  else if (r.type === "matrices") inner = renderMatrixRunner(r);
  else if (r.type === "rotation") inner = renderRotationRunner(r);
  else if (r.type === "digit_span") inner = renderDigitSpanRunner(r);
  else if (r.type === "symbol_search") inner = renderSymbolSearchRunner(r);
  else if (r.type === "bfas") inner = renderBFASRunner(r);
  else if (r.type === "crt") inner = renderCRTRunner(r);
  else if (r.type === "aot") inner = renderAOTRunner(r);

  appRoot.innerHTML = `
    <div class="shell runner">
      <div class="row-between" style="margin-bottom:14px;">
        <div>
          <span class="brand-name" style="font-size:15px;">${esc(r.title)}</span>
        </div>
        <button class="btn btn-ghost btn-sm" id="runner-exit">${r.done ? "Back to Dashboard" : "Exit Test"}</button>
      </div>
      ${inner}
    </div>
  `;

  document.getElementById("runner-exit").onclick = () => {
    stopRunnerTimers();
    state.runner = null;
    render();
  };

  bindRunnerEvents(r);
}

// ---------- 0A. OPENPSYCHOMETRICS VIQT-45 (Human-Normed N=8,368) ----------
function renderVIQTRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">VIQT-45 Human-Normed Benchmark (N=8,368 US-Census-Weighted Adults)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(res.percentile)} US adult pct</span>
              <span class="pill">${ordinal(res.pctViqt)} VIQT sample pct</span>
            </div>
            <div class="iq-ci">
              95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong>
              · Net Score: <strong>${res.rawNet.toFixed(2)} / 45</strong>
              (${res.right}✓, ${res.wrong}✗ [−0.35], ${res.skipped} skipped)
            </div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
        <div style="border-top:1px solid var(--border); padding-top:14px;" class="stack">
          <div class="small" style="font-weight:600;">Item Review (with Empirical Adult Pass Rates)</div>
          ${r.responses.map((x, i) => {
            const pair = [x.item.words[x.item.ans[0]], x.item.words[x.item.ans[1]]];
            const status = x.skipped ? "Skipped" : (x.correct ? "Correct" : `Picked: ${x.picked.map(k => x.item.words[k]).join(" + ")}`);
            return `
              <div class="review-item ${x.correct ? "ok" : "miss"}">
                <div class="row-between">
                  <span><strong>Q${i + 1} ${esc(pair[0])} = ${esc(pair[1])}</strong> <span class="xsmall muted">(${Math.round(x.item.p_census * 100)}% of adults)</span></span>
                  <span class="xsmall muted">${esc(status)}</span>
                </div>
                <div class="xsmall dim" style="margin-top:2px;">Set: ${esc(x.item.words.join(", "))}</div>
              </div>
            `;
          }).join("")}
        </div>
      </div>
    `;
  }

  const item = r.bank.items[r.idx];
  const pct = (r.idx / r.bank.items.length) * 100;
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Question <strong style="color:var(--text);">${r.idx + 1}</strong> of ${r.bank.items.length}</span>
        <span class="pill pill-warn">Wrong answer penalty: −0.35 (Skip = 0)</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center;">
        <div style="font-size:18px; font-weight:600;">Select the TWO words closest in meaning</div>
        <div class="xsmall muted" style="margin-top:4px;">Keys <span class="mono">1–5</span> toggle · <span class="mono">Enter</span> submit · <span class="mono">S</span> skip if unsure</div>
      </div>
      <div class="vocab-grid">
        ${item.words.map((w, idx) => `
          <button class="word-btn ${r.selected.includes(idx) ? "selected" : ""}" data-widx="${idx}">
            <span class="word-text">${esc(w)}</span>
            <span class="key-hint">${idx + 1}</span>
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <button class="btn btn-ghost" id="viqt-skip">Don't Know / Skip (S)</button>
        <button class="btn btn-primary" id="viqt-submit" ${r.selected.length !== 2 ? "disabled" : ""}>Submit Answer (Enter)</button>
      </div>
    </div>
  `;
}

// ---------- 0B. MaRs-IB PEER-REVIEWED FLUID REASONING (UCL, N=659) ----------
function fmtMinSec(sec) {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function renderMaRsIBRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Fluid Reasoning (FRI · MaRs-IB, Chierchia et al. 2019)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">
              95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong>
              · Solved: <strong>${res.correct} / ${res.attempted}</strong> (${res.accuracy}% accuracy)
            </div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
        <div class="xsmall muted" style="border-top:1px solid var(--border); padding-top:12px;">
          Benchmark reference (Chierchia, Fuhrmann, Knoll, Pi-Sunyer, Sakhardande, &amp; Blakemore, 2019, <em>Royal Society Open Science</em> 6(10):190232): adult validation sample (N=106 adults / 659 total) averaged ~25 correct out of ~33–34 attempted in 8 minutes.
        </div>
      </div>
    `;
  }

  if (r.phase === "intro") {
    return `
      <div class="card stack" style="text-align:center; padding:30px;">
        <span class="pill pill-good" style="align-self:center;">Peer-Reviewed Open Science · UCL Blakemore Lab</span>
        <h2 style="margin:4px 0;">MaRs-IB Matrix Reasoning (8 Minutes)</h2>
        <p class="small muted" style="max-width:540px; margin:0 auto;">
          You have <strong>8 minutes</strong> to solve as many 3×3 visual matrices as accurately as possible (up to 48 items, escalating in complexity, using the harder minimal-difference distractor set). Both <strong>accuracy</strong> and <strong>number solved</strong> are scored against Chierchia et al. (2019) adult performance data.
        </p>
        <div style="margin-top:10px;">
          <button class="btn btn-primary btn-lg" id="mars-begin">Start 8-Minute Timer</button>
        </div>
      </div>
    `;
  }

  const item = r.items[r.idx];
  const pct = (r.idx / r.items.length) * 100;
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Matrix <strong style="color:var(--text);">${r.idx + 1}</strong> of ${r.items.length}</span>
        <span class="pill pill-accent mono">Time Left: ${fmtMinSec(r.secondsLeft)}</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center;" class="small muted">Choose the tile that completes the bottom-right corner. Keys <span class="mono">1–4</span> + <span class="mono">Enter</span>.</div>
      <div class="mars-matrix-wrap">
        <div class="mars-matrix-frame">
          <img src="/assets/marsib/${esc(item.matrix)}" alt="MaRs-IB Matrix ${item.num}" />
        </div>
      </div>
      <div class="mars-opts">
        ${item.shuffledOpts.map((fn, idx) => `
          <button class="mars-opt ${r.selected === idx ? "selected" : ""}" data-oidx="${idx}">
            <span class="opt-badge">${idx + 1}</span>
            <img src="/assets/marsib/${esc(fn)}" alt="Option ${idx + 1}" />
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <span class="xsmall muted">${r.selected !== null ? `Selected #${r.selected + 1}` : "Choose 1–4"}</span>
        <button class="btn btn-primary" id="mars-submit" ${r.selected === null ? "disabled" : ""}>Submit (Enter)</button>
      </div>
    </div>
  `;
}

// ---------- 1. VERBAL SYNONYMS CAT ----------
function renderVocabRunner(r) {
  if (r.done) {
    const res = r.result;
    const correctCnt = r.responses.filter(x => x.correct).length;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Verbal Comprehension (VCI · Brysbaert 3PL IRT)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong> · ${correctCnt}/${r.responses.length} correct · SE(θ) = ${res.se.toFixed(2)}</div>
          </div>
          <div class="row">
            <button class="btn btn-primary" id="btn-run-again">Fresh 25-Word Run</button>
            <button class="btn" id="btn-finish">Dashboard</button>
          </div>
        </div>
        <div style="border-top:1px solid var(--border); padding-top:14px;" class="stack">
          <div class="small" style="font-weight:600;">Item Review &amp; Definitions</div>
          ${r.responses.map((x, i) => {
            const pair = [x.item.words[x.item.ans[0]], x.item.words[x.item.ans[1]]];
            const picked = x.picked.map(k => x.item.words[k]);
            return `
              <div class="review-item ${x.correct ? "ok" : "miss"}">
                <div class="row-between">
                  <span><strong>#${i + 1} ${esc(pair[0])} = ${esc(pair[1])}</strong> <span class="xsmall muted">(${esc(x.item.pos)}, IQ~${Math.round(100 + 15 * x.item.b)})</span></span>
                  <span class="xsmall ${x.correct ? "" : "muted"}">${x.correct ? "Correct" : `Picked: ${esc(picked.join(" + "))}`}</span>
                </div>
                <div class="xsmall muted" style="margin-top:3px;">${esc(x.item.gloss)} · <span class="dim">Set: ${esc(x.item.words.join(", "))}</span></div>
              </div>
            `;
          }).join("")}
        </div>
      </div>
    `;
  }

  const step = r.responses.length + 1;
  const pct = ((step - 1) / r.total) * 100;
  const est = eapEstimate(r.responses);
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Item <strong style="color:var(--text);">${step}</strong> of ${r.total}</span>
        <span class="mono xsmall">Adaptive precision SE(θ) ${est.se.toFixed(2)}</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center;">
        <div style="font-size:18px; font-weight:600;">Select the TWO words closest in meaning</div>
        <div class="xsmall muted" style="margin-top:4px;">Press keys <span class="mono">1–5</span> to toggle · <span class="mono">Enter</span> to submit</div>
      </div>
      <div class="vocab-grid">
        ${r.current.words.map((w, idx) => `
          <button class="word-btn ${r.selected.includes(idx) ? "selected" : ""}" data-widx="${idx}">
            <span class="word-text">${esc(w)}</span>
            <span class="key-hint">${idx + 1}</span>
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <span class="xsmall muted">${r.selected.length}/2 selected</span>
        <button class="btn btn-primary" id="vocab-submit" ${r.selected.length !== 2 ? "disabled" : ""}>Submit Answer (Enter)</button>
      </div>
    </div>
  `;
}

// ---------- 2. PROGRESSIVE MATRICES CAT ----------
function renderMatrixRunner(r) {
  if (r.done) {
    const res = r.result;
    const correctCnt = r.responses.filter(x => x.correct).length;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Fluid Reasoning (FRI · Progressive Matrices)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong> · ${correctCnt}/${r.responses.length} correct · SE(θ) = ${res.se.toFixed(2)}</div>
          </div>
          <div class="row">
            <button class="btn" id="btn-finish">Dashboard</button>
          </div>
        </div>
        <div style="border-top:1px solid var(--border); padding-top:14px;" class="stack">
          <div class="small" style="font-weight:600;">Rule Breakdown</div>
          ${r.responses.map((x, i) => `
            <div class="review-item ${x.correct ? "ok" : "miss"}">
              <div class="row-between">
                <span><strong>#${i + 1} Tier ${x.item.tier}</strong> <span class="xsmall muted">(b=${x.item.b > 0 ? "+" : ""}${x.item.b})</span></span>
                <span class="xsmall">${x.correct ? "Correct" : `Missed (ans #${x.item.correctIndex + 1})`}</span>
              </div>
              <div class="xsmall muted" style="margin-top:3px;">${esc(x.item.ruleDesc)}</div>
            </div>
          `).join("")}
        </div>
      </div>
    `;
  }

  const step = r.responses.length + 1;
  const pct = ((step - 1) / r.total) * 100;
  const cells = [];
  for (let row = 0; row < 3; row++) {
    for (let col = 0; col < 3; col++) {
      const c = (row === 2 && col === 2) ? null : r.current.grid[row][col];
      cells.push(`<div class="matrix-cell">${renderMatrixCellSVG(c, 92)}</div>`);
    }
  }
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Matrix <strong style="color:var(--text);">${step}</strong> of ${r.total}</span>
        <span class="pill">Tier ${r.current.tier}</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center;" class="small muted">Which option completes the bottom-right cell? (Keys <span class="mono">1–8</span> + <span class="mono">Enter</span>)</div>
      <div class="matrix-grid">${cells.join("")}</div>
      <div class="matrix-opts">
        ${r.current.options.map((opt, idx) => `
          <button class="opt-cell ${r.selected === idx ? "selected" : ""}" data-oidx="${idx}">
            <span class="opt-badge">${idx + 1}</span>
            ${renderMatrixCellSVG(opt, 74)}
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <span class="xsmall muted">${r.selected !== null ? `Selected #${r.selected + 1}` : "Choose 1–8"}</span>
        <button class="btn btn-primary" id="mx-submit" ${r.selected === null ? "disabled" : ""}>Submit (Enter)</button>
      </div>
    </div>
  `;
}

// ---------- 3. 3D MENTAL ROTATION CAT ----------
function renderRotationRunner(r) {
  if (r.done) {
    const res = r.result;
    const correctCnt = r.responses.filter(x => x.correct).length;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Visual-Spatial Processing (VSI · 3D Mental Rotation)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong> · ${correctCnt}/${r.responses.length} correct · SE(θ) = ${res.se.toFixed(2)}</div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
      </div>
    `;
  }

  const step = r.responses.length + 1;
  const pct = ((step - 1) / r.total) * 100;
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Item <strong style="color:var(--text);">${step}</strong> of ${r.total}</span>
        <span class="pill">${r.current.nCubes} cubes</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center;" class="small muted">Which of the 4 figures is a <strong>pure 3D rotation</strong> of the target (not mirrored or altered)? Keys <span class="mono">1–4</span> + <span class="mono">Enter</span>.</div>
      <div class="rot-target">
        <div class="xsmall dim" style="margin-bottom:4px;">TARGET FIGURE</div>
        ${renderPolycubeSVG(r.current.target, 165)}
      </div>
      <div class="rot-opts">
        ${r.current.options.map((opt, idx) => `
          <button class="opt-cell ${r.selected === idx ? "selected" : ""}" data-oidx="${idx}" style="padding:12px 6px;">
            <span class="opt-badge">${idx + 1}</span>
            ${renderPolycubeSVG(opt, 128)}
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <span class="xsmall muted">${r.selected !== null ? `Selected #${r.selected + 1}` : "Choose 1–4"}</span>
        <button class="btn btn-primary" id="rot-submit" ${r.selected === null ? "disabled" : ""}>Submit (Enter)</button>
      </div>
    </div>
  `;
}

// ---------- 4. WAIS-IV DIGIT SPAN ----------
function renderDigitSpanRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Working Memory (WMI · WAIS-IV Digit Span, Age ${esc(state.vault.ageBand)})</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">Scaled Score ${res.scaledScore}/19</span>
              <span class="pill">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong> · Total Raw: <strong>${res.rawTotal} / 48</strong></div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
        <div class="grid-3" style="margin-top:6px;">
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall muted">Forward (DSF)</div>
            <div class="mono" style="font-size:20px; font-weight:700;">${r.scores.forward} / 16</div>
            <div class="xsmall dim">Longest span: ${r.maxSpan.forward} digits</div>
          </div>
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall muted">Backward (DSB)</div>
            <div class="mono" style="font-size:20px; font-weight:700;">${r.scores.backward} / 16</div>
            <div class="xsmall dim">Longest span: ${r.maxSpan.backward} digits</div>
          </div>
          <div style="background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:12px;">
            <div class="xsmall muted">Sequencing (DSS)</div>
            <div class="mono" style="font-size:20px; font-weight:700;">${r.scores.sequencing} / 16</div>
            <div class="xsmall dim">Longest span: ${r.maxSpan.sequencing} digits</div>
          </div>
        </div>
      </div>
    `;
  }

  const st = r.stages[r.stageIdx];
  const curLen = st.lengths[r.lenIdx];
  if (r.phase === "intro") {
    return `
      <div class="card stack" style="text-align:center; padding:30px;">
        <span class="pill pill-accent" style="align-self:center;">${esc(st.label)} of 3</span>
        <h2 style="margin:4px 0;">${esc(st.desc)}</h2>
        <p class="small muted" style="max-width:480px; margin:0 auto;">
          Digits flash one per second. Each span length has 2 trials; the stage ends automatically if you miss both trials at the same length (exact WAIS-IV protocol). Do not write digits down.
        </p>
        <div style="margin-top:10px;">
          <button class="btn btn-primary btn-lg" id="ds-begin-stage">Begin ${esc(st.label)}</button>
        </div>
      </div>
    `;
  }

  if (r.phase === "showing") {
    const ch = (!r.showBlank && r.showPos >= 0 && r.showPos < r.seq.length) ? r.seq[r.showPos] : "";
    return `
      <div class="card">
        <div class="row-between small muted">
          <span>${esc(st.label)} · Span <strong>${curLen}</strong> (Trial ${r.trialIdx + 1}/2)</span>
          <span class="pill">Watch carefully</span>
        </div>
        <div class="digit-stage">
          <div class="digit-big">${ch}</div>
        </div>
      </div>
    `;
  }

  if (r.phase === "feedback") {
    return `
      <div class="card" style="text-align:center; padding:26px;">
        <div class="pill ${r.lastFeedback.ok ? "pill-good" : "pill-warn"}" style="margin-bottom:10px;">
          ${r.lastFeedback.ok ? "Correct" : "Missed"}
        </div>
        <div class="small muted">${r.lastFeedback.msg}</div>
      </div>
    `;
  }

  // input phase
  return `
    <div class="card stack" style="text-align:center;">
      <div class="row-between small muted">
        <span>${esc(st.label)} · Span <strong>${curLen}</strong> (Trial ${r.trialIdx + 1}/2)</span>
        <span>${esc(st.desc)}</span>
      </div>
      <form id="ds-form" class="stack" style="margin:18px 0;">
        <input id="ds-input" class="input digit-input" type="text" inputmode="numeric" pattern="[0-9]*" autocomplete="off" placeholder="${"·".repeat(curLen)}" autofocus />
        <div>
          <button class="btn btn-primary btn-lg" type="submit">Submit Sequence (Enter)</button>
        </div>
      </form>
    </div>
  `;
}

// ---------- 5. WAIS-IV SYMBOL SEARCH ----------
function renderSymbolSearchRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Processing Speed (PSI · WAIS-IV Symbol Search, Age ${esc(state.vault.ageBand)})</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.iq.toFixed(1)}</span>
              <span class="pill pill-accent">Scaled Score ${res.scaledScore}/19</span>
              <span class="pill">${ordinal(res.percentile)} percentile</span>
            </div>
            <div class="iq-ci">
              95% CI: <strong>${res.ci95[0]} – ${res.ci95[1]}</strong> · Net Raw: <strong>${res.raw}</strong> (${res.correct} correct − ${res.incorrect} errors)
            </div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
      </div>
    `;
  }

  const isPractice = r.phase === "practice";
  return `
    <div class="card">
      <div class="row-between small">
        <span class="pill ${isPractice ? "pill-warn" : "pill-accent"}">
          ${isPractice ? `Warm-Up (${r.practiceLeft} left, unscored)` : `Time Left: ${r.secondsLeft}s`}
        </span>
        <span class="mono small muted">
          ${isPractice ? "Does EITHER left target appear on the right?" : `Correct: ${r.correct} · Errors: ${r.incorrect}`}
        </span>
      </div>
      <div class="sym-row">
        <div class="sym-group">
          ${r.row.targets.map(g => `<div class="sym-box target">${renderSymbolGlyphSVG(g, 42)}</div>`).join("")}
        </div>
        <div class="sym-divider"></div>
        <div class="sym-group">
          ${r.row.search.map(g => `<div class="sym-box">${renderSymbolGlyphSVG(g, 42)}</div>`).join("")}
        </div>
      </div>
      <div class="row" style="justify-content:center; gap:14px;">
        <button class="btn btn-primary btn-lg" id="sym-yes" style="min-width:170px;">MATCH (Y / 1)</button>
        <button class="btn btn-lg" id="sym-no" style="min-width:170px;">NO MATCH (N / 2)</button>
      </div>
      ${r.lastFlash ? `<div class="xsmall muted" style="text-align:center; margin-top:10px;">${esc(r.lastFlash)}</div>` : ""}
    </div>
  `;
}

// ---------- 6. BFAS-100 ----------
function renderBFASRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <h2 style="margin:0 0 4px;">BFAS-100 Complete</h2>
            <p class="small muted" style="margin:0;">Saved to your encrypted vault. View full 10-aspect interpretations under Personality &amp; Rationality.</p>
          </div>
          <button class="btn btn-primary" id="btn-goto-pers">View Full 10-Aspect Profile</button>
        </div>
        <div class="stack" style="gap:10px;">
          ${Object.entries(res.domains).map(([dom, d]) => `
            <div class="bar-row">
              <div class="row-between small"><strong>${esc(dom)}</strong><span class="mono">${ordinal(d.percentile)} pct (T=${d.tScore})</span></div>
              <div class="bar-track"><div class="bar-mid"></div><div class="bar-fill" style="width:${d.percentile}%;"></div></div>
            </div>
          `).join("")}
        </div>
      </div>
    `;
  }

  const item = r.bank.items[r.idx];
  const pct = (r.idx / r.bank.items.length) * 100;
  const labels = ["Strongly Disagree", "Disagree", "Neutral", "Agree", "Strongly Agree"];
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Statement <strong style="color:var(--text);">${r.idx + 1}</strong> of 100</span>
        <span class="xsmall">Keys <span class="mono">1–5</span> · <span class="mono">Backspace</span> to go back</span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center; padding:18px 8px 6px;">
        <div class="xsmall muted" style="margin-bottom:6px;">How accurately does this describe you?</div>
        <div style="font-size:22px; font-weight:600; line-height:1.35;">“I ${esc(item.text.charAt(0).toLowerCase() + item.text.slice(1))}”</div>
      </div>
      <div class="likert-row">
        ${labels.map((lbl, i) => `
          <button class="likert-btn" data-likert="${i + 1}">
            <span class="num">${i + 1}</span>
            <span>${lbl}</span>
          </button>
        `).join("")}
      </div>
      <div class="row-between">
        <button class="btn btn-ghost btn-sm" id="likert-back" ${r.idx === 0 ? "disabled" : ""}>← Previous</button>
        <span class="xsmall dim">DeYoung, Quilty, &amp; Peterson (2007)</span>
      </div>
    </div>
  `;
}

// ---------- 7. CRT-7 ----------
function renderCRTRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Cognitive Reflection Test (CRT-7)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${res.score} / 7</span>
              <span class="pill ${res.lures === 0 ? "pill-good" : "pill-warn"}">${res.lures} intuitive lure${res.lures === 1 ? "" : "s"}</span>
            </div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
        <div class="stack" style="gap:10px; border-top:1px solid var(--border); padding-top:14px;">
          ${r.answers.map((a, i) => `
            <div class="review-item ${a.correct ? "ok" : "miss"}">
              <div class="row-between">
                <strong>#${i + 1} Correct: ${a.item.answer} ${esc(a.item.unit)}</strong>
                <span class="xsmall muted">Your answer: ${esc(a.given)} ${a.hitLure ? "(intuitive trap)" : ""}</span>
              </div>
              <div class="xsmall muted" style="margin-top:4px;">${esc(a.item.explanation)}</div>
            </div>
          `).join("")}
        </div>
      </div>
    `;
  }

  const item = r.items[r.idx];
  const pct = (r.idx / r.items.length) * 100;
  return `
    <div class="card stack">
      <div class="row-between small muted">
        <span>Problem <strong style="color:var(--text);">${r.idx + 1}</strong> of ${r.items.length}</span>
        <span>Untimed · Think carefully</span>
      </div>
      <div class="progress-track" style="margin:0;"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="font-size:17px; line-height:1.55; padding:10px 0;">${esc(item.prompt)}</div>
      <form id="crt-form" class="row">
        <input id="crt-input" class="input mono" type="number" step="any" placeholder="Enter numeric answer" style="max-width:220px;" required autofocus />
        <span class="small muted">${esc(item.unit)}</span>
        <button class="btn btn-primary" type="submit">Submit (Enter)</button>
      </form>
    </div>
  `;
}

// ---------- 8. AOT-13 ----------
function renderAOTRunner(r) {
  if (r.done) {
    const res = r.result;
    return `
      <div class="card stack">
        <div class="row-between">
          <div>
            <div class="xsmall muted" style="text-transform:uppercase;">Actively Open-Minded Thinking (AOT-13)</div>
            <div class="row" style="align-items:baseline; margin-top:6px;">
              <span class="iq-number">${ordinal(res.percentile)}</span>
              <span class="pill pill-accent">Mean ${res.mean.toFixed(2)} / 5.00</span>
            </div>
            <div class="iq-ci">z = ${res.z > 0 ? "+" : ""}${res.z.toFixed(2)} vs adult normative sample (Baron / Haran et al., 2013)</div>
          </div>
          <button class="btn" id="btn-finish">Dashboard</button>
        </div>
      </div>
    `;
  }

  const item = r.bank.aot_items[r.idx];
  const pct = (r.idx / r.bank.aot_items.length) * 100;
  const labels = ["Strongly Disagree", "Disagree", "Neutral", "Agree", "Strongly Agree"];
  return `
    <div class="card">
      <div class="row-between small muted">
        <span>Statement <strong style="color:var(--text);">${r.idx + 1}</strong> of ${r.bank.aot_items.length}</span>
        <span class="xsmall">Keys <span class="mono">1–5</span> · <span class="mono">Backspace</span></span>
      </div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%;"></div></div>
      <div style="text-align:center; padding:16px 8px 6px; font-size:19px; font-weight:600; line-height:1.4;">
        “${esc(item.text)}”
      </div>
      <div class="likert-row">
        ${labels.map((lbl, i) => `
          <button class="likert-btn" data-likert="${i + 1}">
            <span class="num">${i + 1}</span>
            <span>${lbl}</span>
          </button>
        `).join("")}
      </div>
      <button class="btn btn-ghost btn-sm" id="likert-back" ${r.idx === 0 ? "disabled" : ""}>← Previous</button>
    </div>
  `;
}

// ============================================================================
// RUNNER EVENT BINDINGS & KEYBOARD HANDLERS
// ============================================================================

let activeKeyHandler = null;
function setKeyHandler(fn) {
  if (activeKeyHandler) window.removeEventListener("keydown", activeKeyHandler);
  activeKeyHandler = fn;
  if (fn) window.addEventListener("keydown", fn);
}

function bindRunnerEvents(r) {
  setKeyHandler(null);

  const finBtn = document.getElementById("btn-finish");
  if (finBtn) finBtn.onclick = () => { state.runner = null; state.tab = "overview"; render(); };

  const persBtn = document.getElementById("btn-goto-pers");
  if (persBtn) persBtn.onclick = () => { state.runner = null; state.tab = "personality"; render(); };

  const againBtn = document.getElementById("btn-run-again");
  if (againBtn) againBtn.onclick = () => startTest(r.type);

  if (r.done) return;

  // --- VIQT-45 ---
  if (r.type === "viqt") {
    const toggle = (idx) => {
      const pos = r.selected.indexOf(idx);
      if (pos >= 0) r.selected.splice(pos, 1);
      else if (r.selected.length < 2) r.selected.push(idx);
      render();
    };
    const recordAndAdvance = async (skipped) => {
      const item = r.bank.items[r.idx];
      let correct = false;
      let picked = [];
      if (!skipped) {
        if (r.selected.length !== 2) return;
        picked = r.selected.slice().sort((a, b) => a - b);
        correct = picked[0] === item.ans[0] && picked[1] === item.ans[1];
      }
      r.responses.push({ item, picked, correct, skipped });
      if (r.idx + 1 >= r.bank.items.length) {
        const right = r.responses.filter(x => x.correct).length;
        const wrong = r.responses.filter(x => !x.skipped && !x.correct).length;
        const sk = r.responses.filter(x => x.skipped).length;
        const res = scoreVIQT(right, wrong, sk, r.bank.cdf);
        r.result = res;
        r.done = true;
        state.vault.sessions.push({
          test: "viqt",
          domain: "VCI",
          label: "OpenPsychometrics VIQT-45",
          iq: res.iq,
          se: res.se,
          ci95: res.ci95,
          detail: `Net ${res.rawNet.toFixed(2)}/45 (${right}✓ ${wrong}✗ ${sk} skip, N=8,368 norm)`,
          ts: Date.now(),
        });
        await saveVault();
      } else {
        r.idx++;
        r.selected = [];
      }
      render();
    };
    for (const btn of appRoot.querySelectorAll("[data-widx]")) {
      btn.onclick = () => toggle(parseInt(btn.dataset.widx, 10));
    }
    document.getElementById("viqt-submit").onclick = () => recordAndAdvance(false);
    document.getElementById("viqt-skip").onclick = () => recordAndAdvance(true);
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "5") { e.preventDefault(); toggle(parseInt(e.key, 10) - 1); }
      else if (e.key === "Enter" && r.selected.length === 2) { e.preventDefault(); recordAndAdvance(false); }
      else if (e.key.toLowerCase() === "s") { e.preventDefault(); recordAndAdvance(true); }
    });
  }

  // --- MaRs-IB ---
  else if (r.type === "marsib") {
    const finishMaRsIB = async () => {
      stopRunnerTimers();
      if (r.done) return;
      const res = scoreMaRsIB(r.responses, r.meta);
      r.result = res;
      r.done = true;
      state.vault.sessions.push({
        test: "marsib",
        domain: "FRI",
        label: "MaRs-IB Fluid Reasoning (UCL)",
        iq: res.iq,
        se: res.se,
        ci95: res.ci95,
        detail: `${res.correct}/${res.attempted} correct (${res.accuracy}%, 8-min UCL norm)`,
        ts: Date.now(),
      });
      await saveVault();
      render();
    };

    if (r.phase === "intro") {
      document.getElementById("mars-begin").onclick = () => {
        r.phase = "active";
        const iv = setInterval(() => {
          if (!state.runner || state.runner !== r || r.done) { clearInterval(iv); return; }
          r.secondsLeft--;
          if (r.secondsLeft <= 0) {
            clearInterval(iv);
            finishMaRsIB();
            return;
          }
          // Lightweight timer text update without blowing away focus
          const pill = appRoot.querySelector(".pill-accent.mono");
          if (pill) pill.textContent = `Time Left: ${fmtMinSec(r.secondsLeft)}`;
        }, 1000);
        r.timers.push(iv);
        render();
      };
      return;
    }

    const select = (idx) => { r.selected = idx; render(); };
    const submit = async () => {
      if (r.selected === null) return;
      const item = r.items[r.idx];
      const correct = r.selected === item.correctIndex;
      r.responses.push({ item, picked: r.selected, correct, a: item.a, b: item.b, c: item.c });
      if (r.idx + 1 >= r.items.length) {
        await finishMaRsIB();
        return;
      }
      r.idx++;
      r.selected = null;
      render();
    };
    for (const btn of appRoot.querySelectorAll("[data-oidx]")) {
      btn.onclick = () => select(parseInt(btn.dataset.oidx, 10));
    }
    document.getElementById("mars-submit").onclick = submit;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "4") { e.preventDefault(); select(parseInt(e.key, 10) - 1); }
      else if (e.key === "Enter" && r.selected !== null) { e.preventDefault(); submit(); }
    });
  }

  // --- VERBAL ---
  else if (r.type === "vocab") {
    const toggle = (idx) => {
      const pos = r.selected.indexOf(idx);
      if (pos >= 0) r.selected.splice(pos, 1);
      else if (r.selected.length < 2) r.selected.push(idx);
      render();
    };
    const submit = async () => {
      if (r.selected.length !== 2) return;
      const picked = r.selected.slice().sort((a, b) => a - b);
      const ans = r.current.ans;
      const correct = picked[0] === ans[0] && picked[1] === ans[1];
      r.responses.push({
        item: r.current,
        picked,
        correct,
        a: r.current.a,
        b: r.current.b,
        c: r.current.c,
      });
      r.seenRun.add(r.current.id);
      if (!state.vault.seenVocab.includes(r.current.id)) {
        state.vault.seenVocab.push(r.current.id);
      }
      if (r.responses.length >= r.total) {
        const res = eapEstimate(r.responses);
        r.result = res;
        r.done = true;
        const hits = r.responses.filter(x => x.correct).length;
        state.vault.sessions.push({
          test: "vocab",
          domain: "VCI",
          label: "Verbal Synonyms CAT",
          iq: res.iq,
          se: res.se,
          ci95: res.ci95,
          detail: `${hits}/${r.responses.length} correct (SE θ=${res.se.toFixed(2)})`,
          ts: Date.now(),
        });
        await saveVault();
      } else {
        r.current = selectNextAdaptiveItem(r.bank, r.seenRun, r.responses);
        r.selected = [];
      }
      render();
    };
    for (const btn of appRoot.querySelectorAll("[data-widx]")) {
      btn.onclick = () => toggle(parseInt(btn.dataset.widx, 10));
    }
    document.getElementById("vocab-submit").onclick = submit;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "5") { e.preventDefault(); toggle(parseInt(e.key, 10) - 1); }
      else if (e.key === "Enter" && r.selected.length === 2) { e.preventDefault(); submit(); }
    });
  }

  // --- MATRICES ---
  else if (r.type === "matrices") {
    const select = (idx) => { r.selected = idx; render(); };
    const submit = async () => {
      if (r.selected === null) return;
      const correct = r.selected === r.current.correctIndex;
      r.responses.push({
        item: r.current,
        picked: r.selected,
        correct,
        a: r.current.a,
        b: r.current.b,
        c: r.current.c,
      });
      if (r.responses.length >= r.total) {
        const res = eapEstimate(r.responses);
        r.result = res;
        r.done = true;
        const hits = r.responses.filter(x => x.correct).length;
        state.vault.sessions.push({
          test: "matrices",
          domain: "FRI",
          label: "Progressive Matrices CAT",
          iq: res.iq,
          se: res.se,
          ci95: res.ci95,
          detail: `${hits}/${r.responses.length} correct (SE θ=${res.se.toFixed(2)})`,
          ts: Date.now(),
        });
        await saveVault();
      } else {
        const est = eapEstimate(r.responses);
        const seed = (Date.now() ^ Math.floor(Math.random() * 1e9)) >>> 0;
        // Aim slightly above current theta for optimal 3PL information (c=0.125)
        r.current = generateMatrixItem(est.theta + 0.15, seed);
        r.selected = null;
      }
      render();
    };
    for (const btn of appRoot.querySelectorAll("[data-oidx]")) {
      btn.onclick = () => select(parseInt(btn.dataset.oidx, 10));
    }
    document.getElementById("mx-submit").onclick = submit;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "8") { e.preventDefault(); select(parseInt(e.key, 10) - 1); }
      else if (e.key === "Enter" && r.selected !== null) { e.preventDefault(); submit(); }
    });
  }

  // --- 3D ROTATION ---
  else if (r.type === "rotation") {
    const select = (idx) => { r.selected = idx; render(); };
    const submit = async () => {
      if (r.selected === null) return;
      const correct = r.selected === r.current.correctIndex;
      r.responses.push({
        item: r.current,
        picked: r.selected,
        correct,
        a: r.current.a,
        b: r.current.b,
        c: r.current.c,
      });
      if (r.responses.length >= r.total) {
        const res = eapEstimate(r.responses);
        r.result = res;
        r.done = true;
        const hits = r.responses.filter(x => x.correct).length;
        state.vault.sessions.push({
          test: "rotation",
          domain: "VSI",
          label: "3D Mental Rotation CAT",
          iq: res.iq,
          se: res.se,
          ci95: res.ci95,
          detail: `${hits}/${r.responses.length} correct (SE θ=${res.se.toFixed(2)})`,
          ts: Date.now(),
        });
        await saveVault();
      } else {
        const est = eapEstimate(r.responses);
        const seed = (Date.now() ^ Math.floor(Math.random() * 1e9)) >>> 0;
        r.current = generateRotationItem(est.theta + 0.25, seed);
        r.selected = null;
      }
      render();
    };
    for (const btn of appRoot.querySelectorAll("[data-oidx]")) {
      btn.onclick = () => select(parseInt(btn.dataset.oidx, 10));
    }
    document.getElementById("rot-submit").onclick = submit;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "4") { e.preventDefault(); select(parseInt(e.key, 10) - 1); }
      else if (e.key === "Enter" && r.selected !== null) { e.preventDefault(); submit(); }
    });
  }

  // --- WAIS-IV DIGIT SPAN ---
  else if (r.type === "digit_span") {
    const launchTrial = () => {
      const st = r.stages[r.stageIdx];
      const len = st.lengths[r.lenIdx];
      r.seq = generateDigitSequence(len, st.key);
      r.phase = "showing";
      r.showPos = 0;
      r.showBlank = false;
      render();

      const stepShow = (pos) => {
        if (!state.runner || state.runner !== r) return;
        r.showPos = pos;
        r.showBlank = false;
        render();
        const t1 = setTimeout(() => {
          if (!state.runner || state.runner !== r) return;
          r.showBlank = true;
          render();
          const t2 = setTimeout(() => {
            if (!state.runner || state.runner !== r) return;
            if (pos + 1 < r.seq.length) {
              stepShow(pos + 1);
            } else {
              r.phase = "input";
              render();
            }
          }, 220);
          r.timers.push(t2);
        }, 780);
        r.timers.push(t1);
      };
      stepShow(0);
    };

    if (r.phase === "intro") {
      document.getElementById("ds-begin-stage").onclick = launchTrial;
    } else if (r.phase === "input") {
      const form = document.getElementById("ds-form");
      const inp = document.getElementById("ds-input");
      if (inp) inp.focus();
      form.onsubmit = async (e) => {
        e.preventDefault();
        const st = r.stages[r.stageIdx];
        const len = st.lengths[r.lenIdx];
        const given = (inp.value || "").replace(/\D/g, "");
        const expected = expectedDigitAnswer(r.seq, st.key);
        const ok = given === expected;
        if (ok) {
          r.scores[st.key]++;
          r.trialHitsAtLen++;
          if (len > r.maxSpan[st.key]) r.maxSpan[st.key] = len;
        }
        r.phase = "feedback";
        r.lastFeedback = {
          ok,
          msg: ok ? "Moving to next trial..." : `Expected ${expected} (shown: ${r.seq.join(" ")})`,
        };
        render();

        const advance = async () => {
          if (!state.runner || state.runner !== r) return;
          if (r.trialIdx === 0) {
            r.trialIdx = 1;
            launchTrial();
            return;
          }
          // Finished both trials at this span length: check WAIS-IV discontinue rule (0/2)
          const discontinue = r.trialHitsAtLen === 0;
          r.trialIdx = 0;
          r.trialHitsAtLen = 0;
          if (!discontinue && r.lenIdx + 1 < st.lengths.length) {
            r.lenIdx++;
            launchTrial();
            return;
          }
          // Move to next stage or finish
          if (r.stageIdx + 1 < r.stages.length) {
            r.stageIdx++;
            r.lenIdx = 0;
            r.phase = "intro";
            render();
          } else {
            const rawTotal = r.scores.forward + r.scores.backward + r.scores.sequencing;
            const res = scoreDigitSpan(rawTotal, state.vault.ageBand);
            r.result = res;
            r.done = true;
            state.vault.sessions.push({
              test: "digit_span",
              domain: "WMI",
              label: "WAIS-IV Digit Span",
              iq: res.iq,
              se: res.se,
              ci95: res.ci95,
              detail: `Raw ${rawTotal}/48 (SS ${res.scaledScore}, F:${r.maxSpan.forward} B:${r.maxSpan.backward} S:${r.maxSpan.sequencing})`,
              ts: Date.now(),
            });
            await saveVault();
            render();
          }
        };
        r.timers.push(setTimeout(advance, ok ? 550 : 1200));
      };
    }
  }

  // --- WAIS-IV SYMBOL SEARCH ---
  else if (r.type === "symbol_search") {
    const answer = (saidMatch) => {
      const ok = saidMatch === r.row.hasMatch;
      if (r.phase === "practice") {
        r.practiceLeft--;
        r.lastFlash = ok ? "Correct warm-up!" : `Warm-up check: that row was ${r.row.hasMatch ? "MATCH" : "NO MATCH"}.`;
        r.row = generateSymbolSearchRow();
        if (r.practiceLeft <= 0) {
          r.phase = "active";
          r.lastFlash = "Timer started — 120 seconds! Work quickly and accurately.";
          const iv = setInterval(async () => {
            if (!state.runner || state.runner !== r || r.done) { clearInterval(iv); return; }
            r.secondsLeft--;
            if (r.secondsLeft <= 0) {
              clearInterval(iv);
              const res = scoreSymbolSearch(r.correct, r.incorrect, state.vault.ageBand);
              r.result = res;
              r.done = true;
              state.vault.sessions.push({
                test: "symbol_search",
                domain: "PSI",
                label: "WAIS-IV Symbol Search",
                iq: res.iq,
                se: res.se,
                ci95: res.ci95,
                detail: `Net ${res.raw} (${res.correct}✓ − ${res.incorrect}✗, SS ${res.scaledScore})`,
                ts: Date.now(),
              });
              await saveVault();
            }
            render();
          }, 1000);
          r.timers.push(iv);
        }
        render();
        return;
      }
      // Active timed sprint
      if (ok) r.correct++;
      else r.incorrect++;
      r.lastFlash = "";
      r.row = generateSymbolSearchRow();
      render();
    };

    document.getElementById("sym-yes").onclick = () => answer(true);
    document.getElementById("sym-no").onclick = () => answer(false);
    setKeyHandler((e) => {
      const k = e.key.toLowerCase();
      if (k === "y" || k === "1" || e.key === "ArrowLeft") { e.preventDefault(); answer(true); }
      else if (k === "n" || k === "2" || e.key === "ArrowRight") { e.preventDefault(); answer(false); }
    });
  }

  // --- BFAS-100 ---
  else if (r.type === "bfas") {
    const choose = async (val) => {
      const it = r.bank.items[r.idx];
      r.answers[it.id] = val;
      if (r.idx + 1 >= r.bank.items.length) {
        const scored = scoreBFAS(r.bank.items, r.answers, r.bank.norms);
        r.result = scored;
        r.done = true;
        state.vault.bfas = { ...scored, ts: Date.now() };
        state.vault.bfasHistory = [...(state.vault.bfasHistory || []), { ts: Date.now(), domains: scored.domains }];
        await saveVault();
      } else {
        r.idx++;
      }
      render();
    };
    const back = () => { if (r.idx > 0) { r.idx--; render(); } };
    for (const btn of appRoot.querySelectorAll("[data-likert]")) {
      btn.onclick = () => choose(parseInt(btn.dataset.likert, 10));
    }
    document.getElementById("likert-back").onclick = back;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "5") { e.preventDefault(); choose(parseInt(e.key, 10)); }
      else if (e.key === "Backspace") { e.preventDefault(); back(); }
    });
  }

  // --- CRT-7 ---
  else if (r.type === "crt") {
    const form = document.getElementById("crt-form");
    const inp = document.getElementById("crt-input");
    if (inp) inp.focus();
    form.onsubmit = async (e) => {
      e.preventDefault();
      const val = parseFloat(inp.value);
      if (!Number.isFinite(val)) return;
      const item = r.items[r.idx];
      const correct = Math.abs(val - item.answer) < 1e-6;
      const hitLure = Math.abs(val - item.lure) < 1e-6;
      r.answers.push({ item, given: val, correct, hitLure });
      if (r.idx + 1 >= r.items.length) {
        const score = r.answers.filter(a => a.correct).length;
        const lures = r.answers.filter(a => a.hitLure).length;
        r.result = { score, lures };
        r.done = true;
        state.vault.crt = { score, lures, ts: Date.now() };
        await saveVault();
      } else {
        r.idx++;
      }
      render();
    };
  }

  // --- AOT-13 ---
  else if (r.type === "aot") {
    const choose = async (val) => {
      const it = r.bank.aot_items[r.idx];
      r.answers[it.id] = val;
      if (r.idx + 1 >= r.bank.aot_items.length) {
        const res = scoreAOT(r.bank.aot_items, r.answers, r.bank.aot_norms);
        r.result = res;
        r.done = true;
        state.vault.aot = { ...res, ts: Date.now() };
        await saveVault();
      } else {
        r.idx++;
      }
      render();
    };
    const back = () => { if (r.idx > 0) { r.idx--; render(); } };
    for (const btn of appRoot.querySelectorAll("[data-likert]")) {
      btn.onclick = () => choose(parseInt(btn.dataset.likert, 10));
    }
    document.getElementById("likert-back").onclick = back;
    setKeyHandler((e) => {
      if (e.key >= "1" && e.key <= "5") { e.preventDefault(); choose(parseInt(e.key, 10)); }
      else if (e.key === "Backspace") { e.preventDefault(); back(); }
    });
  }
}

// Boot
render();
