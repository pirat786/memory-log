// The canvas shares the CSS flip, coat and size of the original 160px poses.
function createPetPoses(sprite) {
  const sheet = new Image();
  sheet.src = "pet-cat.png";
  const canvas = document.createElement("canvas");
  canvas.width = 512;
  canvas.height = 544;
  canvas.style.cssText = "position:absolute;left:-19.2px;top:-12.8px;width:102.4px;height:108.8px;pointer-events:none";
  sprite.append(canvas);
  const c = canvas.getContext("2d");
  c.setTransform(2, 0, 0, 2, 96, 64);
  c.lineCap = c.lineJoin = "round";
  const ink = "#292843", fur = "#c5b9df", cream = "#fff8ff", shade = "#9188af";
  const bounds = new Path2D("M-48 -32H208V240H-48Z");
  const seatedTail = new Path2D("M0 65H62L53 125L65 154H0Z");
  const raisedTail = new Path2D("M0 0H63L47 85L37 103H0Z");
  const ear = new Path2D("M70 18H107V44L82 68H70Z");
  const standingEar = new Path2D("M78 20H112V46L83 67H78Z");
  let gazeX = 0, gazeY = 0;
  let nextFlick = 0;
  let nextBlink = 0;

  function paint(d, fill, line = ink, width = 3) {
    const path = new Path2D(d);
    if (fill) { c.fillStyle = fill; c.fill(path); }
    if (line) { c.strokeStyle = line; c.lineWidth = width; c.stroke(path); }
  }
  function dot(x, y, rx, ry, fill) {
    c.beginPath();
    c.ellipse(x, y, rx, ry, 0, 0, 2 * Math.PI);
    c.fillStyle = fill;
    c.fill();
  }
  function pose(frame) {
    c.drawImage(sheet, frame * 160, 0, 160, 160, 0, 0, 160, 160);
  }
  function joint(frame, mask, x, y, angle) {
    c.save();
    c.translate(x, y);
    c.rotate(angle);
    c.translate(-x, -y);
    c.clip(mask);
    pose(frame);
    c.restore();
  }

  function hangingTail(t) {
    const sway = Math.sin(t * 2.4) * 13 + Math.sin(t * 4.1) * 3;
    const end = 43 + sway;
    const curve = 'M70 138 C30 139 33 170 ' + (40 + sway * .35) + ' 187 Q' +
      (46 + sway) + ' 207 ' + end + ' 218';
    paint(curve, null, ink, 26);
    paint(curve, null, shade, 21);
    paint(curve, null, fur, 15);
    paint('M' + (44 + sway * .9) + ' 208 Q' + (46 + sway) + ' 215 ' + end + ' 218', null, cream, 19);
  }

  function look(frame, blink) {
    const seated = frame === 10;
    for (const [x, y, w] of seated ? [[99, 74, 8], [129, 70, 5.7]] : [[110, 79, 8], [136, 75, 5.7]]) {
      if (blink) {
        dot(x, y, w + 2, 7.7, fur);
        paint('M' + (x - w) + ' ' + y + 'q' + w + ' 6 ' + (2 * w) + ' -1', null, ink, 3);
        continue;
      }
      dot(x, y, w + .8, 8.1, ink);
      dot(x, y + 3.2, w * .81, 4, "#6194c7");
      const px = x + gazeX * w * .38, py = y + gazeY * 2.4;
      dot(px, py, w * .6, 5.8, "#171933");
      dot(px - 1.8, py - 2.3, 2.5, 2.5, cream);
      dot(px + 2, py + 2.2, 1, 1, "#b4f7ff");
    }
  }

  function turned(t) {
    // The silhouette and shading reuse the sitting pose's palette.
    paint("M43 149Q27 134 47 108Q62 89 56 74H105Q100 88 117 111Q135 149 108 153Q77 159 43 149Z", fur);
    paint("M42 133Q57 157 113 142Q109 160 50 150Z", shade, null);
    paint("M55 92L66 104L79 99L90 106L104 92L101 81H58Z", cream, null);
    c.save();
    c.translate(80, 77);
    c.rotate(.06 * Math.sin(t * 1.8));
    paint("M-48 2L-42 -8Q-51 -29 -44 -45Q-33 -46 -18 -31Q-6 -36 2 -32L8 -37L11 -31L20 -30Q35 -45 43 -44Q49 -29 42 -8L48 1L41 0L45 8Q18 30 -9 24Q-30 22 -45 9L-40 3Z", fur);
    paint("M-42 -10L-42 -38L-30 -22 M31 -24L40 -38L42 -11", shade, null);
    paint("M-20 -29Q-17 -17 -11 -14L-10 -31M-3 -31L3 -12L8 -29M14 -27L17 -16L25 -27", "#aa9cca", null);
    c.restore();
    paint("M43 112Q65 128 53 145Q41 144 41 132M114 116Q99 131 111 145Q121 141 117 126", "#b2a5ce", null);
    paint("M51 92L62 99L69 96L78 102L88 97L95 99L107 91L103 101L96 102L84 111L82 107L73 111L58 103Z", cream, null);
    joint(10, seatedTail, 59, 139, Math.sin(t * 2.5) * .17);
  }

  function wash(t) {
    const p = (t % 1.12) / 1.12;
    const swipe = Math.sin(Math.PI * Math.max(0, (p - .38) / .62));
    const lick = Math.max(0, Math.sin(Math.min(1, p / .38) * Math.PI));
    const x = 113 - 15 * swipe, y = 110 - swipe * 38;
    const leg = 'M102 121 Q79 110 ' + x + ' ' + y;
    paint(leg, null, ink, 21);
    paint(leg, null, fur, 16);
    dot(x, y, 11, 10, ink);
    dot(x, y, 9, 8, cream);
    paint('M' + (x - 3) + ' ' + (y - 7) + 'v4m6 -4v4', null, shade, 1.6);
    if (lick > 0) dot(117, 92 + lick * 4, 3.6, 7 * lick, "#fa89ac");
  }

  function tap(t) {
    const rhythm = Math.sin(t * 19) * Math.min(1, Math.max(0, 1 + Math.cos(t * 4.1)));
    paint("M74 139H145L156 155H80Z", "#726ca5");
    for (let i = 0; i < 7; i++) {
      const down = i === (rhythm > 0 ? 2 : 5);
      c.fillStyle = down ? "#96f5ec" : "#dfdcff";
      c.fillRect(82 + 9 * i, 143 + (down ? 2 : 0), 7, 5);
    }
    for (const sign of [-1, 1]) {
      const y = 131 + sign * rhythm * 9;
      const x = 113 + sign * 15;
      const arm = "M" + (106 + sign * 12) + " 111 Q" + x + " 122 " + x + " " + y;
      paint(arm, null, ink, 19);
      paint(arm, null, fur, 14);
      dot(x, y, 11, 8, ink);
      dot(x, y, 9, 6, cream);
    }
  }

  function draw(frame, mode, now, cursor, localX, localY) {
    if (!sheet.naturalWidth || !mode) {
      if (!canvas.hidden) {
        canvas.hidden = true;
        sprite.style.backgroundImage = "";
      }
      return;
    }
    canvas.hidden = false;
    sprite.style.backgroundImage = "none";
    c.clearRect(-48, -32, 256, 272);
    const t = now / 1000;
    if (mode === "back") return turned(t);
    const seated = frame === 10;
    const mask = seated ? seatedTail : raisedTail;
    const earMask = seated ? ear : standingEar;
    if (now > nextFlick + 380) nextFlick = now + 1900 + Math.random() * 5200;
    if (now > nextBlink + 175) nextBlink = now + 2400 + Math.random() * 3400;
    const flick = Math.max(0, Math.sin(Math.PI * clamp((now - nextFlick) / 380, 0, 1)));
    if (mode === "perch" || mode === "perchTyping") hangingTail(t);
    else joint(frame, mask, seated ? 59 : 41, seated ? 139 : 93,
      Math.sin(t * 2.5) * .14 + Math.cos(t * 4.3) * .04);
    joint(frame, earMask, seated ? 89 : 94, 53, -.27 * flick);
    c.save();
    const body = new Path2D(bounds);
    body.addPath(mask);
    body.addPath(earMask);
    c.clip(body, "evenodd");
    pose(frame);
    c.restore();
    if (mode === "wash") wash((now - groomUntil + 3400) / 1000);
    if (mode === "typing" || mode === "perchTyping") tap(t);
    if (mode === "purr" || mode === "wash") return;
    const gx = cursor ? clamp((cursor[0] - localX) / 190, -1, 1) * dir : 0;
    const gy = cursor ? clamp((cursor[1] - localY) / 150, -1, 1) : 0;
    gazeX += (gx - gazeX) * .26;
    gazeY += (gy - gazeY) * .26;
    look(frame, now > nextBlink);
  }
  return { draw };
}
