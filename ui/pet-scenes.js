// Atlas coordinates in CSS pixels at the default 64px cat size.
// Each entry holds source x, y, width, height and the anchor within the tile.
const petTiles = {
  portal: [2, 66, 100, 100, 50, 50],
  exit: [106, 66, 100, 100, 50, 50],
  boxBack: [212, 70, 76, 24, 38, 22],
  boxFront: [216, 100, 68, 32, 34, 2],
  flap: [232, 140, 36, 14, 23, 2],
  saucer: [294, 72, 76, 40, 38, 28],
  bug: [296, 120, 20, 20, 10, 10],
  butterfly: [326, 120, 30, 22, 15, 11],
  laptop: [384, 68, 62, 54, 31, 51],
  base: [364, 130, 90, 10, 56, 7],
  firefly: [296, 146, 18, 18, 9, 9],
  key: [320, 148, 8, 6, 1, 1],
  keyDown: [334, 148, 8, 6, 1, 1],
  light: [350, 148, 8, 6, 4, 3],
  hot: [362, 148, 8, 6, 4, 3],
  check: [378, 146, 16, 16, 8, 8],
  beam: [454, 68, 74, 96, 37, 2],
};

function petIcon(element, glyph, size) {
  const index = ["fish","yarn","glasses","shine","puff","heart","bubbles","coffee","note","portal","palette","box","paw","ufo"].indexOf(glyph);
  if (index < 0) return;
  const scale = size / 48;
  const x = 538 + index % 7 * 48;
  const y = 67 + Math.floor(index / 7) * 48;
  element.style.width = element.style.height = size + "px";
  element.style.background = `url("pet-cat.png") ${-x * scale}px ${-y * scale}px / ${1024 * scale}px auto no-repeat`;
}

