import { create } from "zustand";
import type { RecordQuality, RecordSpeed, RecorderEncoder } from "../types/recorder";

const STORAGE_KEY = "downkit.recorder";

/** Kaynak seçimi. Monitör sırayla (0 = birincil ekran), birden çok ekran masaüstü
 * sıralarıyla, pencere programı ve başlığıyla saklanır: pencere tutamacı her
 * açılışta değişir. */
export type RecorderSource =
  | { kind: "monitor"; number: number }
  | { kind: "monitors"; numbers: number[] }
  | { kind: "window"; exe: string; title: string };

/** Sistem geneli kısayollar (kayıt ve ekran görüntüsü aynı düzende kaydedilir). */
export type RecorderHotkey =
  | "record"
  | "pause"
  | "toggleMic"
  | "pushToTalk"
  | "saveReplay"
  | "toggleReplay"
  | "marker"
  | "snip"
  | "snipFull"
  | "snipTranslate";

/** Anlık tekrar süresi kaydırıcıyla: 10 sn – 10 dk, 5 sn adım. */
export const REPLAY_MIN_SECONDS = 10;
export const REPLAY_MAX_SECONDS = 600;
export const REPLAY_STEP_SECONDS = 5;
export const RECORD_FPS = [30, 60] as const;
/** "Mikrofondan ses gelmiyor" uyarısının süresi (saniye); 0 = kapalı. */
export const SILENT_ALERT_SECONDS = [0, 30, 60, 120, 300] as const;
/** Süre sınırı seçenekleri (dakika). */
export const MAX_MINUTES = [5, 10, 15, 30, 60, 120, 180] as const;
export const RECORD_HEIGHTS = [null, 2160, 1440, 1080, 720, 480] as const;
/** Özel bit hızı kaydırıcısı (kbps). */
export const BITRATE_MIN_KBPS = 2_000;
export const BITRATE_MAX_KBPS = 80_000;
export const BITRATE_STEP_KBPS = 500;

export function clampReplaySeconds(v: number): number {
  const stepped = Math.round(v / REPLAY_STEP_SECONDS) * REPLAY_STEP_SECONDS;
  return Math.min(REPLAY_MAX_SECONDS, Math.max(REPLAY_MIN_SECONDS, stepped));
}

export function clampBitrate(v: number): number {
  const stepped = Math.round(v / BITRATE_STEP_KBPS) * BITRATE_STEP_KBPS;
  return Math.min(BITRATE_MAX_KBPS, Math.max(BITRATE_MIN_KBPS, stepped));
}
export const RECORD_QUALITIES: RecordQuality[] = ["high", "balanced", "small"];
export const RECORD_SPEEDS: RecordSpeed[] = ["performance", "balanced", "quality"];
export const RECORD_ENCODERS: RecorderEncoder[] = ["nvenc", "amf", "qsv", "x264"];

/** Ayar biçiminin sürümü: eski kayıtlar okunurken göç için. */
export const RECORDER_SETTINGS_VERSION = 2;

export type NoiseLevel = "light" | "strong";

