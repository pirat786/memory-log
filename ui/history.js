function setTrackPosition(node, start, end, from, to) {
  node.style.insetInlineStart = `${(start - from) / (to - from) * 100}%`;
  if (end !== null) node.style.inlineSize = `${(end - start) / (to - from) * 100}%`;
}

function bookmarkLabel(b) {
  return [clock(b.ts), b.device_label, appName(b.app), b.title, b.note].filter(Boolean).join(" · ");
}

function renderDayTrack(summary, dayChanged) {
  const { day_start: from, day_end: to, timeline, bookmarks } = summary;
  const track = $("trackSegments");
  track.dataset.from = from;
  track.dataset.to = to;
  const markers = $("trackBookmarks");
  // Соседние окна одной категории образуют один отрезок, промежутки остаются видимыми.
  const ranges = [];
  for (let i = timeline.length - 1; i >= 0; i--) {
    const { start, end, category } = timeline[i];
    const previous = ranges.at(-1);
    if (previous?.end === start && previous.category === category) previous.end = end;
    else ranges.push({ start, end, category });
  }

  const axes = $("trackHours");
  axes.replaceChildren();
  for (const hour of [0, 6, 12, 18, 24]) {
    const date = new Date(from * 1000);
    date.setHours(hour, 0, 0, 0);
    const tick = el("span", "", `${String(hour).padStart(2, "0")}:00`);
    tick.dataset.edge = hour === 0 ? "start" : hour === 24 ? "end" : "";
    setTrackPosition(tick, date.getTime() / 1000, null, from, to);
    axes.append(tick);
  }

  const used = new Set(ranges.map((range) => range.category));
  const legend = $("trackLegend");
  legend.replaceChildren();
  for (const category of CATEGORIES.filter((category) => used.has(category))) {
    const item = el("span", "legend-item", categoryName(category));
    item.dataset.category = category;
    legend.append(item);
  }
  legend.append(el("span", "legend-item", t("track.gap")));
  if (bookmarks.length) legend.append(el("span", "legend-item legend-bookmark", t("sec.bookmarks")));

  if (!dayChanged && $("dayTrack").contains(document.activeElement)) return;
  track.replaceChildren();
  markers.replaceChildren();
  for (const [index, range] of ranges.entries()) {
    const { start, end, category } = range;
    const btn = el("button", "track-segment");
    btn.type = "button";
    btn.dataset.category = category;
    btn.dataset.start = start;
    btn.dataset.end = end;
    btn.title = t("track.range", { start: clock(start), end: clock(end), category: categoryName(category) });
    btn.setAttribute("aria-label", btn.title);
    btn.tabIndex = index === 0 ? 0 : -1;
    btn.onclick = () => selectRange(range);
    setTrackPosition(btn, start, end, from, to);
    track.append(btn);
  }
  markTrackSelection();
  for (const [index, bookmark] of bookmarks.entries()) {
    const btn = el("button", "track-bookmark");
    btn.type = "button";
    btn.title = bookmarkLabel(bookmark);
    btn.setAttribute("aria-label", t("track.bookmark", { label: btn.title }));
    btn.onclick = () => {
      setView("history");
      setTab("bookmarks");
      $("bookmarks").children[index]?.focus();
    };
    setTrackPosition(btn, bookmark.ts, null, from, to);
    markers.append(btn);
  }
}

document.getElementById("trackSegments").onkeydown = (event) => {
  const track = $("trackSegments");
  const btn = event.target;
  const next = {
    ArrowLeft: btn.previousElementSibling,
    ArrowRight: btn.nextElementSibling,
    Home: track.firstElementChild,
    End: track.lastElementChild,
  }[event.key];
  if (!next) return;
  event.preventDefault();
  btn.tabIndex = -1;
  next.tabIndex = 0;
  next.focus();
};

const expandedClips = new Set();

