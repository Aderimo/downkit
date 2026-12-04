//! Windows ses yakalama (WASAPI). Sistem sesi "loopback" ile yakalanır: hoparlöre
//! giden karışım, sanal ses aygıtı ya da "Stereo Karışım" gerekmeden. Mikrofon
//! doğrudan. Her paket, aygıtın verdiği QPC zaman damgasıyla karıştırıcıya gider.
//!
//! Varsayılan aygıt değişirse (ör. kulaklık takıldı) yakalama yeni aygıtla
//! kendiliğinden yeniden başlar. Seçilen aygıt bir an kaybolursa önce birkaç kez
//! yeniden denenir, olmazsa varsayılanla sürdürülür ve seçilen geri gelince ona
//! dönülür. Sorunlar (izin yok, aygıt meşgul, ses gelmiyor…) `CaptureStatus` ile
//! arayüze bildirilir; eskiden yakalama sessizce boş iz üretiyordu.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eRender, EDataFlow, IAudioCaptureClient, IAudioClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};

use super::denoise::Denoiser;
use super::mixer::{
    decode, is_supported, mic_to_stereo, ticks_to_frames, to_stereo, MicChannels, Mixer, Resampler,
    StampFix, Ticks, TICKS_PER_SEC,
};

/// WASAPI'nin paket zamanıyla aynı saat (QPC, 100 ns birim).
pub fn now_ticks() -> Ticks {
    static FREQ: OnceLock<i64> = OnceLock::new();
    let freq = *FREQ.get_or_init(|| {
        let mut f = 0i64;
        let _ = unsafe { QueryPerformanceFrequency(&mut f) };
        f.max(1)
    });
    let mut counter = 0i64;
    let _ = unsafe { QueryPerformanceCounter(&mut counter) };
    (counter as i128 * TICKS_PER_SEC as i128 / freq as i128) as i64
}

/// İş parçacığında COM'u açar, kapanırken kapatır.
struct Com(bool);

impl Com {
    fn init() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn take_pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let text = unsafe { p.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    text
}

fn device_id(device: &IMMDevice) -> Option<String> {
    take_pwstr(unsafe { device.GetId() }.ok()?)
}

fn device_name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        take_pwstr(PropVariantToStringAlloc(&value).ok()?)
    }
}

/// Windows'un varsayılan aygıtı. Mikrofonda önce "varsayılan iletişim aygıtı"
/// (sesli sohbet programlarının kullandığı, kulaklık mikrofonu çoğu zaman yalnızca
/// bu olarak ayarlıdır), yoksa genel varsayılan.
fn default_device(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
) -> windows::core::Result<IMMDevice> {
    unsafe {
        if flow == eCapture {
            if let Ok(device) = enumerator.GetDefaultAudioEndpoint(flow, eCommunications) {
                return Ok(device);
            }
        }
        enumerator.GetDefaultAudioEndpoint(flow, eConsole)
    }
}

