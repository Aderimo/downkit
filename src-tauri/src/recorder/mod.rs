//! Ekran kaydı ve geriye dönük kayıt (anlık tekrar, NVIDIA ShadowPlay / OBS
//! "Replay Buffer" gibi).
//!
//! - Kayıt: ekran (ya da pencere) ve sesler MKV'ye yazılır; durdurunca MP4'e
//!   aktarılır. Program çökse bile MKV oynatılabilir, Kayıtlar'dan onarılır.
//! - Anlık tekrar: arka planda son N saniye 2 saniyelik parçalar hâlinde diskte
//!   tutulur; "Kaydet" son N saniyeyi tek MP4 yapar. İkisi aynı anda çalışabilir.
//!
//! Durum her yarım saniyede `recorder-status` olayıyla yayınlanır; kaydedilen
//! dosya `recorder-saved`, beklenmedik hata `recorder-error` ile.

pub mod args;
pub mod audio;
mod denoise;
pub mod gpu;
pub(crate) mod library;
pub mod mixer;
pub mod monitor;
mod pipeline;
mod probe_cache;
mod replay;
pub mod screenshot;
mod sources;
mod thumbs;

/// Pencere yakalamasında dürtülecek pencere.
fn nudge_target(target: &CaptureTarget) -> Option<u64> {
    match target {
        CaptureTarget::Window { hwnd, .. } => Some(*hwnd),
        CaptureTarget::Monitor { .. } | CaptureTarget::Monitors { .. } => None,
    }
}

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::commands::edit::sanitize_name;
use crate::error::AppError;
use crate::{ffmpeg, jobs, paths};
use args::{CaptureTarget, Encoder, VideoOptions};
use pipeline::{AudioPlan, Pipeline};
use probe_cache::ProbeCache;

const MAX_REPLAY_SECONDS: u32 = 600;

