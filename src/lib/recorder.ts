// Ekran kaydı eylemleri: başlat/durdur, anlık tekrar, kaydet; sistem geneli
// kısayollar (oyun oynarken de çalışır) ve geri bildirim. Sayfadan bağımsızdır:
// kısayol hangi sayfadayken basılırsa basılsın çalışır. Pencere arkadayken
// sonuç ekranın köşesindeki bilgi penceresinde (HUD) gösterilir.

import { register, unregisterAll } from "@tauri-apps/plugin-global-shortcut";
import { TrayIcon } from "@tauri-apps/api/tray";
import { getCurrentWindow } from "@tauri-apps/api/window";
import i18n from "../i18n";
import { formatDuration } from "./format";
import { localizeError } from "./errors";
import { backendTextIn } from "./backendText";
import { logEvent } from "./log";
import { showHud, type HudKind } from "./hud";
import { playChime } from "./chime";
import { getSettings } from "./appSettings";
import { setLevels } from "./levels";
import { capture } from "./snipActions";
import { audioAlertDue, hotkeyLabel } from "./recorderLogic";
import {
  getRecorderSettings,
  useRecorderSettings,
  type RecorderHotkey,
  type RecorderSettings,
} from "./recorderSettings";
import {
  captureTarget,
  captureTargetMulti,
  fileStamp,
  isMonitor,
  monitorLabel,
  resolveMonitors,
  resolveSource,
  toAccelerator,
} from "./recorderLogic";
import {
  hotkeyAltgrDown,
  hotkeyUnwatch,
  hotkeyUnwatchAll,
  hotkeyWatch,
  isWindowFocused,
  onHotkeyHook,
  onRecorderError,
  onRecorderLevels,
  onRecorderSaved,
  onRecorderStatus,
  recorderDefaultDir,
  recorderPrepare,
  recorderSources,
  recorderStart,
  recorderStatus,
  recorderStop,
  recordingThumbnail,
  recordingsList,
  replaySave,
  replayStart,
  replayStop,
  recorderAppRunning,
  recorderAudioMonitor,
  recorderPause,
  recorderResume,
  recorderSetMicMuted,
  recorderFullscreenApp,
  onRecorderMonitor,
  textFileWrite,
} from "./tauri-api";
import {
  markRecording,
  markReplay,
  markerFile,
  markersPath,
  replayMarkersFor,
  resetRecordingMarkers,
  takeRecordingMarkers,
} from "./markers";
import { isRecorderActive, useRecorderStore, type RecorderPending } from "../store/recorderStore";
import type { AudioState, CaptureOptions, CaptureTarget, SavedRecording } from "../types/recorder";

const store = () => useRecorderStore.getState();
const patch = (p: Parameters<ReturnType<typeof store>["patch"]>[0]) => store().patch(p);
const t = (key: string, options?: Record<string, unknown>) => i18n.t(key, options);

/** Kısayolun ekranda yazılışı (atanmamışsa boş). */
function keyOf(hotkey: RecorderHotkey): string {
  const combo = getRecorderSettings().hotkeys[hotkey];
  return combo ? hotkeyLabel(combo) : "";
}

/** Süre yazısı: "45 saniye", "2 dakika", "1 dk 35 sn". */
export function replayLengthText(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const m = Math.floor(total / 60);
  const s = total % 60;
  if (m === 0) return t("recorder.seconds", { n: s });
  if (s === 0) return t("recorder.minutes", { n: m });
  return t("recorder.minutesSeconds", { m, s });
}

const lengthLabel = replayLengthText;

/** Pencere arkadaysa (oyun, başka program) köşede kısa bilgi gösterir. */
async function feedback(kind: HudKind, title: string, detail?: string | null) {
  // Hatalar pencere öndeyken de gösterilir: kullanıcı başka bir sayfadayken
  // (hata yalnızca Kayıt sayfasında yazıyordu) kısayolla başlatma sessizce başarısız olmasın.
  if (kind === "error" && quietErrors) return;
  if (kind === "error" || !(await isWindowFocused())) await showHud(kind, title, detail);
}