fn default_id(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Option<String> {
    device_id(&default_device(enumerator, flow).ok()?)
}

/// Kimliği verilen aygıt bağlı ve etkin mi.
fn is_active(enumerator: &IMMDeviceEnumerator, id: &str) -> bool {
    unsafe {
        enumerator
            .GetDevice(&HSTRING::from(id))
            .and_then(|d| d.GetState())
            .is_ok_and(|state| state == DEVICE_STATE_ACTIVE)
    }
}

fn reg_string(root: HKEY, path: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 64];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: tampon ve boyutu doğru verilir.
    let status = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// Windows gizlilik ayarlarında mikrofon erişimi kapalı mı (tümüyle ya da
/// "Masaüstü uygulamalarının mikrofona erişmesine izin ver" kapalı). Bu durumda
/// Windows hata vermeden sessiz ses verir; kullanıcıya nedenini söylemek için.
pub fn microphone_blocked() -> bool {
    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |root: HKEY, path: &str| {
        reg_string(root, path, "Value").is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
    };
    denied(HKEY_LOCAL_MACHINE, STORE)
        || denied(HKEY_CURRENT_USER, STORE)
        || denied(HKEY_CURRENT_USER, &format!(r"{STORE}\NonPackaged"))
}

/// Bağlı mikrofonlar (varsayılan işaretli).
pub fn list_microphones() -> Vec<AudioDevice> {
    list_devices(eCapture)
}

/// Bağlı hoparlör / kulaklık gibi çıkış aygıtları (sistem sesi bunlardan birinden alınır).
pub fn list_speakers() -> Vec<AudioDevice> {
    list_devices(eRender)
}

fn list_devices(flow: EDataFlow) -> Vec<AudioDevice> {
    let _com = Com::init();
    let Ok(enumerator) = enumerator() else {
        return Vec::new();
    };
    let default = default_id(&enumerator, flow);
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let device = unsafe { collection.Item(i) }.ok()?;
            let id = device_id(&device)?;
            Some(AudioDevice {
                is_default: default.as_deref() == Some(id.as_str()),
                name: device_name(&device).unwrap_or_else(|| id.clone()),
                id,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Endpoint {
    /// Hoparlöre giden ses; kimlik yoksa Windows'un varsayılan çıkış aygıtı.
    System(Option<String>),
    /// Mikrofon; kimlik yoksa varsayılan.
    Microphone(Option<String>),
}

impl Endpoint {
    fn is_microphone(&self) -> bool {
        matches!(self, Endpoint::Microphone(_))
    }

    fn id(&self) -> Option<&str> {
        match self {
            Endpoint::System(id) | Endpoint::Microphone(id) => id.as_deref(),
        }
    }

    fn as_default(&self) -> Endpoint {
        match self {
            Endpoint::System(_) => Endpoint::System(None),
            Endpoint::Microphone(_) => Endpoint::Microphone(None),
        }
    }
}

/// Yakalamadaki sorun (arayüze bildirilir).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioIssue {
    /// Windows gizlilik ayarı mikrofon erişimini engelliyor.
    Blocked,
    /// Aygıtı başka bir program özel olarak kullanıyor.
    InUse,
    /// Aygıt yok / bağlı değil.
    Missing,
    /// Aygıt açık ama ses gelmiyor (susturulmuş ya da hep sıfır).
    Silent,
    /// Aygıtın ses biçimi desteklenmiyor.
    Unsupported,
    /// Seçilen aygıt bağlı değil; Windows varsayılanı kullanılıyor.
    Switched,
}

/// HRESULT → sorun. Yalnızca kullanıcının bir şey yapabileceği durumlar ayrılır.
pub fn issue_for(code: i32) -> AudioIssue {
    match code as u32 {
        // E_ACCESSDENIED
        0x8007_0005 => AudioIssue::Blocked,
        // AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED
        0x8889_000A | 0x8889_000E => AudioIssue::InUse,
        // AUDCLNT_E_UNSUPPORTED_FORMAT
        0x8889_0008 => AudioIssue::Unsupported,
        // E_NOTFOUND, AUDCLNT_E_DEVICE_INVALIDATED ve diğerleri: aygıt yok
        _ => AudioIssue::Missing,
    }
}

/// Bir yakalamanın anlık durumu (seviye göstergesi ve uyarılar için).
#[derive(Debug, Default)]
pub struct CaptureStatus {
    pub issue: Option<AudioIssue>,
    /// Kullanılan aygıtın adı.
    pub device: Option<String>,
    /// Son okumadan beri en yüksek seviye (kazanç uygulanmış, gürültü kapısından önce).
    pub peak: f32,
}

fn status_lock(status: &Mutex<CaptureStatus>) -> std::sync::MutexGuard<'_, CaptureStatus> {
    status.lock().unwrap_or_else(|e| e.into_inner())
}

/// Gürültü engelleme düzeyi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denoise {
    Off,
    /// Yalnızca RNNoise: gürültü azalır, konuşma hiç kesilmez.
    Light,
    /// RNNoise + konuşma kapısı: konuşma yokken ses iyice kısılır.
    Strong,
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureSettings {
    pub gain: f32,
    pub denoise: Denoise,
    /// İki kanallı mikrofonu tek kanala indir.
    pub mono: bool,
}

#[derive(Debug, Clone, Copy)]
struct Format {
    channels: usize,
    rate: u32,
    bits: u16,
    float: bool,
    block_align: usize,
}

unsafe fn read_format(ptr: *const WAVEFORMATEX) -> Format {
    let base = unsafe { std::ptr::read_unaligned(ptr) };
    let tag = base.wFormatTag as u32;
    let float = if tag == WAVE_FORMAT_EXTENSIBLE && base.cbSize >= 22 {
        let ext = unsafe { std::ptr::read_unaligned(ptr as *const WAVEFORMATEXTENSIBLE) };
        let sub = ext.SubFormat;
        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    } else {
        tag == WAVE_FORMAT_IEEE_FLOAT
    };
    Format {
        channels: base.nChannels as usize,
        rate: base.nSamplesPerSec,
        bits: base.wBitsPerSample,
        float,
        block_align: base.nBlockAlign as usize,
    }
}

/// Çalışan bir yakalama; bırakılınca durur.
pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    status: Arc<Mutex<CaptureStatus>>,
}

impl Capture {
    /// Son okumadan beri en yüksek seviye (0–1).
    pub fn take_peak(&self) -> f32 {
        std::mem::take(&mut status_lock(&self.status).peak).min(1.0)
    }

    pub fn issue(&self) -> Option<AudioIssue> {
        status_lock(&self.status).issue
    }

    pub fn device_name(&self) -> Option<String> {
        status_lock(&self.status).device.clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Paketlerin yazılacağı yer: karıştırıcı ve iz dizini. Yoksa (mikrofon testi)
/// yalnızca seviye ölçülür.
pub type Sink = Option<(Arc<Mutex<Mixer>>, usize)>;

/// Seçilen aygıt bu kadar art arda açılamazsa varsayılana geçilir.
const PREFERRED_RETRIES: u32 = 3;
/// Mikrofondan bu kadar süre hiç ses gelmezse "sessiz" uyarısı.
/// Konuşmamak da sessizliktir: kısa tutulunca kart boşuna uyarıyordu. Köşedeki
/// bildirimin süresi ayrıca ayarlardan seçilir.
const SILENT_AFTER: Duration = Duration::from_secs(20);

/// Yakalamayı başlatır; paketler `sink`teki izine, `origin` anına göre kare
/// dizinleriyle yazılır.
pub fn start(endpoint: Endpoint, sink: Sink, origin: Ticks, settings: CaptureSettings) -> Capture {
    let stop = Arc::new(AtomicBool::new(false));
    let status = Arc::new(Mutex::new(CaptureStatus::default()));
    let (flag, shared) = (stop.clone(), status.clone());
    let thread = std::thread::Builder::new()
        .name("downkit-audio".into())
        .spawn(move || {
            let _com = Com::init();
            let _mmcss = Mmcss::register();
            let ctx = Ctx {
                sink,
                origin,
                settings,
                stop: flag,
                status: shared,
            };
            let mut failures = 0u32;
            while !ctx.stop.load(Ordering::SeqCst) {
                // Seçilen aygıt birkaç kez açılamadıysa varsayılanla sürdürülür.
                let fallback = endpoint.id().is_some() && failures >= PREFERRED_RETRIES;
                let current = if fallback {
                    endpoint.as_default()
                } else {
                    endpoint.clone()
                };
                let prefer = fallback.then(|| endpoint.id().unwrap_or_default().to_string());
                match run(&current, prefer.as_deref(), &ctx) {
                    Ok(Exit::Stopped) => break,
                    Ok(Exit::Restart) => {
                        if !fallback {
                            failures = 0;
                        }
                    }
                    Ok(Exit::PreferredBack) => failures = 0,
                    Err(e) => {
                        failures += 1;
                        let mut issue = issue_for(e.code().0);
                        if endpoint.is_microphone() && microphone_blocked() {
                            issue = AudioIssue::Blocked;
                        }
                        // Seçilen aygıt yokken varsayılan da açılamadıysa asıl sorun gösterilir.
                        status_lock(&ctx.status).issue = Some(issue);
                        sleep_unless_stopped(&ctx.stop, Duration::from_millis(500));
                    }
                }
            }
        })
        .ok();
    Capture {
        stop,
        thread,
        status,
    }
}

fn sleep_unless_stopped(stop: &AtomicBool, total: Duration) {
    let until = Instant::now() + total;
    while Instant::now() < until && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Ses iş parçacığını Windows'un çoklu ortam zamanlayıcısına kaydeder: oyun gibi
/// ağır yükte de zamanında uyanır (eskiden paketler gecikip atılabiliyordu).
struct Mmcss(Option<HANDLE>);

impl Mmcss {
    fn register() -> Mmcss {
        let mut index = 0u32;
        Mmcss(
            unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut index) }
                .ok(),
        )
    }
}

impl Drop for Mmcss {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Ctx {
    sink: Sink,
    origin: Ticks,
    settings: CaptureSettings,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<CaptureStatus>>,
}

enum Exit {
    Stopped,
    /// Aygıt değişti: hemen yeniden kurulur.
    Restart,
    /// Varsayılanla sürdürülürken seçilen aygıt geri geldi.
    PreferredBack,
}

/// İstemciyi kurar: önce olay tabanlı (paket gelince uyanır), olmazsa düz.
fn open_client(
    device: &IMMDevice,
    loopback: bool,
) -> windows::core::Result<(IAudioClient, Format, Option<Event>)> {
    let base = if loopback {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        0
    };
    let mut last = None;
    for with_event in [true, false] {
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let format_ptr = unsafe { client.GetMixFormat()? };
        let format = unsafe { read_format(format_ptr) };
        let flags = if with_event {
            base | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        } else {
            base
        };
        // 100 ms paylaşımlı arabellek.
        let init = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                1_000_000,
                0,
                format_ptr,
                None,
            )
        };
        unsafe { CoTaskMemFree(Some(format_ptr as *const _)) };
        if let Err(e) = init {
            last = Some(e);
            continue;
        }
        if !with_event {
            return Ok((client, format, None));
        }
        let Ok(handle) = (unsafe { CreateEventW(None, false, false, None) }) else {
            continue;
        };
        let event = Event(handle);
        if unsafe { client.SetEventHandle(event.0) }.is_ok() {
            return Ok((client, format, Some(event)));
        }
    }
    Err(last.unwrap_or_else(|| {
        windows::core::Error::from_hresult(windows::core::HRESULT(0x8889_0001_u32 as i32))
    }))
}

fn run(endpoint: &Endpoint, prefer: Option<&str>, ctx: &Ctx) -> windows::core::Result<Exit> {
    let enumerator = enumerator()?;
    let flow = if endpoint.is_microphone() {
        eCapture
    } else {
        eRender
    };
    let device = match endpoint.id() {
        Some(id) => unsafe { enumerator.GetDevice(&HSTRING::from(id))? },
        None => default_device(&enumerator, flow)?,
    };
    // Varsayılanı izleyen yakalama, varsayılan değişince yeniden kurulur.
    let follows_default = endpoint.id().is_none();
    let started_on = device_id(&device);

    let (client, format, event) = open_client(&device, flow == eRender)?;
    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };
    {
        let mut status = status_lock(&ctx.status);
        status.device = device_name(&device);
        status.issue = if !is_supported(format.bits, format.float) {
            Some(AudioIssue::Unsupported)
        } else if prefer.is_some() {
            Some(AudioIssue::Switched)
        } else {
            None
        };
    }

    let mut state = Drain {
        format,
        microphone: endpoint.is_microphone(),
        resampler: Resampler::new(format.rate),
        denoiser: match ctx.settings.denoise {
            Denoise::Off => None,
            Denoise::Light => Some(Denoiser::new(false)),
            Denoise::Strong => Some(Denoiser::new(true)),
        }
        .filter(|_| endpoint.is_microphone()),
        channels: MicChannels::new(ctx.settings.mono),
        stamps: StampFix::default(),
        last_sound: Instant::now(),
    };
    let mut last_check = Instant::now();
    let result = loop {
        if ctx.stop.load(Ordering::SeqCst) {
            break Ok(Exit::Stopped);
        }
        match &event {
            Some(e) => unsafe {
                // Olay gelmezse de (bazı sürücüler geri döngüde olay vermez) 10 ms'de bir bakılır.
                WaitForSingleObject(e.0, 10);
            },
            None => std::thread::sleep(Duration::from_millis(3)),
        }
        if let Err(e) = state.drain(&capture, ctx) {
            break Err(e);
        }
        if state.microphone {
            let silent = state.last_sound.elapsed() > SILENT_AFTER;
            let mut status = status_lock(&ctx.status);
            match (silent, status.issue) {
                (true, None) => {
                    status.issue = Some(if microphone_blocked() {
                        AudioIssue::Blocked
                    } else {
                        AudioIssue::Silent
                    })
                }
                (false, Some(AudioIssue::Silent | AudioIssue::Blocked)) => status.issue = None,
                _ => {}
            }
        }
        if last_check.elapsed() > Duration::from_millis(500) {
            last_check = Instant::now();
            if follows_default && default_id(&enumerator, flow) != started_on {
                break Ok(Exit::Restart);
            }
            if let Some(id) = prefer {
                if is_active(&enumerator, id) {
                    break Ok(Exit::PreferredBack);
                }
            }
        }
    };
    unsafe {
        let _ = client.Stop();
    }
    result
}

