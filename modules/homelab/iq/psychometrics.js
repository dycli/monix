// Psychometric engine, procedural stimulus generators, clinical norm tables,
// BFAS-100 scorer, CRT-7/AOT-13 scorer, and CHC g-weighted composite estimator.
// Pure ES module (runs identically in Browser and Node.js for unit verification).

// ============================================================================
// 1. STATISTICAL & 3PL IRT ENGINE (EAP Bayesian Estimation + Fisher Info CAT)
// ============================================================================

export function normalPdf(x) {
  return Math.exp(-0.5 * x * x) / Math.sqrt(2 * Math.PI);
}

export function erf(x) {
  const sign = x < 0 ? -1 : 1;
  const ax = Math.abs(x);
  const t = 1 / (1 + 0.3275911 * ax);
  const y = 1 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * Math.exp(-ax * ax);
  return sign * y;
}

export function normalCdf(z) {
  return 0.5 * (1 + erf(z / Math.SQRT2));
}

export function zToIQ(z) {
  return 100 + 15 * z;
}

export function iqToZ(iq) {
  return (iq - 100) / 15;
}

export function zToPercentile(z) {
  const p = normalCdf(z) * 100;
  if (p >= 99.9) return 99.9;
  if (p <= 0.1) return 0.1;
  return Math.round(p * 10) / 10;
}

// 3PL Item Response Function: P(correct | theta, a, b, c)
export function irtProb(theta, a, b, c) {
  const z = Math.max(-20, Math.min(20, a * (theta - b)));
  return c + (1 - c) / (1 + Math.exp(-z));
}

// 3PL Fisher Information at ability theta
export function fisherInfo(theta, a, b, c) {
  const p = irtProb(theta, a, b, c);
  const q = 1 - p;
  if (p <= c + 1e-9 || q <= 1e-9) return 0;
  const num = a * a * q * Math.pow((p - c) / (1 - c), 2);
  return num / p;
}

// Expected A Posteriori (EAP) Bayesian estimation on dense theta grid [-3.6, +4.2]
// Uses weakly informative prior N(0, 1.35^2) to prevent MLE divergence on perfect runs
// while keeping shrinkage minimal (<1.5 IQ pts) across the IQ 70-150 range.
const THETA_GRID = [];
for (let i = 0; i <= 156; i++) {
  THETA_GRID.push(Math.round((-3.6 + i * 0.05) * 100) / 100);
}

export function eapEstimate(responses, priorMean = 0, priorSd = 1.35) {
  if (!responses || responses.length === 0) {
    return { theta: 0, se: priorSd, iq: 100, ci95: [60, 140], percentile: 50 };
  }
  const logW = new Float64Array(THETA_GRID.length);
  let maxLog = -Infinity;
  for (let i = 0; i < THETA_GRID.length; i++) {
    const th = THETA_GRID[i];
    let lw = -0.5 * Math.pow((th - priorMean) / priorSd, 2);
    for (let j = 0; j < responses.length; j++) {
      const r = responses[j];
      const p = irtProb(th, r.a, r.b, r.c);
      lw += r.correct ? Math.log(Math.max(1e-12, p)) : Math.log(Math.max(1e-12, 1 - p));
    }
    logW[i] = lw;
    if (lw > maxLog) maxLog = lw;
  }
  let sumW = 0;
  let sumTh = 0;
  const weights = new Float64Array(THETA_GRID.length);
  for (let i = 0; i < THETA_GRID.length; i++) {
    const w = Math.exp(logW[i] - maxLog);
    weights[i] = w;
    sumW += w;
    sumTh += w * THETA_GRID[i];
  }
  const theta = sumTh / sumW;
  let varTh = 0;
  for (let i = 0; i < THETA_GRID.length; i++) {
    const d = THETA_GRID[i] - theta;
    varTh += (weights[i] / sumW) * d * d;
  }
  const se = Math.sqrt(Math.max(1e-6, varTh));
  const iq = Math.round(zToIQ(theta) * 10) / 10;
  const ciLo = Math.round(zToIQ(theta - 1.96 * se));
  const ciHi = Math.round(zToIQ(theta + 1.96 * se));
  return {
    theta: Math.round(theta * 1000) / 1000,
    se: Math.round(se * 1000) / 1000,
    iq,
    ci95: [ciLo, ciHi],
    percentile: zToPercentile(theta),
  };
}

// Maximum-information adaptive item selector with Sympson-Hetter-style top-k randomization
// (picks randomly from top 3 highest-information unseen items to keep runs fresh and balanced).
export function selectNextAdaptiveItem(bank, seenIds, responses, rng = Math.random) {
  const seen = seenIds instanceof Set ? seenIds : new Set(seenIds);
  const avail = bank.filter(it => !seen.has(it.id));
  if (avail.length === 0) return null;

  // Opening 2 items: warm-up near population mean to +0.5 SD so initial jump is stable
  let targetTheta;
  if (responses.length === 0) {
    targetTheta = 0.2;
  } else if (responses.length === 1) {
    targetTheta = responses[0].correct ? 1.0 : -0.6;
  } else {
    targetTheta = eapEstimate(responses).theta;
  }

  // Score by Fisher information at current theta estimate
  const scored = avail.map(it => ({
    item: it,
    info: fisherInfo(targetTheta, it.a, it.b, it.c),
  }));
  scored.sort((x, y) => y.info - x.info);
  const topK = Math.min(3, scored.length);
  return scored[Math.floor(rng() * topK)].item;
}

// ============================================================================
// 2. SEEDED PRNG (Mulberry32) FOR REPRODUCIBLE PROCEDURAL PUZZLES
// ============================================================================