/// Başlatma sürerken ikinci bir başlatma reddedilir: kilit başlatma boyunca
/// tutulamadığı (uzun beklemeler) için ayrı bir işaret. Eskiden iki hızlı basış
/// aynı MKV'ye yazan iki FFmpeg açabiliyordu.
static STARTING_RECORDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static STARTING_REPLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct StartGuard(&'static std::sync::atomic::AtomicBool);

impl StartGuard {
    fn take(flag: &'static std::sync::atomic::AtomicBool) -> Option<StartGuard> {
        (!flag.swap(true, std::sync::atomic::Ordering::SeqCst)).then_some(StartGuard(flag))
    }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}
const MAX_REPLAY_RESTARTS: u32 = 5;
/// Anlık tekrar bu kadar süre hiç ilerlemezse takılmış sayılıp yeniden başlatılır.
const REPLAY_STALL: Duration = Duration::from_secs(12);

#[derive(Default)]
pub struct RecorderState(Mutex<Recorder>);

#[derive(Default)]
struct Recorder {
    recording: Option<Recording>,
    replay: Option<Replay>,
    /// Anahtar: (ddagrab mı, kullanıcının seçtiği kodlayıcı).
    encoders: HashMap<(bool, Option<Encoder>), Encoder>,
    /// Ekran tutamacı → ddagrab o çıkışı yakalayabiliyor mu (bir kez denenir).
    dda_ok: HashMap<u64, bool>,
    ticker: bool,
    meta: library::MetaCache,
    /// Mikrofon susturuldu (kısayol / bas-konuş).
    mic_muted: bool,
}

struct Recording {
    /// Çalışan süreç; duraklatılmışsa yok.
    pipeline: Option<Pipeline>,
    /// Şu anki (ya da en son) parçanın MKV'si.
    mkv: PathBuf,
    mp4: PathBuf,
    has_audio: bool,
    started_at: std::time::Instant,
    /// Duraklatmayla kapanmış parçalar (sırayla); durdurunca birleştirilir.
    parts: Vec<PathBuf>,
    /// Kapanmış parçaların toplam süresi.
    done_seconds: f64,
    /// Devam ederken aynı ayarlarla yeni parça başlatmak için.
    options: CaptureOptions,
    encoder: Encoder,
}

struct Replay {
    pipeline: Pipeline,
    dir: PathBuf,
    seconds: u32,
    wrap: u32,
    options: CaptureOptions,
    encoder: Encoder,
    restarts: u32,
    /// Bu sürecin başladığı an: uzun süre sorunsuz çalıştıysa yeniden başlatma
    /// sayacı sıfırlanır (eskiden oturum boyunca 5 düşüşten sonra hiç açılmıyordu).
    started_at: std::time::Instant,
    /// FFmpeg'in bildirdiği son süre ve o sürenin ilerlediği an: süreç açık ama
    /// parça yazmıyorsa (açılışta masaüstü hazır değil, ekran kilitlendi) fark
    /// edilip yeniden başlatılır. Eskiden anlık tekrar açık görünüp "kaydedilecek
    /// bir şey yok" diyordu.
    progress_seen: f64,
    progress_at: std::time::Instant,
    /// Son kaydın alt sınırı (akış saniyesi) ve alındığı an: arabellek oradan
    /// yeniden sayılır.
    floor: f64,
    saved_at: Option<std::time::Instant>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureOptions {
    pub target: CaptureTarget,
    pub video: VideoOptions,
    #[serde(flatten)]
    pub audio: AudioOptions,
}

impl CaptureOptions {
    fn audio_plan(&self) -> AudioPlan {
        self.audio.audio_plan()
    }
}

/// Ses ayarları (kayıt öncesi ses testi de yalnızca bunları alır).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOptions {
    #[serde(default)]
    pub system_audio: bool,
    #[serde(default = "one")]
    pub system_volume: f32,
    /// Sistem sesinin alınacağı çıkış aygıtı; yoksa Windows varsayılanı.
    #[serde(default)]
    pub system_audio_id: Option<String>,
    #[serde(default)]
    pub microphone: bool,
    #[serde(default)]
    pub microphone_id: Option<String>,
    #[serde(default = "one")]
    pub microphone_volume: f32,
    /// Mikrofonda gürültü engelleme (RNNoise).
    #[serde(default)]
    pub noise_suppression: bool,
    /// Gürültü engelleme düzeyi: "light" (varsayılan, konuşma kesilmez) ya da "strong".
    #[serde(default)]
    pub noise_level: Option<String>,
    /// İki kanallı mikrofonu tek kanala indir.
    #[serde(default)]
    pub microphone_mono: bool,
    /// Mikrofon ayrı ses izine de kaydedilsin (1. iz: her şey, 2. iz: yalnızca mikrofon).
    #[serde(default)]
    pub microphone_separate: bool,
}

fn one() -> f32 {
    1.0
}

impl AudioOptions {
    pub fn audio_plan(&self) -> AudioPlan {
        AudioPlan {
            system: self.system_audio.then(|| {
                (
                    self.system_audio_id.clone().filter(|id| !id.is_empty()),
                    self.system_volume.clamp(0.0, 2.0),
                )
            }),
            microphone: self.microphone.then(|| {
                (
                    self.microphone_id.clone().filter(|id| !id.is_empty()),
                    audio::CaptureSettings {
                        gain: self.microphone_volume.clamp(0.0, 3.0),
                        denoise: match (self.noise_suppression, self.noise_level.as_deref()) {
                            (false, _) => audio::Denoise::Off,
                            (true, Some("strong")) => audio::Denoise::Strong,
                            (true, _) => audio::Denoise::Light,
                        },
                        mono: self.microphone_mono,
                    },
                )
            }),
            separate_mic: self.microphone && self.microphone_separate,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sources {
    monitors: Vec<sources::MonitorInfo>,
    windows: Vec<sources::WindowInfo>,
    microphones: Vec<audio::AudioDevice>,
    speakers: Vec<audio::AudioDevice>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    encoder: Encoder,
    label: &'static str,
    hardware: bool,
}

impl EncoderInfo {
    fn of(encoder: Encoder) -> EncoderInfo {
        EncoderInfo {
            encoder,
            label: encoder.label(),
            hardware: encoder.is_hardware(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRecording {
    pub path: String,
    /// "recording" | "replay"
    pub kind: &'static str,
    pub seconds: f64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    recording: Option<RecordingStatus>,
    replay: Option<ReplayStatus>,
    /// Açık oturumun (kayıt, yoksa anlık tekrar) ses kaynakları: aygıt ve sorun.
    audio: Vec<pipeline::AudioState>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordingStatus {
    seconds: f64,
    bytes: u64,
    path: String,
    has_audio: bool,
    /// Birkaç saniyedir hiç kare gelmedi (pencere simge durumunda, ekran kilitli…).
    stalled: bool,
    /// Kayıt diskinde yer azaldı.
    low_disk: bool,
    /// Duraklatıldı.
    paused: bool,
    /// Mikrofon susturuldu.
    mic_muted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplayStatus {
    buffered_seconds: f64,
    seconds: u32,
    encoder: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecorderError {
    /// "recording" | "replay"
    kind: &'static str,
    message: String,
    detail: Option<String>,
}

fn state(app: &AppHandle) -> &Mutex<Recorder> {
    &app.state::<RecorderState>().inner().0
}

fn err(message: &str, detail: impl Into<Option<String>>) -> AppError {
    AppError::new(message, detail.into())
}

#[tauri::command]
pub async fn recorder_sources(monitors_only: Option<bool>) -> Result<Sources, AppError> {
    // Ekran kaydı başlatılırken yalnızca ekranlar gerekir: bütün pencereleri ve ses
    // aygıtlarını taramak (exe adı, dosya açıklaması…) başlangıcı yavaşlatıyordu.
    let monitors_only = monitors_only.unwrap_or(false);
    if !monitors_only {
        // Kayıt ekranı açıldı: ekran/kart düzeni değişmiş olabilir.
        gpu::invalidate();
    }
    tokio::task::spawn_blocking(move || Sources {
        monitors: sources::list_monitors(),
        windows: if monitors_only {
            Vec::new()
        } else {
            sources::list_windows()
        },
        microphones: if monitors_only {
            Vec::new()
        } else {
            audio::list_microphones()
        },
        speakers: if monitors_only {
            Vec::new()
        } else {
            audio::list_speakers()
        },
    })
    .await
    .map_err(|e| err("Kaynaklar okunamadı.", e.to_string()))
}

/// Kaynak seçicinin önizlemeleri: "m:<hmonitor>" / "w:<hwnd>" → JPEG veri adresi.
/// Çizilemeyen (simge durumundaki) pencereler listede yer almaz.
#[tauri::command]
pub async fn recorder_source_thumbs(width: u32) -> Result<HashMap<String, String>, AppError> {
    let width = width.clamp(120, 640);
    tokio::task::spawn_blocking(move || {
        let mut out = HashMap::new();
        for m in sources::list_monitors() {
            if let Some(url) = thumbs::monitor_thumb(m.hmonitor, width) {
                out.insert(format!("m:{}", m.hmonitor), url);
            }
        }
        for w in sources::list_windows().into_iter().filter(|w| !w.own) {
            if let Some(url) = thumbs::window_thumb(w.hwnd, width) {
                out.insert(format!("w:{}", w.hwnd), url);
            }
        }
        out
    })
    .await
    .map_err(|e| err("Önizlemeler alınamadı.", e.to_string()))
}

/// Oyuna / uygulamaya göre klasör açıksa `Kayıtlar\<Uygulama>`, değilse kayıt klasörü.
/// Tam ekran uygulama bulunamayan ekran kayıtlarında `fallback` (ör. "Ana ekran") kullanılır.
async fn app_dir(
    base: PathBuf,
    target: &CaptureTarget,
    by_app: bool,
    fallback: Option<String>,
) -> PathBuf {
    if !by_app {
        return base;
    }
    let target = target.clone();
    let app = tokio::task::spawn_blocking(move || sources::app_folder(&target))
        .await
        .ok()
        .flatten();
    match app
        .or(fallback)
        .map(|name| sanitize_name(&name))
        .filter(|n| !n.is_empty())
    {
        Some(folder) => base.join(folder),
        None => base,
    }
}

/// Tek ekran hedefi ddagrab ile yakalanamıyorsa (sürücü, ikinci ekran kartı,
/// izin…) Windows.Graphics.Capture yoluna (gfxcapture) düşürür; karar ekran
/// tutamacına göre bir kez denenip hatırlanır. Aksi hâlde kodlayıcı denemeleri
/// hep aynı bozuk girişle yapıldığı için "ekran yakalanamadı" çıkıyordu.
async fn normalize_target(
    app: &AppHandle,
    ffmpeg_exe: &Path,
    target: &CaptureTarget,
) -> CaptureTarget {
    let CaptureTarget::Monitor {
        hmonitor,
        dda_index: Some(index),
        width,
        height,
    } = *target
    else {
        return target.clone();
    };
    let fallback = CaptureTarget::Monitor {
        hmonitor,
        dda_index: None,
        width,
        height,
    };
    if let Some(ok) = state(app).lock().await.dda_ok.get(&hmonitor) {
        return if *ok { target.clone() } else { fallback };
    }
    // Önceki açılışlardan kalan sonuç (aynı kart, sürücü ve FFmpeg) varsa deneme yapılmaz.
    let disk_key = probe_cache::dda_key(index, width, height);
    let mut disk = ProbeCache::load(app, &probe_cache::current_key(ffmpeg_exe));
    let ok = match disk.dda_ok(&disk_key) {
        Some(ok) => ok,
        None => {
            // Giriş yolunu sınamak için her zaman bulunan işlemci kodlayıcısı yeter.
            // Başarısızsa bir kez daha denenir: UAC, kilit ekranı ya da oyunun tam
            // ekrana geçişi gibi anlık bir durum ddagrab'ı kalıcı olarak kapatmasın.
            let probe = || {
                pipeline::probe(
                    ffmpeg_exe,
                    args::probe_args(target, Encoder::X264, false),
                    None,
                )
            };
            let ok = probe().await || {
                tokio::time::sleep(Duration::from_millis(400)).await;
                probe().await
            };
            disk.set_dda_ok(disk_key, ok);
            disk.save(app);
            ok
        }
    };
    state(app).lock().await.dda_ok.insert(hmonitor, ok);
    if ok {
        target.clone()
    } else {
        fallback
    }
}

/// Ekranı süren kartın üreticisi (ddagrab tek ekran yolunda); bilinmiyorsa yok.
fn display_vendor(target: &CaptureTarget, adapters: &[gpu::Adapter]) -> Option<u32> {
    let CaptureTarget::Monitor { hmonitor, .. } = *target else {
        return None;
    };
    adapters
        .iter()
        .find(|a| a.monitors.contains(&hmonitor))
        .map(|a| a.vendor_id)
}

/// Kodlayıcı ekranı süren karttan başka bir kartta mı (ör. ekranı Intel süren
/// dizüstüde NVENC)? Öyleyse kareler önce belleğe indirilir; aksi hâlde ffmpeg
/// başka kartın D3D11 karesini kodlayamaz.
fn needs_download(target: &CaptureTarget, encoder: Encoder, adapters: &[gpu::Adapter]) -> bool {
    if !is_dda(target) || !encoder.takes_gpu_frames() {
        return false;
    }
    match (display_vendor(target, adapters), encoder.vendor_id()) {
        (Some(display), Some(own)) => display != own,
        _ => false,
    }
}

/// Otomatik seçimde deneme sırası: önce ekranı süren kartın kodlayıcısı (kareler
/// kartta kalır), sonra öteki donanım kodlayıcıları, en son işlemci. Bilgisayarda
/// o üreticinin kartı yoksa donanım kodlayıcısı hiç denenmez (her deneme bir
/// FFmpeg süreci açıp saniyeler sürer).
fn auto_order(target: &CaptureTarget, adapters: &[gpu::Adapter]) -> Vec<Encoder> {
    let display = display_vendor(target, adapters);
    let present = |e: &Encoder| match e.vendor_id() {
        None => true,
        // Kart listesi okunamadıysa hepsi denenir.
        Some(v) => adapters.is_empty() || adapters.iter().any(|a| a.vendor_id == v),
    };
    let mut order: Vec<Encoder> = Encoder::ALL.iter().copied().filter(present).collect();
    order.sort_by_key(|e| match (e.vendor_id(), display) {
        (Some(v), Some(d)) if v == d => 0,
        (Some(_), _) => 1,
        (None, _) => 2,
    });
    order
}

/// Bu yakalama için çalışan kodlayıcıyı bulur (ilk seferde dener, sonra hem
/// bellekte hem diskte hatırlar). `preferred` verilirse yalnızca o denenir: seçilen
/// kodlayıcı açılamazsa sessizce işlemciye düşmek yerine kullanıcıya söylenir.
async fn ensure_encoder(
    app: &AppHandle,
    ffmpeg_exe: &Path,
    target: &CaptureTarget,
    preferred: Option<Encoder>,
    exclude: Option<Encoder>,
) -> Result<Encoder, AppError> {
    // Çoklu ekranda kareler zaten belleğe iner (xstack): kodlayıcı seçimi
    // ddagrab yolundan bağımsızdır, tek ekran gibi ele alınır.
    let dda = is_dda(target);
    if let Some(encoder) = state(app).lock().await.encoders.get(&(dda, preferred)) {
        return Ok(*encoder);
    }
    let mut disk = ProbeCache::load(app, &probe_cache::current_key(ffmpeg_exe));
    if let Some(encoder) = disk.encoder(dda, preferred) {
        state(app)
            .lock()
            .await
            .encoders
            .insert((dda, preferred), encoder);
        return Ok(encoder);
    }
    let adapters = gpu::adapters_cached();
    let candidates = match preferred {
        Some(e) => vec![e],
        None => auto_order(target, &adapters)
            .into_iter()
            .filter(|e| Some(*e) != exclude)
            .collect(),
    };
    for encoder in candidates {
        let download = needs_download(target, encoder, &adapters);
        if pipeline::probe(
            ffmpeg_exe,
            args::probe_args(target, encoder, download),
            nudge_target(target),
        )
        .await
        {
            state(app)
                .lock()
                .await
                .encoders
                .insert((dda, preferred), encoder);
            disk.set_encoder(dda, preferred, Some(encoder));
            disk.save(app);
            return Ok(encoder);
        }
    }
    if let Some(e) = preferred {
        return Err(AppError::coded(
            "encoderUnavailable",
            format!(
                "Seçilen kodlayıcı ({}) bu bilgisayarda açılamadı. Kayıt ayarlarında \"Otomatik\" seç ya da ekran kartı sürücünü güncelle.",
                e.label()
            ),
            None,
        ));
    }
    Err(AppError::coded(
        "captureUnavailable",
        "Ekran yakalanamadı. Seçilen ekran ya da pencere kapalı olabilir; Windows 10 (1903) ya da daha yenisi gerekir.",
        None,
    ))
}

/// Kodlayıcıyı bulur ve kare yolunu (indirme gerekli mi) seçeneklere yazar.
async fn prepare_video(
    app: &AppHandle,
    ffmpeg_exe: &Path,
    options: &mut CaptureOptions,
    exclude: Option<Encoder>,
) -> Result<Encoder, AppError> {
    let encoder = ensure_encoder(
        app,
        ffmpeg_exe,
        &options.target,
        options.video.encoder,
        exclude,
    )
    .await?;
    options.video.download_frames =
        needs_download(&options.target, encoder, &gpu::adapters_cached());
    Ok(encoder)
}

#[tauri::command]
pub async fn recorder_prepare(
    app: AppHandle,
    target: CaptureTarget,
    encoder: Option<Encoder>,
) -> Result<EncoderInfo, AppError> {
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let ffmpeg_exe = ffmpeg_dir.join("ffmpeg.exe");
    let target = normalize_target(&app, &ffmpeg_exe, &target).await;
    let encoder = ensure_encoder(&app, &ffmpeg_exe, &target, encoder, None).await?;
    Ok(EncoderInfo::of(encoder))
}

/// Süreç başladıktan kısa süre sonra düşerse (ör. ekran kartı kodlayıcısı açılamadı)
/// hata hemen gösterilir. İlk kare kodlanınca beklemeden dönülür; eskiden her
/// başlatma sabit 1,2 sn beklerdi.
async fn fail_fast(pipeline: Pipeline) -> Result<Pipeline, AppError> {
    for _ in 0..24 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if pipeline.exit_status().is_some() {
            let detail = pipeline.stderr_tail();
            pipeline.dispose().await;
            return Err(err("Kayıt başlatılamadı.", detail));
        }
        let started = {
            let p = pipeline.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.seconds > 0.0 || p.bytes > 0
        };
        if started {
            break;
        }
    }
    Ok(pipeline)
}

/// Hatırlanan kodlayıcı artık açılamıyorsa (sürücü güncellendi, kart değişti)
/// unutulur; sonraki `ensure_encoder` yeniden dener.
async fn forget_encoder(app: &AppHandle, ffmpeg_exe: &Path, options: &CaptureOptions) {
    let (dda, preferred) = (is_dda(&options.target), options.video.encoder);
    {
        let mut s = state(app).lock().await;
        s.encoders.remove(&(dda, preferred));
        // ddagrab kararı da yeniden verilsin (sürücü değişmiş olabilir).
        if let CaptureTarget::Monitor { hmonitor, .. } = options.target {
            s.dda_ok.remove(&hmonitor);
        }
    }
    let mut disk = ProbeCache::load(app, &probe_cache::current_key(ffmpeg_exe));
    disk.set_encoder(dda, preferred, None);
    disk.forget_dda();
    disk.save(app);
}

fn is_dda(target: &CaptureTarget) -> bool {
    matches!(
        target,
        CaptureTarget::Monitor {
            dda_index: Some(_),
            ..
        }
    )
}

#[tauri::command]
pub async fn recorder_start(
    app: AppHandle,
    options: CaptureOptions,
    output_dir: String,
    name: String,
    by_app: Option<bool>,
    folder_fallback: Option<String>,
) -> Result<EncoderInfo, AppError> {
    let Some(_guard) = StartGuard::take(&STARTING_RECORDING) else {
        return Err(err("Kayıt zaten başlatılıyor.", None::<String>));
    };
    let began = std::time::Instant::now();
    if state(&app).lock().await.recording.is_some() {
        return Err(err("Zaten kayıt yapılıyor.", None::<String>));
    }
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let ffmpeg_exe = ffmpeg_dir.join("ffmpeg.exe");
    // ddagrab'ın erişemediği ekranda gfxcapture yoluna düşülür (hedef normalize
    // edilir ki denenen kodlayıcı ile gerçek kayıt aynı girişi kullansın).
    let mut options = options;
    options.target = normalize_target(&app, &ffmpeg_exe, &options.target).await;
    let encoder = prepare_video(&app, &ffmpeg_exe, &mut options, None).await?;

    let dir = app_dir(
        PathBuf::from(&output_dir),
        &options.target,
        by_app.unwrap_or(false),
        folder_fallback,
    )
    .await;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| err("Kayıt klasörü oluşturulamadı.", e.to_string()))?;
    if free_bytes(&dir).is_some_and(|free| free < MIN_FREE_TO_START) {
        return Err(AppError::coded(
            "diskFull",
            "Kayıt klasörünün olduğu diskte yer kalmadı. Yer aç ya da başka bir klasör seç.",
            None,
        ));
    }
    let stem = sanitize_name(&name);
    let mp4 = jobs::unique_output_path(&dir, &stem, "mp4");
    let mkv_stem = mp4
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or(stem);
    let mkv = jobs::unique_output_path(&dir, &mkv_stem, "mkv");
    let plan = options.audio_plan();
    let has_audio = plan.system.is_some() || plan.microphone.is_some();

    let mut started = start_recording_pipeline(&ffmpeg_exe, &options, encoder, &mkv)
        .await
        .map(|p| (p, encoder));
    if started.is_err() {
        // Hatırlanan kodlayıcı bayatlamış olabilir: bir kez yeniden denenir.
        let _ = tokio::fs::remove_file(&mkv).await;
        forget_encoder(&app, &ffmpeg_exe, &options).await;
        // Yalnızca açılamayan kodlayıcı dışındakiler denenir (hepsini baştan
        // denemek başlangıcı saniyelerce uzatıyordu).
        if let Ok(fresh) = prepare_video(&app, &ffmpeg_exe, &mut options, Some(encoder)).await {
            if fresh != encoder {
                started = start_recording_pipeline(&ffmpeg_exe, &options, fresh, &mkv)
                    .await
                    .map(|p| (p, fresh));
            }
        }
    }
    let (pipeline, encoder) = started?;
    crate::applog::append(
        &app,
        &[format!(
            "[recording] {} ms içinde başladı · {}",
            began.elapsed().as_millis(),
            encoder.label()
        )],
    );

    let mut s = state(&app).lock().await;
    if s.mic_muted {
        pipeline.set_mic_muted(true);
    }
    s.recording = Some(Recording {
        pipeline: Some(pipeline),
        mkv,
        mp4,
        has_audio,
        started_at: std::time::Instant::now(),
        parts: Vec::new(),
        done_seconds: 0.0,
        options,
        encoder,
    });
    start_ticker(&app, &mut s);
    Ok(EncoderInfo::of(encoder))
}

/// Kaydın bir parçasını başlatır (ilk parça ya da duraklatmadan sonra devam).
async fn start_recording_pipeline(
    ffmpeg_exe: &Path,
    options: &CaptureOptions,
    encoder: Encoder,
    mkv: &Path,
) -> Result<Pipeline, AppError> {
    let plan = options.audio_plan();
    let mkv_text = mkv.to_string_lossy().into_owned();
    let pipeline = Pipeline::start(
        ffmpeg_exe,
        |pipe| {
            let audio = pipe.map(|pipe| args::AudioIn {
                pipe,
                mic_track: plan.separate_mic,
            });
            args::recording_args(&options.target, &options.video, encoder, audio, &mkv_text)
        },
        plan.clone(),
        nudge_target(&options.target),
    )
    .await
    .map_err(|e| err("Kayıt başlatılamadı.", e))?;
    fail_fast(pipeline).await
}

/// Kaydı duraklatır: o anki parça düzgün kapatılır (FFmpeg durdurulur, ekran
/// ve ses yakalama da durur). Devam edince yeni parça başlar.
#[tauri::command]
pub async fn recorder_pause(app: AppHandle) -> Result<(), AppError> {
    let mut s = state(&app).lock().await;
    let recording = s
        .recording
        .as_mut()
        .ok_or_else(|| err("Kayıt yapılmıyor.", None::<String>))?;
    let Some(pipeline) = recording.pipeline.take() else {
        return Ok(());
    };
    let seconds = pipeline
        .progress
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .seconds;
    let _ = pipeline.stop().await;
    if tokio::fs::metadata(&recording.mkv)
        .await
        .is_ok_and(|m| m.len() > 0)
    {
        recording.parts.push(recording.mkv.clone());
        recording.done_seconds += seconds;
    }
    Ok(())
}

/// Duraklatılmış kayda devam eder (aynı ayarlarla yeni parça).
#[tauri::command]
pub async fn recorder_resume(app: AppHandle) -> Result<(), AppError> {
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let mut s = state(&app).lock().await;
    let muted = s.mic_muted;
    let recording = s
        .recording
        .as_mut()
        .ok_or_else(|| err("Kayıt yapılmıyor.", None::<String>))?;
    if recording.pipeline.is_some() {
        return Ok(());
    }
    let dir = recording
        .mp4
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let stem = recording
        .mp4
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mkv = jobs::unique_output_path(
        &dir,
        &format!("{stem} ~{}", recording.parts.len() + 1),
        "mkv",
    );
    let pipeline = start_recording_pipeline(
        &ffmpeg_dir.join("ffmpeg.exe"),
        &recording.options,
        recording.encoder,
        &mkv,
    )
    .await?;
    if muted {
        pipeline.set_mic_muted(true);
    }
    recording.mkv = mkv;
    recording.pipeline = Some(pipeline);
    recording.started_at = std::time::Instant::now();
    Ok(())
}

/// Mikrofonu kayıt sürerken susturur ya da açar (kısayol / bas-konuş). Ayar
/// kayıt ve anlık tekrar için birlikte geçerlidir, yeni parçalara da uygulanır.
#[tauri::command]
pub async fn recorder_set_mic_muted(app: AppHandle, muted: bool) -> Result<(), AppError> {
    let mut s = state(&app).lock().await;
    s.mic_muted = muted;
    if let Some(p) = s.recording.as_ref().and_then(|r| r.pipeline.as_ref()) {
        p.set_mic_muted(muted);
    }
    if let Some(r) = s.replay.as_ref() {
        r.pipeline.set_mic_muted(muted);
    }
    Ok(())
}

/// Diskteki boş yer (bayt); öğrenilemezse None.
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    // Klasör henüz yoksa var olan ilk üst klasöre bakılır.
    let existing = path.ancestors().find(|p| p.exists())?;
    let mut free = 0u64;
    // SAFETY: çıktı işaretçisi geçerli bir u64'ü gösterir.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(existing.as_os_str()),
            Some(&mut free),
            None,
            None,
        )
    }
    .ok()?;
    Some(free)
}

/// Kayda başlamak için gereken en az boş yer.
const MIN_FREE_TO_START: u64 = 300 * 1024 * 1024;
/// Kayıt sürerken bunun altına inilirse kayıt durdurulup kaydedilir (disk dolup
/// dosya bozulmasın).
const MIN_FREE_WHILE_RECORDING: u64 = 150 * 1024 * 1024;
/// Bunun altında kayıt kartında "disk dolmak üzere" uyarısı.
const LOW_FREE: u64 = 2 * 1024 * 1024 * 1024;

/// MKV'yi MP4'e aktarır; başarılıysa MKV silinir. Aktarılamazsa MKV kalır.
/// Aktarma dosyayı bir kez daha yazar: yer yetmiyorsa MKV olduğu gibi bırakılır
/// (oynatılabilir), yer azsa "hızlı başlatma" (ikinci yazım) atlanır.
async fn finalize(ffmpeg_exe: &Path, mkv: &Path, mp4: &Path) -> PathBuf {
    let size = tokio::fs::metadata(mkv).await.map(|m| m.len()).unwrap_or(0);
    let free = free_bytes(mkv).unwrap_or(u64::MAX);
    if free < size.saturating_add(64 * 1024 * 1024) {
        return mkv.to_path_buf();
    }
    let faststart = free > size.saturating_mul(2).saturating_add(512 * 1024 * 1024);
    let args = args::remux_args(&mkv.to_string_lossy(), &mp4.to_string_lossy(), faststart);
    match pipeline::run_ffmpeg(ffmpeg_exe, args).await {
        Ok(()) => {
            let _ = tokio::fs::remove_file(mkv).await;
            mp4.to_path_buf()
        }
        Err(_) => {
            let _ = tokio::fs::remove_file(mp4).await;
            mkv.to_path_buf()
        }
    }
}

async fn saved(ffmpeg_dir: &Path, path: &Path, kind: &'static str) -> SavedRecording {
    let text = path.to_string_lossy().into_owned();
    let info = ffmpeg::convert::probe_file(ffmpeg_dir, &text).await.ok();
    SavedRecording {
        seconds: info
            .as_ref()
            .and_then(|i| i.duration_seconds)
            .unwrap_or(0.0),
        bytes: info.map(|i| i.file_size_bytes).unwrap_or(0),
        path: text,
        kind,
    }
}

#[tauri::command]
pub async fn recorder_stop(app: AppHandle) -> Result<SavedRecording, AppError> {
    let recording = state(&app)
        .lock()
        .await
        .recording
        .take()
        .ok_or_else(|| err("Kayıt yapılmıyor.", None::<String>))?;
    stop_and_save(&app, recording).await
}

/// Kaydı düzgün durdurur ve MP4'e aktarır. Önce FFmpeg durdurulur: eskiden
/// FFmpeg dosyası sorunluysa (virüs programı karantinaya aldı) durdurma
/// yapılmadan dönülüyor ve kayıt sonlandırılmadan öldürülüyordu.
async fn stop_and_save(app: &AppHandle, recording: Recording) -> Result<SavedRecording, AppError> {
    let mut recording = recording;
    let mut stopped = Ok(());
    if let Some(pipeline) = recording.pipeline.take() {
        stopped = pipeline.stop().await;
        if tokio::fs::metadata(&recording.mkv)
            .await
            .is_ok_and(|m| m.len() > 0)
        {
            recording.parts.push(recording.mkv.clone());
        } else {
            let _ = tokio::fs::remove_file(&recording.mkv).await;
        }
    }
    if recording.parts.is_empty() {
        return Err(err(
            "Kayıt kaydedilemedi.",
            stopped.err().filter(|t| !t.is_empty()),
        ));
    }
    let ffmpeg_dir = match ffmpeg::binary::ensure_ffmpeg(app).await {
        Ok(dir) => dir,
        Err(_) => {
            // Aktarılamasa da MKV oynatılabilir ve sonra Kayıtlarım'dan onarılabilir.
            let first = recording.parts[0].clone();
            let result = SavedRecording {
                path: first.to_string_lossy().into_owned(),
                kind: "recording",
                seconds: 0.0,
                bytes: tokio::fs::metadata(&first)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0),
            };
            let _ = app.emit("recorder-saved", result.clone());
            return Ok(result);
        }
    };
    let ffmpeg_exe = ffmpeg_dir.join("ffmpeg.exe");
    let path = if recording.parts.len() == 1 {
        finalize(&ffmpeg_exe, &recording.parts[0], &recording.mp4).await
    } else {
        join_parts(app, &ffmpeg_exe, &recording.parts, &recording.mp4).await
    };
    let result = saved(&ffmpeg_dir, &path, "recording").await;
    let _ = app.emit("recorder-saved", result.clone());
    Ok(result)
}

/// Duraklatmayla bölünmüş parçaları tek MP4'te birleştirir (yeniden kodlamadan).
/// Başarılıysa parçalar silinir; olmazsa parçalar MKV olarak kalır.
async fn join_parts(app: &AppHandle, ffmpeg_exe: &Path, parts: &[PathBuf], mp4: &Path) -> PathBuf {
    let list = match paths::cache_dir(app, "recording-join") {
        Ok(dir) => dir.join(format!("{}.txt", Uuid::new_v4().simple())),
        Err(_) => return parts[0].clone(),
    };
    let text: String = parts
        .iter()
        .map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''")))
        .collect();
    if tokio::fs::write(&list, text).await.is_err() {
        return parts[0].clone();
    }
    let result = pipeline::run_ffmpeg(
        ffmpeg_exe,
        args::concat_args(&list.to_string_lossy(), &mp4.to_string_lossy()),
    )
    .await;
    let _ = tokio::fs::remove_file(&list).await;
    match result {
        Ok(()) => {
            for part in parts {
                let _ = tokio::fs::remove_file(part).await;
            }
            mp4.to_path_buf()
        }
        Err(_) => {
            let _ = tokio::fs::remove_file(mp4).await;
            parts[0].clone()
        }
    }
}

async fn start_replay_pipeline(
    ffmpeg_exe: &Path,
    options: &CaptureOptions,
    encoder: Encoder,
    dir: &Path,
    wrap: u32,
) -> Result<Pipeline, AppError> {
    let dir_text = dir.to_string_lossy().into_owned();
    let plan = options.audio_plan();
    let mic_track = plan.separate_mic;
    let pipeline = Pipeline::start(
        ffmpeg_exe,
        |pipe| {
            args::replay_args(
                &options.target,
                &options.video,
                encoder,
                pipe.map(|pipe| args::AudioIn { pipe, mic_track }),
                &dir_text,
                wrap,
            )
        },
        plan,
        nudge_target(&options.target),
    )
    .await
    .map_err(|e| err("Anlık tekrar başlatılamadı.", e))?;
    fail_fast(pipeline).await
}

#[tauri::command]
pub async fn replay_start(
    app: AppHandle,
    options: CaptureOptions,
    seconds: u32,
) -> Result<EncoderInfo, AppError> {
    let Some(_guard) = StartGuard::take(&STARTING_REPLAY) else {
        return Err(err("Anlık tekrar zaten başlatılıyor.", None::<String>));
    };
    if state(&app).lock().await.replay.is_some() {
        return Err(err("Anlık tekrar zaten açık.", None::<String>));
    }
    let seconds = seconds.clamp(5, MAX_REPLAY_SECONDS);
    let began = std::time::Instant::now();
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let ffmpeg_exe = ffmpeg_dir.join("ffmpeg.exe");
    let mut options = options;
    options.target = normalize_target(&app, &ffmpeg_exe, &options.target).await;
    let encoder = prepare_video(&app, &ffmpeg_exe, &mut options, None).await?;
    let dir = paths::cache_dir(&app, "replay")?.join(Uuid::new_v4().simple().to_string());
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| err("Geçici klasör oluşturulamadı.", e.to_string()))?;
    let wrap = replay::wrap_for(seconds);
    let mut encoder = encoder;
    let mut started = start_replay_pipeline(&ffmpeg_exe, &options, encoder, &dir, wrap).await;
    if started.is_err() {
        // Hatırlanan kodlayıcı bayatlamış olabilir: bir kez yeniden denenir.
        forget_encoder(&app, &ffmpeg_exe, &options).await;
        // Yalnızca açılamayan kodlayıcı dışındakiler denenir (hepsini baştan
        // denemek başlangıcı saniyelerce uzatıyordu).
        if let Ok(fresh) = prepare_video(&app, &ffmpeg_exe, &mut options, Some(encoder)).await {
            if fresh != encoder {
                encoder = fresh;
                started = start_replay_pipeline(&ffmpeg_exe, &options, encoder, &dir, wrap).await;
            }
        }
    }
    let pipeline = match started {
        Ok(p) => p,
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e);
        }
    };
    let cross_gpu = options.video.download_frames;
    let mut s = state(&app).lock().await;
    if s.mic_muted {
        pipeline.set_mic_muted(true);
    }
    s.replay = Some(Replay {
        pipeline,
        dir,
        seconds,
        wrap,
        options,
        encoder,
        restarts: 0,
        started_at: std::time::Instant::now(),
        progress_seen: 0.0,
        progress_at: std::time::Instant::now(),
        floor: 0.0,
        saved_at: None,
    });
    start_ticker(&app, &mut s);
    drop(s);
    // Farklı donanımlarda başlama süresini ölçebilmek için (Ayarlar → Günlük).
    crate::applog::append(
        &app,
        &[format!(
            "[replay] {} ms içinde başladı · {}{}",
            began.elapsed().as_millis(),
            encoder.label(),
            if cross_gpu { " (kartlar arası)" } else { "" }
        )],
    );
    Ok(EncoderInfo::of(encoder))
}

#[tauri::command]
pub async fn replay_stop(app: AppHandle) -> Result<(), AppError> {
    let replay = state(&app).lock().await.replay.take();
    if let Some(replay) = replay {
        let _ = replay.pipeline.stop().await;
        let _ = tokio::fs::remove_dir_all(&replay.dir).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn replay_save(
    app: AppHandle,
    output_dir: String,
    name: String,
    by_app: Option<bool>,
    folder_fallback: Option<String>,
) -> Result<SavedRecording, AppError> {
    let (dir, seconds, wrap, floor, target) = {
        let s = state(&app).lock().await;
        let replay = s
            .replay
            .as_ref()
            .ok_or_else(|| err("Anlık tekrar açık değil.", None::<String>))?;
        // Tuşa art arda basılınca aynı an iki kez kaydedilmesin.
        if replay
            .saved_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(1500))
        {
            return Err(AppError::coded(
                "replayJustSaved",
                "Az önce kaydedildi.",
                None,
            ));
        }
        (
            replay.dir.clone(),
            replay.seconds,
            replay.wrap,
            replay.floor,
            replay.options.target.clone(),
        )
    };
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let list = tokio::fs::read_to_string(dir.join("list.csv"))
        .await
        .unwrap_or_default();
    let picked = replay::pick(&replay::parse_list(&list), seconds as f64, wrap, floor);
    let files = picked.files;

    // Parçalar kopyalanır: birleştirme sürerken halka en eskinin üzerine yazmasın.
    let work = paths::cache_dir(&app, "replay-save")?.join(Uuid::new_v4().simple().to_string());
    tokio::fs::create_dir_all(&work)
        .await
        .map_err(|e| err("Geçici klasör oluşturulamadı.", e.to_string()))?;
    let mut copies = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let source = dir.join(file);
        let target = work.join(format!("{i:04}.ts"));
        if tokio::fs::copy(&source, &target).await.is_ok_and(|n| n > 0) {
            copies.push(target.to_string_lossy().into_owned());
        }
    }
    if copies.is_empty() {
        let _ = tokio::fs::remove_dir_all(&work).await;
        return Err(AppError::coded(
            "replayEmpty",
            "Henüz kaydedilecek bir şey yok; birkaç saniye sonra tekrar dene.",
            None,
        ));
    }
    let list_path = work.join("list.txt");
    tokio::fs::write(&list_path, replay::concat_list(&copies))
        .await
        .map_err(|e| err("Anlık tekrar kaydedilemedi.", e.to_string()))?;

    // Kaydetme anında öndeki oyunun klasörüne (NVIDIA'daki gibi).
    let out_dir = app_dir(
        PathBuf::from(&output_dir),
        &target,
        by_app.unwrap_or(false),
        folder_fallback,
    )
    .await;
    tokio::fs::create_dir_all(&out_dir)
        .await
        .map_err(|e| err("Kayıt klasörü oluşturulamadı.", e.to_string()))?;
    let output = jobs::unique_output_path(&out_dir, &sanitize_name(&name), "mp4");
    let result = pipeline::run_ffmpeg(
        &ffmpeg_dir.join("ffmpeg.exe"),
        args::concat_args(&list_path.to_string_lossy(), &output.to_string_lossy()),
    )
    .await;
    let _ = tokio::fs::remove_dir_all(&work).await;
    if let Err(detail) = result {
        let _ = tokio::fs::remove_file(&output).await;
        return Err(err("Anlık tekrar kaydedilemedi.", detail));
    }
    // Arabellek kayıt anından yeniden sayılır (aynı oturum sürüyorsa).
    {
        let mut s = state(&app).lock().await;
        if let Some(replay) = s.replay.as_mut().filter(|r| r.dir == dir) {
            replay.floor = picked.current_start;
            replay.saved_at = Some(std::time::Instant::now());
        }
    }
    let result = saved(&ffmpeg_dir, &output, "replay").await;
    let _ = app.emit("recorder-saved", result.clone());
    Ok(result)
}

async fn snapshot(s: &Recorder) -> Status {
    let recording = s.recording.as_ref().map(|r| {
        let p = r
            .pipeline
            .as_ref()
            .map(|p| p.progress.lock().unwrap_or_else(|e| e.into_inner()).clone())
            .unwrap_or_default();
        let paused = r.pipeline.is_none();
        RecordingStatus {
            seconds: r.done_seconds + p.seconds,
            bytes: p.bytes,
            path: r.mp4.to_string_lossy().into_owned(),
            has_audio: r.has_audio,
            stalled: !paused && p.seconds <= 0.0 && r.started_at.elapsed() > Duration::from_secs(3),
            low_disk: free_bytes(&r.mkv).is_some_and(|f| f < LOW_FREE),
            paused,
            mic_muted: s.mic_muted,
        }
    });
    let replay = match &s.replay {
        Some(r) => {
            let list = tokio::fs::read_to_string(r.dir.join("list.csv"))
                .await
                .unwrap_or_default();
            // Son kayıttan beri geçen süre (kayıt yoksa biriken parçalar).
            let buffered = match r.saved_at {
                Some(at) => at.elapsed().as_secs_f64(),
                None => replay::buffered_seconds(&replay::parse_list(&list)),
            };
            Some(ReplayStatus {
                buffered_seconds: buffered.min(r.seconds as f64),
                seconds: r.seconds,
                encoder: r.encoder.label(),
            })
        }
        None => None,
    };
    let audio = s
        .recording
        .as_ref()
        .and_then(|r| r.pipeline.as_ref())
        .or(s.replay.as_ref().map(|r| &r.pipeline))
        .map(Pipeline::audio_states)
        .unwrap_or_default();
    Status {
        recording,
        replay,
        audio,
    }
}

/// Kaynak seviyeleri (0–1, son okumadan beri tepe): sistem sesi, mikrofon
/// (açık olanlar sırasıyla). Kayıt sürüyorsa onun, yoksa anlık tekrarın.
fn take_levels(s: &Recorder) -> Vec<f32> {
    s.recording
        .as_ref()
        .and_then(|r| r.pipeline.as_ref())
        .or(s.replay.as_ref().map(|r| &r.pipeline))
        .map(Pipeline::take_levels)
        .unwrap_or_default()
}

#[tauri::command]
pub async fn recorder_status(app: AppHandle) -> Result<Status, AppError> {
    let s = state(&app).lock().await;
    Ok(snapshot(&s).await)
}

/// Ses seviyeleri bu aralıkla yayınlanır: gösterge akıcı görünsün (saniyede 20).
const LEVELS_MS: u64 = 50;
/// Durum (süre, boyut, arabellek) her bu kadar seviye turunda bir yayınlanır (500 ms).
const STATUS_EVERY: u32 = 10;

/// Etkin bir oturum varken seviyeleri saniyede 20, durumu yarım saniyede bir
/// yayınlar; kendiliğinden biten süreçleri toplar (kaydı kurtarır, anlık
/// tekrarı yeniden başlatır).
fn main_visible(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false))
}

