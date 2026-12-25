import { expect, open, test } from "nsh/test";

test("english-notebook v2 settings, drag-reorder, DPAPI key, recall notebook, and offline export on real windows host", async () => {
  const app = await open("..", {
    width: 540,
    height: 700,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_english_notebook",
    },
  });

  // 1. Streamlined Settings UI (Light mode).
  await app.waitFor("默认翻译");
  await app.waitFor("id:card-reorder-item-cmd_word");
  await app.waitFor("id:card-reorder-item-cmd_sentence");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/en-01-settings-light.png");

  // 2. Add a custom AI command.
  await app.press("id:card-btn-btn_add_cmd");
  await app.waitFor("id:card-input-inp_cmd_name");
  await app.type("id:card-input-inp_cmd_name", "考研词根");
  await app.type("id:card-input-inp_cmd_prompt", "解释考研核心词的词根与常考义项。");
  await app.press("id:card-btn-btn_save_cmd");
  await app.waitFor("考研词根");

  // 3. Real pointer drag-to-reorder AI commands.
  const wordBefore = app.layout("id:card-reorder-item-cmd_word");
  const sentBefore = app.layout("id:card-reorder-item-cmd_sentence");
  expect(wordBefore).not.toBeNull();
  expect(sentBefore).not.toBeNull();

  await app.drag("id:card-reorder-item-cmd_word", { x: 0, y: 65 });
  await app.wait(250);

  const wordAfter = app.layout("id:card-reorder-item-cmd_word");
  const sentAfter = app.layout("id:card-reorder-item-cmd_sentence");
  expect(wordAfter).not.toBeNull();
  expect(sentAfter).not.toBeNull();
  expect(wordAfter!.y).toBeGreaterThan(sentAfter!.y);

  // 4. Configure encrypted OpenAI API key (stored in mioclip.storage.secret).
  await app.press("id:card-btn-btn_cfg_services");
  await app.waitFor("id:card-input-inp_openai_key");
  await app.type("id:card-input-inp_openai_key", "sk-real-window-test");
  await app.press("id:card-btn-btn_save_services");
  await app.waitFor("服务与密钥配置已加密保存");
  await app.waitFor("id:card-btn-btn_open_nb_cfg");

  // Wait for save toast to dismiss cleanly before capturing notebook screenshots.
  await app.wait(1800);
  expect(app.texts().join("\n")).not.toContain("服务与密钥配置已加密保存");

  // 5. Lightweight 生词本 — Recall Mode (collapsed by default!).
  await app.press("id:card-btn-btn_open_nb_cfg");
  await app.waitFor("共 2 条");
  await app.waitFor("ephemeral");
  expect(app.texts().join("\n")).not.toContain("转瞬即逝");
  await app.wait(100);
  await app.screenshot(".nsh/test-screenshots/en-02-notebook-review-light.png");

  // Expand collapsed group to reveal answer, switch to dark mode.
  await app.press("id:card-section-toggle-rev_nb_seed_1");
  await app.waitFor("text:/转瞬即逝/");
  await app.setColorScheme("dark");
  await app.wait(120);
  await app.screenshot(".nsh/test-screenshots/en-03-notebook-expanded-dark.png");

  // 6. Offline Anki TSV export.
  await app.press("id:card-btn-btn_export_tsv");
  await app.waitFor("text:/已导出 Anki TSV/");

  // 7. Back button returns cleanly from 生词本 to Settings UI.
  await app.press("id:ext-custom-settings-back");
  await app.waitFor("默认翻译");
});
