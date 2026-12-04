//! Kayıt öncesi ses testi: Kayıt ekranı açıkken seçili mikrofon ve sistem sesi
//! yalnızca dinlenir (FFmpeg yok, dosya yok); seviye ve sorunlar arayüze
//! `recorder-monitor` olayıyla gider. Kullanıcı kayda başlamadan "sesim geliyor
//! mu" görür; eskiden gösterge yalnızca kayıt sırasında çalışıyordu.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::audio::Capture;
use super::pipeline::{audio_states, take_peaks, AudioSource, AudioState};
use super::AudioOptions;
use crate::error::AppError;

static RUNNING: Mutex<Option<Vec<(AudioSource, Capture)>>> = Mutex::new(None);
/// Her başlatma/durdurmada artar; eski yayın döngüsü kendini bırakır.
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MonitorEvent {
    levels: Vec<f32>,
    audio: Vec<AudioState>,
}

fn take() -> Option<Vec<(AudioSource, Capture)>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Yakalamaları kapatır (iş parçacıkları katılırken çalışma zamanı bloklanmasın).
pub async fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(old) = take() {
        let _ = tokio::task::spawn_blocking(move || drop(old)).await;
    }
}

/// `options` verilirse o ses ayarlarıyla dinlemeye başlar, yoksa durdurur.
#[tauri::command]
pub async fn recorder_audio_monitor(
    app: AppHandle,
    options: Option<AudioOptions>,
) -> Result<(), AppError> {
    stop().await;
    let Some(options) = options else {
        return Ok(());
    };
    let plan = options.audio_plan();
    let captures = plan.start_captures(None, 0);
    if captures.is_empty() {
        return Ok(());
    }
    let generation = GENERATION.load(Ordering::SeqCst);
    *RUNNING.lock().unwrap_or_else(|e| e.into_inner()) = Some(captures);
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if GENERATION.load(Ordering::SeqCst) != generation {
                return;
            }
            let event = {
                let guard = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
                let Some(captures) = guard.as_ref() else {
                    return;
                };
                MonitorEvent {
                    levels: take_peaks(captures),
                    audio: audio_states(captures),
                }
            };
            let _ = app.emit_to("main", "recorder-monitor", event);
        }
    });
    Ok(())
}

/// Windows ayarlarının ilgili sayfasını açar: "privacy" (mikrofon izni) ya da
/// "sound" (ses aygıtları). Sorun uyarısındaki "Düzelt" düğmesi için.
#[tauri::command]
pub fn recorder_open_sound_settings(page: String) -> Result<(), AppError> {
    let uri = match page.as_str() {
        "privacy" => "ms-settings:privacy-microphone",
        _ => "ms-settings:sound",
    };
    std::process::Command::new("explorer.exe")
        .arg(uri)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::new("Windows ayarları açılamadı.", Some(e.to_string())))
}
