//! Tek tıkla güncelleme: yeni sürümün dosyası GitHub Releases'ten indirilir,
//! aynı sürümün SHA256SUMS.txt listesiyle doğrulanır (tutmazsa ya da liste
//! yoksa hiçbir şey çalıştırılmaz), program kapanınca kurulup yeniden açılır.
//!
//! - Kurulu program (yanında uninstall.exe var): kurulum dosyası sessiz
//!   (`/S`) çalıştırılır, bitince program açılır.
//! - Kurulumsuz exe: yeni exe eskisinin yerine konur ve açılır. Klasöre
//!   yazılamıyorsa (ör. Program Files) kullanıcı sürüm sayfasına yönlendirilir.
//!
//! Değişimi küçük bir toplu iş dosyası yapar: çalışan exe kendi üzerine
//! yazılamadığı için program kapandıktan sonra çalışmalıdır.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::AppHandle;

use crate::error::AppError;
use crate::{paths, tool_download};

const REPO: &str = "https://github.com/Aderimo/downkit/releases/download";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Program bir iş nesnesinin içinde başlatıldıysa (bazı başlatıcılar) betik
/// onunla birlikte kapanmasın.
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Bu kopya nasıl güncellenir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallKind {
    /// Kurulumla yüklenmiş (yanında uninstall.exe).
    Installed,
    /// Kurulumsuz exe, klasörüne yazılabiliyor.
    Portable,
    /// Kendiliğinden güncellenemez (geliştirme kopyası ya da yazılamayan klasör):
    /// kullanıcı sürüm sayfasına yönlendirilir.
    Manual,
}

fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".downkit-yazma-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

pub fn install_kind() -> InstallKind {
    if cfg!(debug_assertions) {
        return InstallKind::Manual;
    }
    let Some(exe) = current_exe() else {
        return InstallKind::Manual;
    };
    let Some(dir) = exe.parent() else {
        return InstallKind::Manual;
    };
    if dir.join("uninstall.exe").is_file() {
        InstallKind::Installed
    } else if writable(dir) {
        InstallKind::Portable
    } else {
        InstallKind::Manual
    }
}

/// "1.2.3" biçiminde mi (adres ve dosya adına girer; başka bir şey kabul edilmez).
pub fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 4 && p.chars().all(|c| c.is_ascii_digit()))
}

/// Sürümün yüklenecek dosyasının adı (paketle.ps1'in ürettiği adlar).
pub fn asset_name(version: &str, kind: InstallKind) -> String {
    match kind {
        InstallKind::Installed => format!("DownKit-{version}-kurulum.exe"),
        _ => format!("DownKit-{version}.exe"),
    }
}

/// Program kapandıktan sonra değişimi yapan toplu iş dosyası.
pub fn swap_script(pid: u32, kind: InstallKind, new_file: &Path, exe: &Path) -> String {
    let new_file = new_file.display();
    let exe = exe.display();
    let step = match kind {
        InstallKind::Installed => format!("start \"\" /wait \"{new_file}\" /S\r\n"),
        _ => format!(
            "set n=0\r\n:move\r\nmove /y \"{new_file}\" \"{exe}\" >nul 2>nul\r\nif errorlevel 1 (\r\n  set /a n+=1\r\n  if %n% lss 20 (timeout /t 1 /nobreak >nul & goto move)\r\n)\r\n"
        ),
    };
    format!(
        "@echo off\r\nchcp 65001 >nul\r\n:wait\r\ntasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\nif not errorlevel 1 (timeout /t 1 /nobreak >nul & goto wait)\r\n{step}start \"\" \"{exe}\"\r\n(goto) 2>nul & del \"%~f0\"\r\n"
    )
}

#[tauri::command]
pub async fn app_update_kind() -> InstallKind {
    install_kind()
}