fn start_ticker(app: &AppHandle, s: &mut Recorder) {
    if s.ticker {
        return;
    }
    s.ticker = true;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut tick: u32 = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(LEVELS_MS)).await;
            tick = tick.wrapping_add(1);
            if !tick.is_multiple_of(STATUS_EVERY) {
                // Pencere gizliyse (tepside) ya da simge durumundaysa göstergeyi gören
                // yok: saniyede 20 olay arayüzü boşuna uyandırmasın.
                if !main_visible(&app) {
                    continue;
                }
                // Yalnızca seviyeler: hafif, yalnızca ana pencereye (bilgi penceresi dinlemez).
                let levels = {
                    let s = state(&app).lock().await;
                    take_levels(&s)
                };
                let _ = app.emit_to("main", "recorder-levels", levels);
                continue;
            }
            let crashed_recording;
            let crashed_replay;
            let status;
            let disk_full;
            {
                let mut s = state(&app).lock().await;
                disk_full = if s.recording.as_ref().is_some_and(|r| {
                    free_bytes(&r.mkv).is_some_and(|f| f < MIN_FREE_WHILE_RECORDING)
                }) {
                    s.recording.take()
                } else {
                    None
                };
                crashed_recording = if s
                    .recording
                    .as_ref()
                    .and_then(|r| r.pipeline.as_ref())
                    .is_some_and(|p| p.exit_status().is_some())
                {
                    s.recording.take()
                } else {
                    None
                };
                if let Some(r) = s.replay.as_mut() {
                    let seconds = r
                        .pipeline
                        .progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .seconds;
                    if seconds > r.progress_seen + 0.01 {
                        r.progress_seen = seconds;
                        r.progress_at = std::time::Instant::now();
                    }
                }
                crashed_replay = if s.replay.as_ref().is_some_and(|r| {
                    r.pipeline.exit_status().is_some() || r.progress_at.elapsed() > REPLAY_STALL
                }) {
                    s.replay.take()
                } else {
                    None
                };
                status = snapshot(&s).await;
                if s.recording.is_none() && s.replay.is_none() && crashed_replay.is_none() {
                    s.ticker = false;
                    drop(s);
                    let _ = app.emit("recorder-status", status);
                    if let Some(recording) = disk_full {
                        stop_for_full_disk(&app, recording).await;
                    }
                    if let Some(recording) = crashed_recording {
                        recover_recording(&app, recording).await;
                    }
                    return;
                }
            }
            let _ = app.emit("recorder-status", status);
            if let Some(recording) = disk_full {
                stop_for_full_disk(&app, recording).await;
            }
            if let Some(recording) = crashed_recording {
                recover_recording(&app, recording).await;
            }
            if let Some(replay) = crashed_replay {
                restart_replay(&app, replay).await;
            }
        }
    });
}