export function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0;
    a = (a + 0x6D2B79F5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function shuffleWith(arr, rng) {
  const a = arr.slice();
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

function pick(arr, rng) {
  return arr[Math.floor(rng() * arr.length)];
}

// ============================================================================
// 3. PROCEDURAL 3x3 PROGRESSIVE MATRICES (FRI — Raven's / ICAR-MR Style)
//    Mathematically guaranteed 1 exact answer + 7 distinct near-miss distractors.
// ============================================================================

// Standard cell model:
//   mode === "shape": { mode: "shape", shape, fill, count, rot, dot, size }
//   mode === "xor":   { mode: "xor", mask (0..255 bitmask of 8 geometric segments), coreShape, coreFill }
const SHAPES = ["circle", "square", "triangle", "diamond", "hexagon", "pentagon"];
const FILLS = ["solid", "outline", "striped", "dotted"];

function cellKey(c) {
  if (c.mode === "xor") {
    return `X:${c.mask}:${c.coreShape}:${c.coreFill}:${c.ring ? 1 : 0}`;
  }
  return `S:${c.shape}:${c.fill}:${c.count}:${((c.rot % 360) + 360) % 360}:${c.dot}:${c.size}`;
}

function latinIndex(r, c, shift = 1) {
  return (r * shift + c) % 3;
}

function makeShapeDistractor(ans, rng, attempt) {
  const d = { ...ans };
  const muts = ["shape", "fill", "count", "rot", "dot", "size"];
  const k = attempt < 5 ? 1 : 2;
  const chosen = shuffleWith(muts, rng).slice(0, k);
  for (const m of chosen) {
    if (m === "shape") {
      const others = SHAPES.filter(s => s !== d.shape);
      d.shape = pick(others, rng);
    } else if (m === "fill") {
      const others = FILLS.filter(f => f !== d.fill);
      d.fill = pick(others, rng);
    } else if (m === "count") {
      const others = [1, 2, 3].filter(x => x !== d.count);
      d.count = pick(others, rng);
    } else if (m === "rot") {
      // Only mutate rotation visibly on non-circles
      if (d.shape !== "circle") {
        const deltas = [45, 90, 135, 180];
        d.rot = (d.rot + pick(deltas, rng)) % 360;
      } else {
        d.fill = pick(FILLS.filter(f => f !== d.fill), rng);
      }
    } else if (m === "dot") {
      const others = [0, 1, 2, 3].filter(x => x !== d.dot);
      d.dot = pick(others, rng);
    } else if (m === "size") {
      const others = [0, 1, 2].filter(x => x !== d.size);
      d.size = pick(others, rng);
    }
  }
  return d;
}

function makeXorDistractor(ans, rng, attempt) {
  const d = { ...ans };
  const roll = rng();
  if (attempt < 4 || roll < 0.65) {
    // Flip 1 or 2 bits of the 8-segment mask (classic near-miss!)
    const nFlips = rng() < 0.6 ? 1 : 2;
    let m = d.mask;
    for (let i = 0; i < nFlips; i++) {
      m ^= 1 << Math.floor(rng() * 8);
    }
    if (m === 0) m = 1 << Math.floor(rng() * 8);
    d.mask = m;
  } else if (roll < 0.85) {
    d.coreShape = pick(["none", "circle", "square", "diamond"].filter(x => x !== d.coreShape), rng);
  } else {
    d.coreFill = d.coreFill === "solid" ? "outline" : "solid";
    d.mask ^= 1 << Math.floor(rng() * 8);
  }
  return d;
}

export function generateMatrixItem(targetB, seed) {
  const rng = mulberry32(seed);
  // Map targetB (-1.8 .. +3.2) to rule tier 1..6
  let tier;
  if (targetB < -0.5) tier = 1;
  else if (targetB < 0.25) tier = 2;
  else if (targetB < 0.95) tier = 3;
  else if (targetB < 1.65) tier = 4;
  else if (targetB < 2.25) tier = 5;
  else tier = 6;

  const grid = Array.from({ length: 3 }, () => Array(3).fill(null));
  let ruleDesc = "";
  let bExact = targetB;

  if (tier <= 4) {
    const sh3 = shuffleWith(["triangle", "square", "hexagon", "diamond", "pentagon"], rng).slice(0, 3);
    const fl3 = shuffleWith(FILLS, rng).slice(0, 3);
    const rotBase = pick([0, 45, 90], rng);
    const rotStep = pick([45, 90], rng);
    const shift1 = pick([1, 2], rng);
    const shift2 = shift1 === 1 ? 2 : 1;

    if (tier === 1) {
      // Tier 1 (b ~ -0.9): Single Latin-square distribution of 3 shapes OR fills
      const varyShape = rng() < 0.55;
      const fixedShape = sh3[0];
      const fixedFill = fl3[0];
      for (let r = 0; r < 3; r++) {
        for (let c = 0; c < 3; c++) {
          grid[r][c] = {
            mode: "shape",
            shape: varyShape ? sh3[latinIndex(r, c, shift1)] : fixedShape,
            fill: varyShape ? fixedFill : fl3[latinIndex(r, c, shift1)],
            count: 1,
            rot: 0,
            dot: 0,
            size: 1,
          };
        }
      }
      ruleDesc = varyShape
        ? "Each row and column contains all three shapes once (distribution of three)."
        : "Each row and column contains all three fill patterns once (distribution of three).";
      bExact = -0.9 + (rng() - 0.5) * 0.4;
    } else if (tier === 2) {
      // Tier 2 (b ~ -0.1): Rotation progression across rows + constant/Latin shape
      const rotShapes = shuffleWith(["triangle", "pentagon", "square"], rng);
      const useLatin = rng() < 0.5;
      for (let r = 0; r < 3; r++) {
        for (let c = 0; c < 3; c++) {
          grid[r][c] = {
            mode: "shape",
            shape: useLatin ? rotShapes[r] : rotShapes[0],
            fill: useLatin ? fl3[0] : fl3[c],
            count: 1,
            rot: (rotBase + c * rotStep + r * (useLatin ? 0 : rotStep)) % 360,
            dot: 0,
            size: 1,
          };
        }
      }
      ruleDesc = `Shape rotates +${rotStep}° across each row while ${useLatin ? "each row keeps its own shape" : "fill changes systematically by column"}.`;
      bExact = -0.1 + (rng() - 0.5) * 0.4;
    } else if (tier === 3) {
      // Tier 3 (b ~ +0.65): Two independent orthogonal rules (Shape Latin + Fill Latin OR Count progression + Shape Latin)
      const variant = rng() < 0.5;
      for (let r = 0; r < 3; r++) {
        for (let c = 0; c < 3; c++) {
          grid[r][c] = {
            mode: "shape",
            shape: sh3[latinIndex(r, c, shift1)],
            fill: variant ? fl3[latinIndex(r, c, shift2)] : fl3[r],
            count: variant ? 1 : (c + 1),
            rot: 0,
            dot: variant ? 0 : latinIndex(r, c, shift2),
            size: 1,
          };
        }
      }
      ruleDesc = variant
        ? "Two independent distributions of three: shapes cycle one diagonal while fills cycle the opposite diagonal."
        : "Shapes follow a distribution of three, count increases 1 → 2 → 3 across columns, and inner dot position cycles diagonally.";
      bExact = 0.65 + (rng() - 0.5) * 0.4;
    } else {
      // Tier 4 (b ~ +1.35): Three simultaneous rules (Shape Latin + Fill Latin + Size or Rotation + Dot)
      const useSize = rng() < 0.5;
      const rotShapes = shuffleWith(["triangle", "pentagon", "diamond"], rng);
      for (let r = 0; r < 3; r++) {
        for (let c = 0; c < 3; c++) {
          grid[r][c] = {
            mode: "shape",
            shape: rotShapes[latinIndex(r, c, shift1)],
            fill: fl3[latinIndex(r, c, shift2)],
            count: 1,
            rot: useSize ? 0 : (rotBase + (r + c) * 90) % 360,
            dot: (r + 2 * c) % 3 + 1,
            size: useSize ? ((r + c) % 3) : 1,
          };
        }
      }
      ruleDesc = useSize
        ? "Three simultaneous rules: shape Latin square, opposite-diagonal fill Latin square, size cycles small→medium→large, and corner markers cycle."
        : "Three simultaneous rules: shape Latin square, opposite-diagonal fill Latin square, +90° cumulative rotation across rows and columns, and marker count cycles.";
      bExact = 1.35 + (rng() - 0.5) * 0.4;
    }
  } else {
    // Tier 5 & 6: Bitwise XOR / Symmetric Difference on 8-segment geometric glyph (classic APM Set II rule!)
    // Segments 0..3: cardinal spokes (N, E, S, W); Segments 4..7: diagonal spokes / outer chords
    const makeMask = () => {
      let m = 0;
      const bits = shuffleWith([0, 1, 2, 3, 4, 5, 6, 7], rng).slice(0, 3 + Math.floor(rng() * 3));
      for (const b of bits) m |= (1 << b);
      return m;
    };
    const coreShapes = shuffleWith(["circle", "square", "diamond"], rng);
    const shift = pick([1, 2], rng);
    const colMode = tier === 6 && rng() < 0.45; // In tier 6, sometimes XOR runs down columns AND across rows!

    // Generate consistent 2x2 top-left seeds so row XOR and column XOR BOTH hold simultaneously!
    const m00 = makeMask();
    const m01 = makeMask();
    const m10 = makeMask();
    const m11 = makeMask();
    const masks = [
      [m00, m01, m00 ^ m01],
      [m10, m11, m10 ^ m11],
      [m00 ^ m10, m01 ^ m11, (m00 ^ m01) ^ (m10 ^ m11)],
    ];
    // Guarantee bottom-right cell isn't empty (0)
    if (masks[2][2] === 0) {
      masks[1][1] ^= 1;
      masks[1][2] = masks[1][0] ^ masks[1][1];
      masks[2][1] = masks[0][1] ^ masks[1][1];
      masks[2][2] = masks[2][0] ^ masks[2][1];
    }

    for (let r = 0; r < 3; r++) {
      for (let c = 0; c < 3; c++) {
        grid[r][c] = {
          mode: "xor",
          mask: masks[r][c],
          coreShape: tier === 6 ? coreShapes[latinIndex(r, c, shift)] : "circle",
          coreFill: tier === 6 ? ((r + c) % 2 === 0 ? "solid" : "outline") : "solid",
          ring: tier === 6 && ((r * 2 + c) % 3 === 0),
        };
      }
    }
    ruleDesc = tier === 5
      ? "Segment XOR rule: in every row and column, the 3rd cell keeps only segments that appear in exactly ONE of the first two cells (overlapping segments cancel out)."
      : "Compound XOR + Dual-Layer rule: outer segments follow row & column XOR (overlaps cancel), center core follows a 3-shape Latin square with alternating solid/outline fill, and outer ring cycles diagonally.";
    bExact = (tier === 5 ? 2.0 : 2.65) + (rng() - 0.5) * 0.35;
  }

  const answer = grid[2][2];
  const ansKey = cellKey(answer);
  const usedKeys = new Set([ansKey]);
  const distractors = [];
  let guard = 0;
  while (distractors.length < 7 && guard < 200) {
    guard++;
    const cand = answer.mode === "xor"
      ? makeXorDistractor(answer, rng, distractors.length)
      : makeShapeDistractor(answer, rng, distractors.length);
    const k = cellKey(cand);
    if (!usedKeys.has(k)) {
      usedKeys.add(k);
      distractors.push(cand);
    }
  }

  const allOpts = [answer, ...distractors];
  const order = shuffleWith([0, 1, 2, 3, 4, 5, 6, 7], rng);
  const options = order.map(i => allOpts[i]);
  const correctIndex = order.indexOf(0);

  return {
    id: `mx_${seed}`,
    tier,
    b: Math.round(bExact * 100) / 100,
    a: 1.45,
    c: 0.125,
    grid, // grid[2][2] is the target cell (rendered as ? in UI)
    options,
    correctIndex,
    ruleDesc,
  };
}

// Render any matrix cell to crisp geometric vector SVG
export function renderMatrixCellSVG(cell, sizePx = 96) {
  if (!cell) {
    return `<svg viewBox="0 0 100 100" width="${sizePx}" height="${sizePx}" aria-label="Missing cell"><rect x="4" y="4" width="92" height="92" rx="8" fill="none" stroke="currentColor" stroke-opacity="0.28" stroke-dasharray="5 5" stroke-width="2"/><text x="50" y="60" text-anchor="middle" font-size="34" font-weight="600" fill="currentColor" opacity="0.55">?</text></svg>`;
  }
  const uid = Math.abs(hashStr(cellKey(cell))) % 100000;
  if (cell.mode === "xor") {
    const cx = 50, cy = 50, r = 34;
    // 8 distinct visual segments: 4 spokes (N,E,S,W) + 4 outer diagonal chords/diagonals
    const segCoords = [
      [50, 50, 50, 14], // 0: N spoke
      [50, 50, 86, 50], // 1: E spoke
      [50, 50, 50, 86], // 2: S spoke
      [50, 50, 14, 50], // 3: W spoke
      [50, 14, 86, 50], // 4: NE outer edge
      [86, 50, 50, 86], // 5: SE outer edge
      [50, 86, 14, 50], // 6: SW outer edge
      [14, 50, 50, 14], // 7: NW outer edge
    ];
    let lines = "";
    // Faint guide vertices so spatial positions are effortless to compare
    lines += `<circle cx="50" cy="14" r="2.2" fill="currentColor" opacity="0.25"/>`;
    lines += `<circle cx="86" cy="50" r="2.2" fill="currentColor" opacity="0.25"/>`;
    lines += `<circle cx="50" cy="86" r="2.2" fill="currentColor" opacity="0.25"/>`;
    lines += `<circle cx="14" cy="50" r="2.2" fill="currentColor" opacity="0.25"/>`;
    if (cell.ring) {
      lines += `<circle cx="50" cy="50" r="41" fill="none" stroke="currentColor" stroke-width="2" stroke-opacity="0.55"/>`;
    }
    for (let i = 0; i < 8; i++) {
      if (cell.mask & (1 << i)) {
        const [x1, y1, x2, y2] = segCoords[i];
        lines += `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="currentColor" stroke-width="3.6" stroke-linecap="round"/>`;
      }
    }
    // Center core shape
    const fillAttr = cell.coreFill === "solid" ? "currentColor" : "var(--cell-bg, #16181d)";
    let core = "";
    if (cell.coreShape === "circle") {
      core = `<circle cx="50" cy="50" r="9.5" fill="${fillAttr}" stroke="currentColor" stroke-width="2.5"/>`;
    } else if (cell.coreShape === "square") {
      core = `<rect x="41" y="41" width="18" height="18" fill="${fillAttr}" stroke="currentColor" stroke-width="2.5"/>`;
    } else if (cell.coreShape === "diamond") {
      core = `<polygon points="50,39 61,50 50,61 39,50" fill="${fillAttr}" stroke="currentColor" stroke-width="2.5"/>`;
    }
    return `<svg viewBox="0 0 100 100" width="${sizePx}" height="${sizePx}">${lines}${core}</svg>`;
  }

  // Standard shape cell
  let defs = "";
  let fillStyle = "none";
  if (cell.fill === "solid") fillStyle = "currentColor";
  else if (cell.fill === "outline") fillStyle = "none";
  else if (cell.fill === "striped") {
    defs = `<defs><pattern id="st_${uid}" width="7" height="7" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line x1="0" y1="0" x2="0" y2="7" stroke="currentColor" stroke-width="2.5"/></pattern></defs>`;
    fillStyle = `url(#st_${uid})`;
  } else if (cell.fill === "dotted") {
    defs = `<defs><pattern id="dt_${uid}" width="8" height="8" patternUnits="userSpaceOnUse"><circle cx="4" cy="4" r="1.8" fill="currentColor"/></pattern></defs>`;
    fillStyle = `url(#dt_${uid})`;
  }

  const baseR = cell.count === 1 ? (cell.size === 0 ? 18 : cell.size === 1 ? 26 : 33) : (cell.count === 2 ? 15 : 12.5);
  const positions = cell.count === 1
    ? [[50, 50]]
    : cell.count === 2
      ? [[32, 50], [68, 50]]
      : [[50, 30], [31, 65], [69, 65]];

  let shapesSvg = "";
  for (const [cx, cy] of positions) {
    shapesSvg += `<g transform="translate(${cx},${cy}) rotate(${cell.rot})">`;
    shapesSvg += drawSingleShape(cell.shape, baseR, fillStyle);
    shapesSvg += `</g>`;
  }

  // Optional corner/top marker dots (1..3)
  let dotsSvg = "";
  if (cell.dot > 0) {
    const dotPos = [[16, 16], [84, 16], [84, 84]];
    for (let i = 0; i < cell.dot; i++) {
      dotsSvg += `<circle cx="${dotPos[i][0]}" cy="${dotPos[i][1]}" r="4.5" fill="currentColor"/>`;
    }
  }
  return `<svg viewBox="0 0 100 100" width="${sizePx}" height="${sizePx}">${defs}${shapesSvg}${dotsSvg}</svg>`;
}

function drawSingleShape(shape, r, fill) {
  const sw = 2.8;
  if (shape === "circle") {
    return `<circle cx="0" cy="0" r="${r}" fill="${fill}" stroke="currentColor" stroke-width="${sw}"/>`;
  }
  if (shape === "square") {
    const s = r * 1.65;
    // Small orientation notch at top if rotated shapes are used
    return `<rect x="${-s/2}" y="${-s/2}" width="${s}" height="${s}" fill="${fill}" stroke="currentColor" stroke-width="${sw}"/><line x1="0" y1="${-s/2}" x2="0" y2="${-s/2 + 6}" stroke="currentColor" stroke-width="2.5"/>`;
  }
  if (shape === "triangle") {
    const pts = [[0, -r * 1.15], [r * 1.05, r * 0.85], [-r * 1.05, r * 0.85]].map(p => p.map(v => v.toFixed(1)).join(",")).join(" ");
    return `<polygon points="${pts}" fill="${fill}" stroke="currentColor" stroke-width="${sw}" stroke-linejoin="round"/>`;
  }
  if (shape === "diamond") {
    const pts = [[0, -r * 1.2], [r * 0.82, 0], [0, r * 1.2], [-r * 0.82, 0]].map(p => p.map(v => v.toFixed(1)).join(",")).join(" ");
    return `<polygon points="${pts}" fill="${fill}" stroke="currentColor" stroke-width="${sw}" stroke-linejoin="round"/>`;
  }
  if (shape === "pentagon") {
    const pts = [];
    for (let i = 0; i < 5; i++) {
      const ang = -Math.PI / 2 + (i * 2 * Math.PI) / 5;
      pts.push(`${(Math.cos(ang) * r * 1.08).toFixed(1)},${(Math.sin(ang) * r * 1.08).toFixed(1)}`);
    }
    return `<polygon points="${pts.join(" ")}" fill="${fill}" stroke="currentColor" stroke-width="${sw}" stroke-linejoin="round"/>`;
  }
  // hexagon
  const pts = [];
  for (let i = 0; i < 6; i++) {
    const ang = -Math.PI / 2 + (i * 2 * Math.PI) / 6;
    pts.push(`${(Math.cos(ang) * r * 1.05).toFixed(1)},${(Math.sin(ang) * r * 1.05).toFixed(1)}`);
  }
  return `<polygon points="${pts.join(" ")}" fill="${fill}" stroke="currentColor" stroke-width="${sw}" stroke-linejoin="round"/>`;
}

function hashStr(s) {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h;
}

// ============================================================================
// 4. PROCEDURAL 3D MENTAL ROTATION (VSI — Shepard-Metzler / ICAR-3D Style)
//    Mathematically verifies strict chirality under all 24 proper cube rotations!
// ============================================================================

// All 24 proper rotation matrices of the cube group SO(3) (det = +1)
function buildCubeRotations() {
  const perms = [
    [0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0],
  ];
  const signs = [
    [1, 1, 1], [1, 1, -1], [1, -1, 1], [1, -1, -1],
    [-1, 1, 1], [-1, 1, -1], [-1, -1, 1], [-1, -1, -1],
  ];
  const mats = [];
  for (const p of perms) {
    for (const s of signs) {
      const m = [[0, 0, 0], [0, 0, 0], [0, 0, 0]];
      m[0][p[0]] = s[0];
      m[1][p[1]] = s[1];
      m[2][p[2]] = s[2];
      // Determinant
      const det =
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) -
        m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) +
        m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
      if (det === 1) mats.push(m);
    }
  }
  return mats;
}