/** Kayıt klasörü: ayarlardaki ya da Videolar\DownKit\Kayıtlar. */
export async function resolveOutputDir(): Promise<string> {
  const settings = getRecorderSettings();
  const custom = settings.outputDir;
  // Klasör adı ilk kullanımda sabitlenir: arayüz dili değişince kayıtlar
  // "Kayıtlar" ile "Recordings" arasında bölünmesin, kütüphane boş görünmesin.
  let folder = settings.defaultFolderName;
  if (!folder) {
    folder = t("recorder.folderName");
    useRecorderSettings.getState().update({ defaultFolderName: folder });
  }
  const dir = custom ?? (await recorderDefaultDir(folder));
  if (store().outputDir !== dir) patch({ outputDir: dir });
  return dir;
}

export async function refreshSources(): Promise<void> {
  try {
    patch({ sources: await recorderSources() });
  } catch (err) {
    // Tarayıcı önizlemesinde (Tauri yok) hata gösterilmez.
    if ("__TAURI_INTERNALS__" in window) {
      patch({ error: localizeError(err, "recorder.sourcesFailed") });
    }
  }
}

/** Ayarlardaki kaynağı şu anki ekran/pencerelerle eşler: yakalama hedefi ve
 * (ekran kaydında) klasör etiketi. Çoklu ekran tek hedef olarak döner. */
function resolveCapture(
  settings: RecorderSettings,
  sources: Awaited<ReturnType<typeof recorderSources>>,
): { target: CaptureTarget; folderFallback: string | null } {
  if (settings.source.kind === "monitors") {
    const monitors = resolveMonitors(settings.source.numbers, sources);
    if (monitors.length === 0) {
      throw { message: t("recorder.screenMissing") };
    }
    // Tek ekran kaldıysa (öteki çıkarıldı) hızlı tek ekran yoluna düşülür.
    if (monitors.length === 1) {
      return { target: captureTarget(monitors[0]), folderFallback: monitorLabel(monitors[0], t) };
    }
    return {
      target: captureTargetMulti(monitors),
      folderFallback: t("recorder.multiScreen", { count: monitors.length }),
    };
  }
  const item = resolveSource(settings.source, sources);
  if (!item) {
    throw {
      message:
        settings.source.kind === "window"
          ? t("recorder.sourceMissing")
          : t("recorder.screenMissing"),
    };
  }
  return {
    target: captureTarget(item),
    folderFallback: isMonitor(item) ? monitorLabel(item, t) : null,
  };
}

/** Ayarlardaki kaynağı şu anki ekran/pencerelerle eşleyip kayıt seçeneklerini kurar.
 * `folderFallback`: uygulamaya göre klasörlemede ekran kaydının klasör adı
 * (tam ekran bir uygulama yoksa "Ana ekran" / "2. ekran" gibi). */
async function buildOptions(
  settings: RecorderSettings,
): Promise<{ options: CaptureOptions; folderFallback: string | null }> {
  // Ekran kaydında yalnızca ekranlar yeniden okunur; pencere ve aygıt listeleri
  // eldeki hâliyle korunur. Pencere kaydında pencere tutamacı güncel olmalı.
  const previous = store().sources;
  const monitorsOnly = settings.source.kind !== "window" && previous !== null;
  const fresh = await recorderSources(monitorsOnly);
  const sources = monitorsOnly ? { ...previous, monitors: fresh.monitors } : fresh;
  patch({ sources });
  const { target, folderFallback } = resolveCapture(settings, sources);
  // Kodlayıcı hazırlığı ayrıca sorulmaz: başlatma komutu kendisi yapar ve
  // kullanılan kodlayıcıyı döndürür (eskiden hazırlık iki kez yapılıyordu).
  return {
    folderFallback,
    options: {
      target,
      video: {
        fps: settings.fps,
        maxHeight: settings.maxHeight,
        quality: settings.quality,
        cursor: settings.cursor,
        bitrateKbps: settings.bitrateKbps,
        encoder: settings.encoder,
        speed: settings.speed,
      },
      ...audioOptions(settings),
    },
  };
}

/** Ayarlardaki ses seçenekleri (kayıt ve kayıt öncesi ses testi aynısını kullanır). */
function audioOptions(settings: RecorderSettings) {
  return {
    systemAudio: settings.systemAudio,
    systemAudioId: settings.systemAudioId,
    systemVolume: settings.systemVolume,
    microphone: settings.microphone,
    microphoneId: settings.microphoneId,
    microphoneVolume: settings.microphoneVolume,
    noiseSuppression: settings.noiseSuppression,
    noiseLevel: settings.noiseLevel,
    microphoneMono: settings.microphoneMono,
    microphoneSeparate: settings.microphoneSeparate,
  };
}