/// Disk dolmak üzere: kayıt durdurulur ve o ana kadarki kısım kaydedilir.
async fn stop_for_full_disk(app: &AppHandle, recording: Recording) {
    let _ = app.emit(
        "recorder-error",
        RecorderError {
            kind: "recording",
            message: "Diskte yer kalmadığı için kayıt durduruldu; o ana kadarki kısım kaydedildi."
                .into(),
            detail: None,
        },
    );
    let _ = stop_and_save(app, recording).await;
}

/// Kayıt süreci kendiliğinden bitti (ör. ekran çözünürlüğü değişti): o ana kadar
/// yazılan kısım MP4'e aktarılıp kaydedilir.
async fn recover_recording(app: &AppHandle, recording: Recording) {
    let detail = recording
        .pipeline
        .as_ref()
        .map(Pipeline::stderr_tail)
        .unwrap_or_default();
    let _ = app.emit(
        "recorder-error",
        RecorderError {
            kind: "recording",
            message: "Kayıt beklenmedik biçimde durdu; o ana kadarki kısım kaydedildi.".into(),
            detail: Some(detail),
        },
    );
    // Düşen süreç için durdurma hemen döner; yazılan parçalar birleştirilip kaydedilir.
    let _ = stop_and_save(app, recording).await;
}

