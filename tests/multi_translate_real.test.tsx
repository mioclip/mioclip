import { open, test } from "nsh/test";

test("multi-translate card and custom settings UI on real windows host", async () => {
  const app = await open("..", {
    width: 480,
    height: 680,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_multitranslate",
    },
  });

  // 1. Light mode: STranslate-style multi-engine card with rich Youdao dictionary.
  await app.waitFor("有道词典");
  await app.waitFor("It was a chance to start afresh.");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/mt-01-card-light.png");

  // 2. Open custom settings UI (runs the real installed main.js exports.settingsUI).
  await app.press("id:card-btn-open_cfg");
  await app.waitFor("默认目标语言");
  await app.waitFor("id:card-reorder-item-microsoft");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/mt-02-settings-engines-light.png");

  // 3. Toggle DeepL on and push its dedicated secondary config page.
  await app.press("id:card-toggle-tg_deepl >> role:switch");
  await app.waitFor("DeepL 已启用");
  await app.setColorScheme("dark");
  await app.press("id:card-btn-cfg_btn_deepl");
  await app.waitFor("DeepL 参数配置");
  await app.waitFor("id:ext-custom-settings-back");
  await app.wait(120);
  await app.screenshot(".nsh/test-screenshots/mt-03-settings-params-dark.png");

  // 4. Save engine config -> toast feedback and pop back to single engine list.
  await app.press("id:card-btn-btn_save_engine_cfg");
  await app.waitFor("DeepL 配置已保存");
  await app.waitFor("id:card-reorder-item-microsoft");
});