export interface RecorderSettings {
  version: number;
  /** Boşsa Videolar\DownKit\Kayıtlar. */
  outputDir: string | null;
  source: RecorderSource;
  fps: number;
  maxHeight: number | null;
  quality: RecordQuality;
  /** Verilirse kalite ön ayarı yerine bu bit hızı (kbps). */
  bitrateKbps: number | null;
  cursor: boolean;
  /** Seçilen kodlayıcı (dolayısıyla ekran kartı); boşsa otomatik. */
  encoder: RecorderEncoder | null;
  /** Kodlayıcı hızı: zayıf kartta "performans" oyunu daha az etkiler. */
  speed: RecordSpeed;
  systemAudio: boolean;
  /** Sistem sesinin alınacağı çıkış aygıtı; boşsa Windows'un varsayılanı. */
  systemAudioId: string | null;
  /** 0–2 (1 = olduğu gibi). */
  systemVolume: number;
  microphone: boolean;
  /** Boşsa Windows'un varsayılan mikrofonu. */
  microphoneId: string | null;
  microphoneVolume: number;
  /** Mikrofonda gürültü engelleme (fan, klavye, uğultu). */
  noiseSuppression: boolean;
  /** Hafif: yalnızca gürültü azaltılır, konuşma hiç kesilmez. Güçlü: konuşma
   * yokken mikrofon iyice kısılır (kısık mikrofonda konuşmayı da kısabilir). */
  noiseLevel: NoiseLevel;
  /** İki kanallı mikrofonu tek kanala indir (ses kartı girişleri). */
  microphoneMono: boolean;
  /** Varsayılan kayıt klasörünün adı ("Kayıtlar" / "Recordings"): ilk
   * kullanımda o anki dilde sabitlenir. */
  defaultFolderName: string | null;
  /** Kayıt bu kadar dakika sürünce kendiliğinden durur; boşsa sınır yok. */
  maxMinutes: number | null;
  /** Ses sorunları (izin yok, aygıt yok…) köşede bildirilsin. */
  audioAlerts: boolean;
  /** Mikrofondan bu kadar saniye hiç ses gelmezse bildirilir; 0 = hiç. */
  silentAlertSeconds: number;
  /** Kayıt düğmesine basınca 3-2-1 geri sayım. */
  countdown: boolean;
  /** Ekran kaydı düğmeyle başlatılınca DownKit penceresi küçülsün (kendini kaydetmesin). */
  minimizeOnStart: boolean;
  /** Eski sürümden gelen, mikrofonu kapalı kullanıcıya "açılsın mı?" ipucu bir kez gösterildi. */
  micHintSeen: boolean;
  /** Mikrofon dosyada ayrı ses izine de yazılsın (1. iz her şey, 2. iz yalnızca mikrofon). */
  microphoneSeparate: boolean;
  /** Kayıtlar oyuna / uygulamaya göre alt klasörlere (NVIDIA'daki gibi). */
  byApp: boolean;
  /** Kayıtlarım'da eskiden yeniye (en yeni en altta); kapalıysa yeniden eskiye. */
  libraryNewestLast: boolean;
  replaySeconds: number;
  /** Program açılınca anlık tekrarı kendiliğinden başlat (NVIDIA'daki gibi hep açık). */
  replayOnStartup: boolean;
  /** Tam ekran bir oyun öne gelince anlık tekrar kendiliğinden açılsın, oyun kapanınca kapansın. */
  replayOnGame: boolean;
  hotkeys: Record<RecorderHotkey, string | null>;
}

/** NVIDIA'nın Alt+F9/F10'u çoğu bilgisayarda dolu olduğu için Ctrl eklendi.
 * Tam ekran görüntüsünün varsayılanı yok: sık kullanılan birleşimleri (ör. VS
 * Code'un Alt+Shift+F'si) başka programlardan çalmasın. */
export const DEFAULT_HOTKEYS: Record<RecorderHotkey, string | null> = {
  record: "Ctrl+Alt+F9",
  pause: "Ctrl+Alt+F7",
  toggleMic: "Ctrl+Alt+F6",
  // Bas-konuş isteğe bağlı: atanınca mikrofon yalnızca tuş basılıyken açık.
  pushToTalk: null,
  saveReplay: "Ctrl+Alt+F10",
  toggleReplay: "Ctrl+Alt+Shift+F10",
  marker: "Ctrl+Alt+F8",
  snip: "Alt+Shift+S",
  snipFull: null,
  snipTranslate: "Alt+Shift+T",
};

