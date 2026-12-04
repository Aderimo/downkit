use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tokio::process::Command;
use tokio::sync::Mutex;

use crate::error::AppError;
use crate::{paths, tool_download};

const YTDLP_DOWNLOAD_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
/// Aynı sürümün resmi SHA-256 özet listesi.
const YTDLP_SUMS_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn download_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// yt-dlp.exe'nin yerel kopyasını döner; yoksa resmi GitHub release'inden indirir.
/// Küçük installer + her zaman güncel araç tercihi için bkz. proje planı.
pub async fn ensure_ytdlp(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    let exe = paths::bin_dir(app)?.join("yt-dlp.exe");
    if crate::ffmpeg::binary::usable(&exe) {
        return Ok(exe);
    }
    // Analiz ve indirme aynı anda istese de dosya bir kez indirilsin. Boş ya da
    // yarım dosya (virüs programı boşalttı) da yeniden indirilir.
    let _guard = download_lock().lock().await;
    if !crate::ffmpeg::binary::usable(&exe) {
        download_ytdlp(&exe).await?;
    }
    Ok(exe)
}

/// Ayarlar'daki "Şimdi güncelle" ve açılıştaki otomatik kontrol için.
/// yt-dlp'nin kendi `-U` güncelleyicisi yeni sürüm yoksa hiçbir şey indirmez ve
/// indirdiğini imzayla doğrular. Bozuk bir kopya `-U` çalıştıramazsa baştan indirilir.
pub async fn update_ytdlp(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    let exe = ensure_ytdlp(app).await?;
    let _guard = download_lock().lock().await;

    let mut command = Command::new(&exe);
    command
        .arg("-U")
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true);
    // Zaman aşımı: takılan güncelleme (yavaş ağ) işleri sonsuza dek bekletmesin.
    match tokio::time::timeout(std::time::Duration::from_secs(90), command.output()).await {
        Ok(Ok(output)) if output.status.success() => Ok(exe),
        // Güncelleme yapılamadı ama kopya çalışıyorsa (GitHub sınırı, dosya o an
        // kullanımda) eski sürümle devam edilir; baştan indirmek gereksiz.
        _ if runs(&exe).await => Err(AppError::coded(
            "toolDownloadFailed",
            "yt-dlp güncellenemedi; mevcut sürümle devam ediliyor.",
            None,
        )),
        _ => {
            download_ytdlp(&exe).await?;
            Ok(exe)
        }
    }
}

/// Kopya çalışıyor mu (`--version` yanıt veriyor).
async fn runs(exe: &Path) -> bool {
    let mut command = Command::new(exe);
    command
        .arg("--version")
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true);
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(20), command.output()).await,
        Ok(Ok(o)) if o.status.success()
    )
}

fn download_error(detail: String) -> AppError {
    AppError::coded(
        "toolDownloadFailed",
        "yt-dlp indirilemedi. İnternet bağlantınızı kontrol edin.",
        Some(detail),
    )
}

async fn download_ytdlp(exe: &Path) -> Result<(), AppError> {
    let bytes = tool_download::fetch("yt-dlp", YTDLP_DOWNLOAD_URL)
        .await
        .map_err(download_error)?;
    // Resmi özet listesiyle doğrulanır; liste alınamazsa (geçici ağ) dosya kullanılır.
    if let Ok(sums) = tool_download::fetch_small(YTDLP_SUMS_URL).await {
        if let Some(expected) =
            tool_download::expected_sha256(&String::from_utf8_lossy(&sums), "yt-dlp.exe")
        {
            let actual = tool_download::sha256_hex(&bytes);
            if actual != expected {
                return Err(download_error(format!(
                    "sha256 uyuşmadı: beklenen {expected}, gelen {actual}"
                )));
            }
        }
    }

    // Önce geçici dosyaya yazılıp sonra taşınır: indirme yarıda kesilirse bozuk
    // bir yt-dlp.exe "var" sanılıp her analizde hata vermesin.
    let tmp = exe.with_extension("exe.tmp");
    tokio::fs::write(&tmp, &bytes).await.map_err(|e| {
        AppError::coded(
            "toolDownloadFailed",
            "yt-dlp diske yazılamadı.",
            Some(e.to_string()),
        )
    })?;
    tokio::fs::rename(&tmp, exe).await.map_err(|e| {
        AppError::coded(
            "toolDownloadFailed",
            "yt-dlp diske yazılamadı.",
            Some(e.to_string()),
        )
    })?;
    Ok(())
}