/** Bilgisayar açılışında: masaüstü ve ekran kartı henüz hazır olmayabilir; anlık
 * tekrar birkaç saniye sonra başlatılır, açılamazsa birkaç kez sessizce yeniden
 * denenir (eskiden ilk denemede kalıyor ya da açık görünüp kaydetmiyordu). */
async function startReplayOnBoot(): Promise<void> {
  const delays = [3000, 10_000, 20_000, 40_000];
  for (const [i, delay] of delays.entries()) {
    await new Promise((r) => setTimeout(r, delay));
    if (store().status.replay || !getRecorderSettings().replayOnStartup) return;
    quietErrors = i < delays.length - 1;
    await startReplay();
    quietErrors = false;
    if (store().status.replay) return;
  }
}

/** Açılıştaki sessiz denemelerde hata köşede gösterilmez (son deneme gösterir). */
let quietErrors = false;

// ——— Ön ısıtma ———

let prewarming = false;

/** Kodlayıcı ve ekran yakalama denemelerini kayıttan önce, arka planda yapar
 * (FFmpeg yoksa indirir). Sonuç diskte saklandığı için kayıt anında beklenmez;
 * eskiden ilk kayıt ve her sürücü güncellemesinden sonraki kayıt geç başlıyordu. */
export async function prewarmRecorder(): Promise<void> {
  if (prewarming || isRecorderActive() || store().pending || store().replayPending) return;
  prewarming = true;
  patch({ preparing: true });
  try {
    const settings = getRecorderSettings();
    const sources = store().sources ?? (await recorderSources(true));
    const { target } = resolveCapture(settings, sources);
    patch({ encoder: await recorderPrepare(target, settings.encoder) });
  } catch {
    // Kaynak yok ya da deneme başarısız: kayıt anında yeniden denenir ve hata orada gösterilir.
  } finally {
    prewarming = false;
    patch({ preparing: false });
  }
}

// ——— Kayıt öncesi ses testi ———

let monitorKey: string | null = null;

/** Kayıt ekranı açıkken seçili seslerin seviyesini gösterir (kayıt yokken).
 * Ayar değişince yeniden kurulur; aynı ayarla tekrar çağrı bir şey yapmaz. */
export async function startAudioMonitor(): Promise<void> {
  const settings = getRecorderSettings();
  const options = audioOptions(settings);
  const key = JSON.stringify(options);
  if (key === monitorKey) return;
  monitorKey = key;
  if (!settings.systemAudio && !settings.microphone) {
    await stopAudioMonitor();
    return;
  }
  try {
    await recorderAudioMonitor(options);
  } catch {
    monitorKey = null;
  }
}

export async function stopAudioMonitor(): Promise<void> {
  monitorKey = null;
  patch({ monitorAudio: null });
  try {
    await recorderAudioMonitor(null);
  } catch {
    // Tauri dışında ses testi yok.
  }
}

/** Kayıt ya da anlık tekrar sırasında çıkan ses sorunları köşede bildirilir:
 * her sorun oturum başına EN ÇOK BİR KEZ (eskiden mikrofon her susup
 * konuştuğunda yeniden çıkıyordu). "Ses gelmiyor" uyarısı ayardaki süre boyunca
 * kesintisiz sürerse gösterilir (konuşmamak da sessizlik sayılır); ayarlardan
 * kapatılabilir. Kayıt kartındaki uyarı her zaman görünür. */
const issueSince = new Map<string, number>();
let announcedIssues = new Set<string>();

function announceAudioIssues(audio: AudioState[] | undefined, live: boolean) {
  if (!live) {
    // Oturum bitti: sonraki oturumda yeniden bildirilebilir.
    issueSince.clear();
    announcedIssues = new Set();
    return;
  }
  const now = Date.now();
  const current = new Set(
    (audio ?? []).filter((a) => a.issue).map((a) => `${a.source}:${a.issue}`),
  );
  for (const key of [...issueSince.keys()]) if (!current.has(key)) issueSince.delete(key);
  const settings = getRecorderSettings();
  for (const key of current) {
    if (!issueSince.has(key)) issueSince.set(key, now);
    if (announcedIssues.has(key)) continue;
    if (!audioAlertDue(key, issueSince.get(key)!, now, settings)) continue;
    announcedIssues.add(key);
    const [source, issue] = key.split(":");
    void feedback(
      "error",
      t(`recorder.audioIssue.${issue}`, { source: t(`recorder.audioSource.${source}`) }),
    );
  }
}

