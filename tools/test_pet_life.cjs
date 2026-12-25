const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const source = fs.readFileSync(path.join(__dirname, "../ui/pet-life.js"), "utf8");

function desktop() {
  const mon = { min_x: 0, max_x: 900, top_y: 0, floor_y: 700, scale: 1 };
  const ctx = {
    x: 150, winY: 700, dir: 1, monitors: [mon], activeMonIdx: 0,
    envActiveRect: [100, 300, 900, 600], petCtx: { current_app: "code" },
    cursorMovedAt: -Infinity, isPaused: false, manualSleep: false, isBusy: false,
    zoomiesUntil: 0, toy: null, purrUntil: 0, hoverLean: 0, editors: new Set(["code"]),
    cat: { style: {} }, performance: { now: () => ctx.now }, now: 0,
    monitorAt: () => ({ mon, idx: 0 }), currentMonitor: () => mon,
    monitorCenterX: () => 450, adjacentMonitor: () => -1, applyGait: () => ({ frame: 2 }),
    setDir: d => ctx.dir = d, rememberScene() {}, wakeLoop() {}, movePetWindow() {},
    clamp: (v, min, max) => Math.max(min, Math.min(v, max)),
  };
  ctx.life = vm.runInNewContext(source + "\ncreatePetLife()", ctx);
  ctx.window = [101, 42];
  ctx.life.observe({ active_window: ctx.window }, null, 0);
  return ctx;
}

test("perching tracks the original window through focus changes and falls on minimize", () => {
  const d = desktop();
  assert.ok(d.life.perch(0));
  assert.equal(d.life.tick(2000).mode, "perch");
  const x = d.x;
  d.life.observe({ active_window: [2, 1], tracked_rect: [150, 275, 950, 575] }, d.window, 2050);
  d.life.tick(2100);
  assert.equal(d.x, x + 50);
  assert.equal(d.winY, 275 - 92);
  d.life.observe({ tracked_rect: null }, d.window, 2150);
  assert.equal(d.falling, true);
  assert.equal(d.life.active, false);
  assert.equal(d.winY, 275 - 124);
});

test("dragging keeps the drop target when the pet takes focus", () => {
  const d = desktop();
  d.life.prepareDrag();
  d.life.observe({ tracked_rect: d.envActiveRect }, d.window, 10);
  d.envActiveRect = null;
  d.winY = 176;
  assert.ok(d.life.perch(20, true));
});

test("a maximized editor has no ledge, so a long work session ends in a floor nap", () => {
  const d = desktop();
  d.envActiveRect[1] = 0;
  assert.equal(d.life.perch(0), false);
  for (let i = 0; i < 239; i++) d.life.updateEditor();
  assert.equal(d.life.editorNap(1195000), false);
  d.life.updateEditor();
  assert.ok(d.life.editorNap(1200000));
  assert.equal(d.manualSleep, true);
});

test("only sustained input with a stationary pointer in an editor triggers imitation", () => {
  for (const [app, moving, paused, expected] of [
    ["Code.exe", false, false, true], ["code", true, false, false],
    ["code", false, true, false], ["browser", false, false, false],
  ]) {
    const d = desktop();
    d.petCtx.current_app = app;
    d.isPaused = paused;
    for (d.now = 200; d.now <= 10000; d.now += 200) {
      if (moving) d.cursorMovedAt = d.now;
      d.life.observe({ active_window: d.window, input_time: d.now }, null, d.now);
    }
    assert.equal(d.life.typing, expected);
    d.now += 7000;
    assert.equal(d.life.typing, false);
  }
});

test("climb, peek and release only at an outside monitor edge", () => {
  const d = desktop();
  d.adjacentMonitor = (_, side) => side < 0 ? 1 : -1;
  d.x = 900;
  d.life.edge(0);
  assert.ok(d.life.tick(1800).rotate < -80);
  assert.ok(d.life.tick(4000).dx > 80);
  d.life.tick(5500);
  assert.ok(d.falling);
  assert.ok(d.fallVx < 0);
});