export const DEFAULT_RECORDER_SETTINGS: RecorderSettings = {
  version: RECORDER_SETTINGS_VERSION,
  outputDir: null,
  source: { kind: "monitor", number: 0 },
  fps: 60,
  maxHeight: null,
  quality: "balanced",
  bitrateKbps: null,
  cursor: true,
  encoder: null,
  speed: "balanced",
  systemAudio: true,
  systemAudioId: null,
  systemVolume: 1,
  // Yeni kurulumda mikrofon açık (Windows'un varsayılan mikrofonu): "sesim
  // kayda girmedi" şikâyetlerinin çoğu kapalı mikrofondu.
  microphone: true,
  microphoneId: null,
  microphoneVolume: 1,
  // Gürültü engelleme her ses paketinde işlemci harcar: isteyen açar.
  noiseSuppression: false,
  noiseLevel: "light",
  microphoneMono: false,
  defaultFolderName: null,
  maxMinutes: null,
  audioAlerts: true,
  // Konuşmamak da sessizliktir: kısa sürede uyarmak rahatsız ediyordu.
  silentAlertSeconds: 120,
  countdown: false,
  minimizeOnStart: true,
  micHintSeen: false,
  microphoneSeparate: false,
  byApp: true,
  libraryNewestLast: true,
  replaySeconds: 30,
  replayOnStartup: false,
  replayOnGame: false,
  hotkeys: { ...DEFAULT_HOTKEYS },
};

function volume(v: unknown, fallback: number): number {
  return typeof v === "number" && Number.isFinite(v) ? Math.min(2, Math.max(0, v)) : fallback;
}

function source(v: unknown): RecorderSource {
  const s = (v && typeof v === "object" ? v : {}) as Record<string, unknown>;
  if (s.kind === "window" && typeof s.exe === "string" && typeof s.title === "string") {
    return { kind: "window", exe: s.exe, title: s.title };
  }
  if (s.kind === "monitors" && Array.isArray(s.numbers)) {
    const numbers = s.numbers.filter(
      (n): n is number => typeof n === "number" && Number.isFinite(n) && n >= 0,
    );
    if (numbers.length > 1) return { kind: "monitors", numbers };
    if (numbers.length === 1) return { kind: "monitor", number: numbers[0] };
  }
  if (s.kind === "monitor" && typeof s.number === "number" && s.number >= 0) {
    return { kind: "monitor", number: Math.round(s.number) };
  }
  return DEFAULT_RECORDER_SETTINGS.source;
}

