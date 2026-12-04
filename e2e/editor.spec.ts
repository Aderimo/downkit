import { expect, test, type Page } from "@playwright/test";

// Klip Düzenleyici: demo sahnesinde 4 klip, imleç 2:10'da (ikinci klibin içinde).
const EDITOR = "/?demo=editor&lang=tr&route=editor";

const clips = (page: Page) => page.locator("[data-clip]");

test.describe("Klip Düzenleyici", () => {
  // Bazı testler yüklü modülleri kaynak listesinden bulur; varsayılan 250 kayıtlık
  // arabellek dolunca geç yüklenen modüller listede görünmez.
  test.beforeEach(async ({ page }) => {
    await page.addInitScript(() => performance.setResourceTimingBufferSize(10_000));
  });

  test("S böler, Delete siler, Ctrl+Z geri alır", async ({ page }) => {
    await page.goto(`${EDITOR}&select=none`);
    await expect(clips(page)).toHaveCount(4);
    await page.locator("body").click({ position: { x: 5, y: 5 } });

    await page.keyboard.press("s");
    await expect(clips(page)).toHaveCount(5);

    // Hiçbir şey seçili değilken Delete bir şey silmez; seçili klip silinir.
    await page.keyboard.press("Delete");
    await expect(clips(page)).toHaveCount(5);
    await clips(page)
      .first()
      .click({ position: { x: 20, y: 30 } });
    await page.keyboard.press("Delete");
    await expect(clips(page)).toHaveCount(4);

    await page.keyboard.press("Control+z");
    await expect(clips(page)).toHaveCount(5);
    await page.keyboard.press("Control+z");
    await expect(clips(page)).toHaveCount(4);
  });

  test("M klibi sessize alır, panelde ses düzeyi ve geçiş görünür", async ({ page }) => {
    await page.goto(EDITOR);
    await expect(page.getByText("Ses düzeyi")).toBeVisible();
    await page.locator("body").click({ position: { x: 5, y: 5 } });
    await page.getByRole("button", { name: "Sessize al" }).click();
    await expect(page.getByRole("button", { name: "Sesi aç" })).toBeVisible();
    await page.getByRole("button", { name: "1 sn" }).first().click();
    await expect(page.getByRole("button", { name: "1 sn" }).first()).toHaveClass(/dk-accent/);
  });

  test("İndir penceresinde GIF ve dikey çerçeve seçilebilir", async ({ page }) => {
    await page.goto(EDITOR);
    // Dışa aktarma üst çubuktaki düğmeyle ortada açılan pencerede.
    await page.getByRole("button", { name: "Dışa aktar", exact: true }).click();
    await expect(page.getByRole("dialog")).toBeVisible();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("tab", { name: "GIF" }).click();
    await expect(page.getByText("Kare hızı")).toBeVisible();

    await dialog.getByRole("tab", { name: "Video" }).click();
    await page.getByRole("button", { name: "Çerçeve" }).click();
    await page.getByRole("option", { name: /Dikey kısa video/ }).click();
    await expect(page.getByRole("slider", { name: "Kırpma konumu" }).first()).toBeVisible();
    await expect(page.getByText("9:16", { exact: true }).first()).toBeVisible();
  });

  test("yazı eklenir, metni değişir, silinir ve geri alınır", async ({ page }) => {
    await page.goto(`${EDITOR}&text=0`);
    await expect(page.locator("[data-text]")).toHaveCount(0);
    await page.getByRole("button", { name: "Yazı ekle" }).click();
    await expect(page.locator("[data-text]")).toHaveCount(1);
    const box = page.getByRole("textbox", { name: "Metin" });
    await box.fill("Merhaba DownKit");
    await expect(page.locator("[data-text]")).toContainText("Merhaba DownKit");
    await box.blur();
    await page.getByRole("button", { name: "Yazıyı sil" }).click();
    await expect(page.locator("[data-text]")).toHaveCount(0);
    await page.locator("body").click({ position: { x: 5, y: 5 } });
    await page.keyboard.press("Control+z");
    await expect(page.locator("[data-text]")).toContainText("Merhaba DownKit");
  });

  test("filtre seçili klibe uygulanır ve önizlemede görünür", async ({ page }) => {
    await page.goto(EDITOR);
    await page.locator("[data-clip]").first().click();
    await page.getByRole("button", { name: "Filtreler" }).click();
    await page.getByRole("button", { name: /Siyah-beyaz/ }).click();
    await expect(page.getByRole("button", { name: /Siyah-beyaz/ })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  test("iz düğmeleriyle katman sessize alınır ve gizlenir", async ({ page }) => {
    await page.goto(EDITOR);
    const mute = page.getByRole("button", { name: "Bu katmanın sesini kapat" }).first();
    await mute.click();
    await expect(
      page.getByRole("button", { name: "Bu katmanın sesini aç" }).first(),
    ).toHaveAttribute("aria-pressed", "true");
    await page
      .getByRole("button", { name: /Bu katmanı gizle/ })
      .first()
      .click();
    await expect(page.getByRole("button", { name: "Bu katmanı göster" }).first()).toBeVisible();
  });

  test("metin şablonuyla yazı eklenir", async ({ page }) => {
    await page.goto(EDITOR + "&text=0");
    await expect(page.locator("[data-text]")).toHaveCount(0);
    await page.getByRole("button", { name: "Metin", exact: true }).click();
    await page.getByRole("button", { name: /Büyük başlık/ }).click();
    await expect(page.locator("[data-text]")).toHaveCount(1);
  });

  test("klipler arası geçiş kesime konur, panelde süresi değişir ve kaldırılır", async ({
    page,
  }) => {
    // İmleç ilk kesimde (1:52): seçim yokken geçiş en yakın kesime konur.
    await page.goto(`${EDITOR}&select=none&t=110`);
    await page.getByRole("button", { name: "Geçişler", exact: true }).click();
    await page.getByRole("button", { name: /Çapraz geçiş/ }).click();
    const marker = page.locator("[data-xfade]");
    await expect(marker).toHaveCount(1);
    await marker.click();
    await expect(page.getByText("Sonraki klibe geçiş", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "2 sn" }).last().click();
    await expect(marker).toHaveAttribute("title", /2.0 sn/);
    await page.getByRole("button", { name: "Geçişi kaldır" }).click();
    await expect(marker).toHaveCount(0);
  });

  test("geçiş fareyle sürüklenip klibin kenarına bırakılır", async ({ page }) => {
    // Windows'ta HTML5 sürüklemesi çalışmadığı için sürükleme fare olaylarıyla yapılır.
    await page.goto(`${EDITOR}&select=none&t=10`);
    await page.getByRole("button", { name: "Geçişler", exact: true }).click();
    await expect(page.locator("[data-xfade]")).toHaveCount(0);
    const tile = page.getByRole("button", { name: /Çapraz geçiş/ });
    const target = await clips(page).nth(1).boundingBox();
    if (!target) throw new Error("klip yok");
    await tile.hover();
    await page.mouse.down();
    await page.mouse.move(target.x + 30, target.y + target.height / 2, { steps: 8 });
    await page.mouse.move(target.x + 6, target.y + target.height / 2, { steps: 4 });
    await page.mouse.up();
    await expect(page.locator("[data-xfade]")).toHaveCount(1);
  });

  test("medya kartı zaman çizelgesine sürüklenince klip eklenir", async ({ page }) => {
    await page.goto(`${EDITOR}&select=none`);
    await expect(clips(page)).toHaveCount(4);
    const card = page.getByTitle("Tıkla: önizle · Sürükle: zaman çizelgesine ekle").first();
    const lane = await clips(page).last().boundingBox();
    if (!lane) throw new Error("klip yok");
    await card.hover();
    await page.mouse.down();
    await page.mouse.move(lane.x + lane.width + 60, lane.y + lane.height / 2, { steps: 10 });
    await page.mouse.up();
    await expect(clips(page)).toHaveCount(5);
  });

  test("filtre sürüklenip klibe bırakılınca uygulanır ve efekt listesinde görünür", async ({
    page,
  }) => {
    await page.goto(`${EDITOR}&select=none`);
    await page.getByRole("button", { name: "Filtreler" }).click();
    const tile = page.getByRole("button", { name: /Siyah-beyaz/ });
    const target = await clips(page).nth(1).boundingBox();
    if (!target) throw new Error("klip yok");
    await tile.hover();
    await page.mouse.down();
    await page.mouse.move(target.x + target.width / 2, target.y + target.height / 2, { steps: 10 });
    await page.mouse.up();
    await page.getByRole("button", { name: "Klip", exact: true }).click();
    await expect(page.locator("[data-applied-effects]")).toContainText("Siyah-beyaz");
    await page.getByRole("button", { name: /Kaldır: Filtreler/ }).click();
    // Başka efekt kalmayınca liste hiç görünmez.
    await expect(page.locator("[data-applied-effects]")).toHaveCount(0);
  });

  test("yazı şablonu zaman çizelgesine sürüklenince o ana eklenir", async ({ page }) => {
    await page.goto(`${EDITOR}&text=0&select=none`);
    await page.getByRole("button", { name: "Metin", exact: true }).click();
    const tile = page.getByRole("button", { name: /Büyük başlık/ });
    const target = await clips(page).first().boundingBox();
    if (!target) throw new Error("klip yok");
    await tile.hover();
    await page.mouse.down();
    await page.mouse.move(target.x + 40, target.y + target.height / 2, { steps: 10 });
    await page.mouse.up();
    await expect(page.locator("[data-text]")).toHaveCount(1);
  });

  test("ses Ctrl+L ile A1'e ayrılır, iz susturulur, geri alınır", async ({ page }) => {
    await page.goto(`${EDITOR}&select=none`);
    await clips(page).nth(1).click();
    await page.keyboard.press("Control+l");
    const audio = page.locator('[data-lane="music"][data-audio-lane="0"]');
    await expect(audio).toHaveCount(1);
    await expect(page.locator("[data-applied-effects]")).toContainText("Ses ayrıldı (A1)");
    const mute = page.getByRole("button", { name: "A1 izini sessize al" });
    await mute.click();
    await expect(mute).toHaveAttribute("aria-pressed", "true");
    // Geri bağla: ses bloğu kalkar, klibin sesi açılır.
    await page.getByRole("button", { name: "Sesi geri bağla" }).click();
    await expect(audio).toHaveCount(0);
    await page.locator("body").click({ position: { x: 5, y: 5 } });
    await page.keyboard.press("Control+z");
    await expect(audio).toHaveCount(1);
  });

  test("Shift+Delete boşluğu kapatır; Ctrl+C/Ctrl+V yapıştırır; Ctrl+G grupla birlikte seçilir", async ({
    page,
  }) => {
    await page.goto(`${EDITOR}&select=none&t=0`);
    const lefts = () =>
      page.evaluate(() =>
        [...document.querySelectorAll<HTMLElement>("[data-clip]")]
          .map((el) => Math.round(el.getBoundingClientRect().left))
          .sort((a, b) => a - b),
      );
    await expect(clips(page)).toHaveCount(4);
    const before = await lefts();
    // Ana izdeki ikinci klip: sil ve boşluğu kapat → üçüncü klip onun yerine gelir.
    await clips(page).nth(1).click();
    await page.keyboard.press("Shift+Delete");
    await expect(clips(page)).toHaveCount(3);
    expect((await lefts()).length).toBe(3);
    expect((await lefts())[1]).toBeLessThan(before[2]);
    // Kopyala / yapıştır: imleç 0'da dolu → ileride ilk boş yere eklenir.
    await clips(page).first().click();
    await page.keyboard.press("Control+c");
    await page.keyboard.press("Control+v");
    await expect(clips(page)).toHaveCount(4);
    // İki klibi grupla: birine tıklayınca ikisi de seçili.
    await clips(page).first().click();
    await clips(page)
      .nth(1)
      .click({ modifiers: ["Shift"] });
    await page.keyboard.press("Control+g");
    await page.locator("body").click({ position: { x: 5, y: 5 } });
    await page.keyboard.press("Escape");
    await clips(page).first().click();
    await expect(page.getByText(/2 klip seçili/)).toBeVisible();
  });

  test("önizlemede ızgara, önce/sonra ve kare adımı; durum çubuğundan işlemler açılır", async ({
    page,
  }) => {
    await page.goto(`${EDITOR}&select=none&t=10`);
    await page.getByRole("button", { name: "Izgara ve güvenli alan" }).click();
    await expect(page.locator("[data-preview-grid]")).toBeVisible();
    await page.getByRole("button", { name: "Önce / sonra karşılaştır" }).click();
    await expect(page.locator("[data-compare]")).toBeVisible();
    await expect(page.getByRole("slider", { name: "Karşılaştırma çizgisi" })).toBeVisible();
    await page.getByRole("button", { name: "Bir kare ileri" }).click();
    await expect(page.getByText(/^0:10.0[1-9]$/).first()).toBeVisible();
    await page.getByRole("button", { name: /işlem çalışıyor/ }).click();
    await expect(page.locator("[data-jobs-popover]")).toBeVisible();
  });

  test("an işaretleri zaman çizelgesinde görünür, tıklayınca oraya gidilir", async ({ page }) => {
    await page.goto(`${EDITOR}&select=none&t=10`);
    await expect(page.locator("[data-marker]")).toHaveCount(4);
    await page.locator('[data-marker="91"]').click();
    await expect(page.getByText("1:31.00", { exact: false }).first()).toBeVisible();
    await page.getByRole("button", { name: /Sonraki an işareti/ }).click();
    await expect(page.getByText("2:20.00", { exact: false }).first()).toBeVisible();
  });

  test("gizlenecek alan eklenir, tutamaçlardan boyutlanır, hareketli olur ve silinir", async ({
    page,
  }) => {
    await page.goto(EDITOR);
    await page.getByRole("button", { name: "Gizle", exact: true }).click();
    await page.getByRole("button", { name: "Gizlenecek alan ekle" }).click();
    await expect(page.locator("[data-blur]")).toHaveCount(1);
    // Seçili kutunun 8 tutamacı var; sol kenar tutamacı genişletir, sağ kenar yerinde kalır.
    await expect(page.locator("[data-blur-handle]")).toHaveCount(8);
    const before = (await page.locator("[data-blur]").boundingBox())!;
    const west = (await page.locator("[data-blur-handle=w]").boundingBox())!;
    await page.mouse.move(west.x + west.width / 2, west.y + west.height / 2);
    await page.mouse.down();
    await page.mouse.move(west.x - 40, west.y + west.height / 2, { steps: 4 });
    await page.mouse.up();
    const after = (await page.locator("[data-blur]").boundingBox())!;
    expect(after.width).toBeGreaterThan(before.width + 30);
    expect(after.x + after.width).toBeCloseTo(before.x + before.width, 0);
    // Başlangıç düğmesi oynatma çizgisinin anını gösterir.
    await expect(page.getByRole("button", { name: /^Başlangıç: / })).toBeVisible();
    await page.getByRole("button", { name: "Hareketli yap" }).click();
    await expect(page.getByRole("button", { name: "Hareketli (1 konum)" })).toBeVisible();
    await page.getByRole("button", { name: "Pikselli" }).click();
    await expect(page.locator("[data-blur][data-blur-mode=pixel]")).toHaveCount(1);
    await page.getByRole("button", { name: "Alanı sil" }).click();
    await expect(page.locator("[data-blur]")).toHaveCount(0);
  });

  test("yakınlaştırma bölgesi videoda sürüklenir ve köşesinden büyütülür", async ({ page }) => {
    await page.goto(`${EDITOR}&select=none`);
    await expect(clips(page)).toHaveCount(4);
    const run = (code: string) =>
      page.evaluate(async (src) => {
        const find = (p: string) =>
          performance
            .getEntriesByType("resource")
            .map((e) => e.name)
            .find((n) => n.includes(p)) as string;
        const { useEditorStore } = await import(
          /* @vite-ignore */ find("/src/store/editorStore.ts")
        );
        const { seekTimeline } = await import(
          /* @vite-ignore */ find("/src/lib/sequencePlayer.ts")
        );
        const zoom = await import(/* @vite-ignore */ find("/src/lib/zoomActions.ts"));
        return new Function("s", "seek", "zoom", src)(
          useEditorStore.getState(),
          seekTimeline,
          zoom,
        );
      }, code);
    await run("seek(20); zoom.addZoomAtPlayhead();");
    const box = page.locator("[data-zoom-box]");
    await expect(box).toBeVisible();
    const span = () => run("return s.clips.find((c) => c.zooms)?.zooms[0];");
    const b = (await box.boundingBox())!;
    const host = (await page.locator("[data-zoom-box]").evaluate((el) => {
      const r = el.parentElement!.getBoundingClientRect();
      return { w: r.width, h: r.height };
    }))!;
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + b.width / 2 - host.w * 0.1, b.y + b.height / 2, { steps: 4 });
    await page.mouse.up();
    expect((await span()).x).toBeCloseTo(0.4, 1);
    // Köşeden içeri: bölge küçülür (yakınlık artar), en çok 3×.
    const handle = (await page.locator("[data-zoom-size]").boundingBox())!;
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + b.width / 2 - host.w * 0.1 + 5, b.y + b.height / 2 + 5, {
      steps: 4,
    });
    await page.mouse.up();
    expect((await span()).size).toBeCloseTo(1 / 3, 2);
    // Oynatırken kutu kalkar.
    await page.keyboard.press("Space");
    await expect(box).toHaveCount(0);
  });

  test("efekt şeridi: karta tıklayınca imleçte bloğa düşer, seçiliyken değişir, taşınır, silinir, boş yere bırakılır", async ({
    page,
  }) => {
    await page.goto(`${EDITOR}&select=none&t=20`);
    await expect(clips(page)).toHaveCount(4);
    const state = () =>
      page.evaluate(async () => {
        const url = performance
          .getEntriesByType("resource")
          .map((e) => e.name)
          .find((n) => n.includes("/src/store/editorStore.ts")) as string;
        const { useEditorStore } = await import(/* @vite-ignore */ url);
        const s = useEditorStore.getState();
        return {
          effects: s.effects as { start: number; end: number; look?: { filter?: string } }[],
          looks: s.clips.map((c: { look?: { filter?: string } }) => c.look?.filter ?? null),
          clips: s.clips.length as number,
        };
      });
    await page.getByRole("button", { name: "Filtreler", exact: true }).click();
    await page.locator('[data-filter-card="bw"]').click();
    let s = await state();
    expect(s.effects).toMatchObject([{ start: 20, end: 23, look: { filter: "bw" } }]);
    expect(s.looks).toEqual([null, null, null, null]);
    const block = page.locator('[data-lane="effect"]');
    await expect(block).toHaveCount(1);
    // Blok seçiliyken başka karta tıklamak aynı bloğu değiştirir.
    await page.locator('[data-filter-card="sepia"]').click();
    s = await state();
    expect(s.effects).toHaveLength(1);
    expect(s.effects[0].look?.filter).toBe("sepia");
    // Şeritte sağa taşı.
    const box = (await block.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 40, box.y + box.height / 2, { steps: 4 });
    await page.mouse.up();
    s = await state();
    expect(s.effects[0].start).toBeGreaterThan(20);
    expect(s.effects[0].end - s.effects[0].start).toBeCloseTo(3, 5);
    // Delete: seçili blok silinir, imleçteki klip silinmez.
    await block.click();
    await page.keyboard.press("Delete");
    s = await state();
    expect(s.effects).toHaveLength(0);
    expect(s.clips).toBe(4);
    // Kartı zaman çizelgesinin boş yerine (cetvele) sürükle: o anda blok.
    const card = (await page.locator('[data-filter-card="vivid"]').boundingBox())!;
    const ruler = (await page.locator('[data-tour="editor-timeline"] [data-ruler]').boundingBox())!;
    await page.mouse.move(card.x + card.width / 2, card.y + card.height / 2);
    await page.mouse.down();
    await page.mouse.move(ruler.x + ruler.width * 0.3, ruler.y + ruler.height / 2, { steps: 6 });
    await page.mouse.up();
    s = await state();
    expect(s.effects).toHaveLength(1);
    expect(s.effects[0].look?.filter).toBe("vivid");
  });

  test("geçişler: tıklayınca imlece en yakın kesime / klip ucuna konur, işaret başka kesime taşınır, piksel gerçekten pikselleşir", async ({
    page,
  }) => {
    await page.goto(`${EDITOR}&select=none`);
    await expect(clips(page)).toHaveCount(4);
    const run = (code: string) =>
      page.evaluate(async (src) => {
        const find = (p: string) =>
          performance
            .getEntriesByType("resource")
            .map((e) => e.name)
            .find((n) => n.includes(p)) as string;
        const { useEditorStore } = await import(
          /* @vite-ignore */ find("/src/store/editorStore.ts")
        );
        const { seekTimeline } = await import(
          /* @vite-ignore */ find("/src/lib/sequencePlayer.ts")
        );
        return new Function("s", "seek", src)(useEditorStore.getState(), seekTimeline);
      }, code);
    // Uç uca üç klip; üçüncü seçili, imleç ilk kesimin yanında.
    await run(`
      s.apply(() => [
        { id: "a", track: 0, start: 0, srcStart: 0, srcEnd: 10, speed: 1, name: "" },
        { id: "b", track: 0, start: 10, srcStart: 20, srcEnd: 30, speed: 1, name: "" },
        { id: "c", track: 0, start: 20, srcStart: 40, srcEnd: 50, speed: 1, name: "" },
      ]);
      s.select(["c"]);
      seek(9);
    `);
    await page.getByRole("button", { name: "Geçişler", exact: true }).click();
    await page.locator('[data-xfade-tile="fade"]').click();
    const xf = () => run("return s.clips.map((c) => [c.id, c.xfade?.kind ?? null]);");
    expect(await xf()).toEqual([
      ["a", "fade"],
      ["b", null],
      ["c", null],
    ]);
    // İşareti ikinci kesime (20. sn) sürükle.
    const marker = (await page.locator('[data-xfade="a"]').boundingBox())!;
    const clipC = (await page.locator('[data-clip="c"]').boundingBox())!;
    await page.mouse.move(marker.x + marker.width / 2, marker.y + marker.height / 2);
    await page.mouse.down();
    await page.mouse.move(clipC.x + 2, marker.y + marker.height / 2, { steps: 6 });
    await page.mouse.up();
    expect(await xf()).toEqual([
      ["a", null],
      ["b", "fade"],
      ["c", null],
    ]);
    // Açılma kartı: imlece en yakın klip başına (c, 20. sn).
    await run("seek(21);");
    await page.locator('[data-edge-tile="fadeIn"]').click();
    expect(await run("return s.clips.map((c) => c.fadeIn ?? 0);")).toEqual([0, 0, 0.8]);
    // Stil kartı (yakınlaşarak) en yakın uca (c'nin sonu) süre ve stil verir.
    await run("seek(29.5);");
    await page.locator('[data-edge-tile="zoom"]').click();
    expect(await run("return [s.clips[2].transition, s.clips[2].fadeOut];")).toEqual(["zoom", 0.8]);
    // Dönme yönü iki ayrı kartta, adları açık.
    await expect(page.locator('[data-edge-tile="spin"]')).toContainText("saat yönünde");
    await expect(page.locator('[data-edge-tile="spinCcw"]')).toContainText("saat yönünün tersine");
    await expect(page.locator('[data-xfade-tile="radialccw"]')).toContainText(
      "Saat yönünün tersine",
    );
    // Piksel kartı üstüne gelince SVG süzgeciyle pikselleşir (bulanık değil).
    await page.locator('[data-xfade-tile="pixelize"]').hover();
    await expect
      .poll(() =>
        page
          .locator('[data-xfade-tile="pixelize"] div div')
          .evaluateAll((els) => els.map((e) => (e as HTMLElement).style.filter).join(" ")),
      )
      .toContain('url("#dk-px-');
    await expect(page.locator("filter#dk-px-8")).toHaveCount(1);
  });
});