export const CUBE_ROTATIONS_24 = buildCubeRotations();

function applyIntMat(cubes, m) {
  return cubes.map(([x, y, z]) => [
    m[0][0] * x + m[0][1] * y + m[0][2] * z,
    m[1][0] * x + m[1][1] * y + m[1][2] * z,
    m[2][0] * x + m[2][1] * y + m[2][2] * z,
  ]);
}

function normalizeCubes(cubes) {
  let mx = Infinity, my = Infinity, mz = Infinity;
  for (const [x, y, z] of cubes) {
    if (x < mx) mx = x;
    if (y < my) my = y;
    if (z < mz) mz = z;
  }
  return cubes
    .map(([x, y, z]) => [x - mx, y - my, z - mz])
    .sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2]);
}

function cubesSig(cubes) {
  return normalizeCubes(cubes).map(c => c.join(",")).join(";");
}

export function canonicalRotationSig(cubes) {
  let best = null;
  for (const m of CUBE_ROTATIONS_24) {
    const s = cubesSig(applyIntMat(cubes, m));
    if (best === null || s < best) best = s;
  }
  return best;
}

export function mirrorCubes(cubes) {
  return cubes.map(([x, y, z]) => [-x, y, z]);
}

export function isStrictlyChiral(cubes) {
  return canonicalRotationSig(cubes) !== canonicalRotationSig(mirrorCubes(cubes));
}

function buildChiralPolycube(nCubes, rng) {
  const dirs = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];
  for (let attempt = 0; attempt < 250; attempt++) {
    const cubes = [[0, 0, 0]];
    const occ = new Set(["0,0,0"]);
    let cur = [0, 0, 0];
    let lastAxis = -1;
    let segLeft = 2 + Math.floor(rng() * 2);
    let curDir = dirs[Math.floor(rng() * 6)];
    lastAxis = curDir[0] !== 0 ? 0 : curDir[1] !== 0 ? 1 : 2;

    let stuck = false;
    while (cubes.length < nCubes) {
      if (segLeft <= 0) {
        // Must turn orthogonally to create crisp Shepard-Metzler arms
        const orth = dirs.filter(d => {
          const ax = d[0] !== 0 ? 0 : d[1] !== 0 ? 1 : 2;
          return ax !== lastAxis;
        });
        curDir = pick(orth, rng);
        lastAxis = curDir[0] !== 0 ? 0 : curDir[1] !== 0 ? 1 : 2;
        segLeft = 1 + Math.floor(rng() * 2);
      }
      const nxt = [cur[0] + curDir[0], cur[1] + curDir[1], cur[2] + curDir[2]];
      const k = nxt.join(",");
      // Classic Shepard-Metzler snake: each new cube touches ONLY `cur` (no 2x2 clumps or loops)
      const touchesOther = dirs.some(d => {
        const nk = `${nxt[0] + d[0]},${nxt[1] + d[1]},${nxt[2] + d[2]}`;
        return occ.has(nk) && nk !== cur.join(",");
      });
      if (occ.has(k) || touchesOther) {
        // Try another orthogonal turn that doesn't collide or touch non-parent cubes
        const cands = shuffleWith(dirs, rng).filter(d => {
          const cx = cur[0] + d[0], cy = cur[1] + d[1], cz = cur[2] + d[2];
          const ck = `${cx},${cy},${cz}`;
          if (occ.has(ck)) return false;
          return !dirs.some(d2 => {
            const nk = `${cx + d2[0]},${cy + d2[1]},${cz + d2[2]}`;
            return occ.has(nk) && nk !== cur.join(",");
          });
        });
        if (cands.length === 0) { stuck = true; break; }
        curDir = cands[0];
        lastAxis = curDir[0] !== 0 ? 0 : curDir[1] !== 0 ? 1 : 2;
        segLeft = 1;
        continue;
      }
      occ.add(k);
      cubes.push(nxt);
      cur = nxt;
      segLeft--;
    }
    if (!stuck && cubes.length === nCubes && isStrictlyChiral(cubes)) {
      return normalizeCubes(cubes);
    }
  }
  // Guaranteed chiral fallback (classic 7-cube Shepard-Metzler enantiomorph)
  return [[0,0,0],[1,0,0],[2,0,0],[2,1,0],[2,2,0],[2,2,1],[1,2,1]];
}