/** Kayıtlı ayarları okur; eksik ya da bozuk alanlar varsayılana döner. */
export function normalizeRecorderSettings(raw: unknown): RecorderSettings {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const d = DEFAULT_RECORDER_SETTINGS;
  const bool = (v: unknown, fallback: boolean) => (typeof v === "boolean" ? v : fallback);
  const hk = (r.hotkeys && typeof r.hotkeys === "object" ? r.hotkeys : {}) as Record<
    string,
    unknown
  >;
  // Kayıtlı kısayollar; eksik olana varsayılan verilirken başka bir eylemin
  // kayıtlı kısayoluyla çakışıyorsa boş bırakılır (bir basışta iki eylem olmasın).
  const stored = new Set(
    Object.values(hk)
      .filter((v): v is string => typeof v === "string")
      .map((v) => v.toLowerCase()),
  );
  const hotkey = (key: RecorderHotkey) => {
    if (hk[key] === null) return null;
    if (typeof hk[key] === "string") return hk[key] as string;
    const fallback = d.hotkeys[key];
    return fallback && stored.has(fallback.toLowerCase()) ? null : fallback;
  };
  // Sürümsüz ve boş olmayan kayıt eski sürümden gelir: o zaman mikrofon
  // varsayılanı kapalıydı, kullanıcının o hâli korunur.
  const legacy = typeof r.version !== "number" && Object.keys(r).length > 0;
  return {
    version: RECORDER_SETTINGS_VERSION,
    outputDir: typeof r.outputDir === "string" && r.outputDir ? r.outputDir : null,
    source: source(r.source),
    fps: RECORD_FPS.includes(r.fps as 30) ? (r.fps as number) : d.fps,
    maxHeight: RECORD_HEIGHTS.includes(r.maxHeight as 720)
      ? (r.maxHeight as number | null)
      : d.maxHeight,
    quality: RECORD_QUALITIES.includes(r.quality as RecordQuality)
      ? (r.quality as RecordQuality)
      : d.quality,
    bitrateKbps:
      typeof r.bitrateKbps === "number" && Number.isFinite(r.bitrateKbps)
        ? clampBitrate(r.bitrateKbps)
        : null,
    cursor: bool(r.cursor, d.cursor),
    encoder: RECORD_ENCODERS.includes(r.encoder as RecorderEncoder)
      ? (r.encoder as RecorderEncoder)
      : null,
    speed: RECORD_SPEEDS.includes(r.speed as RecordSpeed) ? (r.speed as RecordSpeed) : d.speed,
    systemAudio: bool(r.systemAudio, d.systemAudio),
    systemAudioId: typeof r.systemAudioId === "string" && r.systemAudioId ? r.systemAudioId : null,
    systemVolume: volume(r.systemVolume, d.systemVolume),
    microphone: bool(r.microphone, legacy ? false : d.microphone),
    microphoneId: typeof r.microphoneId === "string" && r.microphoneId ? r.microphoneId : null,
    microphoneVolume: volume(r.microphoneVolume, d.microphoneVolume),
    noiseSuppression: bool(r.noiseSuppression, d.noiseSuppression),
    noiseLevel: r.noiseLevel === "strong" ? "strong" : "light",
    microphoneMono: bool(r.microphoneMono, d.microphoneMono),
    defaultFolderName:
      typeof r.defaultFolderName === "string" && r.defaultFolderName ? r.defaultFolderName : null,
    maxMinutes: MAX_MINUTES.includes(r.maxMinutes as 10) ? (r.maxMinutes as number) : null,
    audioAlerts: bool(r.audioAlerts, d.audioAlerts),
    silentAlertSeconds: SILENT_ALERT_SECONDS.includes(r.silentAlertSeconds as 60)
      ? (r.silentAlertSeconds as number)
      : d.silentAlertSeconds,
    countdown: bool(r.countdown, d.countdown),
    minimizeOnStart: bool(r.minimizeOnStart, d.minimizeOnStart),
    // Yeni kurulumda mikrofon zaten açık: ipucu gerekmez.
    micHintSeen: bool(r.micHintSeen, !legacy),
    microphoneSeparate: bool(r.microphoneSeparate, d.microphoneSeparate),
    byApp: bool(r.byApp, d.byApp),
    libraryNewestLast: bool(r.libraryNewestLast, d.libraryNewestLast),
    replaySeconds:
      typeof r.replaySeconds === "number" && Number.isFinite(r.replaySeconds)
        ? clampReplaySeconds(r.replaySeconds)
        : d.replaySeconds,
    replayOnStartup: bool(r.replayOnStartup, d.replayOnStartup),
    replayOnGame: bool(r.replayOnGame, d.replayOnGame),
    hotkeys: {
      record: hotkey("record"),
      pause: hotkey("pause"),
      toggleMic: hotkey("toggleMic"),
      pushToTalk: hotkey("pushToTalk"),
      saveReplay: hotkey("saveReplay"),
      toggleReplay: hotkey("toggleReplay"),
      marker: hotkey("marker"),
      snip: hotkey("snip"),
      snipFull: hotkey("snipFull"),
      snipTranslate: hotkey("snipTranslate"),
    },
  };
}

function load(): RecorderSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return normalizeRecorderSettings(raw ? JSON.parse(raw) : {});
  } catch {
    return { ...DEFAULT_RECORDER_SETTINGS };
  }
}

interface RecorderSettingsStore extends RecorderSettings {
  update: (patch: Partial<RecorderSettings>) => void;
}

export const useRecorderSettings = create<RecorderSettingsStore>((set, get) => ({
  ...load(),
  update: (patch) => {
    set(patch);
    try {
      // Yalnızca ayar alanları (işlevler değil) yazılır.
      localStorage.setItem(STORAGE_KEY, JSON.stringify(normalizeRecorderSettings(get())));
    } catch {
      // Kaydedilemezse bu oturumda geçerli kalır.
    }
  },
}));

export function getRecorderSettings(): RecorderSettings {
  return normalizeRecorderSettings(useRecorderSettings.getState());
}
