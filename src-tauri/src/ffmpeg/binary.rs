use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tokio::sync::Mutex;

use crate::error::AppError;
use crate::{paths, tool_download};

fn download_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

const FFMPEG_ZIP_NAME: &str = "ffmpeg-master-latest-win64-gpl.zip";
const FFMPEG_ZIP_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip";
/// Aynı sürümün SHA-256 özet listesi: bozuk ya da değiştirilmiş indirme kabul edilmez.
const FFMPEG_SUMS_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/checksums.sha256";

/// Bu boyuttan küçük exe bozuktur (yarıda kalmış indirme, virüs programının
/// boşalttığı dosya): yeniden indirilir. Eskiden yalnızca "var mı"ya bakılıyordu.
const MIN_EXE_BYTES: u64 = 1024 * 1024;

pub(crate) fn usable(exe: &Path) -> bool {
    std::fs::metadata(exe).is_ok_and(|m| m.len() >= MIN_EXE_BYTES)
}

/// `bin_dir`'in içine ffmpeg.exe + ffprobe.exe konur; yoksa BtbN'in resmi
/// GitHub release'inden indirilip zip'ten çıkarılır. Klasörün kendisi döner
/// (yt-dlp'nin `--ffmpeg-location` argümanı bir klasör bekliyor).
pub async fn ensure_ffmpeg(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    let dir = paths::bin_dir(app)?;
    let ffmpeg_exe = dir.join("ffmpeg.exe");
    let ffprobe_exe = dir.join("ffprobe.exe");

    if usable(&ffmpeg_exe) && usable(&ffprobe_exe) {
        return Ok(dir);
    }
    // Birden çok iş aynı anda isterse FFmpeg yalnızca bir kez iner; diğerleri bekler.
    let _guard = download_lock().lock().await;
    if usable(&ffmpeg_exe) && usable(&ffprobe_exe) {
        return Ok(dir);
    }

    let failed = |detail: String| {
        AppError::coded(
            "toolDownloadFailed",
            "FFmpeg indirilemedi. İnternet bağlantınızı kontrol edin.",
            Some(detail),
        )
    };
    let zip_path = dir.join("ffmpeg-download.zip");
    // "latest" iki istek arasında yenilenmiş olabilir: özet tutmazsa bir kez daha.
    let mut verified = false;
    for _ in 0..2 {
        let actual = tool_download::fetch_to_file("ffmpeg", FFMPEG_ZIP_URL, &zip_path)
            .await
            .map_err(failed)?;
        match tool_download::fetch_small(FFMPEG_SUMS_URL).await {
            Ok(sums) => {
                match tool_download::expected_sha256(
                    &String::from_utf8_lossy(&sums),
                    FFMPEG_ZIP_NAME,
                ) {
                    Some(expected) if expected == actual => {
                        verified = true;
                        break;
                    }
                    Some(_) => continue,
                    // Liste biçimi değiştiyse indirmeyi engelleme.
                    None => {
                        verified = true;
                        break;
                    }
                }
            }
            // Özet alınamadıysa (geçici ağ) indirilen dosya kullanılır; zip
            // açılamazsa zaten hata verilir.
            Err(_) => {
                verified = true;
                break;
            }
        }
    }
    if !verified {
        let _ = tokio::fs::remove_file(&zip_path).await;
        return Err(failed("sha256 uyuşmadı".into()));
    }

    let dest = dir.clone();
    let zip = zip_path.clone();
    let result = tokio::task::spawn_blocking(move || extract_ffmpeg_binaries(&zip, &dest))
        .await
        .map_err(|e| AppError::new("FFmpeg paketi açılamadı.", Some(e.to_string())));
    let _ = tokio::fs::remove_file(&zip_path).await;
    result??;

    Ok(dir)
}

fn extract_ffmpeg_binaries(zip_path: &Path, dest_dir: &Path) -> Result<(), AppError> {
    let file = std::fs::File::open(zip_path)
        .map_err(|e| AppError::new("FFmpeg paketi açılamadı.", Some(e.to_string())))?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| AppError::new("FFmpeg paketi açılamadı.", Some(e.to_string())))?;

    let mut found = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::new("FFmpeg paketi okunamadı.", Some(e.to_string())))?;
        let name = entry.name().to_lowercase().replace('\\', "/");

        let target_name = if name.ends_with("/bin/ffmpeg.exe") {
            Some("ffmpeg.exe")
        } else if name.ends_with("/bin/ffprobe.exe") {
            Some("ffprobe.exe")
        } else {
            None
        };

        if let Some(target_name) = target_name {
            // Önce geçici dosyaya: çıkarma yarıda kalırsa bozuk bir ffmpeg.exe
            // "var" sanılıp her işte hata vermesin.
            let tmp = dest_dir.join(format!("{target_name}.tmp"));
            let mut out = std::fs::File::create(&tmp)
                .map_err(|e| AppError::new("FFmpeg diske yazılamadı.", Some(e.to_string())))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| AppError::new("FFmpeg diske yazılamadı.", Some(e.to_string())))?;
            drop(out);
            std::fs::rename(&tmp, dest_dir.join(target_name))
                .map_err(|e| AppError::new("FFmpeg diske yazılamadı.", Some(e.to_string())))?;
            found += 1;
        }
    }

    if found < 2 {
        return Err(AppError::new(
            "FFmpeg paketinin içinden gerekli dosyalar bulunamadı.",
            None,
        ));
    }

    Ok(())
}