/// Anlık tekrar süreci düştüyse (ör. tam ekran oyuna geçişte ekran erişimi
/// kesildi) aynı ayarlarla yeniden başlatılır; art arda çok düşerse bırakılır.
async fn restart_replay(app: &AppHandle, replay: Replay) {
    let detail = replay.pipeline.stderr_tail();
    replay.pipeline.dispose().await;
    let restarts = if replay.started_at.elapsed() > Duration::from_secs(120) {
        0
    } else {
        replay.restarts
    };
    if restarts >= MAX_REPLAY_RESTARTS {
        give_up_replay(app, &replay.dir, detail).await;
        return;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let Ok(ffmpeg_dir) = ffmpeg::binary::ensure_ffmpeg(app).await else {
        give_up_replay(app, &replay.dir, detail).await;
        return;
    };
    // Eski parçalar yeni oturumun zamanıyla karışmasın.
    let _ = tokio::fs::remove_dir_all(&replay.dir).await;
    let _ = tokio::fs::create_dir_all(&replay.dir).await;
    let started = start_replay_pipeline(
        &ffmpeg_dir.join("ffmpeg.exe"),
        &replay.options,
        replay.encoder,
        &replay.dir,
        replay.wrap,
    )
    .await;
    match started {
        Ok(pipeline) => {
            let mut s = state(app).lock().await;
            if s.mic_muted {
                pipeline.set_mic_muted(true);
            }
            if s.replay.is_none() {
                s.replay = Some(Replay {
                    pipeline,
                    restarts: restarts + 1,
                    started_at: std::time::Instant::now(),
                    progress_seen: 0.0,
                    progress_at: std::time::Instant::now(),
                    // Yeni süreç yeni bir zaman çizgisi başlatır.
                    floor: 0.0,
                    saved_at: None,
                    ..replay
                });
                start_ticker(app, &mut s);
            } else {
                drop(s);
                pipeline.dispose().await;
            }
        }
        Err(e) => give_up_replay(app, &replay.dir, e.detail.unwrap_or(e.message)).await,
    }
}

async fn give_up_replay(app: &AppHandle, dir: &Path, detail: String) {
    let _ = tokio::fs::remove_dir_all(dir).await;
    let _ = app.emit(
        "recorder-error",
        RecorderError {
            kind: "replay",
            message: "Anlık tekrar durdu.".into(),
            detail: Some(detail),
        },
    );
}

/// Program kapanırken: kayıt düzgün kapatılıp MP4'e aktarılır, anlık tekrar bırakılır.
pub async fn shutdown(app: &AppHandle) {
    monitor::stop().await;
    let (recording, replay) = {
        let mut s = state(app).lock().await;
        (s.recording.take(), s.replay.take())
    };
    if let Some(replay) = replay {
        let _ = replay.pipeline.stop().await;
        let _ = tokio::fs::remove_dir_all(&replay.dir).await;
    }
    if let Some(recording) = recording {
        let _ = stop_and_save(app, recording).await;
    }
}

#[tauri::command]
pub async fn recordings_list(
    app: AppHandle,
    dir: String,
) -> Result<Vec<library::RecordingFile>, AppError> {
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let (exclude, mut meta) = {
        let mut s = state(&app).lock().await;
        (
            s.recording.as_ref().map(|r| r.mkv.clone()),
            std::mem::take(&mut s.meta),
        )
    };
    let files = library::list(&ffmpeg_dir, Path::new(&dir), exclude.as_deref(), &mut meta).await;
    state(&app).lock().await.meta = meta;
    Ok(files)
}

#[tauri::command]
pub async fn recording_thumbnail(app: AppHandle, path: String) -> Result<Option<String>, AppError> {
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let cache = paths::cache_dir(&app, "recording-thumbs")?;
    Ok(library::thumbnail(&ffmpeg_dir, &cache, Path::new(&path)).await)
}

#[tauri::command]
pub async fn recording_delete(path: String, dir: String) -> Result<(), AppError> {
    let file = library::check_inside(Path::new(&path), Path::new(&dir))
        .map_err(|m| AppError::new(&m, None))?;
    let markers = markers_path(&file);
    tokio::task::spawn_blocking(move || library::move_to_trash(&file))
        .await
        .map_err(|e| AppError::new("Silinemedi.", Some(e.to_string())))?
        .map_err(|m| AppError::new("Silinemedi.", Some(m)))?;
    // Videonun an işaretleri de gider (yoksa sessizce geçilir).
    let _ = tokio::fs::remove_file(markers).await;
    Ok(())
}

/// Kaydın yanındaki an işaretleri dosyası (`<video>.markers.json`, arayüz yazar).
fn markers_path(video: &Path) -> std::path::PathBuf {
    let mut name = video.as_os_str().to_owned();
    name.push(".markers.json");
    std::path::PathBuf::from(name)
}

#[tauri::command]
pub async fn recording_rename(path: String, dir: String, name: String) -> Result<String, AppError> {
    let file = library::check_inside(Path::new(&path), Path::new(&dir))
        .map_err(|m| AppError::new(&m, None))?;
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mp4".into());
    let target = file.with_file_name(format!("{}.{ext}", sanitize_name(&name)));
    if target == file {
        return Ok(file.to_string_lossy().into_owned());
    }
    if target.exists() {
        return Err(AppError::coded(
            "nameTaken",
            "Bu adla bir kayıt zaten var.",
            None,
        ));
    }
    tokio::fs::rename(&file, &target)
        .await
        .map_err(|e| AppError::new("Yeniden adlandırılamadı.", Some(e.to_string())))?;
    let _ = tokio::fs::rename(markers_path(&file), markers_path(&target)).await;
    Ok(target.to_string_lossy().into_owned())
}

/// Kaydın bir bölümünü alır (Discord'un klip kırpması gibi). Kesim tam istenen
/// karede olur (yeniden kodlanır). `overwrite`: özgün kayıt Geri Dönüşüm
/// Kutusu'na gider ve kırpılmış hâli onun adını alır; değilse yanına kopya yazılır.
#[tauri::command]
pub async fn recording_trim(
    app: AppHandle,
    path: String,
    dir: String,
    start: f64,
    end: f64,
    overwrite: bool,
) -> Result<String, AppError> {
    let file = library::check_inside(Path::new(&path), Path::new(&dir))
        .map_err(|m| AppError::new(&m, None))?;
    // NaN da reddedilir.
    let length_ok = (end - start).is_finite() && end - start >= 0.2;
    if !length_ok || start < 0.0 {
        return Err(AppError::new("Kırpılacak bölüm çok kısa.", None));
    }
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let parent = file.parent().unwrap_or(Path::new(&dir)).to_path_buf();
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Kayıt".into());
    let output = if overwrite {
        parent.join(format!(".{stem}.kirpiliyor.mp4"))
    } else {
        jobs::unique_output_path(&parent, &format!("{stem} (kırpılmış)"), "mp4")
    };
    let args = ffmpeg::trim::build_args(
        &file.to_string_lossy(),
        &output.to_string_lossy(),
        start,
        end,
        true,
    );
    if let Err(detail) = pipeline::run_ffmpeg(&ffmpeg_dir.join("ffmpeg.exe"), args).await {
        let _ = tokio::fs::remove_file(&output).await;
        return Err(AppError::new("Kırpılamadı.", Some(detail)));
    }
    if !overwrite {
        return Ok(output.to_string_lossy().into_owned());
    }
    // Özgün dosya kalıcı silinmez: Geri Dönüşüm Kutusu'ndan geri alınabilir.
    let original = file.clone();
    tokio::task::spawn_blocking(move || library::move_to_trash(&original))
        .await
        .map_err(|e| AppError::new("Kırpılamadı.", Some(e.to_string())))?
        .map_err(|m| AppError::new("Özgün kayıt kaldırılamadı.", Some(m)))?;
    let target = file.with_extension("mp4");
    tokio::fs::rename(&output, &target)
        .await
        .map_err(|e| AppError::new("Kırpılan kayıt kaydedilemedi.", Some(e.to_string())))?;
    Ok(target.to_string_lossy().into_owned())
}

/// Yarım kalmış MKV kaydını MP4'e aktarır.
#[tauri::command]
pub async fn recording_repair(
    app: AppHandle,
    path: String,
    dir: String,
) -> Result<String, AppError> {
    let file = library::check_inside(Path::new(&path), Path::new(&dir))
        .map_err(|m| AppError::new(&m, None))?;
    let ffmpeg_dir = ffmpeg::binary::ensure_ffmpeg(&app).await?;
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "kayit".into());
    let mp4 = jobs::unique_output_path(file.parent().unwrap_or(Path::new(&dir)), &stem, "mp4");
    let result = if is_own_recording(&stem) {
        finalize(&ffmpeg_dir.join("ffmpeg.exe"), &file, &mp4).await
    } else {
        // Kullanıcının kendi MKV'si: dönüştürülür ama asıl dosya silinmez.
        let args = args::remux_args(&file.to_string_lossy(), &mp4.to_string_lossy(), true);
        match pipeline::run_ffmpeg(&ffmpeg_dir.join("ffmpeg.exe"), args).await {
            Ok(()) => mp4.clone(),
            Err(_) => {
                let _ = tokio::fs::remove_file(&mp4).await;
                file.clone()
            }
        }
    };
    if result == file {
        return Err(AppError::coded(
            "repairFailed",
            "Kayıt onarılamadı; dosya bozuk olabilir.",
            None,
        ));
    }
    Ok(result.to_string_lossy().into_owned())
}

