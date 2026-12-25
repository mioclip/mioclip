import { expect, open, test } from "nsh/test";

test("ui.menu dropdown, danger confirm, and viewport-edge auto-flip on real windows host", async () => {
  const app = await open("..", {
    width: 560,
    height: 440,
    colorScheme: "light",
    storage: {
      __mioclip_test_scene: "ui_menu",
    },
  });

  await app.waitFor("id:card-menu-menu_bottom");
  await app.waitFor("id:card-menu-menu_auto_bottom");
  await app.waitFor("等待点击菜单项");

  // 1. Dropdown below icon-only "..." trigger + regular item click.
  const topTrigger = app.layout("id:card-menu-menu_bottom");
  expect(topTrigger).not.toBeNull();
  await app.press("id:card-menu-menu_bottom");
  await app.waitFor("id:card-menu-item-menu_bottom-export");
  await app.wait(120);

  const exportItem = app.layout("id:card-menu-item-menu_bottom-export");
  expect(exportItem).not.toBeNull();
  expect(exportItem!.y).toBeGreaterThan(topTrigger!.y);
  await app.screenshot(".nsh/test-screenshots/menu-01-dropdown-light.png");

  await app.press("id:card-menu-item-menu_bottom-export");
  await app.waitFor("已执行：menu_export");
  expect(app.layout("id:card-menu-item-menu_bottom-export")).toBeNull();

  // 2. Danger item with native confirm modal.
  await app.press("id:card-menu-menu_bottom");
  await app.waitFor("id:card-menu-item-menu_bottom-reset");
  await app.press("id:card-menu-item-menu_bottom-reset");
  await app.waitFor("确认恢复默认？");
  await app.press("id:card-confirm-accept");
  await app.waitFor("已执行：menu_reset");

  // 3. Auto-flip upward near bottom edge + dark mode screenshot.
  const autoTrigger = app.layout("id:card-menu-menu_auto_bottom");
  expect(autoTrigger).not.toBeNull();
  await app.press("id:card-menu-menu_auto_bottom");
  await app.waitFor("id:card-menu-item-menu_auto_bottom-a1");
  await app.wait(160);

  const autoItem = app.layout("id:card-menu-item-menu_auto_bottom-a1");
  expect(autoItem).not.toBeNull();
  expect(autoItem!.y).toBeLessThan(autoTrigger!.y);

  await app.setColorScheme("dark");
  await app.wait(120);
  await app.screenshot(".nsh/test-screenshots/menu-02-auto-flip-dark.png");

  await app.press("id:card-menu-item-menu_auto_bottom-a1");
  await app.waitFor("已执行：auto_a1");
});
