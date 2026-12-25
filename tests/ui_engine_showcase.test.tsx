import { open, test } from "nsh/test";

test("ui engine all-18-primitives showcase on real windows host", async () => {
  const app = await open("..", {
    width: 560,
    height: 740,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_showcase",
    },
  });

  // 1. Light mode: list + filter + progress + Canvas + Rect badge.
  await app.waitFor("Gemini 2.5 Pro");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/showcase-01-list-light.png");

  // 2. Light mode: form controls tab (Select, Toggle, multiline Input, 4 Button variants).
  await app.press("id:card-tab-showcase_tabs-controls");
  await app.waitFor("默认翻译引擎");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/showcase-02-controls-light.png");

  // 3. Light mode: destructive Confirm modal dialog().
  await app.press("id:card-btn-btn_danger");
  await app.waitFor("id:card-confirm-modal");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/showcase-03-confirm-modal-light.png");
  await app.keyboard.press("escape");
  await app.waitFor("id:card-confirm-modal", { state: "gone" });

  // 4. Dark mode: Markdown + inline SVG + mono text + icons.
  await app.setColorScheme("dark");
  await app.press("id:card-tab-showcase_tabs-content");
  await app.waitFor("图文混排与等宽代码");
  await app.wait(120);
  await app.screenshot(".nsh/test-screenshots/showcase-05-content-dark.png");

  // 5. Dark mode: ViewStack pushed detail subview + nav bar back button + green Toast.
  await app.press("id:card-btn-hdr_push");
  await app.waitFor("id:showcase-nav-back");
  await app.waitFor("层级 2/4");
  await app.press("id:card-btn-sub_toast");
  await app.waitFor("详情页同步完成");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/showcase-04-nav-subview-dark.png");

  // 6. Verify top nav bar back button pops ViewStack cleanly.
  await app.press("id:showcase-nav-back");
  await app.waitFor("层级 1/4");
  await app.waitFor("图文混排与等宽代码");
});