/// Dosya adı DownKit'in kayıt adı mı: "<önek> 2026-12-04 21.05.33" (aynı ad
/// varsa sonuna " (2)"). Yalnızca bunlar onarımdan sonra silinir.
fn is_own_recording(stem: &str) -> bool {
    let base = match stem.rfind(" (") {
        Some(i) if stem.ends_with(')') => &stem[..i],
        _ => stem,
    };
    let Some(stamp) = base.len().checked_sub(19).and_then(|i| base.get(i..)) else {
        return false;
    };
    let b = stamp.as_bytes();
    let digits = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    digits.iter().all(|&i| b[i].is_ascii_digit())
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b'.'
        && b[16] == b'.'
        && base.len() > 20
}

/// Varsayılan kayıt klasörü: Videolar\DownKit\<ad> (eski kurulumda Videolar\DownKit).
#[tauri::command]
pub async fn recorder_default_dir(app: AppHandle, folder: String) -> Result<String, AppError> {
    let videos = app
        .path()
        .video_dir()
        .map_err(|e| AppError::new("Videolar klasörü bulunamadı.", Some(e.to_string())))?;
    Ok(crate::paths::media_dir(&videos)
        .join(sanitize_name(&folder))
        .to_string_lossy()
        .into_owned())
}

#[cfg(test)]
mod encoder_choice_tests {
    use super::*;

