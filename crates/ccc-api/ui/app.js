(() => {
  const state = {
    repos: [],
    repoId: null,
    lastBundleId: null,
    lastImpact: null,
    graphAsTable: false,
    memoryTab: "memories",
    activity: [],
  };

  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
      ...opts,
    });
    const text = await res.text();
    try { return { ok: res.ok, status: res.status, json: JSON.parse(text) }; }
    catch { return { ok: res.ok, status: res.status, text }; }
  }

  function switchView(name) {
    document.querySelectorAll(".view").forEach((v) => v.classList.remove("active"));
    document.querySelectorAll(".nav-item").forEach((b) => b.classList.toggle("active", b.dataset.view === name));
    const el = $("view-" + name);
    if (el) el.classList.add("active");
    if (name === "agents") loadActivity();
    if (name === "memory") loadMemoryTab();
    if (name === "verify") loadPolicies();
  }

  document.querySelectorAll(".nav-item").forEach((b) => b.addEventListener("click", () => switchView(b.dataset.view)));
  document.addEventListener("keydown", (e) => {
    if (["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement.tagName)) return;
    const views = ["overview", "agents", "compiler", "graph", "memory", "verify", "eval", "integrations"];
    if (e.key >= "1" && e.key <= "8") switchView(views[Number(e.key) - 1]);
    if (e.key === "t" && $("view-graph").classList.contains("active")) {
      state.graphAsTable = !state.graphAsTable;
      renderImpact();
    }
  });

  function setDrift(current) {
    const pill = $("drift-pill");
    if (current === true) { pill.className = "pill pill-ok"; pill.textContent = "index: current"; }
    else if (current === false) { pill.className = "pill pill-warn"; pill.textContent = "index: stale (drift)"; }
    else { pill.className = "pill pill-muted"; pill.textContent = "index: unknown"; }
  }

  async function loadRepos() {
    const r = await api("/v1/repositories");
    state.repos = (r.json && r.json.data) || [];
    const sel = $("repo-select");
    sel.innerHTML = state.repos.map((repo) => `<option value="${esc(repo.repository_id)}">${esc(repo.name || repo.root_path || repo.repository_id)}</option>`).join("");
    if (!state.repoId && state.repos.length) state.repoId = state.repos[0].repository_id;
    if (state.repoId) sel.value = state.repoId;
    await loadOverview();
  }

  async function loadOverview() {
    if (!state.repoId) {
      $("overview-cards").innerHTML = `<div class="stat"><div class="stat-label">Status</div><div class="stat-val">No repo registered</div></div>`;
      return;
    }
    const [meta, snaps, rules] = await Promise.all([
      api(`/v1/repositories/${state.repoId}`),
      api(`/v1/repositories/${state.repoId}/snapshots`),
      api(`/v1/rules/audit?repo=${encodeURIComponent(state.repoId)}`),
    ]);
    const current = meta.json?.meta?.index_current;
    setDrift(current);
    const snapList = snaps.json?.data || [];
    const rulesData = rules.json?.data || { stale_count: 0, broken_count: 0, rule_files_scanned: [] };
    const banner = $("rules-banner");
    if ((rulesData.stale_count || 0) + (rulesData.broken_count || 0) > 0) {
      banner.classList.remove("hidden");
      banner.innerHTML = `<strong>Agent Rules Freshness Alert:</strong> ${rulesData.stale_count} stale and ${rulesData.broken_count} broken section(s) across ${rulesData.rule_files_scanned.length} rule file(s). Open <strong>WB-05</strong> to inspect.`;
    } else {
      banner.classList.add("hidden");
    }
    $("overview-cards").innerHTML = `
      <div class="stat"><div class="stat-label">Snapshots</div><div class="stat-val">${snapList.length}</div></div>
      <div class="stat"><div class="stat-label">Index Freshness</div><div class="stat-val">${current ? "Current" : "Drift"}</div></div>
      <div class="stat"><div class="stat-label">Rule Files Audited</div><div class="stat-val">${rulesData.rule_files_scanned.length}</div></div>`;
    $("snapshots-table").innerHTML = `<table><thead><tr><th>Snapshot ID</th><th>Commit</th><th>Dirty</th><th>Created</th></tr></thead><tbody>${
      snapList.slice(0, 12).map((s) => `<tr><td><code>${esc(s.snapshot_id)}</code></td><td><code>${esc((s.commit_sha || "").slice(0, 10))}</code></td><td>${s.is_dirty ? "yes" : "no"}</td><td>${esc(s.created_at)}</td></tr>`).join("")
    }</tbody></table>`;
  }

  async function loadActivity() {
    const r = await api("/v1/agents/activity");
    state.activity = r.json?.data || [];
    renderActivity();
  }
  function renderActivity() {
    $("agents-table").innerHTML = state.activity.length === 0
      ? `<p class="muted">No MCP activity recorded yet. Connect Claude Code, Cursor, or Antigravity to <code>http://127.0.0.1:7713/mcp</code>.</p>`
      : `<table><thead><tr><th>Time</th><th>Method</th><th>Tool / Resource</th><th>Latency</th><th>Status</th></tr></thead><tbody>${
          state.activity.slice().reverse().map((a) => `<tr><td>${esc(a.timestamp)}</td><td><code>${esc(a.method)}</code></td><td><code>${esc(a.name)}</code></td><td>${a.latency_ms}ms</td><td><span class="pill ${a.ok ? "pill-ok" : "pill-err"}">${a.ok ? "ok" : "error"}</span></td></tr>`).join("")
        }</tbody></table>`;
  }

  $("compile-budget").addEventListener("input", (e) => { $("budget-label").textContent = e.target.value; });
  $("btn-compile").addEventListener("click", async () => {
    const task = $("compile-task").value.trim();
    if (!task) return;
    const budget = Number($("compile-budget").value);
    const cache_stable = $("compile-cache-stable").checked;
    const memory_quota_pct = Number($("compile-mem-quota").value);
    const r = await api("/v1/context/compile", {
      method: "POST",
      body: JSON.stringify({ repo: state.repoId, task, budget, cache_stable, memory_quota_pct }),
    });
    const b = r.json?.data;
    if (!b) return;
    state.lastBundleId = b.bundle_id;
    let sym = 0, dep = 0, test = 0, mem = 0;
    for (const i of b.items || []) {
      if (i.channel === "symbol" || i.channel === "lexical") sym += i.token_cost;
      else if (i.channel === "test") test += i.token_cost;
      else if (i.channel === "memory") mem += i.token_cost;
      else dep += i.token_cost;
    }
    const tot = Math.max(b.budget_tokens || 1, 1);
    const panel = $("compile-result");
    panel.classList.remove("hidden");
    panel.innerHTML = `
      <div class="row-between">
        <div><strong>Bundle <code>${esc(b.bundle_id)}</code></strong> · ${b.estimated_tokens} / ${b.budget_tokens} tokens (${esc(b.stopping_reason)})</div>
        <div class="row-gap">
          <a class="btn" target="_blank" href="/v1/cards/bundle/${encodeURIComponent(b.bundle_id)}?format=svg">SVG Proof Card</a>
          <a class="btn" target="_blank" href="/v1/cards/bundle/${encodeURIComponent(b.bundle_id)}?format=html">HTML Proof Card</a>
        </div>
      </div>
      <div class="treemap" title="Token Budget Treemap">
        <div class="tm-sym" style="width:${(sym/tot*100).toFixed(1)}%"></div>
        <div class="tm-dep" style="width:${(dep/tot*100).toFixed(1)}%"></div>
        <div class="tm-test" style="width:${(test/tot*100).toFixed(1)}%"></div>
        <div class="tm-mem" style="width:${(mem/tot*100).toFixed(1)}%"></div>
      </div>
      <div class="muted">Symbol/Lexical: ${sym} · Deps: ${dep} · Tests: ${test} · Memory: ${mem} · Omissions: ${(b.omissions||[]).length} · Conflicts: ${(b.conflicts||[]).length}</div>
      <div class="table-wrap" style="margin-top:10px"><table><thead><tr><th>#</th><th>Path</th><th>Channel</th><th>Zone</th><th>Evidence</th><th>Tokens</th></tr></thead><tbody>${
        (b.items || []).map((i) => `<tr><td>${i.position+1}</td><td><code>${esc(i.path)}</code></td><td>${esc(i.channel)}</td><td><code>${esc(i.cache_zone || "-")}</code></td><td>${esc(i.evidence_status)}</td><td>${i.token_cost}</td></tr>`).join("")
      }</tbody></table></div>`;
    $("card-preview").innerHTML = `<img src="/v1/cards/bundle/${encodeURIComponent(b.bundle_id)}?format=svg" alt="Proof Card" style="max-width:100%;border-radius:8px;" />`;
  });

  $("btn-search").addEventListener("click", async () => {
    const q = $("search-q").value.trim();
    if (!q) return;
    const r = await api(`/v1/search?repo=${encodeURIComponent(state.repoId || "")}&q=${encodeURIComponent(q)}&limit=20`);
    const hits = r.json?.data?.hits || [];
    $("search-results").innerHTML = `<table><thead><tr><th>Class</th><th>Kind</th><th>Title</th><th>Path</th></tr></thead><tbody>${
      hits.map((h) => `<tr><td>${esc(h.match_class)}</td><td>${esc(h.kind)}</td><td><code>${esc(h.title || "")}</code></td><td><code>${esc(h.path)}</code></td></tr>`).join("")
    }</tbody></table>`;
  });

  $("btn-impact").addEventListener("click", async () => {
    const base = $("impact-base").value.trim() || "HEAD~1";
    const head = $("impact-head").value.trim() || null;
    const r = await api("/v1/impact/analyze", { method: "POST", body: JSON.stringify({ repo: state.repoId, base, head }) });
    state.lastImpact = r.json?.data || null;
    renderImpact();
  });
  $("btn-toggle-graph").addEventListener("click", () => { state.graphAsTable = !state.graphAsTable; renderImpact(); });

  function renderImpact() {
    const d = state.lastImpact;
    if (!d) return;
    const items = d.affected_artifacts || [];
    if (state.graphAsTable) {
      $("impact-viz").innerHTML = `<table><thead><tr><th>Artifact</th><th>Confidence</th><th>Reason</th></tr></thead><tbody>${
        items.map((a) => `<tr><td><code>${esc(a.symbol_name || a.path)}</code></td><td><span class="pill ${a.confidence === "confirmed" ? "pill-ok" : "pill-warn"}">${esc(a.confidence)}</span></td><td>${esc(a.reason || "")}</td></tr>`).join("")
      }</tbody></table>`;
      return;
    }
    const h = Math.max(180, items.slice(0, 10).length * 36 + 30);
    const nodes = items.slice(0, 10).map((a, idx) => {
      const y = 24 + idx * 34;
      const color = a.confidence === "confirmed" ? "#10b981" : "#f59e0b";
      return `<line x1="150" y1="${h/2}" x2="260" y2="${y+12}" stroke="#3f3f46" stroke-width="1.5"/>
        <rect x="260" y="${y}" width="320" height="24" rx="5" fill="#18181b" stroke="${color}"/>
        <text x="270" y="${y+16}" fill="#fafafa" font-family="monospace" font-size="11">${esc((a.symbol_name || a.path || "").slice(0, 42))}</text>`;
    }).join("");
    $("impact-viz").innerHTML = `<svg width="100%" height="${h}" viewBox="0 0 600 ${h}">
      <rect x="10" y="${h/2-18}" width="140" height="36" rx="6" fill="#1e293b" stroke="#3b82f6"/>
      <text x="24" y="${h/2+4}" fill="#fafafa" font-family="monospace" font-size="12">Changed (${(d.changed_files||[]).length})</text>
      ${nodes}
    </svg>`;
  }

  document.querySelectorAll(".tab").forEach((t) => t.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((x) => x.classList.toggle("active", x === t));
    state.memoryTab = t.dataset.tab;
    loadMemoryTab();
  }));

  async function loadMemoryTab() {
    const body = $("memory-tab-body");
    if (state.memoryTab === "memories") {
      const r = await api(`/v1/memories?repo=${encodeURIComponent(state.repoId || "")}`);
      const list = r.json?.data || [];
      body.innerHTML = list.length === 0 ? `<p class="muted">No engineering memories recorded yet.</p>`
        : `<table><thead><tr><th>Title</th><th>Type</th><th>Status</th><th>Scope</th></tr></thead><tbody>${
            list.map((m) => `<tr><td>${esc(m.title)}</td><td>${esc(m.memory_type)}</td><td><span class="pill pill-muted">${esc(m.status)}</span></td><td><code>${esc(m.scope)}</code></td></tr>`).join("")
          }</tbody></table>`;
    } else if (state.memoryTab === "conflicts") {
      const r = await api(`/v1/conflicts?repo=${encodeURIComponent(state.repoId || "")}`);
      const list = r.json?.data || [];
      body.innerHTML = list.length === 0 ? `<p class="muted">No open conflicts detected.</p>`
        : `<pre class="code-box">${esc(JSON.stringify(list, null, 2))}</pre>`;
    } else {
      const r = await api(`/v1/rules/audit?repo=${encodeURIComponent(state.repoId || "")}`);
      const d = r.json?.data || { findings: [] };
      body.innerHTML = (d.findings || []).length === 0
        ? `<p class="muted">No AGENTS.md, CLAUDE.md, .cursor/rules, or SKILL.md files found.</p>`
        : `<table><thead><tr><th>File</th><th>Heading</th><th>Status</th><th>Reasons</th></tr></thead><tbody>${
            d.findings.map((f) => `<tr><td><code>${esc(f.file_path)}:${f.start_line}</code></td><td>${esc(f.heading)}</td><td><span class="pill ${f.status === "current" ? "pill-ok" : f.status === "unlinked" ? "pill-muted" : "pill-err"}">${esc(f.status)}</span></td><td>${esc((f.reasons||[]).join("; "))}</td></tr>`).join("")
          }</tbody></table>`;
    }
  }

  async function loadPolicies() {
    const r = await api("/v1/policies");
    const list = r.json?.data || [];
    $("policies-list").innerHTML = `<table><thead><tr><th>Name</th><th>Execution</th><th>Hash</th></tr></thead><tbody>${
      list.map((p) => `<tr><td><code>${esc(p.name)}</code></td><td>${p.allow_execution ? "authorized" : "analysis-only"}</td><td><code>${esc((p.hash || "").slice(0, 12))}</code></td></tr>`).join("")
    }</tbody></table>`;
  }

  $("btn-verify").addEventListener("click", async () => {
    const r = await api("/v1/verification", {
      method: "POST",
      body: JSON.stringify({ repo: state.repoId, base: $("verify-base").value, policy: $("verify-policy").value }),
    });
    $("verify-out").textContent = JSON.stringify(r.json, null, 2);
  });

  $("btn-bundle-diff").addEventListener("click", async () => {
    const r = await api("/v1/context/diff", {
      method: "POST",
      body: JSON.stringify({ bundle_a: $("diff-a").value.trim(), bundle_b: $("diff-b").value.trim() }),
    });
    $("diff-out").textContent = JSON.stringify(r.json, null, 2);
  });

  $("btn-eval").addEventListener("click", async () => {
    const r = await api("/v1/evaluation/runs", {
      method: "POST",
      body: JSON.stringify({ repo: state.repoId, suite: $("eval-suite").value.trim() }),
    });
    $("eval-out").textContent = JSON.stringify(r.json, null, 2);
  });

  $("btn-reindex").addEventListener("click", async () => {
    if (!state.repoId) return;
    await api(`/v1/repositories/${state.repoId}/index`, { method: "POST", body: "{}" });
    setTimeout(loadOverview, 1200);
  });
  $("btn-refresh").addEventListener("click", loadOverview);
  $("btn-reload-agents").addEventListener("click", loadActivity);
  $("repo-select").addEventListener("change", (e) => { state.repoId = e.target.value; loadOverview(); });

  // Connect live SSE /v1/events stream.
  const sse = new EventSource("/v1/events");
  sse.onopen = () => { $("sse-pill").className = "pill pill-ok"; $("sse-pill").textContent = "SSE: live"; };
  sse.onerror = () => { $("sse-pill").className = "pill pill-warn"; $("sse-pill").textContent = "SSE: reconnecting"; };
  sse.onmessage = (ev) => {
    try {
      const msg = JSON.parse(ev.data);
      if (msg.type === "index_drift" && msg.repository_id === state.repoId) setDrift(msg.index_current);
      if (msg.type === "mcp_activity") { state.activity.push(msg); renderActivity(); }
    } catch {}
  };

  loadRepos();
})();
