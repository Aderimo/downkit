// Rust `recorder` modülüyle eşleşen tipler (camelCase).

export interface MonitorInfo {
  hmonitor: number;
  /** ddagrab çıkış sırası; monitör başka ekran kartındaysa yok. */
  ddaIndex: number | null;
  /** Masaüstü koordinatı (sanal ekranın sol üstü); çoklu ekran dizilimi bununla yapılır. */
  x: number;
  y: number;
  width: number;
  height: number;
  primary: boolean;
  /** Soldan sağa sıra (1'den): "2. ekran". */
  number: number;
}

export interface WindowInfo {
  hwnd: number;
  title: string;
  exe: string;
  width: number;
  height: number;
  minimized: boolean;
  /** DownKit'in kendi penceresi. */
  own: boolean;
}

export interface AudioDevice {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface RecorderSources {
  monitors: MonitorInfo[];
  windows: WindowInfo[];
  microphones: AudioDevice[];
  /** Çıkış aygıtları (hoparlör, kulaklık): sistem sesi bunlardan birinden alınır. */
  speakers: AudioDevice[];
}

export type RecorderEncoder = "nvenc" | "amf" | "qsv" | "x264";

/** Kodlayıcı hızı (Rust `Speed`). */
export type RecordSpeed = "performance" | "balanced" | "quality";

/** Ekran kartı (Rust `gpu::Adapter`). */
export interface GpuAdapter {
  index: number;
  name: string;
  vendorId: number;
  dedicatedMb: number;
  driver: string;
  /** Bu karta bağlı ekranların tutamaçları. */
  monitors: number[];
}

export interface EncoderInfo {
  encoder: RecorderEncoder;
  label: string;
  hardware: boolean;
}

/** Çoklu ekran kaydında tek ekranın bölgesi (Rust `MonitorRegion`). */
export interface MonitorRegion {
  hmonitor: number;
  ddaIndex: number | null;
  x: number;
  y: number;
  width: number;
  height: number;
}

export type CaptureTarget =
  | { kind: "monitor"; hmonitor: number; ddaIndex: number | null; width: number; height: number }
  | { kind: "monitors"; monitors: MonitorRegion[] }
  | { kind: "window"; hwnd: number; width: number; height: number };

export type RecordQuality = "high" | "balanced" | "small";

/** Rust `recorder::CaptureOptions`. */
export interface CaptureOptions {
  target: CaptureTarget;
  video: {
    fps: number;
    maxHeight: number | null;
    quality: RecordQuality;
    cursor: boolean;
    bitrateKbps: number | null;
    /** Boşsa otomatik (ilk çalışan kodlayıcı). */
    encoder: RecorderEncoder | null;
    speed: RecordSpeed;
  };
  systemAudio: boolean;
  systemAudioId: string | null;
  systemVolume: number;
  microphone: boolean;
  microphoneId: string | null;
  microphoneVolume: number;
  noiseSuppression: boolean;
  noiseLevel?: "light" | "strong";
  microphoneMono?: boolean;
  microphoneSeparate?: boolean;
}

/** Rust `recorder::AudioOptions`: kayıt öncesi ses testi yalnızca bunları alır. */
export type AudioOptions = Omit<CaptureOptions, "target" | "video">;

/** Rust `audio::AudioIssue`. */
export type AudioIssue = "blocked" | "inUse" | "missing" | "silent" | "unsupported" | "switched";

/** Bir ses kaynağının durumu: kullanılan aygıt ve varsa sorun. */
export interface AudioState {
  source: "system" | "microphone";
  device: string | null;
  issue: AudioIssue | null;
}

export interface RecorderStatus {
  recording: {
    seconds: number;
    bytes: number;
    path: string;
    hasAudio: boolean;
    /** Birkaç saniyedir hiç kare gelmedi (pencere simge durumunda, ekran kilitli…). */
    stalled?: boolean;
    /** Kayıt diskinde yer azaldı (dolunca kayıt kendiliğinden durup kaydedilir). */
    lowDisk?: boolean;
    /** Duraklatıldı. */
    paused?: boolean;
    /** Mikrofon susturuldu. */
    micMuted?: boolean;
  } | null;
  replay: { bufferedSeconds: number; seconds: number; encoder: string } | null;
  /** Açık oturumun ses kaynakları (yoksa boş). */
  audio?: AudioState[];
}

export interface SavedRecording {
  path: string;
  kind: "recording" | "replay";
  seconds: number;
  bytes: number;
}

export interface RecorderErrorPayload {
  kind: "recording" | "replay";
  message: string;
  detail: string | null;
}

export interface RecordingFile {
  path: string;
  name: string;
  extension: string;
  sizeBytes: number;
  modifiedMs: number;
  /** Oluşturulma zamanı: kütüphane buna göre gruplar ve sıralar. */
  createdMs: number;
  /** Oyun / uygulama alt klasörü; kayıt klasörünün kendisindeyse null. */
  folder: string | null;
  durationSeconds: number | null;
  width: number | null;
  height: number | null;
  /** Program kapanırken yarım kalmış MKV: MP4'e aktarılabilir. */
  needsRepair: boolean;
}