/** Tek seferde bir kayıt işlemi. Başka biri sürerken basılan kısayol sessizce
 * yutulmaz: kullanıcıya beklemesi söylenir. Başarılıysa true. */
/** Kayıt (başlat/durdur) ve anlık tekrar (aç/kapat/kaydet) birbirini beklemez:
 * eskiden anlık tekrar açılırken kayıt düğmesi sessizce hiçbir şey yapmıyordu. */
const GROUP: Record<NonNullable<RecorderPending>, "record" | "replay"> = {
  record: "record",
  stop: "record",
  replay: "replay",
  save: "replay",
};

async function run(
  kind: NonNullable<RecorderPending>,
  action: () => Promise<void>,
  fallbackKey: string,
): Promise<boolean> {
  const field = GROUP[kind] === "record" ? "pending" : "replayPending";
  if (store()[field]) {
    patch({ notice: t("recorder.hud.busy") });
    void feedback("info", t("recorder.hud.busy"));
    return false;
  }
  patch({ [field]: kind, error: null, notice: null });
  try {
    await action();
    return true;
  } catch (err) {
    const error = localizeError(err, fallbackKey);
    logEvent("error", `Kayıt: ${error.message}`, error.detail);
    patch({ error });
    void feedback("error", error.message);
    return false;
  } finally {
    patch({ [field]: null });
    await syncStatus();
  }
}

async function syncStatus() {
  try {
    patch({ status: await recorderStatus() });
  } catch {
    // Tauri dışında (tarayıcı önizlemesi) durum yok.
  }
}

export async function startRecording(): Promise<void> {
  if (store().pending === "record") {
    void feedback("info", t("recorder.hud.busy"));
    return;
  }
  // Oyundayken kısayola basılınca hemen bir işaret: başlatma bir-iki saniye
  // sürebilir, kullanıcı tekrar basıp kaydı durdurmasın.
  void feedback("info", t("recorder.hud.starting"));
  const ok = await run(
    "record",
    async () => {
      resetRecordingMarkers();
      const settings = getRecorderSettings();
      const { options, folderFallback } = await buildOptions(settings);
      const dir = await resolveOutputDir();
      // Bas-konuş atanmışsa mikrofon tuşa basılana kadar kapalı başlar.
      await recorderSetMicMuted(settings.hotkeys.pushToTalk !== null).catch(() => {});
      const encoder = await recorderStart(
        options,
        dir,
        `${t("recorder.recordingPrefix")} ${fileStamp(new Date())}`,
        settings.byApp,
        folderFallback,
      );
      patch({ encoder });
    },
    "recorder.startFailed",
  );
  const key = keyOf("record");
  if (ok) {
    void feedback(
      "record",
      t("recorder.hud.recordingStarted"),
      key ? t("recorder.hud.stopWith", { key }) : null,
    );
  }
}

export async function stopRecording(): Promise<void> {
  // Sonuç (kaydedildi) `recorder-saved` olayıyla gelir.
  await run("stop", () => recorderStop().then(() => undefined), "recorder.stopFailed");
}

let countdownToken = 0;

/** Kayıt ekranındaki büyük düğme: istenirse 3-2-1 sayar, ekran kaydında
 * DownKit'i küçültür (kendini kaydetmesin), sonra başlatır. Sayım sırasında
 * yeniden basmak iptal eder. */
export async function toggleRecordingFromApp(): Promise<void> {
  if (store().status.recording) return stopRecording();
  if (store().countdown !== null) {
    countdownToken++;
    patch({ countdown: null });
    return;
  }
  const settings = getRecorderSettings();
  if (settings.countdown) {
    const token = ++countdownToken;
    for (const n of [3, 2, 1]) {
      patch({ countdown: n });
      await new Promise((r) => setTimeout(r, 1000));
      if (token !== countdownToken) return;
    }
    patch({ countdown: null });
  }
  if (settings.minimizeOnStart && settings.source.kind !== "window") {
    await getCurrentWindow()
      .minimize()
      .catch(() => {});
  }
  await startRecording();
}

