/* ==========================================================================
   MDG Emu — painel de progresso
   Busca progress.json a cada 5s (cache-busted) e renderiza todos os painéis.
   ========================================================================== */
(() => {
  'use strict';

  const POLL_MS = 5000;

  // Dados mínimos caso o arquivo JSON não possa ser lido (ex.: abrir index.html
  // direto do disco, onde fetch() é bloqueado pelo navegador).
  const FALLBACK = {
    project: { name: 'MDG Emu', commitCount: 85, crates: [], updateBasis: 'M6 avançado; jogo cria device D3D8, texturas e inicializa DirectSound.' },
    metrics: {
      instructions: 50000000, instructionsLabel: 'instruções verificadas (JIT = interp)',
      fps: 0, fpsLabel: 'jogo ainda não renderiza (overlay pronto)', mode: 'JIT',
      divergences: 0, tests: 45, clippyClean: true,
      blocker: 'RenderWare: memcmp(16) em 0x50f33c com operando null', lastRun: new Date().toISOString(),
    },
    milestones: [
      ['M0', 'Ambiente', 100, 'done'], ['M1', 'Arquitetura e esqueleto', 100, 'done'],
      ['M2', 'Radiografia do jogo', 100, 'done'], ['M3', 'Primeiro código x86', 100, 'done'],
      ['M4', 'CPU / runtime completos', 100, 'done'], ['M5', 'Janela / mensagens / entrada', 70, 'progress'],
      ['M6', 'D3D8 mínimo', 85, 'progress'], ['M7', 'Pipeline fixo', 35, 'progress'],
      ['M8', 'Madagascar até o menu', 25, 'blocked'], ['M9', 'JIT x86 → AArch64', 72, 'progress'],
      ['M10', 'Áudio e entrada', 55, 'progress'], ['M11', 'Shaders 1.x', 0, 'todo'],
      ['M12', 'Loop de perfeição', 0, 'todo'], ['M13', 'App Android / UI', 60, 'progress'],
      ['M14', 'Backend Android (Fase 2)', 45, 'progress'],
    ].map(([id, name, percent, status]) => ({ id, name, percent, status, detail: '' })),
    components: [],
    jit: {
      fixes: [
        { hash: '90ed595', title: 'RET X30 em vez de X0', detail: 'O emissor gerava RET X0 (0xD65F0000) em vez de RET X30 (0xD65F03C0); o código traduzido pulava para lixo.', tag: 'aparelho' },
        { hash: '90ed595', title: 'Flush de cache I/D', detail: 'Faltavam dc cvau + ic ivau: no arm64 o mprotect(W^X) não invalida o cache de instruções.', tag: 'aparelho' },
        { hash: '88f37d6', title: 'Escala do SIB', detail: 'O scale do SIB era tratado como log2 em vez do multiplicador real.', tag: 'verificador' },
      ],
      coverage: ['mov', 'add', 'sub', 'and/or/xor', 'inc', 'dec', 'jmp/jcc', 'call/ret', 'flags'],
      notCovered: ['lea (recusado)', 'operandos de 16 bits', 'memória do guest (vai ao interpretador)'],
      benchmark: { speedup: 1.3, blockLength: 9 },
    },
    madagascar: {
      works: [
        'Passa do boot e executa a CRT estática do MSVC.',
        'Cria o dispositivo D3D8 e texturas; chega ao BeginScene.',
        'DirectSound com buffers 3D, notify, listener e IKsPropertySet.',
        'Roda estável no loop de engine até estourar EMU_BUDGET.',
      ],
      missing: [
        'Não renderiza: Clear 0 / DrawPrimitive 0 / Present 0.',
        'Para no memcmp de 16 bytes em 0x50f33c com operando null.',
        'RwFindPlugin não acha handler de stream; RwStreamOpen falha.',
        'SEH de FP existe, mas sem unwinding real o handler não roda.',
      ],
      counters: { clear: 0, drawPrimitive: 0, present: 0 },
      blocker: {
        title: 'RenderWare não carrega o plugin de stream',
        detail: 'O registro dos handlers de stream depende de código/dados que ainda não fornecemos.',
        path: '0x50f33c ← 0x50e610 ← RwFindPlugin 0x50eab0 ← RwStreamOpen 0x50aba0',
      },
    },
    evidence: { frameColor: [0.13, 0.33, 0.67] },
    gallery: [
      { file: 'assets/fps-overlay-jit.svg', title: 'Overlay de FPS no Android', caption: 'App com Surface aberta e modo JIT no overlay.', badge: 'Android / M14' },
      { file: 'assets/d3d8-frame-320x200.svg', title: 'Frame D3D8 → Vulkan', caption: '320x200, Clear 0xFF2255AA → pixels (34, 85, 170).', badge: 'M7 · reconstrução' },
      { file: 'assets/benchmark-jit.svg', title: 'JIT: equivalência × desempenho', caption: '0 divergências em 50M instruções; ~1,3× mais lento.', badge: 'M9' },
      { file: 'assets/d3d8-clear-vulkan.png', title: 'Clear real no Turnip', caption: 'Prova headless do backend Vulkan.', badge: 'evidência real', kind: 'real' },
    ],
    commits: [
      { hash: 'e810056', date: new Date().toISOString(), message: 'ci: d3d8_frame e binário de diagnóstico', tag: 'CI' },
      { hash: '88f37d6', date: new Date().toISOString(), message: 'JIT: agora é EXATAMENTE equivalente ao interpretador', tag: 'JIT' },
      { hash: '90ed595', date: new Date().toISOString(), message: 'JIT: funciona no aparelho!', tag: 'JIT' },
    ],
    commitTags: ['Todos', 'JIT', 'Android', 'D3D8', 'Docs'],
    generatedAt: new Date().toISOString(),
  };

  const $ = (sel) => document.querySelector(sel);
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const num = (n) => Number(n || 0).toLocaleString('pt-BR');
  const STATUS_LABEL = { done: 'concluído', progress: 'em andamento', blocked: 'bloqueado', todo: 'não iniciado' };

  let data = FALLBACK;
  let offline = false;
  let activeTag = 'Todos';
  let visibleCommits = 12;
  let chart = null;
  let lastSync = Date.now();

  /* ── Carregamento ─────────────────────────────────────────────────── */
  async function load() {
    try {
      const res = await fetch('progress.json?t=' + Date.now(), { cache: 'no-store' });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const json = await res.json();
      if (!json || !json.metrics) throw new Error('JSON inválido');
      data = json;
      offline = false;
      lastSync = Date.now();
    } catch (err) {
      if (!offline) console.warn('[mdg-emu] progress.json indisponível; usando dados locais:', err);
      data = FALLBACK;
      offline = true;
    }
    renderAll();
  }

  /* ── Painel de métricas ───────────────────────────────────────────── */
  function renderMetrics() {
    const m = data.metrics;
    const cards = [
      {
        label: 'Instruções', value: num(m.instructions), sub: m.instructionsLabel,
        icon: 'i-cpu', cls: 'info',
      },
      {
        label: 'FPS', value: m.fps > 0 ? String(m.fps) : '—', sub: m.fpsLabel,
        icon: 'i-activity', cls: 'info',
      },
      {
        label: 'Modo', value: esc(m.mode), sub: m.jitActive ? 'JIT ativo no overlay' : 'interpretador',
        icon: 'i-bolt', cls: 'info',
      },
      {
        label: 'Divergências', value: num(m.divergences), sub: 'EMU_JIT_VERIFY=1',
        icon: 'i-shield', cls: 'good',
      },
      {
        label: 'Testes', value: num(m.tests), sub: 'cargo test --workspace',
        icon: 'i-check', cls: 'good',
      },
      {
        label: 'Clippy', value: m.clippyClean ? 'limpo' : 'avisos', sub: '-D warnings',
        icon: 'i-terminal', cls: m.clippyClean ? 'good' : 'warn',
      },
    ];
    $('#metrics').innerHTML = cards.map((c) => `
      <div class="metric ${c.cls}">
        <span class="metric-label"><svg class="ico"><use href="#${c.icon}"/></svg>${c.label}</span>
        <strong class="metric-value">${c.value}</strong>
        <span class="metric-sub" title="${esc(c.sub)}">${esc(c.sub)}</span>
      </div>`).join('');
    $('#blocker-text').textContent = m.blocker;
    $('#sync-label').textContent = offline ? 'offline · dados locais' : 'sincronizado';
    $('#stamp-commits').textContent = num(data.project.commitCount || data.commits.length);
  }

  /* ── Marcos e componentes ─────────────────────────────────────────── */
  function renderProgress() {
    const ms = data.milestones || [];
    $('#milestones').innerHTML = ms.map((m) => `
      <article class="milestone ${esc(m.status)}">
        <div class="milestone-top">
          <span class="milestone-id">${esc(m.id)}</span>
          <span class="status ${esc(m.status)}">${esc(STATUS_LABEL[m.status] || m.status)}</span>
        </div>
        <h3>${esc(m.name)}</h3>
        <p>${esc(m.detail || '—')}</p>
        <div class="bar"><i style="width:${Number(m.percent) || 0}%"></i></div>
        <div class="milestone-foot"><span>progresso</span><span>${Number(m.percent) || 0}%</span></div>
      </article>`).join('');

    const avg = ms.length ? Math.round(ms.reduce((a, m) => a + (Number(m.percent) || 0), 0) / ms.length) : 0;
    $('#overall-percent').textContent = avg + '%';

    const cs = data.components || [];
    $('#components').innerHTML = cs.length ? cs.map((c) => `
      <div class="component">
        <div class="component-top"><strong>${esc(c.name)}</strong><span class="crate">${esc(c.crate)}</span></div>
        <p>${esc(c.detail)}</p>
        <div class="bar"><i style="width:${Number(c.percent) || 0}%"></i></div>
        <div class="component-foot"><span>${Number(c.percent) || 0}%</span><span>${esc(c.crate)}</span></div>
      </div>`).join('') : '<p style="color:var(--dim);font-size:12px">Execute <code>scripts/update_progress.py</code> para carregar os componentes.</p>';
  }

  /* ── JIT ──────────────────────────────────────────────────────────── */
  function renderJit() {
    const j = data.jit;
    $('#jit-fixes').innerHTML = (j.fixes || []).map((f) => `
      <details class="fix">
        <summary><span class="hash">${esc(f.hash)}</span>${esc(f.title)}<span class="fix-tag">${esc(f.tag)}</span></summary>
        <p>${esc(f.detail)}</p>
      </details>`).join('');

    const chips = [
      ...(j.coverage || []).map((c) => `<span class="chip">${esc(c)}</span>`),
      ...(j.notCovered || []).map((c) => `<span class="chip no">${esc(c)}</span>`),
    ].join('');
    $('#jit-coverage').innerHTML = chips;
    renderChart();
  }

  function renderChart() {
    const box = $('.chart-box');
    if (!box) return;
    const slower = Number(data.jit?.benchmark?.speedup) || 1.3;
    const jitSpeed = Math.round((1 / slower) * 100) / 100;
    if (typeof Chart === 'undefined') {
      box.innerHTML = `
        <div style="display:grid;gap:14px;padding-top:18px">
          <div><div style="display:flex;justify-content:space-between;font-size:12px;color:var(--muted)"><span>Interpretador</span><span>1,00×</span></div><div class="bar"><i style="width:100%;background:var(--blue)"></i></div></div>
          <div><div style="display:flex;justify-content:space-between;font-size:12px;color:var(--muted)"><span>JIT (atual)</span><span>${String(jitSpeed).replace('.', ',')}×</span></div><div class="bar"><i style="width:${jitSpeed * 100}%;background:var(--green)"></i></div></div>
        </div>`;
      return;
    }
    if (chart) { chart.destroy(); chart = null; }
    const ctx = $('#jitChart');
    if (!ctx) return;
    chart = new Chart(ctx, {
      type: 'bar',
      data: {
        labels: ['Interpretador', 'JIT (atual)'],
        datasets: [{
          label: 'Velocidade relativa',
          data: [1, jitSpeed],
          backgroundColor: ['rgba(46,168,255,.75)', 'rgba(24,224,160,.75)'],
          borderColor: ['#2ea8ff', '#18e0a0'],
          borderWidth: 1,
          borderRadius: 7,
          barThickness: 34,
        }],
      },
      options: {
        indexAxis: 'y',
        responsive: true,
        maintainAspectRatio: false,
        animation: { duration: 700 },
        plugins: {
          legend: { display: false },
          tooltip: { callbacks: { label: (c) => ' ' + Number(c.raw).toFixed(2).replace('.', ',') + '× (relativo)' } },
        },
        scales: {
          x: { min: 0, max: 1.1, ticks: { color: '#8fa4c0', callback: (v) => Number(v).toFixed(2).replace('.', ',') + '×' }, grid: { color: '#1a2941' } },
          y: { ticks: { color: '#d7ecff', font: { size: 12 } }, grid: { display: false } },
        },
      },
    });
  }

  /* ── Madagascar ───────────────────────────────────────────────────── */
  function renderMadagascar() {
    const g = data.madagascar;
    $('#mad-works').innerHTML = (g.works || []).map((w) => `<li>${esc(w)}</li>`).join('');
    $('#mad-missing').innerHTML = (g.missing || []).map((w) => `<li>${esc(w)}</li>`).join('');
    const counters = g.counters || {};
    const labels = { clear: 'Clear', drawPrimitive: 'DrawPrimitive', present: 'Present' };
    $('#mad-counters').innerHTML = Object.keys(labels).map((k) => `
      <div class="counter"><strong>${num(counters[k])}</strong><span>${labels[k]}</span></div>`).join('');
    $('#blocker-title').textContent = g.blocker?.title || 'Bloqueio atual';
    $('#blocker-desc').textContent = g.blocker?.detail || '';
    $('#blocker-path').textContent = g.blocker?.path || '';
  }

  /* ── Galeria ──────────────────────────────────────────────────────── */
  function renderGallery() {
    $('#gallery').innerHTML = (data.gallery || []).map((s) => `
      <article class="shot" data-src="${esc(s.file)}" data-title="${esc(s.title)}" data-caption="${esc(s.caption)}" tabindex="0" role="button" aria-label="Ampliar: ${esc(s.title)}">
        <div class="shot-frame"><img src="${esc(s.file)}" alt="${esc(s.title)}" loading="lazy"></div>
        <div class="shot-body">
          <div class="shot-title"><strong>${esc(s.title)}</strong><span class="shot-badge ${s.kind === 'real' ? 'real' : ''}">${esc(s.badge)}</span></div>
          <p>${esc(s.caption)}</p>
        </div>
      </article>`).join('');
  }

  /* ── Feed de commits ──────────────────────────────────────────────── */
  function renderFeed() {
    const commits = data.commits || [];
    const tags = ['Todos', ...new Set([...(data.commitTags || []), ...commits.map((c) => c.tag)])]
      .filter((t) => t !== 'Core' || commits.some((c) => c.tag === 'Core'));
    $('#filters').innerHTML = tags.map((t) => `<button class="filter ${t === activeTag ? 'active' : ''}" type="button" data-tag="${esc(t)}">${esc(t)}</button>`).join('');
    $('#filters').querySelectorAll('.filter').forEach((b) => {
      b.addEventListener('click', () => {
        activeTag = b.dataset.tag;
        visibleCommits = 12;
        renderFeed();
      });
    });

    const filtered = activeTag === 'Todos' ? commits : commits.filter((c) => c.tag === activeTag);
    const shown = filtered.slice(0, visibleCommits);
    $('#timeline').innerHTML = shown.map((c) => {
      const date = new Date(c.date);
      const dateStr = isNaN(date) ? '' : date.toLocaleDateString('pt-BR', { day: '2-digit', month: 'short', year: 'numeric' });
      return `<li class="commit">
        <div class="commit-meta"><span class="commit-hash">${esc(c.hash)}</span><span class="commit-tag">${esc(c.tag)}</span><span class="commit-date">${esc(dateStr)}</span></div>
        <p class="commit-msg">${esc(c.message)}</p>
      </li>`;
    }).join('');
    $('#feed-count').textContent = `${shown.length} de ${filtered.length} · ${commits.length} no total`;
    $('#load-more').parentNode.hidden = shown.length >= filtered.length;
    $('#footer-generated').textContent = 'atualizado em ' + (new Date(data.generatedAt || Date.now()).toLocaleString('pt-BR'));
    $('#footer-commits').textContent = `${commits.length} commits · ${(data.project?.crates || []).length || 20} crates`;
  }

  /* ── Render geral ─────────────────────────────────────────────────── */
  function renderAll() {
    renderMetrics();
    renderProgress();
    renderJit();
    renderMadagascar();
    renderGallery();
    renderFeed();
    updateClock();
  }

  function updateClock() {
    const secs = Math.max(0, Math.floor((Date.now() - lastSync) / 1000));
    const label = secs < 5 ? 'agora' : secs < 60 ? `há ${secs}s` : `há ${Math.floor(secs / 60)}min`;
    $('#last-update').textContent = offline ? 'dados locais' : label;
    $('#live-pill-text').textContent = offline ? 'offline' : 'ao vivo';
  }

  /* ── Interações ───────────────────────────────────────────────────── */
  function initInteractions() {
    $('#load-more').addEventListener('click', () => { visibleCommits += 12; renderFeed(); });

    const lb = $('#lightbox');
    const open = (src, title, caption) => {
      $('#lightbox-img').src = src;
      $('#lightbox-img').alt = title;
      $('#lightbox-caption').textContent = `${title} — ${caption}`;
      lb.hidden = false;
    };
    const close = () => { lb.hidden = true; $('#lightbox-img').src = ''; };
    $('#gallery').addEventListener('click', (e) => {
      const shot = e.target.closest('.shot');
      if (shot) open(shot.dataset.src, shot.dataset.title, shot.dataset.caption);
    });
    $('#gallery').addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      const shot = e.target.closest('.shot');
      if (shot) { e.preventDefault(); open(shot.dataset.src, shot.dataset.title, shot.dataset.caption); }
    });
    $('#lightbox-close').addEventListener('click', close);
    lb.addEventListener('click', (e) => { if (e.target === lb) close(); });
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !lb.hidden) close(); });

    const obs = new IntersectionObserver((entries) => {
      entries.forEach((en) => { if (en.isIntersecting) { en.target.classList.add('visible'); obs.unobserve(en.target); } });
    }, { threshold: 0.08 });
    document.querySelectorAll('.reveal').forEach((el) => obs.observe(el));
  }

  /* ── Boot ─────────────────────────────────────────────────────────── */
  initInteractions();
  load();
  setInterval(load, POLL_MS);
  setInterval(updateClock, 1000);
})();
