// Movement in physical desktop pixels. The sprite itself uses logical CSS pixels.
function createPetLife() {
  let activity = null;
  let activeWindow = null;
  let dragWindow = null;
  let dragRect = null;
  let lastStamp = null;
  let stillInput = 0;
  let lastPulse = 0;
  let editorSeconds = 0;
  let typingUntil = 0;
  let nextTyping = 0;
  let nextEditorNap = 0;
  let nextPerch = 0;
  const smooth = p => { p = clamp(p, 0, 1); return p * p * (3 - 2 * p); };
  const editor = () => editors.has(petCtx.current_app?.toLowerCase().replace(/\.exe$/, ""));

  function ledge(rect, anchor = x) {
    if (!rect) return null;
    const [left, top, right] = rect;
    const hit = monitorAt(clamp(anchor, left, right - 1), top);
    const m = hit.mon, scale = m.scale || 1;
    const min = Math.max(m.min_x, left - 42 * scale);
    const max = Math.min(m.max_x, right - 118 * scale);
    // Leave room below the feet for the dangling tail.
    const y = top - Math.round(92 * scale);
    if (max < min || top < m.top_y + 68 * scale || y > m.floor_y - 35 * scale) return null;
    return { x: clamp(anchor, min, max), y, index: hit.idx, scale };
  }

  function cancel() {
    activity = null;
    cat.style.left = "";
    cat.style.top = "";
  }

  function drop(now) {
    fallShift = activity?.kind === "edge" ? parseFloat(cat.style.left) || 0 : 0;
    // Transfer the visible perch height back into the window's origin for gravity.
    if (activity?.id) winY -= (activity.lift || 0) * (currentMonitor().scale || 1);
    cancel();
    falling = true;
    bounced = false;
    manualSleep = false;
    currentSpeed = fallVx = fallVy = 0;
    autoUntil = now + 3800;
    idleUntil = now + 2600;
    wakeLoop();
  }

  function observe(env, tracked, now) {
    activeWindow = env.active_window ?? null;
    if (dragWindow && tracked === dragWindow) dragRect = env.tracked_rect;
    if (activity?.id && tracked === activity.id) {
      const rect = env.tracked_rect;
      const goal = rect && ledge(rect, rect[0] + activity.offset);
      if (!goal) drop(now);
      else activity.goal = goal;
    }
    // A changed system input timestamp with a stationary pointer is only a
    // typing heuristic. Never inspect key codes, text, or the clipboard.
    if (!editor() || isPaused || petCtx.inactive || !activeWindow || now - cursorMovedAt < 400) {
      stillInput = typingUntil = 0;
    } else if (env.input_time != null && env.input_time !== lastStamp) {
      stillInput = now - lastPulse < 1500 ? stillInput + Math.min(450, now - lastPulse) : 0;
      lastPulse = now;
      if (stillInput >= 8000 && now >= nextTyping) {
        typingUntil = now + 6100;
        nextTyping = now + 90000;
        stillInput = 0;
      }
    }
    lastStamp = env.input_time;
  }

  function perch(now, manual = false, nap = false) {
    const id = manual && dragWindow ? dragWindow : activeWindow;
    const rect = manual && dragWindow ? dragRect : envActiveRect;
    dragWindow = dragRect = null;
    if (!id || !rect) return false;
    const [left, top, right] = rect;
    const goal = ledge(rect, manual ? x : left + (right - left) * .67 - 80);
    if (!goal || (manual && (Math.abs(goal.x - x) > 40 * goal.scale ||
        Math.abs(winY + 124 * goal.scale - top) > 46 * goal.scale))) return false;
    const distance = Math.hypot(x - goal.x, winY - goal.y) / goal.scale;
    const travel = manual ? 240 : clamp(distance * 1.15, 650, 1550);
    activity = {
      kind: "perch", id, goal, offset: goal.x - left,
      startX: x, startY: winY, at: now, travel, nap,
      until: now + travel + (manual ? 90000 : nap ? 30000 : 17000 + Math.random() * 20000),
    };
    nextPerch = now + 150000;
    manualSleep = falling = chaseEnabled = false;
    currentSpeed = idleUntil = 0;
    autoUntil = activity.until;
    setDir(goal.x >= x ? 1 : -1);
    rememberScene("perch", now);
    wakeLoop();
    return true;
  }

  function editorNap(now) {
    if (editorSeconds < 1200 || now < nextEditorNap) return false;
    nextEditorNap = now + 1800000;
    if (perch(now, false, true)) return true;
    // Maximized editors have no visible space above their title bar.
    manualSleep = true;
    autoUntil = now + 30000;
    return true;
  }

  function edgeSide() {
    const m = currentMonitor();
    const side = x < monitorCenterX(m) ? -1 : 1;
    if (adjacentMonitor(activeMonIdx, side) < 0) return side;
    return adjacentMonitor(activeMonIdx, -side) < 0 ? -side : 0;
  }

  function edge(now) {
    const side = edgeSide();
    if (!side) return;
    const m = currentMonitor();
    const dest = side < 0 ? m.min_x : m.max_x;
    const travel = Math.max(100, Math.abs(x - dest) / (m.scale || 1) * 7);
    activity = { kind: "edge", at: now, side, dest, startX: x, travel };
    autoUntil = now + travel + 6500;
    currentSpeed = 0;
    rememberScene("edge", now);
  }

  function climb(a, now) {
    const elapsed = now - a.at;
    const m = currentMonitor();
    const scale = m.scale || 1;
    const t = (elapsed - a.travel) / 1000;
    const grip = smooth(t / .52);
    const rise = smooth((t - .34) / 2.45);
    const peek = smooth((t - 2.62) / .64) - smooth((t - 4.68) / .55);
    const dx = a.side * (78 * grip + 9 * peek - 23 * smooth((t - 4.68) / .55));
    const previous = x;
    x = a.startX + (a.dest - a.startX) * clamp(elapsed / a.travel, 0, 1);
    winY = m.floor_y - Math.min(235 * scale, m.floor_y - m.top_y) * rise;
    setDir(t < 2.87 ? a.side : -a.side);
    if (t > 5.26) {
      drop(now);
      fallVx = -a.side * 130 * scale;
      return null;
    }
    if (t < 0) return { frame: applyGait(x - previous, scale, true).frame };
    const cling = grip * (1 - smooth((t - 2.63) / .4));
    const step = Math.sin(t * 15);
    return {
      frame: t < 2.87 ? Math.floor(t * 12) % 8 : 6,
      dx: dx + a.side * (peek * 4 * Math.sin(t * 5) + cling * step),
      rotate: -87 * cling + peek * (12 + 6 * Math.sin(t * 4)),
      lift: cling * (28 + 2 * step),
    };
  }

  function ride(a, now) {
    const p = clamp((now - a.at) / a.travel, 0, 1);
    const f = smooth(p);
    const g = a.goal;
    const jump = 4 * p * (1 - p);
    const arc = Math.min(105, Math.max(0, (g.y - monitors[g.index].top_y) / g.scale)) * g.scale;
    x = a.startX + f * (g.x - a.startX);
    winY = a.startY + f * (g.y - a.startY) - arc * jump;
    a.lift = f * 32;
    if (p < 1) return { frame: p < .55 ? 14 : 15, lift: a.lift, rotate: -jump * 9 };
    activeMonIdx = g.index;
    if (now >= a.until) {
      if (a.nap) {
        a.nap = false;
        a.until = now + 1900;
        stretchUntil = now + 1500;
      } else {
        drop(now);
        return null;
      }
    }
    const land = Math.sin(Math.PI * clamp((now - a.at - a.travel) / 300, 0, 1));
    const typing = now < typingUntil && editor();
    const rub = now < purrUntil ? hoverLean * dir * 3 * Math.min(1, (purrUntil - now) / 350) : 0;
    return { frame: a.nap ? 12 : 10, lift: 32, mode: a.nap ? null : typing ? "perchTyping" : "perch",
      sleep: a.nap, dx: rub, rotate: -rub * dir * .4, sy: 1 - .13 * land + .017 * Math.sin(now / 580) };
  }

  function tick(now) {
    const a = activity;
    if (!a) return null;
    if (a.id && !monitors[a.goal.index]) { drop(now); return null; }
    if (isBusy || isPaused || toy || now < zoomiesUntil) { drop(now); return null; }
    const result = a.kind === "edge" ? climb(a, now) : ride(a, now);
    if (result) movePetWindow(x, winY);
    return result;
  }

  return {
    tick, cancel, observe, edge, edgeSide, perch, editorNap, editor,
    get active() { return !!activity; },
    prepareDrag() {
      dragWindow = activeWindow ?? activity?.id ?? null;
      dragRect = envActiveRect;
    },
    endDrag() { dragWindow = dragRect = null; },
    get tracked() { return activity?.id ?? dragWindow; },
    get typing() { return performance.now() < typingUntil && editor() && !isPaused && !manualSleep; },
    get canPerch() { return activeWindow && ledge(envActiveRect) && performance.now() >= nextPerch; },
    updateEditor() { editorSeconds = editor() && !isPaused && !petCtx.inactive ? editorSeconds + 5 : 0; },
  };
}