/** Kaydı duraklatır ya da devam ettirir (dosyaya duraklatılan süre girmez). */
export async function togglePause(): Promise<void> {
  const recording = store().status.recording;
  if (!recording) {
    void feedback("info", t("recorder.hud.notRecording"));
    return;
  }
  const paused = recording.paused === true;
  const ok = await run(
    "record",
    () => (paused ? recorderResume() : recorderPause()),
    paused ? "recorder.startFailed" : "recorder.stopFailed",
  );
  if (ok) void feedback("info", paused ? t("recorder.hud.resumed") : t("recorder.hud.paused"));
}

/** Mikrofonu susturur / açar; oturum yoksa yalnızca sonraki oturum için hatırlanır. */
export async function setMicMuted(muted: boolean): Promise<void> {
  try {
    await recorderSetMicMuted(muted);
    await syncStatus();
  } catch {
    // Tauri dışında yok.
  }
}

export async function toggleMic(): Promise<void> {
  const muted = !(store().status.recording?.micMuted ?? false);
  await setMicMuted(muted);
  void feedback("info", muted ? t("recorder.hud.micMuted") : t("recorder.hud.micOn"));
}

export function toggleRecording(): Promise<void> {
  return store().status.recording ? stopRecording() : startRecording();
}

export async function startReplay(): Promise<void> {
  const settings = getRecorderSettings();
  const ok = await run(
    "replay",
    async () => {
      const { options } = await buildOptions(settings);
      await recorderSetMicMuted(settings.hotkeys.pushToTalk !== null).catch(() => {});
      patch({ encoder: await replayStart(options, settings.replaySeconds) });
    },
    "recorder.replayFailed",
  );
  const key = keyOf("saveReplay");
  if (ok) {
    void feedback(
      "replayOn",
      t("recorder.hud.replayOn"),
      t("recorder.hud.replayOnDetail", { length: lengthLabel(settings.replaySeconds) }) +
        (key ? ` · ${t("recorder.hud.saveWith", { key })}` : ""),
    );
  }
}

export async function stopReplay(): Promise<void> {
  const ok = await run("replay", () => replayStop(), "recorder.replayFailed");
  if (ok) void feedback("replayOff", t("recorder.hud.replayOff"));
}

export function toggleReplay(): Promise<void> {
  return store().status.replay ? stopReplay() : startReplay();
}

/** Anlık tekrarın son N saniyesini kaydeder. Açık değilse kullanıcıya söyler. */
export async function saveReplay(): Promise<void> {
  if (!store().status.replay) {
    const key = keyOf("toggleReplay");
    // Hata değil, bilgi: "Hatayı bildir" düğmesiyle rapor gerektiren bir durum yok.
    patch({
      notice: key ? t("recorder.replayOffNotice", { key }) : t("recorder.replayOff"),
    });
    void feedback(
      "info",
      t("recorder.hud.replayIsOff"),
      key ? t("recorder.hud.turnOnWith", { key }) : null,
    );
    return;
  }
  await run(
    "save",
    async () => {
      const dir = await resolveOutputDir();
      const settings = getRecorderSettings();
      // Ekran kaydında klasör adı ("Ana ekran" gibi) kaydedilen hedefin etiketidir.
      let folderFallback: string | null = null;
      if (settings.byApp) {
        const sources = store().sources ?? (await recorderSources());
        try {
          folderFallback = resolveCapture(settings, sources).folderFallback;
        } catch {
          folderFallback = null;
        }
      }
      pendingReplaySave = Date.now();
      await replaySave(
        dir,
        `${t("recorder.replayPrefix")} ${fileStamp(new Date())}`,
        settings.byApp,
        folderFallback,
      );
    },
    "recorder.saveFailed",
  );
}

export async function refreshRecordings(): Promise<void> {
  try {
    const dir = await resolveOutputDir();
    patch({ recordings: await recordingsList(dir), recordingsLoaded: true });
  } catch {
    patch({ recordingsLoaded: true });
  }
}

const thumbRequests = new Set<string>();

export async function loadThumb(path: string): Promise<void> {
  if (path in store().thumbs || thumbRequests.has(path)) return;
  thumbRequests.add(path);
  try {
    const url = await recordingThumbnail(path);
    patch({ thumbs: { ...store().thumbs, [path]: url } });
  } catch {
    patch({ thumbs: { ...store().thumbs, [path]: null } });
  } finally {
    thumbRequests.delete(path);
  }
}

function fileName(path: string): string {
  return (path.split(/[\\/]/).pop() ?? path).replace(/\.[^.]+$/, "");
}

/** Anlık tekrar kaydetme isteğinin anı: işaretler kaydedilen pencereye göre hesaplanır. */
let pendingReplaySave = 0;

