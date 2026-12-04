//! Ekran kaydı için FFmpeg argümanları (saf fonksiyonlar).
//!
//! - Monitör `ddagrab` ile yakalanır (Desktop Duplication): ekran durağanken de
//!   kareyi tekrarlayıp sabit kare hızı verir.
//! - Pencere ya da ddagrab'ın erişemediği monitör (ör. ikinci ekran kartındaki)
//!   `gfxcapture` (Windows.Graphics.Capture) ile yakalanır; yalnızca içerik
//!   değişince kare üretir, çıktıda `-fps_mode cfr` boşlukları doldurur.
//! - Kareler ekran kartında kalır; NVENC/AMF bunları doğrudan kodlar. QSV ve
//!   işlemci kodlayıcısı için kareler belleğe indirilir.

use serde::{Deserialize, Serialize};

/// Geriye dönük kayıtta bir parçanın süresi (saniye); anahtar kare aralığı da bu.
pub const SEGMENT_SECONDS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoder {
    Nvenc,
    Amf,
    Qsv,
    X264,
}

impl Encoder {
    /// Denenme sırası: donanım kodlayıcıları işlemciyi neredeyse hiç yormaz.
    pub const ALL: [Encoder; 4] = [Encoder::Nvenc, Encoder::Amf, Encoder::Qsv, Encoder::X264];

    pub fn label(self) -> &'static str {
        match self {
            Encoder::Nvenc => "NVIDIA NVENC",
            Encoder::Amf => "AMD AMF",
            Encoder::Qsv => "Intel Quick Sync",
            Encoder::X264 => "x264",
        }
    }

    /// Önbellek ve arayüz için kısa ad (serde adıyla aynı).
    pub fn id(self) -> &'static str {
        match self {
            Encoder::Nvenc => "nvenc",
            Encoder::Amf => "amf",
            Encoder::Qsv => "qsv",
            Encoder::X264 => "x264",
        }
    }

    pub fn is_hardware(self) -> bool {
        self != Encoder::X264
    }

    /// Kodlayıcının bulunduğu ekran kartının üretici kimliği (işlemci için yok).
    pub fn vendor_id(self) -> Option<u32> {
        match self {
            Encoder::Nvenc => Some(super::gpu::VENDOR_NVIDIA),
            Encoder::Amf => Some(super::gpu::VENDOR_AMD),
            Encoder::Qsv => Some(super::gpu::VENDOR_INTEL),
            Encoder::X264 => None,
        }
    }

    /// Ekran kartındaki (D3D11) kareyi indirmeden alabilir mi?
    pub fn takes_gpu_frames(self) -> bool {
        matches!(self, Encoder::Nvenc | Encoder::Amf)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    High,
    Balanced,
    Small,
}

impl Quality {
    fn level(self) -> usize {
        match self {
            Quality::High => 0,
            Quality::Balanced => 1,
            Quality::Small => 2,
        }
    }
}

/// Kodlayıcı hızı: hız ↔ sıkıştırma dengesi. Zayıf ekran kartında "performans"
/// oyunu daha az etkiler; "kalite" aynı bit hızında daha net görüntü verir.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Performance,
    #[default]
    Balanced,
    Quality,
}

impl Speed {
    fn nvenc(self) -> &'static str {
        match self {
            Speed::Performance => "p2",
            Speed::Balanced => "p4",
            Speed::Quality => "p6",
        }
    }

    fn amf(self) -> &'static str {
        match self {
            Speed::Performance => "speed",
            Speed::Balanced => "balanced",
            Speed::Quality => "quality",
        }
    }

    fn qsv(self) -> &'static str {
        match self {
            Speed::Performance | Speed::Balanced => "veryfast",
            Speed::Quality => "faster",
        }
    }

    /// x264: 60 fps'te bir kademe hızlısı (veryfast çoğu işlemciye ağır gelir).
    fn x264(self, high_fps: bool) -> &'static str {
        const LADDER: [&str; 4] = ["ultrafast", "superfast", "veryfast", "faster"];
        let base = match self {
            Speed::Performance => 1,
            Speed::Balanced => 2,
            Speed::Quality => 3,
        };
        LADDER[base - usize::from(high_fps)]
    }
}