/// Yeni sürümü indirir, doğrular ve kapanınca kurulacak şekilde hazırlar;
/// başarılıysa program kapanır (kayıt sürüyorsa kapanışta düzgün kaydedilir).
#[tauri::command]
pub async fn app_update_install(app: AppHandle, version: String) -> Result<(), AppError> {
    let version = version.trim().trim_start_matches(['v', 'V']).to_string();
    if !valid_version(&version) {
        return Err(AppError::new("Güncelleme bulunamadı.", Some(version)));
    }
    let kind = install_kind();
    if kind == InstallKind::Manual {
        return Err(AppError::coded(
            "updateManual",
            "Bu kopya kendiliğinden güncellenemiyor; sürüm sayfasından indir.",
            None,
        ));
    }
    let exe = current_exe().ok_or_else(|| AppError::new("Güncelleme kurulamadı.", None))?;
    let name = asset_name(&version, kind);
    let failed = |detail: String| {
        AppError::coded(
            "updateFailed",
            "Güncelleme indirilemedi. İnternet bağlantını kontrol et.",
            Some(detail),
        )
    };
    // Önce özet listesi: yoksa indirilen dosya çalıştırılmaz.
    let sums = tool_download::fetch_small(&format!("{REPO}/v{version}/SHA256SUMS.txt"))
        .await
        .map_err(failed)?;
    let expected = tool_download::expected_sha256(&String::from_utf8_lossy(&sums), &name)
        .ok_or_else(|| failed(format!("{name} özet listesinde yok")))?;
    let dir = paths::cache_dir(&app, "update")?;
    let file = dir.join(&name);
    let actual =
        tool_download::fetch_to_file("update", &format!("{REPO}/v{version}/{name}"), &file)
            .await
            .map_err(failed)?;
    if actual != expected {
        let _ = tokio::fs::remove_file(&file).await;
        return Err(failed("sha256 uyuşmadı".into()));
    }
    let script = dir.join("guncelle.cmd");
    tokio::fs::write(&script, swap_script(std::process::id(), kind, &file, &exe))
        .await
        .map_err(|e| AppError::new("Güncelleme kurulamadı.", Some(e.to_string())))?;
    let spawn = |flags: u32| {
        std::process::Command::new("cmd")
            .arg("/c")
            .arg(&script)
            .creation_flags(flags)
            .spawn()
    };
    spawn(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| spawn(CREATE_NO_WINDOW))
        .map_err(|e| AppError::new("Güncelleme kurulamadı.", Some(e.to_string())))?;
    // Kapanış olayı kaydı düzgün kapatır; ardından toplu iş dosyası devralır.
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surum_ve_dosya_adi() {
        assert!(valid_version("0.5.0"));
        assert!(valid_version("10.20.300"));
        assert!(!valid_version("0.5"));
        assert!(!valid_version("0.5.0/../x"));
        assert!(!valid_version("0.5.0-beta"));
        assert_eq!(
            asset_name("0.5.0", InstallKind::Installed),
            "DownKit-0.5.0-kurulum.exe"
        );
        assert_eq!(
            asset_name("0.5.0", InstallKind::Portable),
            "DownKit-0.5.0.exe"
        );
    }

    #[test]
    fn degisim_betigi_kapanmayi_bekler_sonra_kurar_ve_acar() {
        let s = swap_script(
            42,
            InstallKind::Installed,
            Path::new(r"C:\t\DownKit-0.5.0-kurulum.exe"),
            Path::new(r"C:\U\DownKit\downkit.exe"),
        );
        let wait = s.find("PID eq 42").unwrap();
        let install = s
            .find(r#"/wait "C:\t\DownKit-0.5.0-kurulum.exe" /S"#)
            .unwrap();
        let start = s.find(r#"start "" "C:\U\DownKit\downkit.exe""#).unwrap();
        assert!(wait < install && install < start);
        let p = swap_script(
            7,
            InstallKind::Portable,
            Path::new(r"C:\t\DownKit-0.5.0.exe"),
            Path::new(r"D:\Araclar\DownKit.exe"),
        );
        assert!(p.contains(r#"move /y "C:\t\DownKit-0.5.0.exe" "D:\Araclar\DownKit.exe""#));
    }
}
