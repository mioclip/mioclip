import { expect, open, test } from "nsh/test";

test("ui engine real windows host end-to-end", async () => {
  const app = await open("..", {
    width: 540,
    height: 720,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_engine",
    },
  });

  await app.waitFor("id:card-input-search");
  await app.waitFor("text:ev:none count:0 close:0");

  // Capture initial light-mode rendering from the real Windows host.
  await app.screenshot(".nsh/test-screenshots/ui-engine-light.png");

  // 1. filterBy zero-JS filtering.
  await app.type("id:card-input-search", "Gamma");
  await app.waitFor("Gamma");
  expect(app.texts()).not.toContain("Alpha");
  await app.clear("id:card-input-search");
  await app.waitFor("Alpha");

  // 2. Real keyboard navigation (skips disabled Beta) + Enter.
  await app.keyboard.press("down");
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitFor("text:ev:pick:2 count:1 close:0");

  // 3. Document-level shortcut mod+enter.
  await app.keyboard.press("mod+enter");
  await app.waitFor("text:ev:quick_send:- count:2 close:0");

  // 4. Keyed identity preservation when appending sibling nodes.
  await app.type("id:card-input-keep_input", "hello-win");
  await app.press("id:test-append-child");
  await app.waitFor("Row 1");
  expect(app.value("id:card-input-keep_input")).toBe("hello-win");

  // 5. Three-state visibility (Visible / KeepSpace / Collapse).
  const anchorShow = app.layout("id:card-node-vis_after");
  expect(anchorShow).not.toBeNull();
  const yShow = anchorShow!.y;

  await app.press("id:test-vis-keepspace");
  await app.wait(60);
  const yKeep = app.layout("id:card-node-vis_after")!.y;
  expect(Math.abs(yKeep - yShow)).toBeLessThan(2);

  await app.press("id:test-vis-collapse");
  await app.wait(60);
  const yCollapse = app.layout("id:card-node-vis_after")!.y;
  expect(yCollapse).toBeLessThan(yShow - 10);

  await app.press("id:test-vis-show");
  await app.wait(60);
  const yRestored = app.layout("id:card-node-vis_after")!.y;
  expect(Math.abs(yRestored - yShow)).toBeLessThan(2);

  // 6. Reactive style patch, style: null clear, and Image.src swap.
  const wInit = app.layout("id:card-node-styled_box")!.width;
  expect(wInit).toBeGreaterThan(120);
  expect(wInit).toBeLessThan(165);

  await app.press("id:test-patch-style");
  await app.wait(60);
  const wWide = app.layout("id:card-node-styled_box")!.width;
  expect(wWide).toBeGreaterThan(230);

  await app.press("id:test-clear-style");
  await app.wait(60);
  const wCleared = app.layout("id:card-node-styled_box")!.width;
  expect(Math.abs(wCleared - wWide)).toBeGreaterThan(20);

  await app.press("id:test-swap-img");
  await app.wait(60);
  expect(app.layout("id:card-node-dyn_img")).not.toBeNull();

  // 7. Atomic Progress + Toast batch.
  await app.press("id:test-progress-toast");
  await app.waitFor("Done 100%");
  await app.waitFor("Saved!");

  // Capture dark-mode rendering with updated progress, style, and active toast.
  await app.setColorScheme("dark");
  await app.wait(120);
  await app.screenshot(".nsh/test-screenshots/ui-engine-dark.png");

  // 8. Confirm modal: Escape cancels without closing, Enter confirms.
  await app.press("id:card-btn-confirm_btn");
  await app.waitFor("id:card-confirm-modal");
  await app.keyboard.press("escape");
  await app.waitFor("id:card-confirm-modal", { state: "gone" });
  expect(app.texts()).toContain("ev:quick_send:- count:2 close:0");

  await app.press("id:card-btn-confirm_btn");
  await app.waitFor("id:card-confirm-modal");
  await app.keyboard.press("enter");
  await app.waitFor("id:card-confirm-modal", { state: "gone" });
  await app.waitFor("text:ev:confirmed_act:- count:3 close:0");

  // 9. ViewStack Escape priority: pop subview first, then close window.
  await app.press("id:test-push-sub");
  await app.waitFor("Sub Detail View");
  await app.keyboard.press("escape");
  await app.waitFor("Sub Detail View", { state: "gone" });
  expect(app.texts()).toContain("ev:confirmed_act:- count:3 close:0");

  await app.keyboard.press("escape");
  await app.waitFor("text:ev:confirmed_act:- count:3 close:1");
});