/// Çoklu ekran kaydında tek ekranın bölgesi (masaüstü koordinatıyla).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorRegion {
    pub hmonitor: u64,
    pub dda_index: Option<u32>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Neyin kaydedileceği. Tutamaçlar (HMONITOR/HWND) listeden gelir.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CaptureTarget {
    #[serde(rename_all = "camelCase")]
    Monitor {
        hmonitor: u64,
        /// ddagrab'ın çıkış sırası; monitör başka ekran kartındaysa yok.
        dda_index: Option<u32>,
        width: u32,
        height: u32,
    },
    /// Birden çok ekran: her biri ayrı yakalanır ve masaüstündeki konumuna göre
    /// yan yana (xstack) tek görüntüde birleştirilir. Kareler belleğe indirilir;
    /// iki ekran kartı da taşınır ama tek ekrana göre daha ağırdır.
    #[serde(rename_all = "camelCase")]
    Monitors { monitors: Vec<MonitorRegion> },
    #[serde(rename_all = "camelCase")]
    Window { hwnd: u64, width: u32, height: u32 },
}

impl CaptureTarget {
    fn uses_dda(&self) -> bool {
        matches!(
            self,
            CaptureTarget::Monitor {
                dda_index: Some(_),
                ..
            }
        )
    }

    /// Görüntü girişi sayısı (ses borusu bundan sonra gelir).
    fn input_count(&self) -> usize {
        match self {
            CaptureTarget::Monitors { monitors } => monitors.len().max(1),
            _ => 1,
        }
    }

