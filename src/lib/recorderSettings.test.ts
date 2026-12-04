import { describe, expect, it } from "vitest";
import { normalizeRecorderSettings, RECORDER_SETTINGS_VERSION } from "./recorderSettings";

describe("kayıt ayarlarının göçü", () => {
  it("yeni kurulumda mikrofon açık ve ipucu gerekmez", () => {
    const s = normalizeRecorderSettings({});
    expect(s.microphone).toBe(true);
    expect(s.micHintSeen).toBe(true);
    expect(s.version).toBe(RECORDER_SETTINGS_VERSION);
    expect(s.noiseLevel).toBe("light");
  });

  it("eski sürümden gelen kullanıcının mikrofonu kapalı kalır, bir kez sorulur", () => {
    const s = normalizeRecorderSettings({ fps: 30 });
    expect(s.microphone).toBe(false);
    expect(s.micHintSeen).toBe(false);
    // Kullanıcı daha önce açtıysa açık kalır.
    expect(normalizeRecorderSettings({ fps: 30, microphone: true }).microphone).toBe(true);
  });

  it("göçten sonra kaydedilen ayar yeniden okununca değişmez", () => {
    const once = normalizeRecorderSettings({ fps: 30 });
    const twice = normalizeRecorderSettings(JSON.parse(JSON.stringify(once)));
    expect(twice).toEqual(once);
  });

  it("eksik kısayola verilen varsayılan başka eylemin kısayoluyla çakışmaz", () => {
    const s = normalizeRecorderSettings({ hotkeys: { record: "Alt+Shift+S" } });
    expect(s.hotkeys.record).toBe("Alt+Shift+S");
    expect(s.hotkeys.snip).toBeNull();
    expect(s.hotkeys.snipTranslate).toBe("Alt+Shift+T");
  });
});