/** Kayıt ya da anlık tekrar sürerken o anı işaretler (kısayol). */
export async function addMarker(): Promise<void> {
  const { recording, replay } = store().status;
  if (!recording && !replay) {
    void feedback("info", t("recorder.hud.markerNeedsActive"));
    return;
  }
  const now = Date.now();
  let marked = false;
  if (recording) marked = markRecording(recording.seconds, now) || marked;
  if (replay) marked = markReplay(now, getRecorderSettings().replaySeconds) || marked;
  if (marked) void feedback("info", t("recorder.hud.marked"), t("recorder.hud.markedDetail"));
}

/** İşaretler videonun yanına yazılır; yazılamazsa kayıt yine sorunsuzdur. */
function saveMarkers(saved: SavedRecording) {
  const marks =
    saved.kind === "replay"
      ? replayMarkersFor(pendingReplaySave || Date.now(), saved.seconds)
      : takeRecordingMarkers().filter((m) => m <= saved.seconds + 1);
  if (marks.length === 0) return;
  void textFileWrite(markersPath(saved.path), markerFile(marks)).catch(() => {});
}

function onSaved(saved: SavedRecording) {
  saveMarkers(saved);
  patch({ lastSaved: saved });
  // Zil sistem sesinden çalar: kayıt ya da anlık tekrar sürerken çalarsa kayda girer.
  if (getSettings().soundOnSave && !isRecorderActive()) playChime();
  void refreshRecordings();
  void feedback(
    "saved",
    saved.kind === "replay"
      ? t("recorder.hud.replaySaved", { length: lengthLabel(saved.seconds) })
      : t("recorder.hud.recordingSaved", { time: formatDuration(saved.seconds) }),
    fileName(saved.path),
  );
}

// --- Sistem geneli kısayollar ---

const HOTKEY_ACTIONS: Record<RecorderHotkey, () => Promise<void>> = {
  record: toggleRecording,
  pause: togglePause,
  toggleMic: () => toggleMic(),
  // Bas-konuş: basılınca açılır; bırakınca kapanması aşağıda (Released) yapılır.
  pushToTalk: () => setMicMuted(false),
  saveReplay,
  toggleReplay,
  snip: () => capture("region"),
  snipFull: () => capture("full"),
  snipTranslate: () => capture("translate"),
  marker: addMarker,
};

// Kayıt/kaldırma çağrıları sırayla yapılır: üst üste gelen değişiklikler
// birbirinin yarısında çalışıp "zaten kayıtlı" hatası vermesin.
let queue: Promise<void> = Promise.resolve();
let paused = false;

function enqueue(task: () => Promise<void>): Promise<void> {
  queue = queue.then(task, task);
  return queue;
}

/** Tek kısayolu Windows'a kaydeder. Başka program tutuyorsa false. */
async function registerOne(key: RecorderHotkey, accelerator: string): Promise<boolean> {
  try {
    const ctrlAlt = /ctrl|control/i.test(accelerator) && /alt/i.test(accelerator);
    await register(accelerator, (event) => {
      if (key === "pushToTalk" && event.state === "Released") {
        void setMicMuted(true);
        return;
      }
      if (event.state !== "Pressed") return;
      void (async () => {
        // AltGr Windows'a Ctrl+Alt olarak gelir: Türkçe Q'da "@" yazmak kaydı başlatmasın.
        if (ctrlAlt && (await hotkeyAltgrDown().catch(() => false))) return;
        patch({ lastHotkey: { key, at: Date.now() } });
        void HOTKEY_ACTIONS[key]();
      })();
    });
    return true;
  } catch {
    return false;
  }
}

// Başka programın tuttuğu kısayollar atanmış kalır ve ara ara yeniden denenir:
// o program bırakınca (ör. NVIDIA'da kısayol kapatılınca) DownKit devralır.
const RETRY_MS = 5000;
let taken = new Map<RecorderHotkey, string>();
let retryTimer: ReturnType<typeof setInterval> | undefined;

function scheduleRetry() {
  if (taken.size === 0) {
    clearInterval(retryTimer);
    retryTimer = undefined;
    return;
  }
  retryTimer ??= setInterval(() => {
    if (!paused && taken.size > 0) void enqueue(retryTaken);
  }, RETRY_MS);
}

