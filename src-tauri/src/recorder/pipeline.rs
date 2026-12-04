//! Tek bir kayıt süreci: FFmpeg ekranı yakalayıp kodlar, ses Rust'taki
//! karıştırıcıdan adlandırılmış boru (named pipe) ile gelir. Durdurma FFmpeg'e
//! `q` yazılarak yapılır ki dosya düzgün kapansın.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::process::{ChildStdin, Command};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use super::audio::{self, now_ticks, AudioIssue, Capture, CaptureSettings, Denoise, Endpoint};
use super::mixer::{self, ticks_to_frames, Mixer, Ticks};
use super::sources::redraw_window;
use crate::jobs;

/// Paketlerin yakalanıp karıştırıcıya ulaşması için beklenen süre (100 ns).
/// Bu kadar geriden yazılır ki geç gelen paket sessizliğe dönüşmesin.
/// 200 ms: USB, Bluetooth ve sanal mikrofonlar paketleri 100 ms'yi aşan
/// gecikmeyle verebiliyor; 80 ms'lik eski pay bu paketleri attırıp mikrofonu
/// sessiz bırakıyordu. Bu pay yalnızca yazma zamanını geciktirir, ses ile
/// görüntünün hizasını değiştirmez.
const MARGIN: Ticks = 2_000_000;
/// Sesin görüntüye göre öne alınması (100 ns). Ölçüm (her saniye beyaz yanıp
/// bip çalan pencere, 6 olay): ekran yakalamada ses 14–24 ms, pencere
/// yakalamada 39–55 ms sonra (tarayıcının ~48 ms ses gecikmesi dahil). İkisi
/// de fark edilme eşiğinin altında; düzeltme gerekmedi.
pub const AUDIO_LEAD: Ticks = 0;

#[derive(Debug, Clone, Default)]
pub struct AudioPlan {
    /// Sistem sesi: çıkış aygıtı (yoksa varsayılan) ve kazancı (1 = olduğu gibi).
    pub system: Option<(Option<String>, f32)>,
    /// Mikrofon: aygıt (yoksa varsayılan) ve yakalama ayarları.
    pub microphone: Option<(Option<String>, CaptureSettings)>,
    /// Mikrofon ayrıca kendi ses izine de yazılsın.
    pub separate_mic: bool,
}

impl AudioPlan {
    fn is_empty(&self) -> bool {
        self.system.is_none() && self.microphone.is_none()
    }

    /// Yakalamaları başlatır (sistem sesi, mikrofon sırasıyla). `mixer` yoksa
    /// yalnızca seviye ölçülür (kayıt öncesi mikrofon testi).
    pub fn start_captures(
        &self,
        mixer: Option<&Arc<Mutex<Mixer>>>,
        origin: Ticks,
    ) -> Vec<(AudioSource, Capture)> {
        let mut captures = Vec::new();
        let add = |m: &Arc<Mutex<Mixer>>, gain: f32| {
            m.lock().unwrap_or_else(|e| e.into_inner()).add_track(gain)
        };
        if let Some((device, gain)) = self.system.clone() {
            let sink = mixer.map(|m| (m.clone(), add(m, gain)));
            let settings = CaptureSettings {
                gain,
                denoise: Denoise::Off,
                mono: false,
            };
            captures.push((
                AudioSource::System,
                audio::start(Endpoint::System(device), sink, origin, settings),
            ));
        }
        if let Some((device, settings)) = self.microphone.clone() {
            let sink = mixer.map(|m| {
                let track = add(m, settings.gain);
                if self.separate_mic {
                    m.lock().unwrap_or_else(|e| e.into_inner()).isolate(track);
                }
                (m.clone(), track)
            });
            captures.push((
                AudioSource::Microphone,
                audio::start(Endpoint::Microphone(device), sink, origin, settings),
            ));
        }
        captures
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioSource {
    System,
    Microphone,
}

/// Bir ses kaynağının durumu: kullanılan aygıt ve varsa sorun.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioState {
    pub source: AudioSource,
    pub device: Option<String>,
    pub issue: Option<AudioIssue>,
}

pub fn audio_states(captures: &[(AudioSource, Capture)]) -> Vec<AudioState> {
    captures
        .iter()
        .map(|(source, c)| AudioState {
            source: *source,
            device: c.device_name(),
            issue: c.issue(),
        })
        .collect()
}

pub fn take_peaks(captures: &[(AudioSource, Capture)]) -> Vec<f32> {
    captures.iter().map(|(_, c)| c.take_peak()).collect()
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Kaydedilen süre.
    pub seconds: f64,
    pub bytes: u64,
}

pub struct Pipeline {
    stdin: Option<ChildStdin>,
    exited: watch::Receiver<Option<bool>>,
    kill: Option<oneshot::Sender<()>>,
    audio_stop: Arc<AtomicBool>,
    writer: Option<tokio::task::JoinHandle<()>>,
    captures: Vec<(AudioSource, Capture)>,
    /// Karıştırıcı ve mikrofon izi: kayıt sürerken mikrofonu susturmak için.
    mixer: Option<Arc<Mutex<Mixer>>>,
    mic_track: Option<usize>,
    pub progress: Arc<Mutex<Progress>>,
    stderr: Arc<Mutex<String>>,
}

impl Pipeline {
    /// `build` boru adını (ses varsa) alıp FFmpeg argümanlarını döndürür.
    /// `nudge`: pencere yakalamasında pencerenin tutamacı; kare akışı durursa
    /// pencereye yeniden çizim isteği gönderilir.
    pub async fn start(
        ffmpeg: &Path,
        build: impl FnOnce(Option<&str>) -> Vec<String>,
        audio_plan: AudioPlan,
        nudge: Option<u64>,
    ) -> Result<Pipeline, String> {
        let origin = now_ticks();
        let mixer = (!audio_plan.is_empty()).then(|| Arc::new(Mutex::new(Mixer::default())));
        let captures = audio_plan.start_captures(mixer.as_ref(), origin);
        // Mikrofon izi sistem sesinden sonra eklenir.
        let mic_track = audio_plan
            .microphone
            .as_ref()
            .map(|_| usize::from(audio_plan.system.is_some()));

        let pipe_name = format!(r"\\.\pipe\downkit-rec-{}", Uuid::new_v4().simple());
        let server = match &mixer {
            Some(_) => Some(
                ServerOptions::new()
                    .first_pipe_instance(true)
                    .access_inbound(false)
                    .out_buffer_size(1 << 16)
                    .create(&pipe_name)
                    .map_err(|e| format!("Ses borusu açılamadı: {e}"))?,
            ),
            None => None,
        };

        let args = build(server.as_ref().map(|_| pipe_name.as_str()));
        let mut command = Command::new(ffmpeg);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        jobs::hide_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("FFmpeg başlatılamadı: {e}"))?;
        if let Some(pid) = child.id() {
            crate::process_guard::attach(pid);
        }
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout piped");
        let stderr_pipe = child.stderr.take().expect("stderr piped");