struct Drain {
    format: Format,
    microphone: bool,
    resampler: Resampler,
    denoiser: Option<Denoiser>,
    channels: MicChannels,
    stamps: StampFix,
    /// Mikrofondan son gerçek ses (sıfır olmayan örnek) gelen an.
    last_sound: Instant,
}

/// Bu seviyenin üstü "ses var" sayılır (≈ −90 dBFS): gerçek mikrofonlar hiç
/// tam sıfır vermez; susturulmuş ya da izinsiz mikrofon verir.
const SOUND_FLOOR: f32 = 3e-5;

impl Drain {
    fn drain(&mut self, capture: &IAudioCaptureClient, ctx: &Ctx) -> windows::core::Result<()> {
        let format = self.format;
        loop {
            let packet = unsafe { capture.GetNextPacketSize()? };
            if packet == 0 {
                return Ok(());
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let mut qpc = 0u64;
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))? };
            let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            let samples = if silent || data.is_null() {
                vec![0.0; frames as usize * format.channels]
            } else {
                let bytes = unsafe {
                    std::slice::from_raw_parts(data, frames as usize * format.block_align)
                };
                decode(bytes, format.bits, format.float)
            };
            unsafe { capture.ReleaseBuffer(frames)? };
            if samples.is_empty() {
                continue;
            }