    fn adapter(index: u32, vendor_id: u32, monitors: Vec<u64>) -> gpu::Adapter {
        gpu::Adapter {
            index,
            name: format!("gpu{index}"),
            vendor_id,
            dedicated_mb: 0,
            driver: String::new(),
            monitors,
        }
    }

    fn monitor(hmonitor: u64, dda: bool) -> CaptureTarget {
        CaptureTarget::Monitor {
            hmonitor,
            dda_index: dda.then_some(0),
            width: 1920,
            height: 1080,
        }
    }

    /// Ekranı Intel süren, NVIDIA'lı hibrit dizüstü.
    fn hybrid() -> Vec<gpu::Adapter> {
        vec![
            adapter(0, gpu::VENDOR_INTEL, vec![7]),
            adapter(1, gpu::VENDOR_NVIDIA, vec![]),
        ]
    }

    #[test]
    fn otomatikte_ekrani_suren_kartin_kodlayicisi_once_denenir() {
        let order = auto_order(&monitor(7, true), &hybrid());
        assert_eq!(order[0], Encoder::Qsv);
        assert_eq!(*order.last().unwrap(), Encoder::X264);
        // Ekranı süren kart bilinmiyorsa eski sıra korunur (bilgisayarda
        // olmayan AMD kartının kodlayıcısı hiç denenmez).
        assert_eq!(
            auto_order(&monitor(99, true), &hybrid()),
            vec![Encoder::Nvenc, Encoder::Qsv, Encoder::X264]
        );
    }

