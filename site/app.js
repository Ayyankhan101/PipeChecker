// The live page. Everything it shows is data from the repo: findings and jobs recorded from the real tool by
// build.mjs (samples.json), the shipped weights (secret_model.json, scored by model.js) and the evidence numbers
// (proof.json). No framework, no network calls after load.
import { loadModel, occlude, trace } from './model.js';

const $ = (sel) => document.querySelector(sel);
const NS = 'http://www.w3.org/2000/svg';

function apply(e, props) {
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v === true ? '' : v);
  }
}
const h = (tag, props = {}, ...kids) => {
  const e = document.createElement(tag);
  apply(e, props);
  for (const k of kids.flat()) e.append(k);
  return e;
};
const s = (tag, props = {}, ...kids) => {
  const e = document.createElementNS(NS, tag);
  apply(e, props);
  for (const k of kids.flat()) e.append(k);
  return e;
};
const text = (x, y, str, cls = 'f-t2', size = 12, extra = {}) => s('text', { x, y, class: cls, 'font-size': size, ...extra }, String(str));
const fmt = (v, d = 2) => Number(v).toFixed(d);
const scale = (v, lo, hi, a, b) => a + ((v - lo) / (hi - lo)) * (b - a);

// ---- tooltip ---------------------------------------------------------------------------------------------------
const tip = $('#tip');
function placeTip(e) {
  tip.style.left = `${Math.max(8, Math.min(e.clientX + 14, innerWidth - tip.offsetWidth - 8))}px`;
  tip.style.top = `${e.clientY + 16}px`;
}
function tipOn(el, content) {
  el.addEventListener('pointermove', (e) => {
    tip.textContent = typeof content === 'function' ? content(e) : content;
    tip.hidden = false;
    placeTip(e);
  });
  el.addEventListener('pointerleave', () => (tip.hidden = true));
}

// ---- theme -----------------------------------------------------------------------------------------------------
const root = document.documentElement;
try {
  const saved = localStorage.getItem('pc-theme');
  if (saved === 'light' || saved === 'dark') root.dataset.theme = saved;
} catch { /* storage can be blocked; the system setting still applies */ }
$('#theme').addEventListener('click', () => {
  const now = root.dataset.theme ?? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
  root.dataset.theme = now === 'dark' ? 'light' : 'dark';
  try { localStorage.setItem('pc-theme', root.dataset.theme); } catch { /* ignore */ }
});

// ---- state -----------------------------------------------------------------------------------------------------
const state = { data: null, model: null, proof: null, i: 0, job: null, line: null };
const cur = () => state.data.samples[state.i];
const SEV = { error: 3, warning: 2, info: 1 };
const SEV_CLASS = { error: 'crit', warning: 'warn', info: 'neutral' };
const SEV_LETTER = { error: '!', warning: '!', info: 'i' };

// ---- 1. job graph ----------------------------------------------------------------------------------------------
function analyse(jobs) {
  const byId = new Map(jobs.map((j) => [j.id, j]));
  const ghosts = new Set();
  for (const j of jobs) for (const n of j.needs) if (!byId.has(n)) ghosts.add(n);
  // An edge "a needs b" that closes a loop (found by depth-first search in file order) is drawn as the loop.
  const back = new Set();
  const colour = new Map();
  const visit = (id) => {
    colour.set(id, 1);
    for (const d of byId.get(id).needs) {
      if (!byId.has(d)) continue;
      if (colour.get(d) === 1) back.add(`${id}>${d}`);
      else if (!colour.get(d)) visit(d);
    }
    colour.set(id, 2);
  };
  [...jobs].sort((a, b) => a.line - b.line).forEach((j) => !colour.get(j.id) && visit(j.id));
  const depth = new Map();
  const depthOf = (id) => {
    if (depth.has(id)) return depth.get(id);
    depth.set(id, 0);
    let d = 0;
    for (const n of byId.get(id).needs) {
      if (!byId.has(n)) d = Math.max(d, 1); // a missing job sits in the column before
      else if (!back.has(`${id}>${n}`)) d = Math.max(d, depthOf(n) + 1);
    }
    depth.set(id, d);
    return d;
  };
  jobs.forEach((j) => depthOf(j.id));
  // Jobs that can reach themselves through needs: are all part of the loop, whichever one the tool names.
  const inLoop = new Set();
  for (const j of jobs) {
    const seen = new Set();
    const walk = (id) => {
      for (const d of byId.get(id)?.needs ?? []) {
        if (d === j.id) inLoop.add(j.id);
        if (byId.has(d) && !seen.has(d)) { seen.add(d); walk(d); }
      }
    };
    walk(j.id);
  }
  return { ghosts, back, depth, inLoop };
}

