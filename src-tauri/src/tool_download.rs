//! FFmpeg'in ilk indirmesi: parça parça indirilir ve ilerleme
//! `tool-download` olayıyla arayüze bildirilir (ilk açılışta ~245 MB; ilerleme
//! görünmezse program donmuş sanılıyordu).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

static APP: OnceLock<AppHandle> = OnceLock::new();
const EMIT_INTERVAL: Duration = Duration::from_millis(250);

/// Uygulama açılırken bir kez çağrılır; testlerde çağrılmaz (olay yayınlanmaz).
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolProgress {
    /// "ffmpeg"
    tool: &'static str,
    downloaded: u64,
    total: Option<u64>,
    /// "downloading" | "done" | "failed"
    state: &'static str,
}

fn emit(progress: ToolProgress) {
    if let Some(app) = APP.get() {
        let _ = app.emit("tool-download", progress);
    }
}

/// Paylaşılan HTTP istemcisi: bağlantı ve okuma zaman aşımları var. Eskiden
/// zaman aşımı yoktu; takılan bir bağlantıda (otel/okul ağı, sessizce paket
/// düşüren güvenlik duvarı) indirme sonsuza dek "indiriliyor"da kalıyordu.
pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .user_agent(concat!("DownKit/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default()
    })
}

/// Geçici ağ hatalarında kaç kez denenir.
const ATTEMPTS: u32 = 3;

async fn retry<T, F, Fut>(mut attempt: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let mut last = String::new();
    for i in 0..ATTEMPTS {
        match attempt().await {
            Ok(v) => return Ok(v),
            // 404 gibi kalıcı hatalar yeniden denenmez.
            Err(e) if e.starts_with("HTTP 4") => return Err(e),
            Err(e) => last = e,
        }
        if i + 1 < ATTEMPTS {
            tokio::time::sleep(Duration::from_secs(2 * (i as u64 + 1))).await;
        }
    }
    Err(last)
}

/// Küçük bir dosyayı (özet listesi gibi) ilerleme yayınlamadan indirir.
pub async fn fetch_small(url: &str) -> Result<Vec<u8>, String> {
    retry(|| async {
        let response = client().get(url).send().await.map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("HTTP {} — {url}", response.status()));
        }
        response
            .bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| e.to_string())
    })
    .await
}

/// `url`'yi indirir; indirdikçe ilerleme yayınlar. Hata metni ayrıntı içindir.
pub async fn fetch(tool: &'static str, url: &str) -> Result<Vec<u8>, String> {
    let result = retry(|| fetch_inner(tool, url)).await;
    if result.is_err() {
        emit(ToolProgress {
            tool,
            downloaded: 0,
            total: None,
            state: "failed",
        });
    }
    result
}

/// Büyük dosyayı belleğe almadan diske indirir (`dest`'in yanına `.part`, bitince
/// taşınır) ve SHA-256 özetini döner. Eskiden 250–500 MB'lık dosyalar bellekte
/// tutuluyordu.
pub async fn fetch_to_file(
    tool: &'static str,
    url: &str,
    dest: &std::path::Path,
) -> Result<String, String> {
    let result = retry(|| fetch_file_inner(tool, url, dest)).await;
    if result.is_err() {
        emit(ToolProgress {
            tool,
            downloaded: 0,
            total: None,
            state: "failed",
        });
    }
    result
}

async fn fetch_file_inner(
    tool: &'static str,
    url: &str,
    dest: &std::path::Path,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncWriteExt;
    let response = client().get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {} — {url}", response.status()));
    }
    let total = response.content_length();
    let part = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&part)
        .await
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut stream = response.bytes_stream();
    let mut last = Instant::now() - EMIT_INTERVAL;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        if last.elapsed() >= EMIT_INTERVAL {
            last = Instant::now();
            emit(ToolProgress {
                tool,
                downloaded,
                total,
                state: "downloading",
            });
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    if total.is_some_and(|t| t != downloaded) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!("eksik indirme: {downloaded}/{total:?} bayt"));
    }
    tokio::fs::rename(&part, dest)
        .await
        .map_err(|e| e.to_string())?;
    emit(ToolProgress {
        tool,
        downloaded,
        total,
        state: "done",
    });
    Ok(hex(&hasher.finalize()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// "özet  dosya" satırlarından (sha256sum biçimi) `file` için beklenen özet.
pub fn expected_sha256(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name.eq_ignore_ascii_case(file)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
    })
}

async fn fetch_inner(tool: &'static str, url: &str) -> Result<Vec<u8>, String> {
    let response = client().get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {} — {url}", response.status()));
    }
    let total = response.content_length();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0).min(64 * 1024 * 1024) as usize);
    let mut stream = response.bytes_stream();
    let mut last = Instant::now() - EMIT_INTERVAL;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        bytes.extend_from_slice(&chunk);
        if last.elapsed() >= EMIT_INTERVAL {
            last = Instant::now();
            emit(ToolProgress {
                tool,
                downloaded: bytes.len() as u64,
                total,
                state: "downloading",
            });
        }
    }
    emit(ToolProgress {
        tool,
        downloaded: bytes.len() as u64,
        total,
        state: "done",
    });
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ozet_listesinden_dosyanin_ozeti_bulunur() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  other.zip\n{b} *yt-dlp.exe\n");
        assert_eq!(expected_sha256(&sums, "yt-dlp.exe"), Some("b".repeat(64)));
        assert_eq!(expected_sha256(&sums, "other.zip"), Some(a));
        assert_eq!(expected_sha256(&sums, "none"), None);
        assert_eq!(expected_sha256("kısa  x", "x"), None);
    }

    #[test]
    fn ozet_hesabi() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