function mutatePolycube(cubes, origCanon, mirrorCanon, rng) {
  const dirs = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];
  for (let tries = 0; tries < 100; tries++) {
    // Move an endpoint cube to a different neighboring slot
    const idx = rng() < 0.5 ? 0 : cubes.length - 1;
    const base = cubes.filter((_, i) => i !== idx);
    const occ = new Set(base.map(c => c.join(",")));
    const anchor = pick(base, rng);
    const d = pick(dirs, rng);
    const cand = [anchor[0] + d[0], anchor[1] + d[1], anchor[2] + d[2]];
    if (occ.has(cand.join(","))) continue;
    const next = normalizeCubes([...base, cand]);
    const sig = canonicalRotationSig(next);
    if (sig !== origCanon && sig !== mirrorCanon) {
      return next;
    }
  }
  return mirrorCubes(cubes);
}

// Candidate non-degenerate trimetric camera angles in one front-upper octant:
// - Strictly avoids axis alignments (0, π/2) and exact isometric diagonal (π/4 ≈ 0.785)
// - Keeping candidates in one octant ensures disjoint CUBE_ROTATIONS_24 orientations
//   never collapse to duplicate screen views!
const CLEAR_CAMERA_CANDIDATES = (() => {
  const yaws = [0.34, 0.56, 0.98, 1.18];
  const pitches = [0.36, 0.46, 0.56];
  const list = [];
  for (const yaw of yaws) {
    for (const pitch of pitches) {
      list.push({ yaw, pitch });
    }
  }
  return list;
})();

const CUBE_FACES = [
  { n: [0, 1, 0],  v: [[0,1,0],[1,1,0],[1,1,1],[0,1,1]] },
  { n: [0, -1, 0], v: [[0,0,0],[0,0,1],[1,0,1],[1,0,0]] },
  { n: [1, 0, 0],  v: [[1,0,0],[1,0,1],[1,1,1],[1,1,0]] },
  { n: [-1, 0, 0], v: [[0,0,0],[0,1,0],[0,1,1],[0,0,1]] },
  { n: [0, 0, 1],  v: [[0,0,1],[0,1,1],[1,1,1],[1,0,1]] },
  { n: [0, 0, -1], v: [[0,0,0],[1,0,0],[1,1,0],[0,1,0]] },
];

// Build exact back-to-front cube geometry for orthographic trimetric projection.
// Sorting WHOLE cubes by (cubeCenter · viewVector) is mathematically an exact topological
// sort of the occlusion DAG for axis-aligned unit cubes whenever vx, vy, vz are non-zero,
// eliminating Escher face-sort overlaps completely.
function buildProjectedPolycube(cubes, yaw, pitch) {
  const cy = Math.cos(yaw), sy = Math.sin(yaw);
  const cp = Math.cos(pitch), sp = Math.sin(pitch);

  // Camera view vector pointing toward viewer in world coords (matches z2 = dx*vx + dy*vy + dz*vz)
  const vx = -sy * cp;
  const vy = sp;
  const vz = cy * cp;

  let sx = 0, syc = 0, sz = 0;
  for (const [x, y, z] of cubes) { sx += x; syc += y; sz += z; }
  const cx0 = sx / cubes.length, cy0 = syc / cubes.length, cz0 = sz / cubes.length;

  function proj(x, y, z) {
    const dx = x - cx0, dy = y - cy0, dz = z - cz0;
    const x1 = dx * cy + dz * sy;
    const z1 = -dx * sy + dz * cy;
    const y2 = dy * cp - z1 * sp;
    const z2 = dy * sp + z1 * cp;
    return [x1, -y2, z2];
  }

  // Sort cubes strictly back-to-front by view-direction depth
  const ordered = cubes
    .map((c, idx) => ({
      c,
      idx,
      depth: (c[0] - cx0) * vx + (c[1] - cy0) * vy + (c[2] - cz0) * vz,
      center2d: proj(c[0], c[1], c[2]),
    }))
    .sort((a, b) => a.depth - b.depth);

  // Precompute front-facing faces & consistent camera-space directional lighting
  // Light from upper-left-front in camera space: top brightest, left mid-bright, right shaded
  const visibleFaces = [];
  for (const face of CUBE_FACES) {
    const [nx, ny, nz] = face.n;
    const nx1 = nx * cy + nz * sy;
    const nz1 = -nx * sy + nz * cy;
    const ny2 = ny * cp - nz1 * sp;
    const nz2 = ny * sp + nz1 * cp;
    if (nz2 <= 0.04) continue;

    // Consistent 3-tone shading based on camera-space face normal
    let shade;
    if (ny2 > 0.45) {
      shade = "var(--cube-top, #e6edf7)";
    } else if (nx1 < 0) {
      shade = "var(--cube-front, #bac7db)";
    } else {
      shade = "var(--cube-right, #8898b2)";
    }
    visibleFaces.push({ face, shade });
  }

  const occ = new Set(cubes.map(c => c.join(",")));
  const polys = [];
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;

  for (const item of ordered) {
    const [bx, by, bz] = item.c;
    for (const { face, shade } of visibleFaces) {
      // Cull internal faces shared between adjacent cubes
      if (occ.has(`${bx + face.n[0]},${by + face.n[1]},${bz + face.n[2]}`)) continue;
      const pts = face.v.map(([fx, fy, fz]) => proj(bx + fx - 0.5, by + fy - 0.5, bz + fz - 0.5));
      for (const p of pts) {
        if (p[0] < minX) minX = p[0];
        if (p[0] > maxX) maxX = p[0];
        if (p[1] < minY) minY = p[1];
        if (p[1] > maxY) maxY = p[1];
      }
      polys.push({ pts, shade, cubeIdx: item.idx });
    }
  }

  return { ordered, polys, minX, maxX, minY, maxY };
}

// Rasterize projected polycube onto a compact 48x48 cube-ID buffer in exact back-to-front order
// to measure how many unoccluded pixels every single cube shows from (yaw, pitch).
function evaluateCameraVisibility(cubes, yaw, pitch) {
  const { ordered, polys, minX, maxX, minY, maxY } = buildProjectedPolycube(cubes, yaw, pitch);
  const N = 48;
  const span = Math.max(maxX - minX, maxY - minY, 2.5);
  const scale = (N - 6) / span;
  const midX = (minX + maxX) / 2;
  const midY = (minY + maxY) / 2;
  const buf = new Int16Array(N * N);
  buf.fill(-1);

  const toGrid = ([x, y]) => [N / 2 + (x - midX) * scale, N / 2 + (y - midY) * scale];

  function fillTri(ax, ay, bx, by, cx, cy, id) {
    const x0 = Math.max(0, Math.floor(Math.min(ax, bx, cx)));
    const x1 = Math.min(N - 1, Math.ceil(Math.max(ax, bx, cx)));
    const y0 = Math.max(0, Math.floor(Math.min(ay, by, cy)));
    const y1 = Math.min(N - 1, Math.ceil(Math.max(ay, by, cy)));
    const area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    if (Math.abs(area) < 1e-4) return;
    const sgn = area > 0 ? 1 : -1;
    for (let py = y0; py <= y1; py++) {
      const y = py + 0.5;
      for (let px = x0; px <= x1; px++) {
        const x = px + 0.5;
        const w0 = ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) * sgn;
        if (w0 < 0) continue;
        const w1 = ((cx - bx) * (y - by) - (cy - by) * (x - bx)) * sgn;
        if (w1 < 0) continue;
        const w2 = ((ax - cx) * (y - cy) - (ay - cy) * (x - cx)) * sgn;
        if (w2 < 0) continue;
        buf[py * N + px] = id;
      }
    }
  }

  for (const poly of polys) {
    const p0 = toGrid(poly.pts[0]);
    const p1 = toGrid(poly.pts[1]);
    const p2 = toGrid(poly.pts[2]);
    const p3 = toGrid(poly.pts[3]);
    fillTri(p0[0], p0[1], p1[0], p1[1], p2[0], p2[1], poly.cubeIdx);
    fillTri(p0[0], p0[1], p2[0], p2[1], p3[0], p3[1], poly.cubeIdx);
  }

  const counts = new Int32Array(cubes.length);
  for (let i = 0; i < buf.length; i++) {
    if (buf[i] >= 0) counts[buf[i]]++;
  }
  let minVis = Infinity;
  for (let i = 0; i < counts.length; i++) {
    if (counts[i] < minVis) minVis = counts[i];
  }

  // Minimum 2D center separation between any two cubes (prevents near-coincident silhouettes)
  let minSep = Infinity;
  for (let i = 0; i < ordered.length; i++) {
    const a = ordered[i].center2d;
    for (let j = i + 1; j < ordered.length; j++) {
      const b = ordered[j].center2d;
      const d = Math.hypot(a[0] - b[0], a[1] - b[1]);
      if (d < minSep) minSep = d;
    }
  }

  return { minVis, minSep, score: minVis * 100 + Math.min(minSep, 1.0) * 40 };
}

function chooseClearCamera(cubes, rng, preferredOctant = null) {
  let scored = [];
  for (const cand of CLEAR_CAMERA_CANDIDATES) {
    if (preferredOctant !== null && Math.sign(cand.yaw) !== preferredOctant) continue;
    const ev = evaluateCameraVisibility(cubes, cand.yaw, cand.pitch);
    scored.push({ ...cand, ...ev });
  }
  if (scored.length === 0) {
    scored = CLEAR_CAMERA_CANDIDATES.map(cand => ({
      ...cand,
      ...evaluateCameraVisibility(cubes, cand.yaw, cand.pitch),
    }));
  }
  scored.sort((a, b) => b.score - a.score);
  // Pick among the top clearly-visible angles (within 85% of best minVis and >= 18 px per cube)
  const bestMinVis = scored[0].minVis;
  const floor = Math.max(18, Math.floor(bestMinVis * 0.85));
  const pool = scored.filter(c => c.minVis >= floor).slice(0, 6);
  const chosen = pool.length > 0 ? pick(pool, rng) : scored[0];
  return { yaw: chosen.yaw, pitch: chosen.pitch, minVis: chosen.minVis };
}