const NODE_W = 124, NODE_H = 44, COL_GAP = 56, ROW_GAP = 18, PAD = 18;

function drawGraph() {
  const { jobs, issues } = cur().audit;
  const g = $('#graph');
  g.replaceChildren();
  const { ghosts, back, depth, inLoop } = analyse(jobs);
  const nodes = [
    ...[...ghosts].map((id) => ({ id, ghost: true, depth: 0, line: 0 })),
    ...jobs.map((j) => ({ id: j.id, ghost: false, depth: depth.get(j.id), line: j.line })),
  ].sort((a, b) => a.depth - b.depth || a.line - b.line);
  const rows = new Map();
  for (const n of nodes) {
    n.row = rows.get(n.depth) ?? 0;
    rows.set(n.depth, n.row + 1);
    n.x = PAD + n.depth * (NODE_W + COL_GAP);
    n.y = PAD + n.row * (NODE_H + ROW_GAP);
  }
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const maxDepth = Math.max(...nodes.map((n) => n.depth));
  const W = PAD * 2 + (maxDepth + 1) * NODE_W + maxDepth * COL_GAP;
  const H = PAD * 2 + Math.max(...rows.values()) * (NODE_H + ROW_GAP) - ROW_GAP + (back.size ? 70 : 0);
  g.setAttribute('viewBox', `0 0 ${W} ${H}`);
  g.style.maxWidth = `${Math.round(W * 1.35)}px`;
  g.append(
    s('defs', {},
      s('marker', { id: 'arr', viewBox: '0 0 10 10', refX: 8, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto' }, s('path', { d: 'M1,1 L9,5 L1,9 z', class: 'f-mu' })),
      s('marker', { id: 'arrc', viewBox: '0 0 10 10', refX: 8, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto' }, s('path', { d: 'M1,1 L9,5 L1,9 z', style: 'fill:var(--crit)' }))),
  );
  for (const j of jobs) {
    for (const n of j.needs) {
      const from = byId.get(n), to = byId.get(j.id);
      if (back.has(`${j.id}>${n}`)) {
        const fx = from.x + NODE_W / 2, fy = from.y + NODE_H, tx = to.x + NODE_W / 2, ty = to.y + NODE_H;
        g.append(s('path', { class: 'edge back flow', d: `M${fx},${fy} C${fx},${fy + 52} ${tx},${ty + 52} ${tx},${ty + 3}`, 'marker-end': 'url(#arrc)' }));
        g.append(s('text', { class: 'back-label', x: (fx + tx) / 2, y: Math.max(fy, ty) + 62, 'text-anchor': 'middle' }, 'circular wait'));
      } else {
        const x1 = from.x + NODE_W, y1 = from.y + NODE_H / 2, x2 = to.x - 2, y2 = to.y + NODE_H / 2, dx = Math.max(18, (x2 - x1) / 2);
        g.append(s('path', { class: 'edge flow s-mu', d: `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}`, 'marker-end': 'url(#arr)' }));
      }
    }
  }
  for (const n of nodes) {
    const mine = issues.filter((i) => i.job === n.id && !i.whole_file);
    const worst = mine.reduce((w, i) => (SEV[i.severity] > (SEV[w] ?? 0) ? i.severity : w), null);
    const looped = inLoop.has(n.id);
    const cls = n.ghost ? 'mu' : looped ? 'crit' : worst ? SEV_CLASS[worst] : 'good';
    const label = n.id.length > 15 ? `${n.id.slice(0, 14)}…` : n.id;
    const sub = n.ghost ? 'missing' : looped ? 'in the loop' : mine.length ? `${mine.length} problem${mine.length > 1 ? 's' : ''}` : 'ok';
    const grp = s('g', {
      class: `node${n.ghost ? ' ghost' : ''}${state.job === n.id ? ' sel' : ''}`, tabindex: n.ghost ? null : 0, role: n.ghost ? null : 'button',
      'aria-label': n.ghost ? `${n.id}, a job that does not exist` : `${n.id}, ${sub}. Press to filter the problems`,
    },
      s('rect', { x: n.x, y: n.y, width: NODE_W, height: NODE_H, rx: 8, class: `s-${cls}` }),
      text(n.x + 10, n.y + 19, label, 'f-t1', 13.5, { 'font-weight': 600 }),
      text(n.x + 10, n.y + 35, sub, 'f-mu', 12));
    if (!n.ghost) {
      const toggle = () => { state.job = state.job === n.id ? null : n.id; state.line = null; drawGraph(); renderProblems(); renderSource(); };
      grp.addEventListener('click', toggle);
      grp.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(); } });
    }
    tipOn(grp, n.ghost ? `${n.id}: no job with this name is defined` : `${n.id}: ${sub}${n.line ? `, line ${n.line}` : ''}`);
    g.append(grp);
  }
  $('#graphLegend').replaceChildren(
    ...[['good', 'ok'], ['neutral', 'hint'], ['warn', 'warning'], ['crit', 'error']].map(([c, t]) => h('span', {}, h('i', { class: `dot ${c}` }), t)),
    h('span', {}, '┄ missing job'));
}

// ---- problems and source ---------------------------------------------------------------------------------------
function renderProblems() {
  const { issues } = cur().audit;
  const sorted = [...issues].sort((a, b) => SEV[b.severity] - SEV[a.severity] || a.line - b.line);
  const list = state.job ? sorted.filter((i) => i.job === state.job) : sorted;
  $('#probTitle').textContent = `Problems · ${list.length}${state.job ? ` in ${state.job}` : ''}`;
  $('#clearJob').hidden = !state.job;
  const ul = $('#problems');
  ul.replaceChildren(
    ...(list.length
      ? list.map((i) => h('li', {
        class: state.line === i.line && i.line ? 'on' : '', tabindex: 0,
        onclick: () => { state.line = i.line || null; renderProblems(); renderSource(); },
        onkeydown: (e) => { if (e.key === 'Enter') e.currentTarget.click(); },
      },
      h('span', { class: `sev ${i.severity}`, title: i.severity }, SEV_LETTER[i.severity]),
      h('span', { class: 'msg' }, h('span', { class: 'pill' }, i.code), i.message, i.suggestion ? h('span', { class: 'sug' }, i.suggestion) : ''),
      h('span', { class: 'ln' }, i.whole_file ? 'whole file' : `line ${i.line}`)))
      : [h('li', { class: 'empty' }, state.job ? 'No problems in this job.' : 'Nothing found. Info-level hints would show here too.')]),
  );
}
$('#clearJob').addEventListener('click', () => { state.job = null; state.line = null; drawGraph(); renderProblems(); renderSource(); });

function renderSource() {
  const { content, audit } = cur();
  const flags = new Map();
  for (const i of audit.issues) if (i.line > 0 && SEV[i.severity] > (SEV[flags.get(i.line)] ?? 0)) flags.set(i.line, i.severity);
  const pre = $('#source');
  pre.replaceChildren(
    ...content.replace(/\n$/, '').split('\n').map((t, k) => h('div', {
      class: `${flags.has(k + 1) ? `flag-${flags.get(k + 1)}` : ''}${state.line === k + 1 ? ' on' : ''}`.trim(), 'data-line': k + 1,
    }, h('span', { class: 'n' }, String(k + 1)), h('span', {}, t || ' '))),
  );
  if (state.line) {
    const row = pre.querySelector(`[data-line="${state.line}"]`);
    if (row) pre.scrollTop = Math.max(0, row.offsetTop - pre.clientHeight / 2);
  }
}

// ---- 2. secret check table -------------------------------------------------------------------------------------
const WHERE = { 'env-workflow': 'env: (workflow)', 'env-job': 'env: (job)', 'env-step': 'env: (step)', with: 'with: (action input)' };
const REASON = {
  pattern: 'a regular expression', public: 'a public value (address, plain link, path)', descriptive: 'a branch, repository, licence or algorithm name', reference: 'a reference to another setting', fingerprint: 'a hash or commit id', number: 'a number', version: 'a version',
  path: 'a file path', text: 'plain text', empty: 'empty', word: 'a plain word', variable: 'a database address whose password is only a variable',
};

function renderValues() {
  const { values } = cur().audit;
  const t = $('#valueTable');
  t.replaceChildren(
    h('thead', {}, h('tr', {}, ...['Name', 'Where', 'Value', 'Old name rule', 'Network'].map((c) => h('th', {}, c)))),
    h('tbody', {}, ...(values.length ? values.map((v) => {
      const old = v.heuristic && v.place !== 'with';
      const net = v.skip_reason
        ? h('span', { class: 'badge skip' }, `skipped: ${REASON[v.skip_reason] ?? v.skip_reason}`)
        : h('div', { class: 'cell-net' },
          h('div', { class: 'meter', title: `score ${fmt(v.score)}` }, h('i', { style: `width:${(v.score * 100).toFixed(1)}%` }), h('b', { class: 'tick', style: 'left:20%' }), h('b', { class: 'tick', style: 'left:50%' })),
          h('span', {}, `${fmt(v.score)} `, h('span', { class: `badge ${v.flagged ? 'alarm' : 'quiet'}` }, v.flagged ? 'alarm' : 'quiet')));
      return h('tr', {},
        h('td', { class: 'k' }, v.key, v.job ? h('div', { class: 'muted small' }, `job ${v.job}`) : ''),
        h('td', { class: 'muted' }, WHERE[v.place] ?? v.place),
        h('td', { style: 'font-family:ui-monospace,Menlo,monospace' }, v.preview),
        h('td', {}, h('span', { class: `badge ${old ? 'alarm' : 'quiet'}` }, old ? 'alarm' : 'quiet')),
        h('td', {}, net));
    }) : [h('tr', {}, h('td', { colspan: 5, class: 'empty' }, 'This pipeline has no env: or with: values.'))])),
  );
}

function renderSample() {
  const sm = cur();
  $('#blurb').textContent = sm.blurb;
  drawGraph();
  renderProblems();
  renderSource();
  renderValues();
}

function renderTabs() {
  $('#tabs').replaceChildren(...state.data.samples.map((sm, i) => h('button', {
    class: 'tab', role: 'tab', type: 'button', 'data-sample': sm.id, 'aria-selected': String(i === state.i),
    onclick: () => { state.i = i; state.job = null; state.line = null; renderTabs(); renderSample(); },
  }, sm.title)));
}

// ---- 3. score a value ------------------------------------------------------------------------------------------
const PRESETS = [
  ['Random-looking', 'DEPLOY_PASSWORD', 'Zx9Qm2LkP7vR4tYw8NcB3hJf'],
  ['URL with a password', 'DATABASE_URL', 'postgres://admin:S3cretPass99@db.internal:5432/app'],
  ['Commit id', 'RELEASE_COMMIT', '3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b'],
  ['Build name', 'BUILD_NAME', 'release-candidate-1'],
  ['Short password', 'PASSWORD', 'hunter2'],
];

function labInput() { return [$('#lk').value, $('#lv').value, $('#lw').value]; }

function renderLab() {
  const [key, value, where] = labInput();
  const m = state.model;
  const t = trace(m, key, value, where);
  $('#scoreNum').textContent = fmt(t.score);
  $('#meterFill').style.width = `${(t.score * 100).toFixed(1)}%`;
  $('#verdict').textContent = t.score >= m.sure
    ? `Alarm. The combined score meets the threshold on its own (${fmt(m.sure)} or higher).`
    : t.score >= m.confirm
      ? `Borderline. It becomes an alarm only if the name also looks like a secret, which is what the old name rule decides (score from ${fmt(m.confirm)} to ${fmt(m.sure)}).`
      : `Quiet. The combined score is below the alarm threshold (${fmt(m.confirm)}).`;
  if (t.unsure) $('#verdict').textContent += ` Unsure: between ${fmt(m.unsureLow)} and ${fmt(m.unsureHigh)} the detector cannot place a value reliably, so a person should look.`;

  const W = 760, H = 124, mid = 62, slot = W / 64;
  const max = Math.max(1, ...t.votes.map(Math.abs));
  const svg = $('#neurons');
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  svg.replaceChildren(
    s('path', { class: 'axis', d: `M0,${mid} H${W}` }),
    ...t.votes.map((v, i) => {
      const bh = Math.max(1, (Math.abs(v) / max) * (mid - 6));
      const r = s('rect', { x: i * slot + 1.5, y: v >= 0 ? mid - bh : mid, width: slot - 3, height: bh, rx: 2, class: v >= 0 ? 'f-orange' : 'f-blue' });
      tipOn(r, `neuron ${i + 1}: vote ${v >= 0 ? '+' : ''}${fmt(v)} (fires at ${fmt(t.neurons[i])})`);
      return r;
    }),
  );
  $('#sum').textContent = `Sum of the 64 votes ${fmt(t.z - t.bias)} + bias ${fmt(t.bias)} = ${fmt(t.z)} before the squash: the network alone says ${fmt(t.networkScore)}. ${t.pieces} hashed pieces of the input fired.`;
  const forestSays = 1 / (1 + Math.exp(-t.forestZ));
  $('#forest').replaceChildren(
    h('div', {}, `The 200-tree forest says ${fmt(forestSays)} (logit ${fmt(t.forestZ)}). The verdict averages the two logits: (${fmt(t.z)} + ${fmt(t.forestZ)}) / 2 = ${fmt((t.z + t.forestZ) / 2)}, squashed to ${fmt(t.score)}. What moved the forest most:`),
    ...t.forestTop.map((x) => h('div', {}, `${x.push >= 0 ? '▲ towards secret' : '▼ towards harmless'}: ${x.input} (${x.push >= 0 ? '+' : ''}${fmt(x.push)})`)),
  );
  $('#seen').replaceChildren(
    h('dt', {}, 'words in the name'), h('dd', {}, t.keyWords.join(', ') || '(none)'),
    h('dt', {}, 'shape of the value'), h('dd', {}, t.shape || '(empty)'),
    ...t.dense.flatMap(([name, v]) => [h('dt', {}, name), h('dd', {}, fmt(v))]),
  );
  $('#whyBox').className = 'why muted small';
  $('#whyBox').textContent = 'Press the button: the value is rescored with four characters removed at a time, and the characters that moved the score are coloured.';
}

$('#whyBtn').addEventListener('click', () => {
  const [key, value, where] = labInput();
  const box = $('#whyBox');
  if (!value) { box.textContent = 'Type a value first.'; return; }
  const w = occlude(state.model, key, value, where);
  const max = Math.max(...w.deltas.map(Math.abs), 1e-6);
  box.className = 'why';
  box.replaceChildren(
    h('div', { class: 'chars' }, ...w.all.map((c, i) => {
      const d = i < w.covered ? w.deltas[i] : 0;
      const sp = h('span', {}, c);
      if (Math.abs(d) >= 0.005) {
        sp.style.background = `color-mix(in srgb, var(${d > 0 ? '--orange' : '--blue'}) ${Math.round(18 + 62 * Math.abs(d) / max)}%, transparent)`;
        sp.title = `${d > 0 ? '+' : '-'}${Math.abs(d * 100).toFixed(0)} points from the pieces around this character`;
      }
      return sp;
    })),
    h('div', { class: 'pts' },
      h('span', {}, 'The name moves the score by ', h('b', {}, `${w.nameEffect >= 0 ? '+' : '-'}${Math.abs(w.nameEffect).toFixed(0)} points`)),
      h('span', {}, 'The value moves it by ', h('b', {}, `${w.valueEffect >= 0 ? '+' : '-'}${Math.abs(w.valueEffect).toFixed(0)} points`))),
    h('p', { class: 'muted small' }, 'Orange: removing the characters around here lowers the score, so this part pushes towards "secret". Blue: removing them raises it, so it pushes towards "harmless".'
      + (w.all.length > w.covered ? ` Only the first ${w.covered} characters are tested.` : '')
      + ' This is what the model does, not proof of how a person would judge the value.'),
  );
});

// ---- 4. evidence charts ----------------------------------------------------------------------------------------
const METRICS = [
  ['f1', 'F1', 1, false], ['precision', 'Precision', 1, false], ['recall', 'Recall', 1, false],
  ['unseen_provider_recall', 'Recall on unseen providers', 1, false], ['false_alarms_per_1000', 'False alarms per 1,000', 500, true],
];
const MODEL_LABEL = { 'original heuristic': 'Original rule', 'heuristic + exact rules': 'Rule + exact filters', 'shipped model': 'Previous model', 'new model': 'Shipped model' };

function drawPolicies(mi) {
  const [key, label, vmax, lowerBetter] = METRICS[mi];
  const svg = $('#chartPolicies');
  const W = 760, rowH = 44, x0 = 210, span = W - x0 - 80;
  const rows = state.proof.held_out;
  svg.setAttribute('viewBox', `0 0 ${W} ${rows.length * rowH + 28}`);
  svg.replaceChildren(
    s('path', { class: 'axis', d: `M${x0},4 V${rows.length * rowH + 4}` }),
    ...rows.flatMap((r, i) => {
      const y = 12 + i * rowH, v = r[key], w = Math.max(2, (v / vmax) * span);
      const bar = s('rect', { x: x0, y, width: w, height: 22, rx: 4, class: r.id === 'new model' ? 'f-blue' : 'f-neutral' });
      tipOn(bar, `${MODEL_LABEL[r.id]}: ${label} ${key === 'false_alarms_per_1000' ? fmt(v, 1) : fmt(v, 3)}${lowerBetter ? ' (lower is better)' : ''}`);
      return [text(0, y + 16, MODEL_LABEL[r.id], 'f-t2', 13), bar, text(x0 + w + 8, y + 16, key === 'false_alarms_per_1000' ? fmt(v, 1) : fmt(v, 3), 'f-t1', 13, { 'font-weight': 600 })];
    }),
  );
}

function drawTrain(k) {
  const t = state.proof.training;
  const svg = $('#chartTrain');
  const W = 520, H = 280, l = 52, r = 14, top = 14, b = 38;
  const [lo, hi, ticks, f] = k === 1 ? [0, 0.3, [0, 0.1, 0.2, 0.3], (v) => v.toFixed(1)] : [0.95, 1, [0.95, 0.97, 0.99], (v) => v.toFixed(2)];
  const X = (e) => scale(e, 1, 40, l, W - r), Y = (v) => scale(Math.min(Math.max(v, lo), hi), lo, hi, H - b, top);
  const line = (rows, cls) => s('path', { d: rows.map((p, i) => `${i ? 'L' : 'M'}${X(p[0]).toFixed(1)},${Y(p[k]).toFixed(1)}`).join(' '), fill: 'none', class: cls, 'stroke-width': 2, 'stroke-linejoin': 'round' });
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  const cross = s('path', { class: 's-mu', d: 'M0,0', 'stroke-width': 1, opacity: 0 });
  const d1 = s('circle', { r: 4.5, class: 'f-orange s-surface', 'stroke-width': 2, opacity: 0 });
  const d2 = s('circle', { r: 4.5, class: 'f-blue s-surface', 'stroke-width': 2, opacity: 0 });
  const bestAp = t.stage2.find((p) => p[0] === t.best_epoch);
  const hit = s('rect', { x: l, y: top, width: W - l - r, height: H - b - top, fill: 'transparent' });
  hit.addEventListener('pointermove', (e) => {
    const box = svg.getBoundingClientRect();
    const px = ((e.clientX - box.left) / box.width) * W;
    const ep = Math.max(1, Math.min(40, Math.round(scale(px, l, W - r, 1, 40))));
    const a = t.stage1[ep - 1], c = t.stage2[ep - 1];
    cross.setAttribute('d', `M${X(ep)},${top} V${H - b}`);
    d1.setAttribute('cx', X(ep)); d1.setAttribute('cy', Y(a[k]));
    d2.setAttribute('cx', X(ep)); d2.setAttribute('cy', Y(c[k]));
    [cross, d1, d2].forEach((n) => n.setAttribute('opacity', 1));
    tip.textContent = `epoch ${ep} · stage 1: ${a[k].toFixed(4)} · stage 2: ${c[k].toFixed(4)}${ep === t.best_epoch ? ' · best epoch of stage 2' : ''}`;
    tip.hidden = false;
    placeTip(e);
  });
  hit.addEventListener('pointerleave', () => { tip.hidden = true; [cross, d1, d2].forEach((n) => n.setAttribute('opacity', 0)); });
  svg.replaceChildren(
    ...ticks.flatMap((v) => [s('path', { class: v === ticks[0] ? 'axis' : 'grid', d: `M${l},${Y(v)} H${W - r}` }), text(l - 8, Y(v) + 4, f(v), 'f-mu', 11, { 'text-anchor': 'end' })]),
    ...[1, 10, 20, 30, 40].map((e) => text(X(e), H - b + 18, e, 'f-mu', 11, { 'text-anchor': 'middle' })),
    text((l + W - r) / 2, H - 6, k === 1 ? 'epoch · training loss (lower is better)' : 'epoch · validation average precision (axis from 0.95)', 'f-mu', 11, { 'text-anchor': 'middle' }),
    line(t.stage1, 's-orange'), line(t.stage2, 's-blue'),
    ...(k === 2 ? [s('circle', { cx: X(t.best_epoch), cy: Y(bestAp[2]), r: 5, class: 'f-blue s-surface', 'stroke-width': 2 }), text(X(t.best_epoch) + 9, Y(bestAp[2]) + 20, `best: epoch ${t.best_epoch}`, 'f-t1', 11.5, { 'font-weight': 600 })] : []),
    cross, d1, d2, hit,
  );
}

function drawCal() {
  const cal = state.proof.seeds.calibration;
  const svg = $('#chartCal');
  const W = 360, H = 360, l = 46, top = 12, size = 296;
  const X = (v) => scale(v, 0, 1, l, l + size), Y = (v) => scale(v, 0, 1, top + size, top);
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  svg.style.maxWidth = '420px';
  svg.replaceChildren(
    ...[0, 0.25, 0.5, 0.75, 1].flatMap((v) => [
      s('path', { class: v === 0 ? 'axis' : 'grid', d: `M${l},${Y(v)} H${l + size}` }), s('path', { class: 'grid', d: `M${X(v)},${top} V${top + size}` }),
      text(l - 8, Y(v) + 4, v.toFixed(2), 'f-mu', 11, { 'text-anchor': 'end' }), text(X(v), top + size + 16, v.toFixed(2), 'f-mu', 11, { 'text-anchor': 'middle' }),
    ]),
    s('path', { class: 's-mu', d: `M${X(0)},${Y(0)} L${X(1)},${Y(1)}`, 'stroke-width': 1 }),
    text(l + 10, top + 22, 'diagonal = a score that is exactly right', 'f-mu', 11),
    text(l + size / 2, H - 6, 'mean predicted score in the bin', 'f-mu', 11, { 'text-anchor': 'middle' }),
    s('path', { d: cal.map((c, i) => `${i ? 'L' : 'M'}${X(c.mean_score)},${Y(c.fraction_secret)}`).join(' '), fill: 'none', class: 's-blue', 'stroke-width': 2, 'stroke-linejoin': 'round' }),
    ...cal.map((c) => {
      const dot = s('circle', { cx: X(c.mean_score), cy: Y(c.fraction_secret), r: 5.5, class: 'f-blue s-surface', 'stroke-width': 2 });
      tipOn(dot, `scores ${c.lo.toFixed(1)} to ${c.hi.toFixed(1)}: ${(c.fraction_secret * 100).toFixed(1)}% really were secrets, mean score ${c.mean_score.toFixed(2)}, ${c.n.toLocaleString('en')} values`);
      return dot;
    }),
  );
  const mid = cal.slice(1, -1).map((c) => c.n);
  $('#calNote').textContent = `The network alone, without the forest. Expected calibration error ${state.proof.seeds.ece_run1.toFixed(3)} for this run, ${state.proof.seeds.ece.toFixed(3)} averaged over 5 runs. ${cal[0].n.toLocaleString('en')} held-out values land in the lowest bin and ${cal.at(-1).n.toLocaleString('en')} in the highest; each bin between holds only ${Math.min(...mid)} to ${Math.max(...mid)}, so those points are noisy.`;
}

function chips(el, labels, onpick, start = 0) {
  const draw = (sel) => el.replaceChildren(...labels.map((l, i) => h('button', { class: 'chip', role: 'tab', type: 'button', 'aria-selected': String(i === sel), onclick: () => { draw(i); onpick(i); } }, l)));
  draw(start);
}

// ---- start -----------------------------------------------------------------------------------------------------
async function main() {
  try {
    const get = (f) => fetch(f).then((r) => { if (!r.ok) throw new Error(`${f}: ${r.status}`); return r.json(); });
    const [data, weights, forest, proof] = await Promise.all([get('samples.json'), get('secret_model.json'), get('secret_trees.json'), get('proof.json')]);
    Object.assign(state, { data, model: loadModel(weights, forest), proof });
  } catch (e) {
    $('#flow').prepend(h('p', { class: 'note' }, `Could not load the page data (${e.message}). Serve this folder over http, for example with python3 -m http.server.`));
    return;
  }
  $('#ver').textContent = `v${state.data.version}`;
  $('#builtWith').textContent = `pipechecker ${state.data.version}`;
  renderTabs();
  renderSample();
  $('#presets').replaceChildren(...PRESETS.map(([name, k, v]) => h('button', { class: 'preset', type: 'button', onclick: () => { $('#lk').value = k; $('#lv').value = v; renderLab(); } }, name)));
  for (const id of ['#lk', '#lv', '#lw']) $(id).addEventListener('input', renderLab);
  renderLab();
  chips($('#metricChips'), METRICS.map((m) => m[1]), drawPolicies);
  drawPolicies(0);
  chips($('#trainChips'), ['Loss', 'Validation precision'], (i) => drawTrain(i + 1));
  drawTrain(1);
  drawCal();
}
main();