        let progress = Arc::new(Mutex::new(Progress::default()));
        let progress_task = progress.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            while let Some(line) = jobs::read_line_lossy(&mut reader, &mut buf).await {
                let Some((key, value)) = line.trim().split_once('=') else {
                    continue;
                };
                let mut p = progress_task.lock().unwrap_or_else(|e| e.into_inner());
                match key {
                    "out_time_us" => {
                        if let Ok(us) = value.parse::<i64>() {
                            p.seconds = us.max(0) as f64 / 1_000_000.0;
                        }
                    }
                    "total_size" => {
                        if let Ok(bytes) = value.parse::<u64>() {
                            p.bytes = bytes;
                        }
                    }
                    _ => {}
                }
            }
        });

        let stderr = Arc::new(Mutex::new(String::new()));
        let stderr_task = stderr.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr_pipe);
            let mut buf = Vec::new();
            while let Some(line) = jobs::read_line_lossy(&mut reader, &mut buf).await {
                jobs::push_tail(
                    &mut stderr_task.lock().unwrap_or_else(|e| e.into_inner()),
                    &line,
                );
            }
        });

        let (exit_tx, exited) = watch::channel(None);
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let success = tokio::select! {
                status = child.wait() => status.map(|s| s.success()).unwrap_or(false),
                _ = kill_rx => {
                    let _ = child.kill().await;
                    false
                }
            };
            let _ = exit_tx.send(Some(success));
        });

        if let Some(hwnd) = nudge {
            let (progress, mut exited) = (progress.clone(), exited.clone());
            tokio::spawn(async move {
                let mut last = -1.0;
                let mut stale = 0;
                loop {
                    tokio::select! {
                        _ = exited.wait_for(Option::is_some) => return,
                        _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                    }
                    let now = progress.lock().unwrap_or_else(|e| e.into_inner()).seconds;
                    stale = if now > last { 0 } else { stale + 1 };
                    last = now;
                    // Başlangıçta sık, sonra kare akışı 1 sn durduğunda.
                    if now <= 0.0 || stale >= 4 {
                        redraw_window(hwnd);
                        stale = 0;
                    }
                }
            });
        }

        let audio_stop = Arc::new(AtomicBool::new(false));
        let writer = match (server, &mixer) {
            (Some(server), Some(mixer)) => {
                let (mixer, stop) = (mixer.clone(), audio_stop.clone());
                Some(tokio::spawn(async move {
                    write_audio(server, mixer, origin, stop).await;
                }))
            }
            _ => None,
        };

        Ok(Pipeline {
            stdin,
            exited,
            kill: Some(kill_tx),
            audio_stop,
            writer,
            captures,
            mixer: mixer.clone(),
            mic_track,
            progress,
            stderr,
        })
    }

    /// Süreç kendiliğinden bittiyse (hata ya da ekran erişimi kesildi) sonucu.
    pub fn exit_status(&self) -> Option<bool> {
        *self.exited.borrow()
    }

    pub fn stderr_tail(&self) -> String {
        self.stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Kaynakların son seviyeleri (0–1): sistem sesi, mikrofon sırasıyla.
    /// Gürültü kapısından önce ölçülür: kapı kısarken de gösterge konuşmayı gösterir.
    pub fn take_levels(&self) -> Vec<f32> {
        take_peaks(&self.captures)
    }

    /// Mikrofonu susturur / açar (dosyaya sessizlik yazılır, iz bozulmaz).
    pub fn set_mic_muted(&self, muted: bool) {
        if let (Some(mixer), Some(track)) = (&self.mixer, self.mic_track) {
            mixer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_muted(track, muted);
        }
    }

    /// Ses kaynaklarının durumu (kullanılan aygıt, sorun).
    pub fn audio_states(&self) -> Vec<AudioState> {
        audio_states(&self.captures)
    }

    /// Düzgün durdurur: FFmpeg dosyayı kapatır. Başarılıysa Ok.
    pub async fn stop(mut self) -> Result<(), String> {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"q").await;
            let _ = stdin.flush().await;
        }
        let mut exited = self.exited.clone();
        let finished =
            tokio::time::timeout(Duration::from_secs(15), exited.wait_for(Option::is_some))
                .await
                .is_ok();
        if !finished {
            if let Some(kill) = self.kill.take() {
                let _ = kill.send(());
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), exited.wait_for(Option::is_some))
                .await;
        }
        let success = self.exit_status() == Some(true);
        let tail = self.stderr_tail();
        self.shutdown_audio().await;
        if success {
            Ok(())
        } else {
            Err(tail)
        }
    }

    /// Kendiliğinden bitmiş sürecin kalıntılarını (ses yakalama) kapatır.
    pub async fn dispose(mut self) {
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
        self.shutdown_audio().await;
    }

    async fn shutdown_audio(&mut self) {
        self.audio_stop.store(true, Ordering::SeqCst);
        if let Some(writer) = self.writer.take() {
            writer.abort();
        }
        let captures = std::mem::take(&mut self.captures);
        // Yakalama iş parçacıkları katılırken çalışma zamanı bloklanmasın.
        let _ = tokio::task::spawn_blocking(move || drop(captures)).await;
    }
}