function extractUrl(text) {
  if (!text) return null;
  const m = String(text).match(/https?:\/\/[^\s<>"'`]+/i);
  if (!m) return null;
  return m[0].replace(/[.,);:!?]+$/, "");
}

function linkButton(url) {
  const btn = el("button", "small link-btn", t("hist.open_link"));
  btn.type = "button";
  btn.title = url;
  btn.onclick = (e) => {
    e.preventDefault();
    e.stopPropagation();
    invoke("open_url", { url }).catch(() => {});
  };
  return btn;
}

function shortDuration(secs) {
  return secs < 60 ? `${secs} ${t("unit.sec")}` : duration(secs);
}

function historyRow(time, text, tail, button, tag = "div", expandKey = null) {
  const row = el(tag, "item hist");
  const body = el("span", "tl-name");
  const long = expandKey !== null && text.length > 300;
  const isExpanded = long && expandedClips.has(expandKey);
  body.append(document.createTextNode(long && !isExpanded ? text.slice(0, 300) + "…" : text));
  if (long) {
    const toggle = el("button", "clip-expand-btn", t(isExpanded ? "clip.show_less" : "clip.show_more"));
    toggle.type = "button";
    toggle.onclick = (e) => {
      e.stopPropagation();
      if (expandedClips.has(expandKey)) expandedClips.delete(expandKey);
      else expandedClips.add(expandKey);
      renderHistory();
    };
    body.append(" ", toggle);
  } else if (expandKey === null && text.length > 300) {
    body.textContent = text.slice(0, 300) + "…";
  }
  body.title = text;
  row.append(el("span", "tl-time", time), body);
  row.append(button ?? el("span", "muted", tail ?? ""));
  return row;
}

function windowRow(s) {
  const app = appName(s.app);
  const actions = el("span", "visit-actions");
  actions.append(el("span", "muted", shortDuration(s.end - s.start)));
  if (s.url) actions.append(linkButton(s.url));
  const button = categoryButton(s);
  if (button) actions.append(button);
  const title = [s.device_label, s.title ? `${app} — ${s.title}` : app].filter(Boolean).join(" · ");
  const row = historyRow(`${clock(s.start)}–${clock(s.end)}`, title, "", actions);
  row.dataset.category = s.category;
  return row;
}

// Список сессий уже отсортирован от новых к старым, поэтому первая запись определяет порядок группы.
function groupWindowVisits(sessions) {
  const groups = new Map();
  for (const session of sessions) {
    const key = JSON.stringify([renderedDate, session.device, session.app, session.title]);
    let group = groups.get(key);
    if (!group) {
      group = { key, sessions: [], seconds: 0 };
      groups.set(key, group);
    }
    group.sessions.push(session);
    group.seconds += session.end - session.start;
  }
  return [...groups.values()];
}

function visitDuration(secs) {
  const remainder = secs % 60;
  if (secs < 60) return shortDuration(secs);
  const minutes = duration(secs - remainder);
  return remainder ? `${minutes} ${shortDuration(remainder)}` : minutes;
}

function groupedWindowRow(group, open) {
  const [latest] = group.sessions;
  const count = group.sessions.length;
  if (count === 1) return windowRow(latest);

  const app = appName(latest.app);
  const totals = el("span", "visit-totals");
  const firstUrl = group.sessions.find((s) => s.url)?.url;
  if (firstUrl) totals.append(linkButton(firstUrl));
  const badge = el("span", "visit-count", `×${count}`);
  badge.title = t("hist.visits", { n: count });
  totals.append(badge, el("span", "muted", visitDuration(group.seconds)));
  const title = [latest.device_label, latest.title ? `${app} — ${latest.title}` : app].filter(Boolean).join(" · ");
  const row = historyRow(clock(latest.start), title, "", totals, "summary");
  row.dataset.category = latest.category;

  const visits = el("ul", "visit-list");
  const block = el("details", "history-block");
  block.dataset.historyKey = group.key;
  block.open = open;
  block.append(row, visits);

  const showVisits = () => {
    if (!block.open || visits.childElementCount) return;
    const clockWithSeconds = new Intl.DateTimeFormat(I18N.locale, {
      hour: "2-digit", minute: "2-digit", second: "2-digit",
    });
    for (const visit of group.sessions) {
      const start = clockWithSeconds.format(visit.start * 1000);
      const end = clockWithSeconds.format(visit.end * 1000);
      const item = el("li", "visit");
      const actions = el("span", "visit-actions");
      actions.append(el("span", "", visitDuration(visit.end - visit.start)));
      const button = categoryButton(visit);
      if (button) actions.append(button);
      item.append(el("span", "", `${start}–${end}`), actions);
      visits.append(item);
    }
  };
  block.ontoggle = showVisits;
  showVisits();
  return block;
}

const BREAK_ROW_SECS = 5 * 60;

function timelineWithMarks(openBlocks) {
  const out = [];
  let lastHour = null;
  historyBlocks.forEach((b, i) => {
    const hour = new Date(b.start * 1000).getHours();
    if (hour !== lastHour) {
      out.push(el("div", "hour-mark", `${String(hour).padStart(2, "0")}:00`));
      lastHour = hour;
    }
    out.push(blockRow(b, openBlocks.has(String(b.start))));
    const older = historyBlocks[i + 1];
    if (older && b.start - older.end >= BREAK_ROW_SECS) {
      out.push(el("div", "break-row", t("hist.break", { v: duration(b.start - older.end) })));
    }
  });
  return out;
}

// Один блок ленты: программа, главное окно и «ещё N»; по щелчку раскрывается список всех окон блока.
function blockRow(b, open) {
  const main = b.titles[0]?.title ?? "";
  let text = main ? `${appName(b.app)} — ${main}` : appName(b.app);
  if (b.device_label) text = `${b.device_label} · ${text}`;
  if (b.title_count > 1) text += ` ${t("hist.more_titles", { n: b.title_count - 1 })}`;
  const expandable = b.title_count > 1;
  const singleUrl = !expandable ? b.titles[0]?.url : null;
  let singleActions = null;
  if (singleUrl) {
    singleActions = el("span", "visit-actions");
    singleActions.append(el("span", "muted", shortDuration(b.active_secs)), linkButton(singleUrl));
  }
  const row = historyRow(`${clock(b.start)}–${clock(b.end)}`, text, shortDuration(b.active_secs), singleActions, expandable ? "summary" : "div");
  row.dataset.category = b.category;
  row.title = categoryName(b.category);
  if (!expandable) return row;

  const titles = el("div", "block-titles");
  for (const x of b.titles) {
    const detail = el("div", "detail detail-row");
    detail.append(el("span", "", `${x.title || appName(b.app)} · ${shortDuration(x.secs)}`));
    if (x.url) detail.append(linkButton(x.url));
    titles.append(detail);
  }
  if (b.title_count > b.titles.length) titles.append(note(t("hist.more_hidden", { n: b.title_count - b.titles.length })));
  const block = el("details", "history-block");
  block.dataset.historyKey = b.start;
  block.open = open;
  block.append(row, titles);
  return block;
}

async function copyText(text, btn) {
  let ok = true;
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    ok = false;
  }
  if (!btn) {
    $("tabNote").textContent = ok ? t("clip.copied_note") : t("clip.copy_failed");
    return;
  }
  btn.textContent = ok ? t("clip.copied") : t("clip.failed");
  setTimeout(() => (btn.textContent = t("clip.copy")), 1500);
}