async function retryTaken(): Promise<void> {
  if (paused) return;
  let changed = false;
  for (const [key, accelerator] of taken) {
    if (await registerOne(key, accelerator)) {
      taken.delete(key);
      // Normal kayıt devraldı; yedek kancaya gerek kalmadı (çift tetikleme olmasın).
      void hotkeyUnwatch(key).catch(() => {});
      changed = true;
    }
  }
  if (!changed) return;
  const errors = { ...store().hotkeyErrors };
  const active = new Set(store().activeHotkeys);
  for (const key of Object.keys(HOTKEY_ACTIONS) as RecorderHotkey[]) {
    if (errors[key] && !taken.has(key) && getRecorderSettings().hotkeys[key]) {
      delete errors[key];
      active.add(key);
    }
  }
  patch({ hotkeyErrors: errors, activeHotkeys: [...active] });
  scheduleRetry();
}

async function registerNow(hotkeys: RecorderSettings["hotkeys"]): Promise<void> {
  try {
    // Uygulama yalnızca bu kısayolları kullanıyor: hepsini kaldırıp baştan kurmak en güvenlisi.
    await unregisterAll();
    await hotkeyUnwatchAll().catch(() => {});
  } catch {
    // Tauri dışında kısayol yok.
    return;
  }
  const errors: Partial<Record<RecorderHotkey, string>> = {};
  const active: RecorderHotkey[] = [];
  taken = new Map();
  for (const key of Object.keys(HOTKEY_ACTIONS) as RecorderHotkey[]) {
    const combo = hotkeys[key];
    if (!combo) continue;
    const accelerator = toAccelerator(combo);
    if (!accelerator) {
      errors[key] = t("recorder.hotkeyInvalid");
      continue;
    }
    if (await registerOne(key, accelerator)) {
      active.push(key);
    } else {
      // Windows bir birleşimi tek programa verir. Kayıt reddedildiyse yedek
      // klavye kancası devreye girer: tuş DownKit'te yine çalışır (öteki
      // programın kısayolu da çalışmaya devam eder). Birleşim boşalınca
      // yeniden denenip normal kayda geçilir.
      try {
        await hotkeyWatch(key, accelerator);
        active.push(key);
        errors[key] = t("recorder.hotkeyShared");
      } catch {
        errors[key] = t("recorder.hotkeyTaken");
      }
      taken.set(key, accelerator);
    }
  }
  patch({ hotkeyErrors: errors, activeHotkeys: active });
  scheduleRetry();
}

/** Kısayol atanırken sistem geneli kısayollar geçici olarak kaldırılır; yoksa
 * atanan tuşa basınca Windows onu yakalar ve sayfa hiç görmez. */
let pauseCount = 0;

export function pauseHotkeys(): Promise<void> {
  pauseCount++;
  return enqueue(async () => {
    paused = true;
    await unregisterAll().catch(() => {});
    // Yedek kanca da susar: atanırken basılan birleşim eylemi tetiklemesin.
    await hotkeyUnwatchAll().catch(() => {});
    patch({ activeHotkeys: [] });
  });
}

export function resumeHotkeys(): Promise<void> {
  // Aynı anda iki kısayol düzenleyici açıksa, biri kapanınca öteki hâlâ tuş
  // beklerken kısayollar geri kurulmasın (basılan birleşim eylemi tetiklerdi).
  pauseCount = Math.max(0, pauseCount - 1);
  if (pauseCount > 0) return queue;
  return enqueue(async () => {
    paused = false;
    await registerNow(getRecorderSettings().hotkeys);
  });
}

// --- Tepsi simgesinin ipucu: kayıt ve anlık tekrar durumu ---

let lastTooltip = "";

function updateTooltip() {
  const { recording, replay } = store().status;
  const parts = ["DownKit"];
  if (recording)
    parts.push(`● ${t("recorder.statusRecording", { time: formatDuration(recording.seconds) })}`);
  if (replay) parts.push(t("recorder.statusReplay", { time: formatDuration(replay.seconds) }));
  const text = parts.join(" · ");
  if (text === lastTooltip) return;
  lastTooltip = text;
  void TrayIcon.getById("downkit")
    .then((tray) => tray?.setTooltip(text))
    .catch(() => {});
}

let initialized = false;

/** Uygulama açılışında bir kez: olaylar, kısayollar, istenirse anlık tekrar. */
export async function initRecorder(): Promise<void> {
  if (initialized) return;
  initialized = true;
  try {
    await initRecorderOnce();
  } catch (err) {
    // Yarıda kalan kurulum bir sonraki çağrıda yeniden denensin.
    initialized = false;
    throw err;
  }
}