// Draw props around the same 16-frame sprite sheet used for walking.
function createPetScenes(c, sheet) {
  const tau = 2 * Math.PI;
  const ink = "#292442", milk = "#fff8fc";
  let filter = "none";
  const ramp = (t, a, b) => {
    const v = Math.max(0, Math.min(1, (t - a) / (b - a)));
    return v * v * (3 - 2 * v);
  };
  const wave = (t, a, b) => Math.sin(Math.PI * ramp(t, a, b));

  function paint(path, fill, line = ink, width = 1.35) {
    if (fill) { c.fillStyle = fill; c.fill(path); }
    if (line) { c.strokeStyle = line; c.lineWidth = width; c.stroke(path); }
  }
  function tile(name, x = 0, y = 0, sx = 1, sy = sx) {
    const [u, v, w, h, dx, dy] = petTiles[name];
    const ratio = sheet.naturalWidth / 1024;
    c.drawImage(sheet, u * ratio, v * ratio, w * ratio, h * ratio,
      x - dx * sx, y - dy * sy, w * sx, h * sy);
  }

  function oval(x, y, w, h, ...args) {
    const path = new Path2D();
    path.ellipse(x, y, w, h, 0, 0, tau);
    paint(path, ...args);
  }
  function rect(x, y, w, h, r, ...args) {
    const path = new Path2D();
    path.roundRect(x, y, w, h, r);
    paint(path, ...args);
  }
  function at(x, y, angle, draw) {
    c.save();
    c.translate(x, y);
    c.rotate(angle);
    draw();
    c.restore();
  }
  const colors = ["#ffe398","#fff8fc","#88ffcf","#ffffff","#fff5c3","#ffdf80","#ffda79","#9ffff9"];
  function sparkle(x, y, r, color = "#ffe398") {
    if (r <= 0) return;
    const i = Math.max(0, colors.indexOf(color));
    const u = 900 + 32 * (i % 4);
    const v = 94 + 46 * Math.floor(i / 4);
    const edge = 16 * r / 11;
    c.drawImage(sheet, (u - 16) * 2.5, (v - 16) * 2.5, 80, 80,
      x - edge, y - edge, 2 * edge, 2 * edge);
  }
  function cat(frame, x, feet, angle = 0, sx = 1, sy = sx) {
    const cell = sheet.naturalWidth / 16;
    at(x, feet - 32 * sy, angle, () => {
      c.filter = filter;
      c.imageSmoothingQuality = "high";
      c.drawImage(sheet, frame * cell, 0, cell, cell,
        -32 * sx, -32 * sy, 64 * sx, 64 * sy);
    });
  }

  const phase = (t, a, b) => Math.min(1, Math.max(0, (t - a) / (b - a)));
  const arc = (t, a, b) => {
    const p = phase(t, a, b);
    return 4 * p * (1 - p);
  };
  const walk = (progress, steps = 1) => progress > 0 && progress < 1
    ? Math.floor(progress * 8 * steps) % 8 : 6;

  function shadow(x, height) {
    const k = Math.max(.25, 1 - height / 80);
    oval(x, 123, 24 * k, 3 * k, "#17132c55", null);
  }

  function box(t) {
    const approach = ramp(t, .02, .16);
    const enter = ramp(t, .22, .36);
    const inside = t > .28 && t < .77;
    const exit = ramp(t, .71, .84);
    const back = ramp(t, .87, .98);
    const jump = arc(t, .22, .36) + arc(t, .71, .84);
    const crouch = wave(t, .16, .225) + wave(t, .65, .715);
    const land = wave(t, .36, .44) + wave(t, .84, .91);
    const peek = ramp(t, .39, .46) - ramp(t, .5, .52) * .35 - ramp(t, .54, .62) * .65;
    const slide = ramp(t, .01, .17);
    const bx = 207 - 104 * slide - 17 * enter - 136 * ramp(t, .79, .96);
    const shake = wave(t, .36, .48) * Math.sin(t * 125);
    const rim = 97 + 3 * land + 1.6 * shake;
    const x = 80 - 37 * approach + 40 * enter + 25 * exit - 28 * back + 2 * shake;
    const feet = 126 - jump * 40 + peek * 15;
    shadow(x, jump * 40);

    function panel() {
      if (!slide || bx < -44) return;
      at(bx, rim, .04 * shake, () => {
        c.scale(1, (125 - rim) / 28);
        tile("boxFront");
        const flap = 9 + shake * 5 + jump * 4;
        for (const i of [-1, 1]) {
          at(i * 30, 0, 0, () => {
            c.scale(i, 1);
            tile("flap", 0, 0, 1, flap / 9);
          });
        }
      });
    }
    tile("boxBack", bx, rim);
    if (!inside) panel();
    c.save();
    if (inside) {
      c.beginPath();
      c.rect(0, -40, 160, rim + 41);
      c.clip();
    }
    const frame = jump > .07 ? (jump > .85 ? 15 : 14)
      : peek > .5 ? 10 : t > .625 && t < .65 ? 9 : walk(t < .5 ? approach : back);
    cat(frame, x, feet, -.11 * jump + .04 * shake,
      1 + .055 * land, 1 - .16 * crouch - .09 * land);
    c.restore();
    if (inside) panel();
    for (const i of [-1, 1]) sparkle(x + i * 28, 63, wave(t, .56, .68) * 4);
  }

  function hunt(t, target) {
    const stalk = ramp(t, .08, .31);
    const crouch = ramp(t, .19, .39) - ramp(t, .45, .49);
    const leap = arc(t, .46, .66);
    const reach = ramp(t, .46, .66);
    const land = wave(t, .66, .75);
    const back = ramp(t, .81, .97);
    const wiggle = Math.sin(t * 99) * wave(t, .3, .46);
    const aimX = target ? Math.max(89, Math.min(130, target.x)) : 122;
    const aimY = target ? Math.max(33, Math.min(82, target.y)) : 45;
    const height = leap * Math.max(9, 82 - aimY);
    const x = 80 - 11 * stalk + (aimX - 80) * reach - (aimX - 91) * back;
    const frame = leap > .05 ? (t < .56 ? 14 : 15) : land > .6 ? 9 : walk(t < .5 ? stalk : back);
    shadow(x, height);
    cat(frame, x + wiggle, 126 - height, -.075 * leap + .026 * wiggle,
      1 + .06 * crouch, 1 - crouch * .22 - land * .15);
    if (!target && t < .58) {
      const appear = ramp(t, .02, .13) - ramp(t, .55, .58);
      const drift = 1 - ramp(t, .32, .56);
      const px = aimX + drift * 10 * Math.cos(t * 18);
      const py = aimY + drift * 16 * Math.sin(t * 19);
      tile("firefly", px, py, appear);
    }
    for (let i = 0; i < 5; i++) {
      const k = phase(t, .56, .74);
      sparkle(aimX + Math.cos(i * 1.26) * k * 18, aimY + Math.sin(i * 1.26) * k * 17,
        Math.sin(k * Math.PI) * 3);
      oval(x - 20 - 6 * i, 122 - i * 2, land * 4, land * 2, "#fff8ebbb", null);
    }
  }

  function ufo(t) {
    const fly = ramp(t, 0, .22) - ramp(t, .79, 1);
    const beam = ramp(t, .18, .29) - ramp(t, .7, .82);
    const lift = ramp(t, .31, .49) - phase(t, .56, .74) ** 2;
    const bounce = arc(t, .74, .82);
    const impact = wave(t, .74, .78) + .5 * wave(t, .82, .88);
    const scout = wave(t, .1, .28);
    const a = t * tau;
    const x = 80 + (1 - fly) * (t < .5 ? -125 : 125);
    const y = 32 + 3 * Math.sin(a * 3);
    oval(80, 122, 21 - 13 * lift, 3, "#19183855", null);
    if (beam > 0) {
      c.save();
      c.globalAlpha *= beam;
      const end = y + (122 - y) * beam;
      tile("beam", 80, y + 3, 1, Math.max(0, end - y - 3) / 90);
      c.globalAlpha *= ramp(beam, .7, 1);
      oval(80, 122, 35, 4, "#6afacd55", "#beffee");
      for (let i = 0; i < 13; i++) {
        const f = (i / 13 + 4 - t * 4) % 1;
        sparkle(80 + Math.sin(i * 5) * (9 + f * 23), 39 + 80 * f, 1.8, milk);
      }
      c.restore();
    }
    const frame = lift > .01 || bounce > .15 ? (Math.sin(a * 8) > 0 ? 14 : 15)
      : impact > .42 ? 9 : t > .85 && t < .94 ? 10 : 6;
    const shrink = 1 - lift * .92;
    if (lift < .99) cat(frame, 80 + 5 * Math.sin(a * 4) * lift - 3 * scout, 126 - lift * 90 - bounce * 7,
      .28 * Math.sin(a * 5) * lift - .08 * scout, shrink * (1 + .11 * impact),
      shrink * (1 - .18 * impact - .07 * scout));
    for (let i = 0; i < 3; i++) {
      const spin = a * 4 + i * tau / 3;
      sparkle(88 + 19 * Math.cos(spin), 60 + 5 * Math.sin(spin), wave(t, .75, .94) * 3.5);
    }
    at(x, y, .06 * Math.sin(a * 3), () => {
      tile("saucer");
      for (let i = -2; i <= 2; i++) {
        tile(Math.sin(i + a * 6) > 0 ? "hot" : "light", i * 11, 1 - i * i * .45);
      }
    });
  }

  function bug(x, y, t) {
    at(x, y, Math.sin(t * 68) * .28, () => tile("bug"));
  }

  function coder(t, _, dir) {
    const arrive = ramp(t, .015, .16);
    const leave = ramp(t, .84, .99);
    const lid = ramp(t, .12, .23) - ramp(t, .8, .89);
    const run = t > .43;
    const done = t > .645;
    const swat = arc(t, .57, .71);
    const loading = phase(t, .43, .49);
    const typing = t > .225 && !run ? Math.sin(t * 173) : 0;
    const land = wave(t, .71, .76);
    const x = 80 - 28 * (arrive - leave) + 10 * swat;
    shadow(x, swat * 19);
    at(109 + 122 * (1 - arrive + leave), 125, 0, () => {
      tile("base");
      for (let i = 0; i < 5; i++) {
        const press = typing * (i % 2 ? -1 : 1);
        tile(press > .6 ? "keyDown" : "key", -52 + i * 6, -7 + Math.max(0, press * 2));
      }
      c.translate(29, -5);
      c.transform(1, 0, .74 * (1 - lid), lid, -29 * lid, 0);
      if (lid < .02) return;
      if (dir < 0) c.scale(-1, 1);
      tile("laptop");
      c.font = "bold 8px monospace";
      for (const [i, label] of ["code", "test"].entries()) {
        const active = Number(run) === i;
        rect(-25 + 25 * i, -45, 25, 11, 2, active ? "#7965d8" : "#353752", null);
        c.fillStyle = active ? milk : "#bbc3eb";
        c.fillText(label, -22 + i * 25, -37);
      }
      if (!run) {
        const colors = ["#ff94bc", "#80eaff", "#ffd08b", "#97eab7"];
        for (let i = 0; i < 12; i++) {
          const w = 11 * ramp(t, .225 + i * .016, .24 + i * .016);
          rect(-21 + i % 3 * 15, -30 + Math.floor(i / 3) * 6, w, 3, 1, colors[i % 4], null);
        }
      } else if (loading < 1) {
        rect(-19, -21, 38 * loading, 3, 1, "#a4daff", null);
      } else {
        c.fillStyle = done ? "#81f5bf" : "#ff9bb7";
        c.fillText(done ? "> PASS" : "> BUG!", -20, -19);
        if (done) tile("check", 16, -17);
      }
    });
    const frame = swat > .07 ? (swat > .75 ? 15 : 14)
      : t > .74 && t < .84 ? 10 : typing > .65 ? 2 : typing < -.65 ? 6 : walk(t < .5 ? arrive : leave);
    cat(frame, x, 126 - swat * 18 - 2 * Math.abs(typing), typing * .03 - swat * .1,
      1, 1 - .11 * land - .08 * wave(t, .53, .57));
    if (t > .49 && !done) {
      const k = ramp(t, .49, .645);
      bug(122 - k * 36 + Math.sin(k * tau) * 5, 100 - 30 * k - 34 * wave(k, 0, 1), t);
    }
    for (let i = 0; i < 5; i++) {
      const k = phase(t, .645, .775);
      sparkle(86 + Math.cos(i * 1.26) * k * 26, 70 + Math.sin(i * 1.26) * k * 24,
        Math.sin(k * Math.PI) * 4, "#88ffcf");
    }
  }

  const scenes = { box, hunt, ufo, coder };
  const durations = { box: 5600, hunt: 3200, ufo: 6400, coder: 7200 };
  function draw(kind, t, dir, coatFilter, size, target) {
    filter = coatFilter;
    c.save();
    c.lineCap = c.lineJoin = "round";
    c.translate(80, 126);
    // Ease back to the exact resting scale before returning to the DOM sprite.
    const limit = kind === "ufo" ? 1.02 : kind === "box" ? 1.04 : 1.16;
    const zoom = size - Math.max(0, size - limit) * (ramp(t, 0, .12) - ramp(t, .9, 1));
    c.scale(dir * zoom, zoom);
    c.translate(-80, -126);
    scenes[kind](t, target, dir);
    c.restore();
  }
  return { durations, draw, tile, sparkle };
}