function deleteButton(text) {
  const btn = el("button", "small", t("clip.delete"));
  btn.title = t("clip.delete_title");
  btn.onclick = async (e) => {
    e.stopPropagation();
    await invoke("delete_clip", { text });
    clipData = clipData.filter((c) => c.text !== text);
    renderHistory();
  };
  return btn;
}

function copyButton(text) {
  const btn = el("button", "small", t("clip.copy"));
  btn.onclick = (e) => { e.stopPropagation(); copyText(text, btn); };
  return btn;
}

function clipHint() {
  return clipRows.length ? t("clip.hint", { n: clipSel + 1, total: clipRows.length }) : tabNoteText("clips");
}

// Одна лента на пять вкладок: окна дня, буфер обмена, закладки, загрузки и поиск по всем дням.
function renderHistory() {
  const q = $("q").value.trim().toLowerCase();
  if (tab === "bookmarks") {
    const target = $("bookmarks");
    const filtered = bookmarksData.filter((b) =>
      matches(q, appName(b.app), b.title, b.note, b.url || ""));
    if (!filtered.length) {
      return target.replaceChildren(note(q ? t("hist.empty.day_q") : t("bookmarks.empty")));
    }
    target.replaceChildren(...filtered.map((b) => {
      const row = el("div", "item item-row");
      row.tabIndex = -1;
      const label = el("span", "tl-name", bookmarkLabel(b));
      const btns = el("span", "btns");
      if (b.url) btns.append(linkButton(b.url));
      if (!b.device || b.device === "local") {
        const editBtn = el("button", "small", t("bookmark.edit"));
        editBtn.type = "button";
        editBtn.onclick = async () => {
          $("noteText").value = b.note || "";
          if ((await ask($("noteDlg"))) !== "ok") return;
          await invoke("update_bookmark", { ts: b.ts, oldNote: b.note, newNote: $("noteText").value });
          render();
        };
        const delBtn = el("button", "small danger", t("bookmark.delete"));
        delBtn.type = "button";
        delBtn.onclick = async () => {
          await invoke("delete_bookmark", { ts: b.ts, note: b.note });
          render();
        };
        btns.append(editBtn, delBtn);
      }
      row.append(label, btns);
      return row;
    }));
    return;
  }
  if (tab === "downloads") {
    const target = $("downloads");
    const filtered = downloadsData.filter((d) => matches(q, d.name));
    if (!filtered.length) {
      return target.replaceChildren(note(q ? t("hist.empty.day_q") : t("downloads.empty")));
    }
    target.replaceChildren(...filtered.map((d) => {
      const row = el("div", "item item-row");
      const label = el("span", "tl-name", `${clock(d.ts)} · ${d.name} (${bytes(d.size)})`);
      const btns = el("span", "btns");
      if (d.path) {
        const revealBtn = el("button", "small", t("widget.files.reveal"));
        revealBtn.type = "button";
        revealBtn.onclick = () => invoke("reveal_path", { path: d.path }).catch(() => {});
        btns.append(revealBtn);
      }
      row.append(label, btns);
      return row;
    }));
    return;
  }
  const target = $("list");
  const openBlocks = new Set([...target.querySelectorAll("details[open]")].map((block) => block.dataset.historyKey));
  const focusedBlock = target.contains(document.activeElement)
    ? document.activeElement.closest("details")?.dataset.historyKey
    : null;
  target.replaceChildren();
  $("clearClips").hidden = true;
  $("clipKind").hidden = tab !== "clips";
  const range = tab === "windows" ? selectedRange : null;
  $("historyRange").hidden = !range;
  if (range) {
    $("rangeLabel").textContent = t("track.range", {
      start: clock(range.start), end: clock(range.end), category: categoryName(range.category),
    });
  }

  let rows;
  let empty;
  let totalRows;
  if (tab === "windows") {
    const grouped = $("windowOrder").value === "grouped";
    const cat = $("windowCategory")?.value || "all";
    if (!grouped && !range && !q && cat === "all" && historyBlocks.length) {
      rows = timelineWithMarks(openBlocks);
    } else {
      const sessions = timelineData.filter((s) =>
        (!range || (s.start < range.end && s.end > range.start))
        && (cat === "all" || s.category === cat)
        && matches(q, appName(s.app), s.title, s.url || ""));
      if (grouped) {
        const groups = groupWindowVisits(sessions);
        totalRows = groups.length;
        rows = groups.slice(0, HISTORY_LIMIT).map((g) => groupedWindowRow(g, openBlocks.has(g.key)));
      } else {
        totalRows = sessions.length;
        rows = sessions.slice(0, HISTORY_LIMIT).map(windowRow);
      }
    }
    empty = (q || cat !== "all") ? t("hist.empty.day_q") : t("hist.empty.windows");
  } else if (tab === "clips") {
    const kind = $("clipKind")?.value || "all";
    const globalMode = Boolean(q && clipSearchHits);
    const activeImages = globalMode ? clipSearchHits.images : clipImages;
    const activeClips = globalMode ? clipSearchHits.clips : clipData;
    const fmtStamp = (ts) => (globalMode
      ? `${new Date(ts * 1000).toLocaleDateString(I18N.locale, { day: "numeric", month: "short" })} ${clock(ts)}`
      : clock(ts));

    const dlg = $("clipImageDlg");
    const dlgImg = $("clipImageFull");
    if (dlg && !dlg.dataset.bound) {
      dlg.dataset.bound = "1";
      $("clipImageClose").onclick = () => dlg.close();
      dlg.onclick = (e) => { if (e.target === dlg) dlg.close(); };
      dlg.addEventListener("close", () => { dlgImg.src = ""; });
    }
    const visibleImages = (kind === "text" || kind === "links" || kind === "pinned")
      ? []
      : activeImages.filter((img) => globalMode || matches(q, appName(img.app), `${img.width}x${img.height}`));
    const imageGrid = visibleImages.length ? el("div", "clip-images-grid") : null;
    if (imageGrid) {
      for (const img of visibleImages) {
        const card = el("div", "clip-img-card");
        const thumb = document.createElement("img");
        thumb.className = "clip-thumb";
        thumb.src = img.thumb_url;
        thumb.loading = "lazy";
        thumb.onclick = async () => {
          const full = await invoke("clip_image_preview", { id: img.id });
          if (!full) return;
          $("clipImageMeta").textContent = `${fmtStamp(img.ts)} · ${appName(img.app)} · ${img.width}×${img.height} · ${Math.max(1, Math.round(img.size_bytes / 1024))} KB`;
          dlgImg.src = full;
          dlg.showModal();
        };
        const meta = el("div", "clip-img-meta", `${fmtStamp(img.ts)} · ${appName(img.app)} · ${Math.max(1, Math.round(img.size_bytes / 1024))} KB`);
        const copyBtn = el("button", "small", t("clip.copy"));
        copyBtn.type = "button";
        copyBtn.onclick = async (e) => {
          e.stopPropagation();
          try {
            await invoke("copy_clip_image", { id: img.id });
            copyBtn.textContent = t("clip.copied");
          } catch {
            copyBtn.textContent = t("clip.failed");
          }
          setTimeout(() => (copyBtn.textContent = t("clip.copy")), 1500);
        };
        const delBtn = el("button", "small", t("clip.delete"));
        delBtn.type = "button";
        delBtn.title = t("clip.delete_title");
        delBtn.onclick = async (e) => {
          e.stopPropagation();
          await invoke("delete_clip_image", { id: img.id });
          clipImages = clipImages.filter((x) => x.id !== img.id);
          if (clipSearchHits) clipSearchHits.images = clipSearchHits.images.filter((x) => x.id !== img.id);
          renderHistory();
        };
        const actions = el("div", "clip-img-actions");
        actions.append(copyBtn, delBtn);
        card.append(thumb, meta, actions);
        imageGrid.append(card);
      }
    }

    let pinned = [];
    try { pinned = JSON.parse(localStorage.getItem("pinnedClips") || "[]"); } catch {}
    if (!Array.isArray(pinned)) pinned = [];
    const pinnedSet = new Set(pinned.map((p) => p.text));
    const savePinned = (next) => localStorage.setItem("pinnedClips", JSON.stringify(next));
    const combined = kind === "images" ? [] : kind === "pinned"
      ? pinned.filter((c) => matches(q, appName(c.app), c.text)).map((c) => ({ ...c, pinned: true }))
      : (globalMode
      ? activeClips.map((c) => ({ ...c, pinned: pinnedSet.has(c.text) }))
      : [
          ...pinned.map((c) => ({ ...c, pinned: true })),
          ...activeClips.filter((c) => !pinnedSet.has(c.text)).map((c) => ({ ...c, pinned: false })),
        ]);
    clipRows = combined.filter((c) =>
      (kind !== "links" || Boolean(extractUrl(c.text)))
      && (globalMode || matches(q, appName(c.app), c.text)));
    clipSel = Math.min(clipSel, Math.max(clipRows.length - 1, 0));
    rows = clipRows.map((c, i) => {
      const buttons = el("span", "btns");
      const clipUrl = extractUrl(c.text);
      if (clipUrl) buttons.append(linkButton(clipUrl));
      const pinBtn = el("button", "small", t(c.pinned ? "clip.unpin" : "clip.pin"));
      pinBtn.type = "button";
      pinBtn.onclick = (e) => {
        e.stopPropagation();
        const next = c.pinned
          ? pinned.filter((p) => p.text !== c.text)
          : [{ text: c.text, app: c.app, ts: c.ts }, ...pinned];
        savePinned(next);
        renderHistory();
      };
      buttons.append(copyButton(c.text), pinBtn);
      if (!c.pinned) buttons.append(deleteButton(c.text));
      const meta = c.pinned ? `📌 ${t("clip.pinned")}` : `${fmtStamp(c.ts)} · ${appName(c.app)}`;
      const row = historyRow(meta, c.text, "", buttons, "div", c.text);
      if (c.pinned) row.classList.add("clip-pinned");
      row.classList.toggle("selected", i === clipSel);
      row.onclick = () => { clipSel = i; renderHistory(); };
      return row;
    });
    if (imageGrid) rows = [imageGrid, ...rows];
    $("tabNote").textContent = clipHint();
    $("clearClips").hidden = false;
    empty = q ? t("hist.empty.day_q") : t("hist.empty.clips");
  } else {
    const day = (ts) => new Date(ts * 1000).toLocaleDateString(I18N.locale, { day: "numeric", month: "short" });
    rows = allHits.map((h) => {
      const actions = el("span", "visit-actions");
      if (h.count > 1) {
        const countBadge = el("span", "visit-count", `×${h.count}`);
        countBadge.title = t("hist.visits", { n: h.count });
        actions.append(countBadge);
      }
      if (h.url) actions.append(linkButton(h.url));
      const button = el("button", "small", t("search.open_day"));
      button.type = "button";
      button.onclick = () => guarded(() => openSearchDay(h));
      actions.append(button);
      const title = [h.device && deviceName(h.device), h.title ? `${appName(h.app)} — ${h.title}` : appName(h.app)].filter(Boolean).join(" · ");
      return historyRow(`${day(h.last_ts)} ${clock(h.last_ts)}`, title, "", actions);
    });
    empty = q ? t("hist.empty.all_q") : t("hist.empty.all");
  }

  if (!rows.length) return target.append(note(empty));
  target.append(...rows.slice(0, HISTORY_LIMIT));
  const total = totalRows ?? rows.length;
  if (total > HISTORY_LIMIT) target.append(note(t("hist.more", { n: HISTORY_LIMIT, total })));
  if (focusedBlock) {
    const block = [...target.querySelectorAll("details")].find((node) => node.dataset.historyKey === focusedBlock);
    block?.querySelector("summary").focus({ preventScroll: true });
  }
}