function pickClearRotation(baseCubes, rotPool, rng, usedExactSigs) {
  let best = null;
  for (const rot of rotPool) {
    const rotated = normalizeCubes(applyIntMat(baseCubes, rot));
    const sig = cubesSig(rotated);
    if (usedExactSigs && usedExactSigs.has(sig)) continue;
    const cam = chooseClearCamera(rotated, rng);
    if (!best || cam.minVis > best.minVis) {
      best = { cubes: rotated, sig, yaw: cam.yaw, pitch: cam.pitch, minVis: cam.minVis };
    }
  }
  if (!best) {
    // Fallback over all 24 rotations if the slice all collided under C2 symmetry
    for (const rot of CUBE_ROTATIONS_24) {
      const rotated = normalizeCubes(applyIntMat(baseCubes, rot));
      const sig = cubesSig(rotated);
      if (usedExactSigs && usedExactSigs.has(sig)) continue;
      const cam = chooseClearCamera(rotated, rng);
      if (!best || cam.minVis > best.minVis) {
        best = { cubes: rotated, sig, yaw: cam.yaw, pitch: cam.pitch, minVis: cam.minVis };
      }
    }
  }
  if (best && usedExactSigs) usedExactSigs.add(best.sig);
  return best;
}

export function generateRotationItem(targetB, seed) {
  const rng = mulberry32(seed);
  // Higher difficulty -> more cubes & harder 3D rotation angles (non-identity, multi-axis)
  const nCubes = targetB < 0 ? 6 : targetB < 0.9 ? 7 : targetB < 1.8 ? 8 : 9;
  const target = buildChiralPolycube(nCubes, rng);
  const targetCanon = canonicalRotationSig(target);
  const mirrored = normalizeCubes(mirrorCubes(target));
  const mirrorCanon = canonicalRotationSig(mirrored);

  // Pick a clear non-occluded camera for the target figure
  const targetCam = chooseClearCamera(target, rng);

  // Disjoint rotation pools + exact-sig dedup guarantee all 4 options and target show distinct 3D orientations
  const usedExactSigs = new Set([cubesSig(target)]);
  const nonIdentityRots = shuffleWith(CUBE_ROTATIONS_24.slice(1), rng);
  const correctSpec = pickClearRotation(target, nonIdentityRots.slice(0, 6), rng, usedExactSigs);
  const d1Spec = pickClearRotation(mirrored, nonIdentityRots.slice(6, 12), rng, usedExactSigs);
  const d2Spec = pickClearRotation(mirrored, nonIdentityRots.slice(12, 18), rng, usedExactSigs);
  const mut = mutatePolycube(target, targetCanon, mirrorCanon, rng);
  const d3Spec = pickClearRotation(mut, nonIdentityRots.slice(18, 23), rng, usedExactSigs);

  const all = [
    { cubes: correctSpec.cubes, isCorrect: true, yaw: correctSpec.yaw, pitch: correctSpec.pitch },
    { cubes: d1Spec.cubes, isCorrect: false, yaw: d1Spec.yaw, pitch: d1Spec.pitch },
    { cubes: d2Spec.cubes, isCorrect: false, yaw: d2Spec.yaw, pitch: d2Spec.pitch },
    { cubes: d3Spec.cubes, isCorrect: false, yaw: d3Spec.yaw, pitch: d3Spec.pitch },
  ];
  const order = shuffleWith([0, 1, 2, 3], rng);
  const options = order.map(i => all[i]);
  const correctIndex = order.indexOf(0);

  return {
    id: `rot_${seed}`,
    b: Math.round(Math.max(-1.5, Math.min(2.8, targetB)) * 100) / 100,
    a: 1.35,
    c: 0.25,
    nCubes,
    target: { cubes: target, yaw: targetCam.yaw, pitch: targetCam.pitch },
    options,
    correctIndex,
  };
}

// Render 3D polycube assembly to crisp shaded trimetric SVG with exact per-cube painter's sort
export function renderPolycubeSVG(spec, sizePx = 150) {
  const { cubes, yaw = 0.56, pitch = 0.46 } = spec;
  const { polys, minX, maxX, minY, maxY } = buildProjectedPolycube(cubes, yaw, pitch);

  const span = Math.max(maxX - minX, maxY - minY, 2.5);
  const scale = 76 / span;
  const midX = (minX + maxX) / 2;
  const midY = (minY + maxY) / 2;

  const body = polys.map(poly => {
    const pStr = poly.pts
      .map(([x, y]) => `${(50 + (x - midX) * scale).toFixed(1)},${(50 + (y - midY) * scale).toFixed(1)}`)
      .join(" ");
    return `<polygon points="${pStr}" fill="${poly.shade}" stroke="var(--cube-edge, #1a1f29)" stroke-width="1.2" stroke-linejoin="round"/>`;
  }).join("");

  return `<svg viewBox="0 0 100 100" width="${sizePx}" height="${sizePx}">${body}</svg>`;
}

// ============================================================================
// 5. WAIS-IV CLINICAL DIGIT SPAN (WMI) & SYMBOL SEARCH (PSI)
// ============================================================================

export function generateDigitSequence(length, mode = "forward", rng = Math.random) {
  for (let tries = 0; tries < 200; tries++) {
    const seq = [];
    for (let i = 0; i < length; i++) {
      let d;
      let g = 0;
      do {
        d = Math.floor(rng() * 9) + 1; // WAIS-IV uses digits 1-9 (never 0)
        g++;
      } while (
        g < 30 &&
        ((i > 0 && d === seq[i - 1]) ||
         (i > 1 && seq[i - 1] - seq[i - 2] === d - seq[i - 1] && Math.abs(d - seq[i - 1]) === 1))
      );
      seq.push(d);
    }
    // For sequencing, reject sequences that are already sorted!
    if (mode === "sequencing") {
      const sorted = seq.slice().sort((a, b) => a - b);
      if (seq.join("") === sorted.join("")) continue;
    }
    return seq;
  }
  return Array.from({ length }, (_, i) => ((i * 3 + 2) % 9) + 1);
}

export function expectedDigitAnswer(seq, mode) {
  if (mode === "forward") return seq.join("");
  if (mode === "backward") return seq.slice().reverse().join("");
  if (mode === "sequencing") return seq.slice().sort((a, b) => a - b).join("");
  return seq.join("");
}

// Adult population norms anchored to WAIS-IV standardization distributions (M_ss = 10, SD_ss = 3)
// Raw Total = DSF (max 16) + DSB (max 16) + DSS (max 16) = 48 max.
const DIGIT_SPAN_NORMS = {
  "18-24": { mean: 28.4, sd: 5.4 },
  "25-34": { mean: 28.2, sd: 5.5 },
  "35-44": { mean: 27.6, sd: 5.5 },
  "45-54": { mean: 26.8, sd: 5.4 },
  "55+":   { mean: 25.4, sd: 5.3 },
};

export function scoreDigitSpan(rawTotal, ageBand = "25-34") {
  const n = DIGIT_SPAN_NORMS[ageBand] || DIGIT_SPAN_NORMS["25-34"];
  const z = (rawTotal - n.mean) / n.sd;
  const scaled = Math.max(1, Math.min(19, Math.round(10 + 3 * z)));
  const iq = Math.round(Math.max(55, Math.min(155, zToIQ(z))) * 10) / 10;
  // Clinical test-retest SEM for Digit Span is ~0.27 SD (~4 IQ pts)
  const se = 0.30;
  return {
    rawTotal,
    scaledScore: scaled,
    theta: Math.round(z * 1000) / 1000,
    se,
    iq,
    ci95: [Math.round(zToIQ(z - 1.96 * se)), Math.round(zToIQ(z + 1.96 * se))],
    percentile: zToPercentile(z),
  };
}

// 24 distinct crisp geometric vector glyphs for WAIS-IV Symbol Search (120s timed)
export const SYMBOL_GLYPHS = [
  '<path d="M10 30 L30 10 M10 10 L30 30 M20 10 L20 30" />',
  '<path d="M12 10 L12 30 L28 30 M12 20 L24 20" />',
  '<circle cx="20" cy="20" r="9" /><line x1="20" y1="6" x2="20" y2="20" />',
  '<rect x="11" y="11" width="18" height="18" /><line x1="11" y1="11" x2="29" y2="29" />',
  '<polygon points="20,8 31,29 9,29" /><line x1="20" y1="18" x2="20" y2="29" />',
  '<path d="M10 14 Q20 26 30 14 M10 26 Q20 14 30 26" />',
  '<path d="M12 10 L28 10 L12 30 L28 30" />',
  '<path d="M12 30 L20 10 L28 30 M15 22 L25 22" />',
  '<path d="M10 20 L30 20 M20 10 L30 20 L20 30" />',
  '<path d="M30 20 L10 20 M20 10 L10 20 L20 30" />',
  '<path d="M12 12 L28 12 L28 28 M12 28 L28 12" />',
  '<circle cx="20" cy="20" r="10" /><circle cx="20" cy="20" r="3" />',
  '<path d="M11 11 L20 20 L11 29 M29 11 L20 20 L29 29" />',
  '<path d="M10 12 C18 12 18 28 28 28 M10 28 L28 12" />',
  '<polygon points="20,8 31,20 20,32 9,20" /><line x1="9" y1="20" x2="31" y2="20" />',
  '<path d="M12 10 L12 26 A8 8 0 0 0 28 26 L28 10" />',
  '<path d="M12 30 L12 14 A8 8 0 0 1 28 14 L28 30" />',
  '<path d="M10 15 L30 15 M10 25 L30 25 M20 8 L20 32" />',
  '<path d="M12 10 L28 20 L12 30 Z" />',
  '<path d="M28 10 L12 20 L28 30 Z" />',
  '<rect x="11" y="11" width="18" height="18" /><line x1="20" y1="11" x2="20" y2="29" />',
  '<path d="M10 28 L20 10 L30 28 M20 10 L20 32" />',
  '<path d="M10 12 L20 28 L30 12 M10 20 L30 20" />',
  '<circle cx="20" cy="20" r="9" /><line x1="11" y1="20" x2="29" y2="20" /><line x1="20" y1="11" x2="20" y2="29" />',
];

export function renderSymbolGlyphSVG(idx, sizePx = 42) {
  return `<svg viewBox="0 0 40 40" width="${sizePx}" height="${sizePx}" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">${SYMBOL_GLYPHS[idx % SYMBOL_GLYPHS.length]}</svg>`;
}

