// Coordinates are in the pet window's 160 x 128 logical pixels.
function createPetEffects(canvas, cat, shadow, setFrame) {
  const ctx = canvas.getContext("2d");
  const tau = Math.PI * 2;
  const unit = n => Math.max(0, Math.min(1, n));
  const smooth = n => unit(n) ** 2 * (3 - 2 * unit(n));
  let action = null;

  function star(x, y, r, color) {
    ctx.fillStyle = color;
    ctx.beginPath();
    for (let i = 0; i < 8; i++) {
      const a = i * tau / 8;
      const d = i % 2 ? r * .32 : r;
      ctx.lineTo(x + Math.cos(a) * d, y + Math.sin(a) * d * 1.25);
    }
    ctx.closePath();
    ctx.fill();
  }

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
    const glow = ctx.createRadialGradient(0, 0, 1, 0, 0, 49);
    glow.addColorStop(0, "#100d36");
    glow.addColorStop(.52, "#372183");
    glow.addColorStop(.7, exit ? "#168ddf" : "#9152ff");
    glow.addColorStop(.76, "#c8faff");
    glow.addColorStop(.82, exit ? "#36e4ff88" : "#b683ff99");
    glow.addColorStop(1, "#695bff00");
    ctx.fillStyle = glow;
    ctx.fillRect(-49, -49, 98, 98);
    ctx.lineCap = "round";
    for (let j = 0; j < 3; j++) {
      ctx.rotate(tau / 3);
      ctx.strokeStyle = "#bdbaff88";
      ctx.lineWidth = 1.4;
      ctx.beginPath();
      ctx.moveTo(0, 0);
      ctx.bezierCurveTo(22, -9, 18, 30, -15, 30);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(0, 0, 41, .15, 1.48);
      ctx.strokeStyle = j === 1 ? "#ffccfc" : "#9affff";
      ctx.lineWidth = 2;
      ctx.stroke();
      star(41, 0, 4, "#fff");
    }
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
    pose(t < .24 ? 10 : 14, 18 * pull + 10 * Math.sin(pull * Math.PI),
      dir * pull * (exit ? -250 : 250), k * (1 + spring * .12), k * (1 - spring * .14));
  }

  function butterfly(p, dir) {
    const a = p * tau;
    const jump = Math.sin(Math.PI * unit((p - .47) / .32));
    const x = 80 + dir * (32 + 22 * Math.cos(a * 2) + 10 * Math.sin(a));
    const y = 41 + 13 * Math.sin(a * 3) - jump * 15;
    for (let i = 1; i <= 5; i++) {
      star(x - dir * i * 4, y + i * 2 + Math.sin(a * 4 + i) * 3, 2 - i * .3, "#ffdf80");
    }
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(.4 * Math.cos(a * 2));
    const size = smooth(p * 7) * smooth((1 - p) * 6);
    ctx.scale(size * (.64 + .35 * Math.cos(15 * a)), size);
    for (const side of [-1, 1]) {
      for (const bottom of [false, true]) {
        ctx.beginPath();
        ctx.ellipse(side * (bottom ? 4 : 6), bottom ? 4 : -3, bottom ? 4 : 6,
          bottom ? 3 : 4, side * (bottom ? .4 : -.6), 0, tau);
        ctx.fillStyle = bottom ? "#ff89b8" : "#ffcc66";
        ctx.fill();
        ctx.strokeStyle = "#622f62";
        ctx.stroke();
      }
      star(side * 7, -4, 2, "#fff");
    }
    ctx.fillStyle = "#4c2552";
    ctx.fillRect(-1, -4, 2, 10);
    ctx.restore();
    pose(jump > .05 ? 14 : 10, jump * 24, dir * (4 * Math.sin(2 * a) - jump * 9),
      1, 1, dir * jump * 9);
  }

  function tumble(p, dir) {
    const t = unit((p - .2) / .64);
    const jump = 4 * t * (1 - t);
    const squash = .2 * Math.sin(Math.PI * unit(p / .2));
    for (let i = 0; i < 9; i++) {
      const a = dir * (t * tau - i * .32);
      star(80 + 41 * Math.cos(a), 78 - 13 * jump + 34 * Math.sin(a),
        jump * (5 - i * .49), i % 2 ? "#ffda79" : "#9ffff9");
    }
    pose(jump > .05 ? 8 : 10, jump * 39, dir * 360 * smooth(t), 1 + squash, 1 - squash);
  }

  function clear() {
    ctx.clearRect(0, 0, 160, 128);
    cat.style.transform = "";
    shadow.style.opacity = "";
    shadow.style.transform = "";
    action = null;
  }

  function start(kind, now, dir, relocate) {
    action = { kind, start: now, dir, relocate, exit: false };
    cat.classList.remove("sleep");
    cat.querySelector(".cat-sprite").style.transform = "";
    canvas.width = 160 * Math.ceil(window.devicePixelRatio || 1);
    canvas.height = canvas.width * .8;
    ctx.scale(canvas.width / 160, canvas.width / 160);
  }

  function tick(now) {
    if (!action) return false;
    const { kind, start, dir, exit, relocate } = action;
    const duration = kind === "portal" ? 850 : kind === "butterfly" ? 2800 : 1050;
    const p = unit((now - start) / duration);
    ctx.clearRect(0, 0, 160, 128);
    if (kind === "portal") portal(p, dir, exit);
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
  return { start, tick, clear, get active() { return !!action; } };
}
