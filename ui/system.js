let liveSystemData = null;

function renderLiveProcList() {
  const target = $("liveProcs");
  if (!liveSystemData) return target.replaceChildren();
  const query = $("procSearch").value.trim().toLowerCase();
  const sortBy = $("procSort").value;
  let listRows = liveSystemData.processes.filter((p) => !query || p.name.toLowerCase().includes(query));
  if (sortBy === "mem") {
    listRows = [...listRows].sort((a, b) => b.mem_mb - a.mem_mb || b.cpu_pct - a.cpu_pct);
  }
  const items = listRows.slice(0, 60).map((p) => {
    const row = el("div", "item live-proc");
    const name = p.count > 1 ? `${p.name} ×${p.count}` : p.name;
    const stats = `${pct(p.cpu_pct)} · ${p.mem_mb} ${t("unit.mb")}`;
    const kill = el("button", "small danger", t("system.kill"));
    kill.type = "button";
    kill.onclick = async () => {
      if (!window.confirm(t("system.confirm_kill", { name: p.name, count: p.count }))) return;
      try {
        const count = await invoke("kill_process", { name: p.name });
        $("liveProcMsg").textContent = t("system.killed", { name: p.name, count });
        await guarded(refreshLiveSystem);
      } catch (err) {
        const key = String(err);
        $("liveProcMsg").textContent = key.startsWith("system.") ? t(key) : key;
      }
    };
    const actions = el("div", "btns");
    if (p.exe) {
      const open = el("button", "small", t("system.open_folder"));
      open.type = "button";
      open.onclick = async () => {
        try { await invoke("reveal_path", { path: p.exe }); }
        catch (err) { $("liveProcMsg").textContent = String(err).startsWith("system.") ? t(String(err)) : String(err); }
      };
      actions.append(open);
    }
    actions.append(kill);
    row.append(el("strong", "live-proc-name", name), el("span", "muted live-proc-stats", stats), actions);
    return row;
  });
  target.replaceChildren(...(items.length ? items : [note(t("common.nodata"))]));
}

async function refreshLiveSystem() {
  if (activeView !== "system" || document.hidden) return;
  const data = await invoke("live_system");
  liveSystemData = data;
  $("sysLiveClock").textContent = `${data.os_name} · ${data.host_name}`;
  cards($("sysSpecs"), [
    [t("system.cpu_live"), pct(data.cpu_pct), `${data.cpu_brand} (${data.cpu_cores})`],
    [t("system.ram_live"), `${(data.used_mem_mb / 1024).toFixed(1)} / ${(data.total_mem_mb / 1024).toFixed(1)} ${t("unit.gb")}`,
      pct((data.used_mem_mb / Math.max(data.total_mem_mb, 1)) * 100)],
    [t("system.uptime_live"), duration(data.uptime_s), data.host_name],
  ], t("common.nodata"));

  bars($("sysDisks"), data.disks.map((d) => {
    const used = Math.max(0, d.total_gb - d.free_gb);
    const label = d.name ? `${d.mount} (${d.name})` : d.mount;
    return {
      label,
      secs: used,
      over: d.free_gb / Math.max(d.total_gb, 1) < 0.1,
      value: t("system.disk_val", { free: d.free_gb.toFixed(1), total: d.total_gb.toFixed(0), gb: t("unit.gb") }),
    };
  }));
  renderLiveProcList();
}

let junkCategories = [];

function renderJunkList() {
  const target = $("junkList");
  if (!junkCategories.length) {
    $("cleanJunk").hidden = true;
    return target.replaceChildren(note(t("system.junk_hint")));
  }
  const rows = junkCategories.map((cat) => {
    const row = el("label", "item junk-row");
    const check = el("input");
    check.type = "checkbox";
    check.value = cat.id;
    check.checked = cat.bytes > 0;
    check.disabled = cat.bytes === 0;
    const text = el("div");
    text.append(
      el("strong", "", t(`system.junk_${cat.id}`)),
      el("div", "muted small-text", t("system.junk_files", { files: cat.files })),
    );
    row.append(check, text, el("span", "junk-size", bytes(cat.bytes)));
    return row;
  });
  target.replaceChildren(...rows);
  $("cleanJunk").hidden = !junkCategories.some((c) => c.bytes > 0);
}

async function runJunkScan() {
  $("scanJunk").disabled = true;
  $("junkAge").disabled = true;
  $("junkMsg").textContent = t("system.junk_scanning");
  try {
    junkCategories = await invoke("scan_junk", { minAgeHours: Number($("junkAge").value) });
    const total = junkCategories.reduce((sum, c) => sum + c.bytes, 0);
    $("junkMsg").textContent = t("system.junk_found", { size: bytes(total) });
    renderJunkList();
  } finally {
    $("scanJunk").disabled = false;
    $("junkAge").disabled = false;
  }
}

async function runJunkClean() {
  const ids = [...$("junkList").querySelectorAll("input:checked")].map((i) => i.value);
  if (!ids.length) return;
  if (!window.confirm(t("system.junk_confirm"))) return;
  $("cleanJunk").disabled = true;
  $("scanJunk").disabled = true;
  $("junkAge").disabled = true;
  $("junkMsg").textContent = t("system.junk_cleaning");
  try {
    const minAgeHours = Number($("junkAge").value);
    const res = await invoke("clean_junk", { ids, minAgeHours });
    $("junkMsg").textContent = t("system.junk_done", {
      size: bytes(res.freed_bytes),
      deleted: res.deleted_files,
      skipped: res.skipped_files,
    });
    junkCategories = await invoke("scan_junk", { minAgeHours });
    renderJunkList();
  } finally {
    $("cleanJunk").disabled = false;
    $("scanJunk").disabled = false;
    $("junkAge").disabled = false;
  }
}
