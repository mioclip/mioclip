import { expect, open, test } from "nsh/test";

test("multi-translate real drag-reorder, scroll, and settings stress (with FPS/memory)", async () => {
  const t0 = Date.now();
  const app = await open("..", {
    width: 480,
    height: 680,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_multitranslate",
    },
  });

  // 1. Initial render latency until rich Youdao dictionary card appears.
  await app.waitFor("有道词典");
  await app.waitFor("It was a chance to start afresh.");
  const loadMs = Date.now() - t0;

  // 2. Open custom settings UI backed by real installed main.js.
  const tOpenCfg = Date.now();
  await app.press("id:card-btn-open_cfg");
  await app.waitFor("默认目标语言");
  await app.waitFor("id:card-reorder-item-microsoft");
  await app.waitFor("id:card-reorder-item-google");
  const openCfgMs = Date.now() - tOpenCfg;

  // 3. Real pointer drag-to-reorder: move microsoft down past google.
  const msBefore = app.layout("id:card-reorder-item-microsoft");
  const ggBefore = app.layout("id:card-reorder-item-google");
  expect(msBefore).not.toBeNull();
  expect(ggBefore).not.toBeNull();

  const tDrag = Date.now();
  await app.drag("id:card-reorder-item-microsoft", { x: 0, y: 90 });
  await app.wait(250);
  const dragMs = Date.now() - tDrag;

  const msAfter = app.layout("id:card-reorder-item-microsoft");
  const ggAfter = app.layout("id:card-reorder-item-google");
  expect(msAfter).not.toBeNull();
  expect(ggAfter).not.toBeNull();
  expect(msAfter!.y).toBeGreaterThan(ggAfter!.y);

  // 4. 4x stress cycle: push DeepL config -> toggle theme -> save (DPAPI secret write) -> pop.
  const tCycles = Date.now();
  for (let i = 0; i < 4; i++) {
    await app.press("id:card-btn-cfg_btn_deepl");
    await app.waitFor("DeepL 参数配置");
    await app.waitFor("id:ext-custom-settings-back");
    await app.setColorScheme(i % 2 === 0 ? "dark" : "light");
    await app.wait(40);
    await app.press("id:card-btn-btn_save_engine_cfg");
    await app.waitFor("DeepL 配置已保存");
    await app.waitFor("id:card-reorder-item-microsoft");
  }
  const cycleAvgMs = (Date.now() - tCycles) / 4;

  // 5. Wait past 1s so --fps emits a settled post-stress memory/FPS reading.
  await app.wait(1200);

  console.log(
    `[PERF:mt] loadMs=${loadMs} openCfgMs=${openCfgMs} dragMs=${dragMs} ` +
      `msY=${msBefore!.y.toFixed(1)}->${msAfter!.y.toFixed(1)} ` +
      `ggY=${ggBefore!.y.toFixed(1)}->${ggAfter!.y.toFixed(1)} ` +
      `cycleAvgMs=${cycleAvgMs.toFixed(1)}`,
  );
});

test("ui-engine rapid append, filterBy, visibility, and ViewStack churn stress (with FPS/memory)", async () => {
  const app = await open("..", {
    width: 540,
    height: 720,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_engine",
    },
  });

  await app.waitFor("id:card-input-search");
  await app.type("id:card-input-keep_input", "keep-focus");

  // 1. Append a dynamic child once and verify keyed input keeps exact value.
  await app.press("id:test-append-child");
  await app.waitFor("Row 1");
  expect(app.value("id:card-input-keep_input")).toBe("keep-focus");

  // 2. 6x rapid style patch/clear + 3-state visibility cycles.
  const tStyle = Date.now();
  for (let i = 0; i < 6; i++) {
    await app.press("id:test-patch-style");
    await app.press("id:test-clear-style");
    await app.press("id:test-vis-keepspace");
    await app.press("id:test-vis-collapse");
    await app.press("id:test-vis-show");
  }
  const styleVisAvgMs = (Date.now() - tStyle) / 6;
  expect(app.value("id:card-input-keep_input")).toBe("keep-focus");

  // 3. 6x rapid filterBy search/clear cycles.
  const tFilter = Date.now();
  for (let i = 0; i < 6; i++) {
    await app.type("id:card-input-search", "Gamma");
    await app.waitFor("Gamma");
    expect(app.texts()).not.toContain("Alpha");
    await app.clear("id:card-input-search");
    await app.waitFor("Alpha");
  }
  const filterAvgMs = (Date.now() - tFilter) / 6;

  // 4. 6x rapid theme + ViewStack push/escape cycles.
  const tStack = Date.now();
  for (let i = 0; i < 6; i++) {
    await app.setColorScheme(i % 2 === 0 ? "dark" : "light");
    await app.press("id:test-push-sub");
    await app.waitFor("Sub Detail View");
    await app.keyboard.press("escape");
    await app.waitFor("Sub Detail View", { state: "gone" });
  }
  const stackAvgMs = (Date.now() - tStack) / 6;
  expect(app.value("id:card-input-keep_input")).toBe("keep-focus");

  // 5. Wait past 1s so --fps captures steady-state idle FPS/CPU/memory after churn.
  await app.wait(1200);

  console.log(
    `[PERF:engine] styleVisAvgMs=${styleVisAvgMs.toFixed(1)} ` +
      `filterAvgMs=${filterAvgMs.toFixed(1)} stackAvgMs=${stackAvgMs.toFixed(1)}`,
  );
});