    #[test]
    fn baska_karttaki_kodlayiciya_kareler_bellekten_gider() {
        let adapters = hybrid();
        assert!(needs_download(&monitor(7, true), Encoder::Nvenc, &adapters));
        assert!(!needs_download(&monitor(7, true), Encoder::Qsv, &adapters));
        // Zaten belleğe inen yollar (gfxcapture, x264) etkilenmez.
        assert!(!needs_download(
            &monitor(7, false),
            Encoder::Nvenc,
            &adapters
        ));
        assert!(!needs_download(&monitor(7, true), Encoder::X264, &adapters));
    }
}

/// Öndeki tam ekran oyun (yoksa boş). Arayüz birkaç saniyede bir sorar.
#[tauri::command]
pub async fn recorder_fullscreen_app() -> Option<sources::FullscreenApp> {
    sources::fullscreen_app()
}

/// Programın hâlâ açık bir penceresi var mı.
#[tauri::command]
pub async fn recorder_app_running(exe: String) -> bool {
    sources::exe_has_window(&exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(vendor_id: u32, monitors: Vec<u64>) -> gpu::Adapter {
        gpu::Adapter {
            index: 0,
            name: String::new(),
            vendor_id,
            dedicated_mb: 0,
            driver: String::new(),
            monitors,
        }
    }

    fn monitor(hmonitor: u64) -> CaptureTarget {
        CaptureTarget::Monitor {
            hmonitor,
            dda_index: Some(0),
            width: 1920,
            height: 1080,
        }
    }

    #[test]
    fn olmayan_kartin_kodlayicisi_denenmez() {
        // Yalnızca Intel kartı olan dizüstü: NVENC ve AMF denenmez.
        let order = auto_order(&monitor(7), &[adapter(gpu::VENDOR_INTEL, vec![7])]);
        assert_eq!(order, vec![Encoder::Qsv, Encoder::X264]);
    }

    #[test]
    fn ekrani_suren_kartin_kodlayicisi_once() {
        let adapters = [
            adapter(gpu::VENDOR_INTEL, vec![7]),
            adapter(gpu::VENDOR_NVIDIA, vec![]),
        ];
        let order = auto_order(&monitor(7), &adapters);
        assert_eq!(order, vec![Encoder::Qsv, Encoder::Nvenc, Encoder::X264]);
    }

    #[test]
    fn kart_listesi_okunamazsa_hepsi_denenir() {
        assert_eq!(auto_order(&monitor(7), &[]).len(), Encoder::ALL.len());
    }

    #[test]
    fn yalnizca_kendi_kayit_adlarimiz_taninir() {
        assert!(is_own_recording("Kayıt 2026-12-04 21.05.33"));
        assert!(is_own_recording("Recording 2026-12-04 21.05.33 (2)"));
        assert!(!is_own_recording("tatil videom"));
        assert!(!is_own_recording("2026-12-04 21.05.33"));
        assert!(!is_own_recording("film (2)"));
    }

    #[test]
    fn baslatma_isareti_ikinci_baslatmayi_engeller() {
        static FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let first = StartGuard::take(&FLAG);
        assert!(first.is_some());
        assert!(StartGuard::take(&FLAG).is_none());
        drop(first);
        assert!(StartGuard::take(&FLAG).is_some());
    }
}
