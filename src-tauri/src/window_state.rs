//! Ana pencerenin boyutu ve konumu: kapanırken kaydedilir, açılırken geri konur.
//! Kayıt yoksa ya da kaydedilen yer artık hiçbir ekrana düşmüyorsa (ekran
//! çıkarıldı) pencere bulunduğu ekranın çalışma alanına sığdırılıp ortalanır.
//! Eskiden pencere her zaman 1440×900 açılıyor ve 1100×700'den küçülemiyordu;
//! %150 ölçekli dizüstülerde ekrandan taşıyordu.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

const FILE: &str = "window.json";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Saved {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

fn path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join(FILE))
}

/// Dikdörtgenin en az 120×80'lik bir kısmı ekranlardan birinde mi.
fn visible_on(rect: (i32, i32, u32, u32), monitors: &[(i32, i32, u32, u32)]) -> bool {
    let (x, y, w, h) = rect;
    monitors.iter().any(|&(mx, my, mw, mh)| {
        let left = x.max(mx);
        let top = y.max(my);
        let right = (x + w as i32).min(mx + mw as i32);
        let bottom = (y + h as i32).min(my + mh as i32);
        right - left >= 120 && bottom - top >= 80
    })
}

/// Pencere boyutunu çalışma alanına sığdırır (en çok %92'si).
fn fit(size: (u32, u32), area: (u32, u32)) -> (u32, u32) {
    let max_w = (area.0 as f64 * 0.92) as u32;
    let max_h = (area.1 as f64 * 0.92) as u32;
    (size.0.min(max_w), size.1.min(max_h))
}

pub fn restore(window: &WebviewWindow) {
    let app = window.app_handle();
    let monitors: Vec<(i32, i32, u32, u32)> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let a = m.work_area();
            (a.position.x, a.position.y, a.size.width, a.size.height)
        })
        .collect();
    let saved = path(app)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
    if let Some(s) = saved {
        if s.width >= 400 && s.height >= 300 && visible_on((s.x, s.y, s.width, s.height), &monitors)
        {
            let _ = window.set_size(PhysicalSize::new(s.width, s.height));
            let _ = window.set_position(PhysicalPosition::new(s.x, s.y));
            if s.maximized {
                let _ = window.maximize();
            }
            return;
        }
    }
    // İlk açılış: bulunduğu ekrana sığdır ve ortala.
    if let (Ok(Some(monitor)), Ok(size)) = (window.current_monitor(), window.outer_size()) {
        let area = monitor.work_area();
        let (w, h) = fit(
            (size.width, size.height),
            (area.size.width, area.size.height),
        );
        if (w, h) != (size.width, size.height) {
            let _ = window.set_size(PhysicalSize::new(w, h));
        }
        let _ = window.center();
    }
}

/// Konum/boyut değiştikçe çağrılır; diske en çok yarım saniyede bir yazılır.
pub fn save(window: &WebviewWindow, force: bool) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if !force && last.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return;
        }
        *last = Some(Instant::now());
    }
    // Simge durumundaki pencerenin konumu (-32000) kaydedilmez.
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let previous = path(window.app_handle())
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
    let saved = if maximized {
        // Ekranı kaplarken boyutu değil, önceki normal boyutu korunur.
        match previous {
            Some(p) => Saved {
                maximized: true,
                ..p
            },
            None => return,
        }
    } else {
        let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) else {
            return;
        };
        Saved {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized: false,
        }
    };
    if let (Some(p), Ok(bytes)) = (path(window.app_handle()), serde_json::to_vec(&saved)) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ekrandan_tasan_pencere_sigdirilir() {
        // 1366×768 %125 ölçek ≈ 1093×614 mantıksal; fiziksel çalışma alanı 1366×728.
        assert_eq!(fit((1440, 900), (1366, 728)), (1256, 669));
        assert_eq!(fit((1000, 600), (2560, 1400)), (1000, 600));
    }

    #[test]
    fn cikarilan_ekrandaki_konum_kullanilmaz() {
        let monitors = [(0, 0, 1920, 1040)];
        assert!(visible_on((100, 100, 800, 600), &monitors));
        assert!(!visible_on((2000, 100, 800, 600), &monitors));
        assert!(!visible_on((1900, 100, 800, 600), &monitors));
    }
}
