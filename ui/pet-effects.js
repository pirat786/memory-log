// Coordinates are in the pet window's 160 x 128 logical pixels.
function createPetEffects(canvas, cat, shadow, setFrame) {
  const ctx = canvas.getContext("2d");
  const sheet = new Image();
  sheet.src = "pet-cat.png";
  const scenes = createPetScenes(ctx, sheet);
  const durations = { ...scenes.durations, portal: 1050, butterfly: 4200, tumble: 1450 };
  const sprite = cat.querySelector(".cat-sprite");
  const tau = Math.PI * 2;
  const unit = n => Math.max(0, Math.min(1, n));
  const smooth = n => unit(n) ** 2 * (3 - 2 * unit(n));
  let action = null;

  const { tile, sparkle: star } = scenes;

  function pose(frame, height, angle, sx, sy = sx, dx = 0) {
    setFrame(frame);
    cat.style.transform = `translate(${dx}px,${-height}px) rotate(${angle}deg) scale(${sx},${sy})`;
    shadow.style.opacity = String(unit(sx) * (1 - unit(height / 55)));
    shadow.style.transform = `translateX(-50%) scaleX(${1 - height / 80})`;
  }

  function vortex(size, angle, exit) {
    if (size <= 0) return;
    ctx.save();
    ctx.translate(80, 78);
    ctx.scale(size, size);
    ctx.rotate(angle);
    tile(exit ? "exit" : "portal");
    for (let i = 0; i < 18; i++) {
      const a = i * 2.4 - angle * .55;
      const r = 30 + 16 * Math.sin(i * 7 + angle);
      star(Math.cos(a) * r, Math.sin(a) * r, 1.7 + Math.sin(i + angle), "#fff5c3");
    }
    ctx.restore();
  }

  function portal(p, dir, exit) {
    const t = exit ? 1 - p : p;
    const pull = smooth((t - .25) / .56);
    const spring = Math.sin(Math.PI * unit(t / .25));
    vortex(smooth(t / .34) * smooth((1 - t) / .2), p * 5, exit);
    const k = 1 - pull;
    pose(t < .24 ? 6 : 14, 18 * pull + 10 * Math.sin(pull * Math.PI),
      dir * pull * (exit ? -250 : 250), k * (1 + spring * .12), k * (1 - spring * .14));
  }

  function butterfly(p, dir) {
    const a = p * tau;
    const flight = unit((p - .51) / .21);
    const jump = 4 * flight * (1 - flight);
    const crouch = smooth((p - .39) / .11) - smooth((p - .5) / .05);
    const land = Math.sin(Math.PI * unit((p - .72) / .09));
    const x = 80 + dir * (34 + 14 * Math.cos(a * 2) + 18 * smooth((p - .66) / .25));
    const y = 52 + 9 * Math.sin(a * 3) - 31 * smooth((p - .6) / .33);
    const size = smooth(p * 7) * smooth((1 - p) * 6);
    for (let i = 1; i <= 5; i++) {
      star(x - dir * i * 4, y + i * 2 + Math.sin(a * 4 + i) * 3, size * (2 - i * .3), "#ffdf80");
    }
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(.4 * Math.cos(a * 2));
    ctx.scale(size * (.64 + .35 * Math.cos(15 * a)), size);
    tile("butterfly");
    ctx.restore();
    pose(jump > .05 ? (flight < .55 ? 14 : 15) : land > .6 ? 9 : 6,
      jump * 28 - 4 * (crouch + land), dir * (3 * Math.sin(2 * a) - jump * 6),
      1 + .07 * land, 1 - .13 * (crouch + land), dir * jump * 9);
  }

  function tumble(p, dir) {
    const t = unit((p - .2) / .64);
    const jump = 4 * t * (1 - t);
    const squash = .15 * Math.sin(Math.PI * unit(p / .2)) +
      .18 * Math.sin(Math.PI * unit((p - .84) / .12));
    for (let i = 0; i < 9; i++) {
      const a = dir * (t * tau - i * .32);
      star(80 + 41 * Math.cos(a), 78 - 13 * jump + 34 * Math.sin(a),
        jump * (5 - i * .49), i % 2 ? "#ffda79" : "#9ffff9");
    }
    pose(jump > .65 ? 12 : jump > .05 ? 14 : 6, jump * 38 - squash * 30,
      dir * 360 * smooth(t), 1 + squash, 1 - squash);
  }

  function clear() {
    ctx.clearRect(0, 0, 160, 128);
    cat.style.transform = "";
    cat.style.opacity = "";
    shadow.style.opacity = "";
    shadow.style.transform = "";
    action = null;
  }

  function setHidden(hidden, now) {
    if (!action) return;
    if (hidden) action.hiddenAt ??= now;
    else if (action.hiddenAt != null) {
      action.start += Math.max(0, now - action.hiddenAt);
      action.hiddenAt = null;
    }
  }

  function start(kind, now, dir, relocate, target) {
    const filter = getComputedStyle(sprite).filter;
    const size = Number(cat.style.getPropertyValue("--cat-scale")) || 1;
    action = { kind, start: now, dir, relocate, exit: false, filter, size, target };
    cat.classList.remove("sleep");
    sprite.style.transform = "";
    canvas.width = 160 * Math.ceil(window.devicePixelRatio || 1);
    canvas.height = canvas.width * .8;
    ctx.scale(canvas.width / 160, canvas.width / 160);
  }

  function tick(now) {
    if (!action) return false;
    const { kind, start, dir, exit, relocate } = action;
    const duration = durations[kind];
    const p = unit((now - start) / duration);
    ctx.clearRect(0, 0, 160, 128);
    if (!sheet.complete || !sheet.naturalWidth) {
      clear();
      return false;
    }
    if (scenes.durations[kind]) {
      scenes.draw(kind, p, dir, action.filter, action.size, action.target);
      cat.style.opacity = "0";
      shadow.style.opacity = "0";
    } else if (kind === "portal") portal(p, dir, exit);
    else if (kind === "butterfly") butterfly(p, dir);
    else tumble(p, dir);
    if (p < 1) return true;
    if (relocate && !exit) {
      // Move only between two transparent frames, including slow IPC round trips.
      if (relocate()) {
        action.exit = true;
        action.start = now;
      }
      return true;
    }
    clear();
    return false;
  }
  return { start, tick, clear, setHidden, durations, get active() { return !!action; } };
}
