import { expect, test } from "@playwright/test";

// Düzenleyicinin sabit yerleşimi: araç şeridi, ipuçları ve panellerin yeri.

const EDITOR = "/?demo=editor&lang=tr&route=editor";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem(
      "downkit.settings",
      JSON.stringify({ setupDone: true, showTutorial: false, pageTours: false }),
    );
  });
});

test("araç simgesinin üzerinde bekleyince önce adı, sonra açıklaması görünür", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(EDITOR);
  await expect(page.locator("[data-clip]").first()).toBeVisible();
  await page.getByRole("button", { name: "Medya", exact: true }).hover();
  const tip = page.getByRole("tooltip");
  await expect(tip).toHaveText("Medya", { timeout: 1200 });
  await expect(tip.locator("[data-tip-detail]")).toContainText("Video, ses", { timeout: 2500 });
  // Örnek animasyon yüklenip oynar.
  const video = tip.locator("video");
  await expect(video).toHaveAttribute("src", "/tips/media.webm");
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.readyState)).toBeGreaterThan(1);
  await page.mouse.move(700, 450);
  await expect(tip).toHaveCount(0);
});

test("basit düzen sabit: araçlar solda yazılı, paneller kapatılamaz, sürükleme yok", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(EDITOR);
  await expect(page.locator("[data-clip]").first()).toBeVisible();
  const rail = page.locator('[data-tour="editor-add"]');
  for (const name of ["Medya", "Metin", "Müzik", "Yakınlaştır"]) {
    await expect(rail.getByRole("button", { name, exact: true })).toBeVisible();
  }
  // Kaldırılan profesyonel araçlar görünmez.
  await expect(page.getByRole("button", { name: "Kısalt", exact: true })).toHaveCount(0);
  await expect(page.locator(".dv-default-tab-action")).toHaveCount(0);
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
});