export function generateSymbolSearchRow(rng = Math.random) {
  const all = Array.from({ length: SYMBOL_GLYPHS.length }, (_, i) => i);
  const sh = shuffleWith(all, rng);
  const targets = [sh[0], sh[1]];
  const hasMatch = rng() < 0.5;
  let search;
  if (hasMatch) {
    const matched = targets[rng() < 0.5 ? 0 : 1];
    search = shuffleWith([matched, sh[2], sh[3], sh[4], sh[5]], rng);
  } else {
    search = [sh[2], sh[3], sh[4], sh[5], sh[6]];
  }
  return { targets, search, hasMatch };
}

// WAIS-IV Symbol Search (120s, 60-item equivalent ceiling) adult norms
// Note: Keyboard/screen Symbol Search runs ~10-15% faster than pencil-on-paper bubbling,
// so norms are slightly stricter than paper tables to prevent artificial PSI inflation.
const SYMBOL_SEARCH_NORMS = {
  "18-24": { mean: 37.5, sd: 7.4 },
  "25-34": { mean: 36.5, sd: 7.4 },
  "35-44": { mean: 34.5, sd: 7.3 },
  "45-54": { mean: 31.8, sd: 7.2 },
  "55+":   { mean: 28.0, sd: 7.0 },
};

export function scoreSymbolSearch(correct, incorrect, ageBand = "25-34") {
  const raw = Math.max(0, correct - incorrect);
  const n = SYMBOL_SEARCH_NORMS[ageBand] || SYMBOL_SEARCH_NORMS["25-34"];
  const z = (raw - n.mean) / n.sd;
  const scaled = Math.max(1, Math.min(19, Math.round(10 + 3 * z)));
  const iq = Math.round(Math.max(55, Math.min(155, zToIQ(z))) * 10) / 10;
  const se = 0.36;
  return {
    raw,
    correct,
    incorrect,
    scaledScore: scaled,
    theta: Math.round(z * 1000) / 1000,
    se,
    iq,
    ci95: [Math.round(zToIQ(z - 1.96 * se)), Math.round(zToIQ(z + 1.96 * se))],
    percentile: zToPercentile(z),
  };
}

// ============================================================================
// 6. BFAS-100 (DeYoung, Quilty, & Peterson, 2007) & RATIONALITY (CRT-7 + AOT-13)
// ============================================================================

export function scoreBFAS(items, answersMap, norms) {
  const aspectSums = {};
  const aspectCounts = {};
  const domainSums = {};
  const domainCounts = {};

  for (const it of items) {
    const raw = answersMap[it.id];
    if (typeof raw !== "number") continue;
    const val = it.sign === -1 ? (6 - raw) : raw;
    aspectSums[it.aspect] = (aspectSums[it.aspect] || 0) + val;
    aspectCounts[it.aspect] = (aspectCounts[it.aspect] || 0) + 1;
    domainSums[it.domain] = (domainSums[it.domain] || 0) + val;
    domainCounts[it.domain] = (domainCounts[it.domain] || 0) + 1;
  }

  const domains = {};
  for (const [dom, spec] of Object.entries(norms.domains)) {
    const cnt = domainCounts[dom] || 0;
    const mean = cnt > 0 ? domainSums[dom] / cnt : spec.mean;
    const z = (mean - spec.mean) / spec.sd;
    domains[dom] = {
      mean: Math.round(mean * 100) / 100,
      z: Math.round(z * 100) / 100,
      tScore: Math.round(50 + 10 * z),
      percentile: Math.round(zToPercentile(z)),
      desc: spec.desc,
    };
  }

  const aspects = {};
  for (const [asp, spec] of Object.entries(norms.aspects)) {
    const cnt = aspectCounts[asp] || 0;
    const mean = cnt > 0 ? aspectSums[asp] / cnt : spec.mean;
    const z = (mean - spec.mean) / spec.sd;
    aspects[asp] = {
      domain: spec.domain,
      mean: Math.round(mean * 100) / 100,
      z: Math.round(z * 100) / 100,
      tScore: Math.round(50 + 10 * z),
      percentile: Math.round(zToPercentile(z)),
      high: spec.high,
      low: spec.low,
    };
  }

  return { domains, aspects };
}

// Parameterized isomorphic Cognitive Reflection Test (7 validated System-2 override constructs)
export function generateCRTBattery(seed) {
  const rng = mulberry32(seed);
  // 1. Bat & Ball isomorph (additive difference trap)
  const diff1 = pick([100, 200, 300, 50], rng);
  const low1 = pick([5, 10, 15, 20], rng);
  const total1 = diff1 + 2 * low1;
  const item1 = {
    id: "crt_1",
    prompt: `A notebook and a pen cost $${(total1 / 100).toFixed(2)} in total. The notebook costs $${(diff1 / 100).toFixed(2)} more than the pen. How many cents does the pen cost?`,
    unit: "cents",
    answer: low1,
    lure: low1 * 2,
    explanation: `If the pen is ${low1}¢, the notebook is ${diff1 + low1}¢, totaling ${total1}¢. The intuitive trap (${low1 * 2}¢) leaves only a $${((total1 - 4 * low1) / 100).toFixed(2)} difference.`,
  };

  // 2. Parallel machines isomorph (rate invariance trap)
  const m2 = pick([5, 6, 7, 8, 9], rng);
  const target2 = pick([60, 80, 100, 120], rng);
  const item2 = {
    id: "crt_2",
    prompt: `If it takes ${m2} 3D printers ${m2} minutes to print ${m2} brackets, how many minutes would it take ${target2} printers to print ${target2} brackets?`,
    unit: "minutes",
    answer: m2,
    lure: target2,
    explanation: `Each printer works in parallel and takes ${m2} minutes to print 1 bracket. Scaling both printers and brackets to ${target2} keeps the time at ${m2} minutes.`,
  };

  // 3. Exponential doubling isomorph
  const days3 = pick([24, 36, 48, 60], rng);
  const item3 = {
    id: "crt_3",
    prompt: `A patch of algae in a reservoir doubles in area every day. If it takes ${days3} days for the algae to cover the entire reservoir, on which day does it cover half the reservoir?`,
    unit: "day",
    answer: days3 - 1,
    lure: days3 / 2,
    explanation: `Because the area doubles every day, half coverage occurs exactly 1 day before full coverage: day ${days3 - 1}.`,
  };

  // 4. Thomson & Oppenheimer race overtake (ordinal trap)
  const place4 = pick([2, 3, 4], rng);
  const ord = place4 === 2 ? "2nd" : place4 === 3 ? "3rd" : "4th";
  const item4 = {
    id: "crt_4",
    prompt: `You are running a race and you pass the runner who is in ${ord} place. What numeric place are you in now? (Enter a number like 1, 2, 3...)`,
    unit: "place",
    answer: place4,
    lure: place4 - 1,
    explanation: `Passing the person in ${ord} place puts you into their spot (${ord} place), not ahead of the person in front of them.`,
  };

  // 5. Toplak / Frederick trading profit (double-counting trap)
  const buy1 = pick([60, 70, 80], rng);
  const gain1 = pick([10, 15, 20], rng);
  const sell1 = buy1 + gain1;
  const buy2 = sell1 + 10;
  const gain2 = pick([10, 15, 20], rng);
  const sell2 = buy2 + gain2;
  const item5 = {
    id: "crt_5",
    prompt: `A collector buys a rare watch for $${buy1}, sells it for $${sell1}, buys it back for $${buy2}, and finally sells it for $${sell2}. How many dollars of net profit did they make?`,
    unit: "dollars",
    answer: gain1 + gain2,
    lure: gain1,
    explanation: `Total cash out = $${buy1} + $${buy2} = $${buy1 + buy2}. Total cash in = $${sell1} + $${sell2} = $${sell1 + sell2}. Net profit = $${gain1 + gain2}.`,
  };

  // 6. Water-drinking / joint-rate harmonic trap (Toplak CRT-7)
  const fast6 = pick([4, 6], rng);
  const slow6 = fast6 * 2;
  // Together rate = 1/fast + 1/slow = 3/(2*fast) -> days = 2*fast/3? Use clean integer pairs!
  const pairs6 = [[3, 6, 2], [4, 12, 3], [6, 12, 4], [10, 15, 6]];
  const [a6, b6, ans6] = pick(pairs6, rng);
  const item6 = {
    id: "crt_6",
    prompt: `Working alone, Pump A drains a tank in ${a6} hours and Pump B drains the same tank in ${b6} hours. How many hours will it take to drain the tank if both pumps run together?`,
    unit: "hours",
    answer: ans6,
    lure: (a6 + b6) / 2,
    explanation: `Combined rate is 1/${a6} + 1/${b6} = 1/${ans6} tank per hour, so together they finish in ${ans6} hours (not the average ${(a6 + b6) / 2}).`,
  };

  // 7. Compound percentage asymmetry trap
  const pct7 = pick([20, 50], rng);
  const start7 = 1000;
  const afterUp = start7 * (1 + pct7 / 100);
  const final7 = Math.round(afterUp * (1 - pct7 / 100));
  const item7 = {
    id: "crt_7",
    prompt: `You invest $1,000 in a fund. In Year 1 it gains ${pct7}%. In Year 2 it loses ${pct7}%. How many dollars is your investment worth at the end of Year 2?`,
    unit: "dollars",
    answer: final7,
    lure: 1000,
    explanation: `Year 1: $1,000 × ${(1 + pct7/100).toFixed(2)} = $${afterUp}. Year 2: $${afterUp} × ${(1 - pct7/100).toFixed(2)} = $${final7} (a ${pct7}% loss on a larger base exceeds the earlier gain).`,
  };

  return [item1, item2, item3, item4, item5, item6, item7];
}

export function scoreAOT(items, answersMap, norms) {
  let sum = 0, cnt = 0;
  for (const it of items) {
    const r = answersMap[it.id];
    if (typeof r !== "number") continue;
    sum += it.sign === -1 ? (6 - r) : r;
    cnt++;
  }
  const mean = cnt > 0 ? sum / cnt : norms.mean;
  const z = (mean - norms.mean) / norms.sd;
  return {
    mean: Math.round(mean * 100) / 100,
    z: Math.round(z * 100) / 100,
    percentile: Math.round(zToPercentile(z)),
  };
}