    fn size(&self) -> (u32, u32) {
        match *self {
            CaptureTarget::Monitor { width, height, .. } => (width, height),
            CaptureTarget::Window { width, height, .. } => (width, height),
            CaptureTarget::Monitors { ref monitors } => {
                // Sanal masaüstünün kaplayan kutusu.
                let right = monitors
                    .iter()
                    .map(|m| m.x + m.width as i32)
                    .max()
                    .unwrap_or(0);
                let bottom = monitors
                    .iter()
                    .map(|m| m.y + m.height as i32)
                    .max()
                    .unwrap_or(0);
                let left = monitors.iter().map(|m| m.x).min().unwrap_or(0);
                let top = monitors.iter().map(|m| m.y).min().unwrap_or(0);
                ((right - left).max(2) as u32, (bottom - top).max(2) as u32)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoOptions {
    pub fps: u32,
    /// Bundan yüksekse küçültülür (ör. 1440p ekran 1080p kaydedilir). Yoksa özgün.
    pub max_height: Option<u32>,
    pub quality: Quality,
    #[serde(default = "yes")]
    pub cursor: bool,
    /// Verilirse kalite ön ayarı yerine bu bit hızı (kbps) hedeflenir.
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    /// Kullanıcının seçtiği kodlayıcı; yoksa otomatik (ilk çalışan).
    #[serde(default)]
    pub encoder: Option<Encoder>,
    #[serde(default)]
    pub speed: Speed,
    /// Kodlayıcı ekranı süren karttan farklı bir kartta (hibrit dizüstü): kareler
    /// önce belleğe indirilir. Arayüzden gelmez, Rust tarafında belirlenir.
    #[serde(skip)]
    pub download_frames: bool,
}

fn yes() -> bool {
    true
}

impl VideoOptions {
    fn fps(&self) -> u32 {
        self.fps.clamp(10, 120)
    }
}

/// Çıktı boyutu: en fazla `max_height`, en-boy korunur, iki boyut da çift sayı.
pub fn output_size(source: (u32, u32), max_height: Option<u32>) -> Option<(u32, u32)> {
    let (w, h) = source;
    let limit = max_height?;
    if h <= limit || w == 0 || h == 0 {
        return None;
    }
    let width = ((w as u64 * limit as u64 / h as u64) as u32) & !1;
    Some((width.max(2), limit & !1))
}

fn bool01(value: bool) -> u8 {
    u8::from(value)
}

/// Tek ekranın yakalama kaynağı: varsa ddagrab (ekran kartında kalır), yoksa
/// gfxcapture. Boyut verilmez: çoklu ekranda küçültme birleştirmeden sonra yapılır.
fn monitor_source(hmonitor: u64, dda_index: Option<u32>, fps: u32, cursor: u8) -> String {
    match dda_index {
        Some(index) => format!("ddagrab=output_idx={index}:framerate={fps}:draw_mouse={cursor}"),
        None => format!(
            "gfxcapture=hmonitor={hmonitor}:max_framerate={fps}:capture_cursor={cursor}:width=-2:height=-2"
        ),
    }
}

/// Yakalama girişleri (`-f lavfi -i …`); çoklu ekranda her ekran bir giriş.
fn capture_inputs(target: &CaptureTarget, video: &VideoOptions) -> Vec<String> {
    let fps = video.fps();
    let cursor = bool01(video.cursor);
    let sources: Vec<String> = match *target {
        CaptureTarget::Monitor {
            dda_index: Some(index),
            ..
        } => vec![format!(
            "ddagrab=output_idx={index}:framerate={fps}:draw_mouse={cursor}"
        )],
        CaptureTarget::Monitor { hmonitor, .. } => {
            vec![gfx_source(
                &format!("hmonitor={hmonitor}"),
                target.size(),
                video,
            )]
        }
        CaptureTarget::Monitors { ref monitors } => monitors
            .iter()
            .map(|m| monitor_source(m.hmonitor, m.dda_index, fps, cursor))
            .collect(),
        CaptureTarget::Window { hwnd, .. } => {
            vec![gfx_source(&format!("hwnd={hwnd}"), target.size(), video)]
        }
    };
    let mut args = Vec::new();
    for source in sources {
        args.extend(["-fpsprobesize", "0", "-f", "lavfi", "-i", source.as_str()].map(String::from));
    }
    args
}

fn gfx_source(handle: &str, size: (u32, u32), video: &VideoOptions) -> String {
    let fps = video.fps();
    let cursor = bool01(video.cursor);
    // Küçültme yakalamanın içinde (ekran kartında) yapılır; -2: çift sayıya yuvarla
    // (pencerelerin boyutu tek sayı olabilir, H.264 çift ister).
    let size = match output_size(size, video.max_height) {
        Some((w, h)) => format!(":width={w}:height={h}:resize_mode=scale_aspect"),
        None => ":width=-2:height=-2".to_string(),
    };
    format!("gfxcapture={handle}:max_framerate={fps}:capture_cursor={cursor}{size}")
}

/// Kodlayıcıya giden görüntü filtresi.
enum VideoFilter {
    /// Tek girişli basit zincir (`-vf`).
    Simple(String),
    /// Çoklu ekran birleştirme (`-filter_complex`); çıktısı `[vout]` ile eşlenir.
    Complex(String),
}

/// Kodlayıcıdan önceki filtreler (gerekmiyorsa yok).
fn video_filter(
    target: &CaptureTarget,
    video: &VideoOptions,
    encoder: Encoder,
) -> Option<VideoFilter> {
    if let CaptureTarget::Monitors { monitors } = target {
        return Some(VideoFilter::Complex(stack_filter(monitors, video, encoder)));
    }
    single_filter(target, video, encoder).map(VideoFilter::Simple)
}

fn single_filter(target: &CaptureTarget, video: &VideoOptions, encoder: Encoder) -> Option<String> {
    let scale = if target.uses_dda() {
        output_size(target.size(), video.max_height)
    } else {
        None
    };
    let mut steps: Vec<String> = Vec::new();
    if scale.is_some() || !encoder.takes_gpu_frames() || video.download_frames {
        steps.push("hwdownload".into());
        steps.push("format=bgra".into());
    }
    if let Some((w, h)) = scale {
        steps.push(format!("scale={w}:{h}:flags=bilinear"));
    }
    match encoder {
        Encoder::Qsv => steps.push("format=nv12".into()),
        Encoder::X264 => steps.push("format=yuv420p".into()),
        _ => {}
    }
    (!steps.is_empty()).then(|| steps.join(","))
}

/// Ekranları masaüstündeki konumlarıyla yan yana dizer: her giriş belleğe
/// indirilir, xstack ile tek tuvalde birleştirilir, istenirse küçültülür.
fn stack_filter(monitors: &[MonitorRegion], video: &VideoOptions, encoder: Encoder) -> String {
    let left = monitors.iter().map(|m| m.x).min().unwrap_or(0);
    let top = monitors.iter().map(|m| m.y).min().unwrap_or(0);
    let right = monitors
        .iter()
        .map(|m| m.x + m.width as i32)
        .max()
        .unwrap_or(0);
    let bottom = monitors
        .iter()
        .map(|m| m.y + m.height as i32)
        .max()
        .unwrap_or(0);
    let bbox = ((right - left).max(2) as u32, (bottom - top).max(2) as u32);

    let mut chains: Vec<String> = (0..monitors.len())
        .map(|i| format!("[{i}:v]hwdownload,format=bgra[v{i}]"))
        .collect();
    let inputs: String = (0..monitors.len()).map(|i| format!("[v{i}]")).collect();
    let layout = monitors
        .iter()
        .map(|m| format!("{}_{}", m.x - left, m.y - top))
        .collect::<Vec<_>>()
        .join("|");
    // fill: farklı boydaki ekranların arasında kalan boşluk siyah olsun (yoksa çöp/yeşil).
    let mut tail = format!(
        "{inputs}xstack=inputs={}:layout={layout}:fill=black",
        monitors.len()
    );
    // H.264 çift sayı ister; küçültme yoksa bile tek sayılı ekranlar yuvarlanır.
    match output_size(bbox, video.max_height) {
        Some((w, h)) => tail += &format!(",scale={w}:{h}:flags=bilinear"),
        None => tail += ",scale=trunc(iw/2)*2:trunc(ih/2)*2",
    }
    match encoder {
        Encoder::Qsv => tail += ",format=nv12",
        _ => tail += ",format=yuv420p",
    }
    chains.push(format!("{tail}[vout]"));
    chains.join(";")
}

/// Özel bit hızı sabittir (CBR): kullanıcının seçtiği değer dosyaya gerçekten
/// yansısın (VBR durağan ekranda hedefin çok altında kalıyordu). Arabellek 2 kat.
const MIN_BITRATE_KBPS: u32 = 1_000;
const MAX_BITRATE_KBPS: u32 = 100_000;

fn bitrate_args(encoder: Encoder, kbps: u32, speed: Speed, high_fps: bool) -> Vec<String> {
    let k = kbps.clamp(MIN_BITRATE_KBPS, MAX_BITRATE_KBPS);
    let rate = |v: u32| format!("{v}k");
    let (target, peak, buffer) = (rate(k), rate(k), rate(k * 2));
    let head: &[&str] = match encoder {
        Encoder::Nvenc => &[
            "-c:v",
            "h264_nvenc",
            "-preset",
            speed.nvenc(),
            "-rc",
            "cbr",
            "-spatial-aq",
            "1",
        ],
        Encoder::Amf => &[
            "-c:v",
            "h264_amf",
            "-usage",
            "transcoding",
            "-quality",
            speed.amf(),
            "-rc",
            "cbr",
        ],
        Encoder::Qsv => &["-c:v", "h264_qsv", "-preset", speed.qsv()],
        Encoder::X264 => &["-c:v", "libx264", "-preset", speed.x264(high_fps)],
    };
    head.iter()
        .map(|s| s.to_string())
        .chain([
            "-b:v".into(),
            target,
            "-maxrate".into(),
            peak,
            "-bufsize".into(),
            buffer,
        ])
        .collect()
}

fn encoder_args(encoder: Encoder, video: &VideoOptions) -> Vec<String> {
    let q = video.quality.level();
    let gop = (video.fps() * SEGMENT_SECONDS).to_string();
    let args: Vec<String> = match (encoder, video.bitrate_kbps) {
        (_, Some(kbps)) => bitrate_args(encoder, kbps, video.speed, video.fps() > 30),
        _ => match encoder {
            Encoder::Nvenc => {
                let cq = ["19", "23", "28"][q];
                [
                    "-c:v",
                    "h264_nvenc",
                    "-preset",
                    video.speed.nvenc(),
                    "-rc",
                    "vbr",
                    "-cq",
                    cq,
                    "-b:v",
                    "0",
                    "-spatial-aq",
                    "1",
                ]
                .map(String::from)
                .to_vec()
            }
            Encoder::Amf => {
                let (i, p) = [("18", "20"), ("22", "24"), ("27", "29")][q];
                [
                    "-c:v",
                    "h264_amf",
                    "-usage",
                    "transcoding",
                    "-quality",
                    video.speed.amf(),
                    "-rc",
                    "cqp",
                    "-qp_i",
                    i,
                    "-qp_p",
                    p,
                ]
                .map(String::from)
                .to_vec()
            }
            Encoder::Qsv => {
                let gq = ["20", "24", "28"][q];
                [
                    "-c:v",
                    "h264_qsv",
                    "-preset",
                    video.speed.qsv(),
                    "-global_quality",
                    gq,
                ]
                .map(String::from)
                .to_vec()
            }
            Encoder::X264 => {
                let crf = ["19", "23", "27"][q];
                let preset = video.speed.x264(video.fps() > 30);
                ["-c:v", "libx264", "-preset", preset, "-crf", crf]
                    .map(String::from)
                    .to_vec()
            }
        },
    };
    let mut args = args;
    args.extend(["-g".into(), gop]);
    args
}

/// Rust tarafındaki karıştırıcının yazdığı ses borusu (48 kHz, f32).
#[derive(Debug, Clone, Copy)]
pub struct AudioIn<'a> {
    pub pipe: &'a str,
    /// Boruda 4 kanal var: 1-2 karışım, 3-4 yalnızca mikrofon. Dosyaya iki ses izi yazılır.
    pub mic_track: bool,
}

fn audio_input(audio: AudioIn) -> Vec<String> {
    let channels = if audio.mic_track { "4" } else { "2" };
    [
        "-f", "f32le", "-ar", "48000", "-ac", channels, "-i", audio.pipe,
    ]
    .map(String::from)
    .to_vec()
}

/// 4 kanallı borudan iki stereo iz: [amix] (her şey) ve [amic] (yalnızca mikrofon).
fn split_audio(input: usize) -> String {
    format!(
        "[{input}:a]asplit=2[sa][sb];[sa]pan=stereo|c0=c0|c1=c1[amix];[sb]pan=stereo|c0=c2|c1=c3[amic]"
    )
}

/// Kayıt ve geriye dönük kaydın ortak kısmı: girişler, eşleme, kodlama, ilerleme.
fn common(
    target: &CaptureTarget,
    video: &VideoOptions,
    encoder: Encoder,
    audio: Option<AudioIn>,
    keyframes_every_segment: bool,
) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-y"]
        .map(String::from)
        .to_vec();
    args.extend(capture_inputs(target, video));
    if let Some(audio) = audio {
        args.extend(audio_input(audio));
    }
    let split = audio
        .filter(|a| a.mic_track)
        .map(|_| split_audio(target.input_count()));
    let filter = video_filter(target, video, encoder);
    let complex = match (&filter, &split) {
        (Some(VideoFilter::Complex(f)), Some(s)) => Some(format!("{f};{s}")),
        (Some(VideoFilter::Complex(f)), None) => Some(f.clone()),
        (_, Some(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some(graph) = complex {
        args.extend(["-filter_complex".into(), graph]);
    }
    // Çoklu ekranda birleştirilmiş çıkış, tekilde ilk girişin görüntüsü eşlenir.
    match &filter {
        Some(VideoFilter::Complex(_)) => args.extend(["-map".into(), "[vout]".into()]),
        _ => args.extend(["-map".into(), "0:v".into()]),
    }
    if split.is_some() {
        args.extend(["-map", "[amix]", "-map", "[amic]"].map(String::from));
        args.extend(
            [
                "-metadata:s:a:0",
                "title=Mix",
                "-metadata:s:a:1",
                "title=Microphone",
            ]
            .map(String::from),
        );
    } else if audio.is_some() {
        // Ses borusu görüntü girişlerinden sonra gelir.
        args.extend(["-map".into(), format!("{}:a", target.input_count())]);
    }
    if let Some(VideoFilter::Simple(f)) = &filter {
        args.extend(["-vf".into(), f.clone()]);
    }
    args.extend([
        "-fps_mode".into(),
        "cfr".into(),
        "-r".into(),
        video.fps().to_string(),
    ]);
    args.extend(encoder_args(encoder, video));
    if keyframes_every_segment {
        args.extend([
            "-force_key_frames".into(),
            format!("expr:gte(t,n_forced*{SEGMENT_SECONDS})"),
        ]);
    }
    if audio.is_some() {
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
    }
    args.extend(["-progress", "pipe:1", "-stats_period", "0.5", "-nostats"].map(String::from));
    args
}

/// Normal kayıt: önce MKV'ye yazılır (program çökse de dosya oynatılabilir),
/// durdurunca MP4'e aktarılır.
pub fn recording_args(
    target: &CaptureTarget,
    video: &VideoOptions,
    encoder: Encoder,
    audio: Option<AudioIn>,
    output_mkv: &str,
) -> Vec<String> {
    let mut args = common(target, video, encoder, audio, false);
    args.extend(["-f".into(), "matroska".into(), output_mkv.into()]);
    args
}

/// Geriye dönük kayıt: 2 saniyelik parçalar halka hâlinde yazılır (en eskinin
/// üzerine), liste dosyası son parçaları sırasıyla tutar.
pub fn replay_args(
    target: &CaptureTarget,
    video: &VideoOptions,
    encoder: Encoder,
    audio: Option<AudioIn>,
    dir: &str,
    wrap: u32,
) -> Vec<String> {
    let mut args = common(target, video, encoder, audio, true);
    let sep = if dir.ends_with(['\\', '/']) { "" } else { "\\" };
    args.extend([
        "-f".into(),
        "segment".into(),
        "-segment_time".into(),
        SEGMENT_SECONDS.to_string(),
        "-segment_format".into(),
        "mpegts".into(),
        "-segment_wrap".into(),
        wrap.to_string(),
        "-segment_list".into(),
        format!("{dir}{sep}list.csv"),
        "-segment_list_type".into(),
        "csv".into(),
        // Liste halkadan bir eksik: yazılmakta olan (üzerine yazılan) parça listede olmaz.
        "-segment_list_size".into(),
        wrap.saturating_sub(1).max(1).to_string(),
        "-reset_timestamps".into(),
        "1".into(),
        // Kalıptaki yol printf gibi okunur: klasör adındaki % kaçışlanır.
        format!("{}{sep}seg%04d.ts", dir.replace('%', "%%")),
    ]);
    args
}

/// Bu yakalama + kodlayıcı bu bilgisayarda çalışıyor mu? (birkaç kare, çıktı yok)
pub fn probe_args(target: &CaptureTarget, encoder: Encoder, download_frames: bool) -> Vec<String> {
    let video = VideoOptions {
        fps: 30,
        max_height: None,
        quality: Quality::Balanced,
        cursor: false,
        bitrate_kbps: None,
        encoder: None,
        speed: Speed::Balanced,
        download_frames,
    };
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error"]
        .map(String::from)
        .to_vec();
    args.extend(capture_inputs(target, &video));
    match video_filter(target, &video, encoder) {
        Some(VideoFilter::Simple(filter)) => args.extend(["-vf".into(), filter]),
        Some(VideoFilter::Complex(filter)) => {
            args.extend([
                "-filter_complex".into(),
                filter,
                "-map".into(),
                "[vout]".into(),
            ]);
        }
        None => {}
    }
    args.extend(encoder_args(encoder, &video));
    // Pencere yakalaması yalnızca içerik değişince kare verir: tek kare yeter.
    args.extend(["-frames:v", "1", "-f", "null", "-"].map(String::from));
    args
}

/// MKV kaydı MP4'e aktarır (yeniden kodlamadan, saniyeler sürer).
/// `faststart`: dizin dosyanın başına taşınır (internette hemen oynar) ama
/// dosya ikinci kez yazılır; diskte yer azsa kapatılır.
pub fn remux_args(input: &str, output: &str, faststart: bool) -> Vec<String> {
    let movflags: &[&str] = if faststart {
        &["-movflags", "+faststart"]
    } else {
        &[]
    };
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        input,
        "-map",
        "0",
        "-c",
        "copy",
    ]
    .iter()
    .chain(movflags)
    .chain([&output])
    .map(|s| s.to_string())
    .collect()
}

/// Anlık tekrar parçalarını tek MP4'te birleştirir.
pub fn concat_args(list_path: &str, output: &str) -> Vec<String> {
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        list_path,
        "-map",
        "0:v",
        "-map",
        "0:a?",
        "-c",
        "copy",
        "-bsf:a",
        "aac_adtstoasc",
        "-movflags",
        "+faststart",
        output,
    ]
    .map(String::from)
    .to_vec()
}

/// Kayıtlar sayfasındaki küçük resim.
pub fn thumbnail_args(input: &str, seconds: f64, output: &str) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{seconds:.2}"),
        "-i".into(),
        input.into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        "scale=320:-2".into(),
        "-q:v".into(),
        "5".into(),
        output.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(pipe: &str) -> Option<AudioIn<'_>> {
        Some(AudioIn {
            pipe,
            mic_track: false,
        })
    }

    fn monitor(dda: Option<u32>) -> CaptureTarget {
        CaptureTarget::Monitor {
            hmonitor: 65537,
            dda_index: dda,
            width: 2560,
            height: 1440,
        }
    }

    fn video(max_height: Option<u32>) -> VideoOptions {
        VideoOptions {
            fps: 60,
            max_height,
            quality: Quality::Balanced,
            cursor: true,
            bitrate_kbps: None,
            encoder: None,
            speed: Speed::Balanced,
            download_frames: false,
        }
    }

    #[test]
    fn ozel_bit_hizi_kalite_on_ayarinin_yerine_gecer() {
        let video = VideoOptions {
            fps: 60,
            max_height: None,
            quality: Quality::Balanced,
            cursor: true,
            bitrate_kbps: Some(12_000),
            encoder: None,
            speed: Speed::Balanced,
            download_frames: false,
        };
        let nvenc = encoder_args(Encoder::Nvenc, &video).join(" ");
        assert!(nvenc.contains("-rc cbr"));
        assert!(nvenc.contains("-b:v 12000k -maxrate 12000k -bufsize 24000k"));
        assert!(!nvenc.contains("-cq"));
        let amf = encoder_args(Encoder::Amf, &video).join(" ");
        assert!(amf.contains("-rc cbr") && amf.contains("-b:v 12000k"));
        // Sınır dışı değer kırpılır; GOP yine eklenir.
        let tiny = VideoOptions {
            bitrate_kbps: Some(10),
            ..video
        };
        let x264 = encoder_args(Encoder::X264, &tiny).join(" ");
        assert!(x264.contains("-b:v 1000k") && x264.contains("-g 120"));
    }

    #[test]
    fn cikti_boyutu_en_boyu_koruyup_cift_sayiya_iner() {
        assert_eq!(output_size((2560, 1440), Some(1080)), Some((1920, 1080)));
        assert_eq!(output_size((1920, 1080), Some(1080)), None);
        assert_eq!(output_size((1001, 777), Some(500)), Some((644, 500)));
        assert_eq!(output_size((1920, 1080), None), None);
    }

    #[test]
    fn monitor_ddagrab_ile_nvenc_kareleri_indirmeden_kodlar() {
        let args = recording_args(
            &monitor(Some(1)),
            &video(None),
            Encoder::Nvenc,
            None,
            "k.mkv",
        )
        .join(" ");
        assert!(args.contains("-i ddagrab=output_idx=1:framerate=60:draw_mouse=1"));
        assert!(!args.contains("hwdownload"));
        assert!(args.contains("-c:v h264_nvenc") && args.contains("-g 120"));
        assert!(args.contains("-fps_mode cfr -r 60"));
        assert!(args.ends_with("-f matroska k.mkv"));
        assert!(!args.contains("-map 1:a"));
    }

    #[test]
    fn kucultmede_ve_islemci_kodlayicisinda_kareler_indirilir() {
        let args = recording_args(
            &monitor(Some(0)),
            &video(Some(1080)),
            Encoder::X264,
            None,
            "k.mkv",
        )
        .join(" ");
        assert!(args
            .contains("-vf hwdownload,format=bgra,scale=1920:1080:flags=bilinear,format=yuv420p"));
        assert!(args.contains("-preset superfast"));
    }

    #[test]
    fn pencere_gfxcapture_ile_yakalanir_kucultme_yakalamada() {
        let window = CaptureTarget::Window {
            hwnd: 1234,
            width: 1600,
            height: 1201,
        };
        let args =
            recording_args(&window, &video(Some(720)), Encoder::Nvenc, None, "k.mkv").join(" ");
        assert!(args.contains(
            "gfxcapture=hwnd=1234:max_framerate=60:capture_cursor=1:width=958:height=720:resize_mode=scale_aspect"
        ));
        let native = recording_args(&window, &video(None), Encoder::Nvenc, None, "k.mkv").join(" ");
        assert!(native.contains(":width=-2:height=-2"));
        // ddagrab'ın göremediği monitör de gfxcapture ile.
        let other =
            recording_args(&monitor(None), &video(None), Encoder::Nvenc, None, "k.mkv").join(" ");
        assert!(other.contains("gfxcapture=hmonitor=65537"));
    }

    #[test]
    fn ses_borusu_ikinci_giris_olarak_eslenir() {
        let args = recording_args(
            &monitor(Some(0)),
            &video(None),
            Encoder::Nvenc,
            stereo(r"\\.\pipe\dk"),
            "k.mkv",
        )
        .join(" ");
        assert!(args.contains(r"-f f32le -ar 48000 -ac 2 -i \\.\pipe\dk"));
        assert!(args.contains("-map 0:v -map 1:a"));
        assert!(args.contains("-c:a aac"));
    }

    #[test]
    fn geriye_donuk_kayit_halka_parcalar_yazar() {
        let args = replay_args(
            &monitor(Some(0)),
            &video(None),
            Encoder::Nvenc,
            None,
            r"C:\tmp\replay",
            18,
        )
        .join(" ");
        assert!(args.contains("-f segment -segment_time 2 -segment_format mpegts"));
        assert!(args.contains(r"-segment_wrap 18 -segment_list C:\tmp\replay\list.csv"));
        assert!(args.contains("-force_key_frames expr:gte(t,n_forced*2)"));
        assert!(args.ends_with(r"C:\tmp\replay\seg%04d.ts"));
    }

    #[test]
    fn deneme_birkac_kareyi_bosa_kodlar() {
        let args = probe_args(&monitor(Some(0)), Encoder::Qsv, false).join(" ");
        assert!(args.contains("-vf hwdownload,format=bgra,format=nv12"));
        assert!(args.ends_with("-frames:v 1 -f null -"));
    }

    #[test]
    fn coklu_ekran_masaustu_konumuyla_birlestirilir() {
        let target = CaptureTarget::Monitors {
            monitors: vec![
                MonitorRegion {
                    hmonitor: 11,
                    dda_index: Some(1),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                MonitorRegion {
                    hmonitor: 22,
                    dda_index: None,
                    x: 1920,
                    y: -120,
                    width: 2560,
                    height: 1440,
                },
            ],
        };
        let args = recording_args(
            &target,
            &video(None),
            Encoder::Nvenc,
            stereo(r"\\.\pipe\dk"),
            "k.mkv",
        )
        .join(" ");
        // Her ekran kendi girişinden yakalanır; ses borusu onlardan sonra gelir.
        assert!(args.contains("-i ddagrab=output_idx=1:framerate=60:draw_mouse=1"));
        assert!(args.contains("gfxcapture=hmonitor=22:max_framerate=60"));
        assert!(args.contains("-map 2:a"));
        // İkinci ekran sağda ve 120 piksel yukarıda: dizilim konumu korunur.
        assert!(args.contains("xstack=inputs=2:layout=0_120|1920_0:fill=black"));
        assert!(args.contains("-map [vout]"));
        // Kareler belleğe iner ve H.264 için çift sayıya yuvarlanır.
        assert!(args.contains("hwdownload,format=bgra[v0]"));
        assert!(args.contains("scale=trunc(iw/2)*2:trunc(ih/2)*2"));
        assert!(args.contains("-c:v h264_nvenc"));
    }

    #[test]
    fn coklu_ekran_kucultme_kaplayan_kutuya_uygulanir() {
        let target = CaptureTarget::Monitors {
            monitors: vec![
                MonitorRegion {
                    hmonitor: 1,
                    dda_index: Some(0),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                MonitorRegion {
                    hmonitor: 2,
                    dda_index: Some(1),
                    x: 1920,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
            ],
        };
        // 3840×1080 kaplayan kutu 1080p sınırını aşmaz: küçültme olmaz.
        let args =
            recording_args(&target, &video(Some(1080)), Encoder::X264, None, "k.mkv").join(" ");
        assert!(args.contains("xstack=inputs=2:layout=0_0|1920_0:fill=black,scale=trunc"));
        let args =
            recording_args(&target, &video(Some(720)), Encoder::X264, None, "k.mkv").join(" ");
        assert!(args.contains(
            "xstack=inputs=2:layout=0_0|1920_0:fill=black,scale=2560:720:flags=bilinear"
        ));
        assert!(args.contains("format=yuv420p[vout]"));
    }

    #[test]
    fn mikrofon_ayri_iz_iki_ses_akisi_yazar() {
        let audio = Some(AudioIn {
            pipe: r"\.pipedk",
            mic_track: true,
        });
        let args =
            recording_args(&monitor(None), &video(None), Encoder::Nvenc, audio, "k.mkv").join(" ");
        assert!(args.contains("-ac 4"), "{args}");
        assert!(args.contains("[1:a]asplit=2[sa][sb]"), "{args}");
        assert!(args.contains("-map [amix] -map [amic]"), "{args}");
        assert!(!args.contains("-map 1:a"), "{args}");
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;

    fn video(speed: Speed, fps: u32) -> VideoOptions {
        VideoOptions {
            fps,
            max_height: None,
            quality: Quality::Balanced,
            cursor: true,
            bitrate_kbps: None,
            encoder: None,
            speed,
            download_frames: false,
        }
    }

    #[test]
    fn hiz_secimi_kodlayici_on_ayarina_yansir() {
        let nvenc = encoder_args(Encoder::Nvenc, &video(Speed::Performance, 60)).join(" ");
        assert!(nvenc.contains("-preset p2"));
        let amf = encoder_args(Encoder::Amf, &video(Speed::Quality, 60)).join(" ");
        assert!(amf.contains("-quality quality"));
        // Dengeli, eski sabit değerlerle aynı kalır.
        let x264_30 = encoder_args(Encoder::X264, &video(Speed::Balanced, 30)).join(" ");
        let x264_60 = encoder_args(Encoder::X264, &video(Speed::Balanced, 60)).join(" ");
        assert!(x264_30.contains("-preset veryfast") && x264_60.contains("-preset superfast"));
    }

    #[test]
    fn baska_karta_giden_kareler_indirilir() {
        let target = CaptureTarget::Monitor {
            hmonitor: 1,
            dda_index: Some(0),
            width: 1920,
            height: 1080,
        };
        let mut v = video(Speed::Balanced, 60);
        assert_eq!(single_filter(&target, &v, Encoder::Nvenc), None);
        v.download_frames = true;
        assert_eq!(
            single_filter(&target, &v, Encoder::Nvenc).as_deref(),
            Some("hwdownload,format=bgra")
        );
    }
}