/// FFmpeg boruya bağlanınca karışımı gerçek zamanlı yazar. Her 10 ms'de saatin
/// gösterdiği ana kadar (paket gecikmesi payı bırakılarak) örnek üretilir.
async fn write_audio(
    mut server: tokio::net::windows::named_pipe::NamedPipeServer,
    mixer: Arc<Mutex<Mixer>>,
    origin: Ticks,
    stop: Arc<AtomicBool>,
) {
    let connected = tokio::time::timeout(Duration::from_secs(30), server.connect()).await;
    if !matches!(connected, Ok(Ok(()))) {
        return;
    }
    // Sesin ilk örneği bu ana denk gelir; yazmaya ise MARGIN kadar sonra başlanır.
    let start = now_ticks() - AUDIO_LEAD;
    mixer
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_start(ticks_to_frames(start - origin));
    let mut interval = tokio::time::interval(Duration::from_millis(10));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let until = ticks_to_frames(now_ticks() - origin - MARGIN);
        let bytes = {
            let pcm = mixer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .render(until);
            mixer::to_bytes(&pcm)
        };
        if bytes.is_empty() {
            continue;
        }
        if server.write_all(&bytes).await.is_err() {
            break;
        }
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Yakalama + kodlayıcıyı tek karelik bir denemeyle sınar.
pub async fn probe(ffmpeg: &Path, args: Vec<String>, nudge: Option<u64>) -> bool {
    let mut command = Command::new(ffmpeg);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    jobs::hide_console(&mut command);
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let wait = async {
        loop {
            tokio::select! {
                status = child.wait() => return status.map(|s| s.success()).unwrap_or(false),
                _ = tokio::time::sleep(Duration::from_millis(300)) => {
                    if let Some(hwnd) = nudge {
                        redraw_window(hwnd);
                    }
                }
            }
        }
    };
    // 5 sn: çalışan bir kodlayıcı ilk kareyi 1-2 sn içinde verir; eskiden 15 sn
    // beklenip dört kodlayıcı sırayla denenince ilk kayıt bir dakikaya kadar gecikiyordu.
    tokio::time::timeout(PROBE_TIMEOUT, wait)
        .await
        .unwrap_or(false)
}

/// Kısa bir FFmpeg işi (aktarma, birleştirme, küçük resim). Hata metnini döner.
pub async fn run_ffmpeg(ffmpeg: &Path, args: Vec<String>) -> Result<(), String> {
    let mut command = Command::new(ffmpeg);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    jobs::hide_console(&mut command);
    let output = command
        .output()
        .await
        .map_err(|e| format!("FFmpeg başlatılamadı: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}