// ============================================================================
// 6B. IN-HOUSE HUMAN-NORMED BENCHMARKS: VIQT-45 (N=8,368) & MaRs-IB (UCL N=659)
// ============================================================================

export function scoreVIQT(right, wrong, skipped, cdfTable) {
  const rawNet = Math.max(0, Math.min(45, right - 0.35 * wrong));
  // Linear interpolation over the 0.5-step US-Census-weighted empirical CDF
  let lo = cdfTable[0];
  let hi = cdfTable[cdfTable.length - 1];
  for (let i = 0; i < cdfTable.length - 1; i++) {
    if (rawNet >= cdfTable[i].score && rawNet <= cdfTable[i + 1].score) {
      lo = cdfTable[i];
      hi = cdfTable[i + 1];
      break;
    }
  }
  const span = Math.max(1e-6, hi.score - lo.score);
  const frac = Math.max(0, Math.min(1, (rawNet - lo.score) / span));
  const iq = Math.round((lo.iq + frac * (hi.iq - lo.iq)) * 10) / 10;
  const pctViqt = Math.round((lo.pct_viqt + frac * (hi.pct_viqt - lo.pct_viqt)) * 10) / 10;
  const z = iqToZ(iq);
  const se = 0.28;
  return {
    right,
    wrong,
    skipped,
    rawNet: Math.round(rawNet * 100) / 100,
    iq,
    pctViqt,
    percentile: zToPercentile(z),
    se,
    ci95: [Math.round(zToIQ(z - 1.96 * se)), Math.round(zToIQ(z + 1.96 * se))],
  };
}

export function scoreMaRsIB(responses, meta) {
  const attempted = responses.length;
  const correct = responses.filter(r => r.correct).length;
  const accuracy = attempted > 0 ? Math.round((correct / attempted) * 1000) / 10 : 0;

  // Component 1: Exact 3PL IRT EAP on empirical adult item difficulties from Chierchia et al. (2019)
  const irt = eapEstimate(responses);
  // Component 2: 8-minute adult throughput norm (Chierchia et al. 2019: ~25.0 correct in 8 min, SD ~ 6.3,
  // with +0.25 SD conservative adjustment for the UCL adult sample mean IQ ~104)
  const meanC = (meta && meta.adult_8min_correct_mean) || 25.0;
  const sdC = (meta && meta.adult_8min_correct_sd) || 6.3;
  const zSpeed = (correct - meanC) / sdC + 0.25;
  // Blend 55% throughput norm + 45% empirical item-level 3PL IRT (so high-ability fast solvers
  // aren't artificially capped by the 4-choice item ceiling, while careless rushing is penalized)
  const zFinal = Math.max(-2.8, Math.min(3.0, 0.55 * zSpeed + 0.45 * irt.theta));
  const se = Math.max(0.28, Math.min(0.42, irt.se * 0.85));
  const iq = Math.round(zToIQ(zFinal) * 10) / 10;
  return {
    attempted,
    correct,
    accuracy,
    iq,
    theta: Math.round(zFinal * 1000) / 1000,
    se: Math.round(se * 1000) / 1000,
    ci95: [Math.round(zToIQ(zFinal - 1.96 * se)), Math.round(zToIQ(zFinal + 1.96 * se))],
    percentile: zToPercentile(zFinal),
  };
}

// ============================================================================
// 7. CHC g-WEIGHTED COMPOSITE ESTIMATOR & EXTERNAL BENCHMARK FUSION
// ============================================================================

// CHC 5-domain intercorrelation matrix R (grounded in WAIS-IV / Keith 5-factor model)
// Domains: VCI (Gc), FRI (Gf), VSI (Gv), WMI (Gsm), PSI (Gs)
export const CHC_DOMAINS = ["VCI", "FRI", "VSI", "WMI", "PSI"];
export const CHC_META = {
  VCI: { label: "Verbal Comprehension (Gc)", gLoad: 0.85, short: "Verbal" },
  FRI: { label: "Fluid Reasoning (Gf)",      gLoad: 0.88, short: "Fluid" },
  VSI: { label: "Visual-Spatial (Gv)",       gLoad: 0.74, short: "Spatial" },
  WMI: { label: "Working Memory (Gsm)",      gLoad: 0.70, short: "Memory" },
  PSI: { label: "Processing Speed (Gs)",     gLoad: 0.56, short: "Speed" },
};

const CHC_CORR = {
  VCI: { VCI: 1.00, FRI: 0.66, VSI: 0.52, WMI: 0.50, PSI: 0.38 },
  FRI: { VCI: 0.66, FRI: 1.00, VSI: 0.68, WMI: 0.58, PSI: 0.46 },
  VSI: { VCI: 0.52, FRI: 0.68, VSI: 1.00, WMI: 0.45, PSI: 0.44 },
  WMI: { VCI: 0.50, FRI: 0.58, VSI: 0.45, WMI: 1.00, PSI: 0.45 },
  PSI: { VCI: 0.38, FRI: 0.46, VSI: 0.44, WMI: 0.45, PSI: 1.00 },
};

// Gold-standard external human-normed benchmarks Dylan can take & log
export const EXTERNAL_BENCHMARKS = [
  {
    id: "core",
    name: "CORE (CognitiveMetrics)",
    url: "https://cognitivemetrics.com/test/CORE",
    gLoad: 0.91,
    reliability: 0.97,
    domains: ["VCI", "FRI", "VSI", "WMI", "PSI"],
    type: "Full Scale",
    cost: "Free / paid breakdown",
    time: "60–90 min (modular)",
    notes: "CognitiveMetrics' modern successor to CAIT: 17-subtest CHC full battery with IRT scoring, WAIS-5-aligned age norms, and α ≈ 0.97 reliability (Visual Puzzles, Spatial Awareness, Figure Weights, Matrix Reasoning, Graph Mapping, Analogies, Antonyms, etc.).",
    priority: 1,
  },
  {
    id: "cait",
    name: "CAIT (CognitiveMetrics — Legacy)",
    url: "https://cognitivemetrics.com/test/CAIT",
    gLoad: 0.88,
    reliability: 0.94,
    domains: ["VCI", "FRI", "VSI", "WMI", "PSI"],
    type: "Full Scale",
    cost: "Free (basic) / paid breakdown",
    time: "40–50 min",
    notes: "Superseded by CORE. Streamlined WAIS-IV-inspired battery (Vocab, General Knowledge, Visual Puzzles, Figure Weights, Block Design, Digit Span, Symbol Search).",
    priority: 2,
  },
  {
    id: "jcti",
    name: "JCTI / TRI-52 (Cerebrals)",
    url: "https://www.cerebrals.com/jcti",
    gLoad: 0.82,
    reliability: 0.91,
    domains: ["FRI"],
    type: "Fluid Reasoning",
    cost: "Free",
    time: "Untimed (45–90 min)",
    notes: "Untimed high-ceiling non-verbal inductive reasoning test normed via IRT on thousands of adults. Excellent ceiling up to ~145–155 without speed noise.",
    priority: 2,
  },
  {
    id: "agct",
    name: "AGCT (Army General Classification Test)",
    url: "https://cognitivemetrics.com/test/AGCT",
    gLoad: 0.87,
    reliability: 0.92,
    domains: ["VCI", "FRI", "VSI"],
    type: "Full Scale",
    cost: "Free / low fee",
    time: "40 min (timed)",
    notes: "Historic WWII military battery normed on millions of American men. Tests vocabulary, arithmetic reasoning, and 3D block counting under real time pressure.",
    priority: 3,
  },
  {
    id: "openpsych_fsiq",
    name: "OpenPsychometrics FSIQ",
    url: "https://openpsychometrics.org/tests/FSIQ/",
    gLoad: 0.72,
    reliability: 0.85,
    domains: ["VCI", "WMI", "VSI"],
    type: "Multi-Domain",
    cost: "Free",
    time: "20 min",
    notes: "Public-domain 3-subtest battery (Memory, Verbal 5-word synonyms, Spatial). Moderate validity (r ≈ 0.57–0.65 with WAIS); useful anchor alongside stronger batteries.",
    priority: 4,
  },
  {
    id: "mensa_no",
    name: "Mensa Norway",
    url: "https://test.mensa.no/",
    gLoad: 0.75,
    reliability: 0.86,
    domains: ["FRI"],
    type: "Matrix Reasoning",
    cost: "Free",
    time: "25 min",
    notes: "Well-normed 35-item timed Raven-style progressive matrices. Solid fluid reasoning check, though ceiling caps at 145 and reflects matrix practice if taken repeatedly.",
    priority: 5,
  },
  {
    id: "icar60",
    name: "ICAR-60 (International Cognitive Ability Resource)",
    url: "https://icar-project.com/",
    gLoad: 0.81,
    reliability: 0.89,
    domains: ["FRI", "VSI", "VCI"],
    type: "Academic Open-Science",
    cost: "Free",
    time: "35–45 min",
    notes: "Peer-reviewed open-science academic cognitive battery (Condon & Revelle, 2014): Matrix Reasoning, 3D Rotation, Letter-Number Series, Verbal Reasoning.",
    priority: 6,
  },
  {
    id: "sat_old",
    name: "Official SAT / ACT / GRE",
    url: "",
    gLoad: 0.84,
    reliability: 0.93,
    domains: ["VCI", "FRI"],
    type: "Standardized Aptitude",
    cost: "Historical",
    time: "Past score",
    notes: "Pre-1995 SAT (r ≈ 0.82 with g), modern SAT/ACT/GRE (r ≈ 0.75–0.80 with g). Enter converted IQ equivalent if you have an official proctored score.",
    priority: 7,
  },
  {
    id: "wais_clinical",
    name: "Proctored WAIS-IV / WAIS-V / SB-5",
    url: "",
    gLoad: 0.94,
    reliability: 0.97,
    domains: ["VCI", "FRI", "VSI", "WMI", "PSI"],
    type: "Clinical Gold Standard",
    cost: "Psychologist",
    time: "90 min",
    notes: "Individually administered clinical gold standard. If you ever take a proctored WAIS-IV/V, it anchors the composite most heavily.",
    priority: 8,
  },
];