async function initRecorderOnce(): Promise<void> {
  await onRecorderStatus((status) => {
    patch({ status });
    announceAudioIssues(status.audio, status.recording !== null || status.replay !== null);
    // Süre sınırı: kayıt istenen süreye ulaşınca kendiliğinden durur.
    const max = getRecorderSettings().maxMinutes;
    const rec = status.recording;
    if (max && rec && !rec.paused && rec.seconds >= max * 60 && !store().pending) {
      patch({ notice: t("recorder.maxReached", { minutes: max }) });
      void stopRecording();
    }
  });
  await onRecorderLevels((levels) => setLevels(levels));
  await onRecorderMonitor(({ levels, audio }) => {
    // Oturum varken göstergeyi oturumun seviyeleri sürer.
    if (isRecorderActive()) return;
    setLevels(levels);
    const prev = store().monitorAudio;
    if (JSON.stringify(prev) !== JSON.stringify(audio)) patch({ monitorAudio: audio });
  });
  await onRecorderSaved((saved) => onSaved(saved));
  await onRecorderError((e) => {
    logEvent("error", `Kayıt (${e.kind}): ${e.message}`, e.detail);
    const message = backendTextIn(i18n.language ?? "tr", e.message);
    patch({ error: { message, detail: e.detail } });
    void syncStatus();
    void feedback("error", message);
  });
  await syncStatus();
  useRecorderStore.subscribe((next, prev) => {
    if (next.status !== prev.status) updateTooltip();
  });
  await enqueue(() => registerNow(getRecorderSettings().hotkeys));
  // Yedek kancadan gelen tetiklemeler: birleşim başka bir programda tutulsa bile çalışır.
  await onHotkeyHook((action) => {
    const key = action as RecorderHotkey;
    if (!(key in HOTKEY_ACTIONS)) return;
    patch({ lastHotkey: { key, at: Date.now() } });
    void HOTKEY_ACTIONS[key]();
  });
  useRecorderSettings.subscribe((next, prev) => {
    if (!paused && JSON.stringify(next.hotkeys) !== JSON.stringify(prev.hotkeys)) {
      void enqueue(() => registerNow(next.hotkeys));
    }
  });
  if (getRecorderSettings().replayOnStartup && !store().status.replay) {
    void startReplayOnBoot();
  } else {
    // Açılış yavaşlamasın diye biraz sonra.
    setTimeout(() => void prewarmRecorder(), 4000);
  }
  setInterval(() => void watchGames(), GAME_POLL_MS);
}

// ——— Oyun açılınca anlık tekrar ———

const GAME_POLL_MS = 4000;
/** Kendiliğinden açtığımız anlık tekrarın oyunu: kapanınca anlık tekrar da kapanır. */
let autoGame: { exe: string; name: string } | null = null;
let watching = false;
let gameBackoff = GAME_POLL_MS;
let gameRetryAt = 0;

async function watchGames(): Promise<void> {
  if (watching || !getRecorderSettings().replayOnGame) return;
  watching = true;
  try {
    const { replay, recording } = store().status;
    if (autoGame) {
      // Kullanıcı elle kapattıysa artık bizim değil.
      if (!replay) {
        autoGame = null;
        return;
      }
      if (!(await recorderAppRunning(autoGame.exe))) {
        autoGame = null;
        await stopReplay();
      }
      return;
    }
    if (replay || recording || store().pending || store().replayPending) return;
    if (Date.now() < gameRetryAt) return;
    const game = await recorderFullscreenApp();
    if (!game) return;
    await startReplay();
    if (store().status.replay) {
      autoGame = game;
      gameBackoff = GAME_POLL_MS;
      void feedback("replayOn", t("recorder.hud.gameDetected", { name: game.name }));
    } else {
      // Açılamadı: oyunun üstünde 4 saniyede bir hata göstermemek için giderek
      // daha seyrek denenir (en çok 5 dakikada bir).
      gameBackoff = Math.min(gameBackoff * 2, 5 * 60_000);
      gameRetryAt = Date.now() + gameBackoff;
    }
  } catch {
    // Tauri dışında ya da sorgu başarısızsa sessizce geçilir; bir sonraki turda yeniden denenir.
  } finally {
    watching = false;
  }
}