            let stereo = if self.microphone {
                self.channels
                    .process(&mic_to_stereo(&samples, format.channels))
            } else {
                to_stereo(&samples, format.channels)
            };
            let out = self.resampler.process(&stereo);
            let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            if peak > SOUND_FLOOR {
                self.last_sound = Instant::now();
            }
            {
                let mut status = status_lock(&ctx.status);
                status.peak = status.peak.max(peak * ctx.settings.gain);
            }
            let Some((mixer, track)) = &ctx.sink else {
                continue;
            };
            let at = self.stamps.apply(qpc, now_ticks());
            let frame = ticks_to_frames(at - ctx.origin);
            // Gürültü engelleme 10 ms'lik kareler işler: çıktı biraz geride kalır ve
            // o kadar önceki kareye yazılır.
            let (out, frame) = match self.denoiser.as_mut() {
                Some(d) => {
                    let (clean, delay) = d.process(&out);
                    (clean, frame - delay as i64)
                }
                None => (out, frame),
            };
            if !out.is_empty() {
                if let Ok(mut m) = mixer.lock() {
                    m.push(*track, frame, &out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hata_kodlari_kullanici_sorununa_cevrilir() {
        assert_eq!(issue_for(0x8007_0005_u32 as i32), AudioIssue::Blocked);
        assert_eq!(issue_for(0x8889_000A_u32 as i32), AudioIssue::InUse);
        assert_eq!(issue_for(0x8889_0008_u32 as i32), AudioIssue::Unsupported);
        assert_eq!(issue_for(0x8007_0490_u32 as i32), AudioIssue::Missing);
    }

    #[test]
    fn secilen_aygit_varsayilana_donusebilir() {
        let mic = Endpoint::Microphone(Some("x".into()));
        assert_eq!(mic.as_default(), Endpoint::Microphone(None));
        assert_eq!(mic.id(), Some("x"));
        assert!(mic.is_microphone());
        assert!(!Endpoint::System(None).is_microphone());
    }
}