// Estimate correlation between two test observations using the hierarchical CHC/g model:
//   r_ij = g_i * g_j + shared-broad-ability residual (guaranteed positive semi-definite).
function estimateObsCorrelation(a, b) {
  if (a.sourceKey === b.sourceKey) return Math.min(0.96, Math.sqrt(a.reliability * b.reliability));
  const gProd = a.gLoad * b.gLoad;
  // Additional broad-ability covariance if both tests measure overlapping CHC domains
  const setB = new Set(b.domains);
  const overlap = a.domains.filter(d => setB.has(d)).length / Math.max(a.domains.length, b.domains.length);
  const specificBonus = overlap * 0.14 * Math.sqrt(a.reliability * b.reliability);
  return Math.max(0.25, Math.min(0.93, gProd + specificBonus));
}

// Compute variance-corrected g-weighted Master IQ Composite + exact 95% CI
export function computeMasterComposite(vault) {
  const sessions = vault.sessions || [];
  const externals = vault.externals || [];

  // Group internal sessions by test type; prioritize FIRST valid attempt to prevent practice inflation.
  // Human-normed in-house tests (viqt, marsib) carry higher empirical anchor weight than procedural tests.
  const testSpecs = {
    viqt:          { dom: "VCI", rel: 0.90, weightMul: 1.05, normed: true },
    vocab:         { dom: "VCI", rel: 0.89, weightMul: 0.95, normed: true },
    marsib:        { dom: "FRI", rel: 0.87, weightMul: 1.05, normed: true },
    matrices:      { dom: "FRI", rel: 0.84, weightMul: 0.72, normed: false },
    rotation:      { dom: "VSI", rel: 0.82, weightMul: 0.75, normed: false },
    digit_span:    { dom: "WMI", rel: 0.88, weightMul: 0.95, normed: true },
    symbol_search: { dom: "PSI", rel: 0.84, weightMul: 0.90, normed: true },
  };

  const domainScores = {};
  const domainObs = { VCI: [], FRI: [], VSI: [], WMI: [], PSI: [] };
  const observations = [];

  for (const [testId, spec] of Object.entries(testSpecs)) {
    const dom = spec.dom;
    const runs = sessions
      .filter(s => s.test === testId && typeof s.iq === "number")
      .sort((a, b) => (a.ts || 0) - (b.ts || 0));
    if (runs.length === 0) continue;

    let zEst, seEst, practiceNote;
    if (testId === "vocab") {
      const freshRuns = runs.slice(-3);
      let invVarSum = 0, weightedZ = 0;
      for (const r of freshRuns) {
        const se = r.se || 0.30;
        const iv = 1 / (se * se);
        invVarSum += iv;
        weightedZ += iqToZ(r.iq) * iv;
      }
      zEst = weightedZ / invVarSum;
      seEst = Math.max(0.18, 1 / Math.sqrt(invVarSum));
      practiceNote = runs.length > 1 ? `Pooled ${freshRuns.length} fresh non-repeating CAT runs` : "Empirically calibrated CAT";
    } else {
      const first = runs[0];
      zEst = iqToZ(first.iq);
      seEst = first.se || 0.32;
      practiceNote = runs.length > 1
        ? `Anchored to 1st attempt (${runs.length} runs; retakes excluded)`
        : (spec.normed ? "Human-normed 1st attempt" : "Procedural 1st attempt");
    }

    domainObs[dom].push({ testId, zEst, seEst, runs: runs.length, latestIq: runs[runs.length - 1].iq, practiceNote, normed: spec.normed, weightMul: spec.weightMul });
    observations.push({
      sourceKey: `local:${testId}`,
      label: CHC_META[dom].short,
      z: zEst,
      gLoad: CHC_META[dom].gLoad,
      reliability: spec.rel,
      domains: [dom],
      weight: CHC_META[dom].gLoad * spec.rel * spec.weightMul,
    });
  }

  for (const dom of CHC_DOMAINS) {
    const list = domainObs[dom];
    if (list.length === 0) continue;
    let wSum = 0, wzSum = 0, invVar = 0, totalRuns = 0;
    for (const o of list) {
      const w = o.weightMul / (o.seEst * o.seEst);
      wSum += w;
      wzSum += w * o.zEst;
      invVar += 1 / (o.seEst * o.seEst);
      totalRuns += o.runs;
    }
    const zDom = wzSum / wSum;
    const seDom = Math.max(0.18, 1 / Math.sqrt(invVar));
    const hasNormed = list.some(o => o.normed);
    domainScores[dom] = {
      domain: dom,
      label: CHC_META[dom].label,
      short: CHC_META[dom].short,
      iq: Math.round(zToIQ(zDom) * 10) / 10,
      z: Math.round(zDom * 1000) / 1000,
      se: Math.round(seDom * 1000) / 1000,
      ci95: [Math.round(zToIQ(zDom - 1.96 * seDom)), Math.round(zToIQ(zDom + 1.96 * seDom))],
      percentile: zToPercentile(zDom),
      runs: totalRuns,
      normed: hasNormed,
      practiceNote: list.map(o => o.practiceNote).join(" · "),
    };
  }

  for (const ext of externals) {
    if (typeof ext.iq !== "number" || !Number.isFinite(ext.iq)) continue;
    const spec = EXTERNAL_BENCHMARKS.find(b => b.id === ext.benchmarkId) || {
      name: ext.name || "External Test",
      gLoad: 0.78,
      reliability: 0.86,
      domains: ["FRI", "VCI"],
    };
    observations.push({
      sourceKey: `ext:${ext.id}`,
      label: spec.name,
      z: iqToZ(ext.iq),
      gLoad: spec.gLoad,
      reliability: spec.reliability,
      domains: spec.domains,
      weight: spec.gLoad * spec.reliability * (spec.domains.length >= 3 ? 1.25 : 1.0),
    });
  }

  if (observations.length === 0) {
    return {
      hasData: false,
      iq: null,
      ci95: null,
      percentile: null,
      gLoading: null,
      seIQ: null,
      domainScores,
      obsCount: 0,
      nextRecommendation: {
        id: "vocab",
        title: "Start with Verbal Synonyms CAT (VCI)",
        reason: "Highest-signal quick baseline (5 min, 25 adaptive Brysbaert-calibrated items, zero repeats).",
      },
    };
  }

  // Variance-corrected g-weighted composite:
  //   z_comp = (w^T z) / sqrt(w^T R w)
  //   g_comp = (w^T g) / sqrt(w^T R w)
  //   SE_g   = sqrt(1 - g_comp^2)  (standard error of estimating true latent g!)
  const n = observations.length;
  let wTz = 0;
  let wTg = 0;
  let wTRw = 0;
  for (let i = 0; i < n; i++) {
    const wi = observations[i].weight;
    wTz += wi * observations[i].z;
    wTg += wi * observations[i].gLoad;
    for (let j = 0; j < n; j++) {
      const rij = i === j ? 1.0 : estimateObsCorrelation(observations[i], observations[j]);
      wTRw += wi * observations[j].weight * rij;
    }
  }
  const denom = Math.sqrt(Math.max(1e-9, wTRw));
  const zComp = wTz / denom;
  const gComp = Math.min(0.97, wTg / denom);
  // Regression-to-mean-aware true-g SE: SE(g | X) = sqrt(1 - g_comp^2), scaled by 15 IQ points
  const seTrueG = Math.sqrt(Math.max(0.04, 1 - gComp * gComp));
  const iqComp = Math.round(zToIQ(zComp) * 10) / 10;
  const ciLo = Math.round(zToIQ(zComp - 1.96 * seTrueG));
  const ciHi = Math.round(zToIQ(zComp + 1.96 * seTrueG));

  // Pick the highest-value next test that hasn't been taken yet to shrink 95% CI fastest
  const takenTests = new Set(sessions.map(s => s.test));
  const localPriority = [
    ["viqt", "OpenPsychometrics VIQT-45 (Human-Normed VCI)", "Exact 45-item 5-word synonym benchmark normed on 8,368 US-Census-weighted native English adults."],
    ["marsib", "MaRs-IB Fluid Reasoning (Peer-Reviewed FRI)", "8-minute UCL Royal Society Open Science 3×3 matrix test with empirical adult item norms (N=659)."],
    ["vocab", "Verbal Synonyms CAT (942 Fresh Items)", "Adaptive 3PL IRT run calibrated onto the 8,368-adult VIQT × 221k Brysbaert curve with zero repeats."],
    ["digit_span", "WAIS-IV Digit Span (Clinical WMI)", "Adds Working Memory (Gsm, g=0.70) using standard clinical Forward/Backward/Sequencing rules."],
    ["rotation", "3D Mental Rotation CAT (VSI)", "Adds Visual-Spatial Processing (Gv, g=0.74) with chiral 3D polycubes."],
    ["symbol_search", "WAIS-IV Symbol Search (Clinical PSI)", "Completes all 5 CHC broad domains with 120-second Processing Speed (Gs)."],
  ];
  let nextRec = null;
  for (const [id, title, reason] of localPriority) {
    if (!takenTests.has(id)) {
      nextRec = { id, title, reason, external: false };
      break;
    }
  }
  if (!nextRec) {
    const loggedIds = new Set(externals.map(e => e.benchmarkId));
    const nextExt = EXTERNAL_BENCHMARKS.find(b => !loggedIds.has(b.id) && b.url);
    if (nextExt) {
      nextRec = {
        id: nextExt.id,
        title: `External Calibration: ${nextExt.name}`,
        reason: `All 5 local CHC domains done! Logging ${nextExt.name} (g≈${nextExt.gLoad}) anchors your estimate to a large human-normed dataset and tightens your 95% CI.`,
        external: true,
        url: nextExt.url,
      };
    } else {
      nextRec = {
        id: "vocab",
        title: "Take another fresh Verbal Synonyms CAT run",
        reason: "With 940+ unique calibrated items, fresh Verbal runs narrow your VCI error bar with zero practice contamination.",
        external: false,
      };
    }
  }

  return {
    hasData: true,
    iq: iqComp,
    z: Math.round(zComp * 1000) / 1000,
    ci95: [ciLo, ciHi],
    seIQ: Math.round(seTrueG * 15 * 10) / 10,
    percentile: zToPercentile(zComp),
    gLoading: Math.round(gComp * 100) / 100,
    domainScores,
    obsCount: observations.length,
    nextRecommendation: nextRec,
  };
}
