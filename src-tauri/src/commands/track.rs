//! İşaretlenen kutuyu takip: kullanıcının videoda çizdiği bölge her karede
//! aranır (normalize çapraz korelasyon, önceki yerin çevresinde) ve bölgenin
//! merkezinin yolu döner. Yakınlaştırma bu yolu izler (nesneyi takip eden kamera).
//! Model ya da ağ yok: küçük gri kareler üzerinde saf hesap, birkaç saniye sürer.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use tauri::AppHandle;

use super::face::frame_args;
use crate::error::AppError;
use crate::ffmpeg;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Çalışma karesinin genişliği (küçük: hızlı, yeterince ayrıntılı).
const WORK_WIDTH: u32 = 320;
/// Saniyede incelenen kare.
const FPS: f64 = 10.0;
/// Şablon en çok bu kadar örnek noktayla karşılaştırılır (büyük kutuda seyreltilir).
const MAX_TEMPLATE_SIDE: usize = 40;
/// Bir karede kutunun en çok kayabileceği yol (karenin oranı).
const SEARCH: f64 = 0.12;
/// Bu benzerliğin altında nesne kayıp sayılır: kutu son bilinen yerde kalır.
const LOST: f64 = 0.35;
const MAX_SECONDS: f64 = 120.0;
const ERROR_MESSAGE: &str = "Takip yapılamadı.";

pub struct Gray<'a> {
    pub data: &'a [u8],
    pub w: usize,
    pub h: usize,
}

/// Şablon: bölgeden seyreltilmiş örnekler (ortalaması çıkarılmış) ve adımı.
pub struct Template {
    /// Örneklerin bölgeye göre konumları (piksel).
    offsets: Vec<(usize, usize)>,
    values: Vec<f64>,
    pub tw: usize,
    pub th: usize,
}

impl Template {
    pub fn cut(img: &Gray, x: usize, y: usize, tw: usize, th: usize) -> Template {
        let step = tw.max(th).div_ceil(MAX_TEMPLATE_SIDE).max(1);
        let mut offsets = Vec::new();
        let mut values = Vec::new();
        for oy in (0..th).step_by(step) {
            for ox in (0..tw).step_by(step) {
                offsets.push((ox, oy));
                values.push(img.data[(y + oy) * img.w + x + ox] as f64);
            }
        }
        let mean = values.iter().sum::<f64>() / values.len().max(1) as f64;
        for v in &mut values {
            *v -= mean;
        }
        Template {
            offsets,
            values,
            tw,
            th,
        }
    }

    /// (x, y) konumundaki benzerlik (−1…1).
    pub fn score(&self, img: &Gray, x: usize, y: usize) -> f64 {
        let n = self.values.len() as f64;
        let mut sum = 0.0;
        let mut patch = Vec::with_capacity(self.values.len());
        for &(ox, oy) in &self.offsets {
            let v = img.data[(y + oy) * img.w + x + ox] as f64;
            sum += v;
            patch.push(v);
        }
        let mean = sum / n;
        let (mut num, mut a, mut b) = (0.0, 0.0, 0.0);
        for (t, p) in self.values.iter().zip(&patch) {
            let p = p - mean;
            num += t * p;
            a += t * t;
            b += p * p;
        }
        if a < 1e-6 || b < 1e-6 {
            return 0.0;
        }
        num / (a * b).sqrt()
    }

    /// Görünüm yavaşça güncellenir (ışık, dönüş değişse de izlesin).
    pub fn blend(&mut self, img: &Gray, x: usize, y: usize, amount: f64) {
        let fresh = Template::cut(img, x, y, self.tw, self.th);
        for (v, f) in self.values.iter_mut().zip(&fresh.values) {
            *v = *v * (1.0 - amount) + f * amount;
        }
    }
}

/// Önceki konumun çevresinde en iyi eşleşme: önce 2 piksel adımla, sonra yakın çevrede 1.
pub fn search(
    t: &Template,
    img: &Gray,
    px: usize,
    py: usize,
    radius: usize,
) -> (usize, usize, f64) {
    let max_x = img.w.saturating_sub(t.tw);
    let max_y = img.h.saturating_sub(t.th);
    let range = |c: usize, max: usize| (c.saturating_sub(radius), (c + radius).min(max));
    let (x0, x1) = range(px, max_x);
    let (y0, y1) = range(py, max_y);
    let mut best = (px.min(max_x), py.min(max_y), f64::MIN);
    for y in (y0..=y1).step_by(2) {
        for x in (x0..=x1).step_by(2) {
            let s = t.score(img, x, y);
            if s > best.2 {
                best = (x, y, s);
            }
        }
    }
    let (bx, by) = (best.0, best.1);
    for y in by.saturating_sub(1)..=(by + 1).min(max_y) {
        for x in bx.saturating_sub(1)..=(bx + 1).min(max_x) {
            let s = t.score(img, x, y);
            if s > best.2 {
                best = (x, y, s);
            }
        }
    }
    best
}

/// Kareler üzerinde takip; dönen yol: [kaynak saniyesi, merkez x, merkez y] (0–1).
pub fn track_frames(
    frames: &[Vec<u8>],
    w: usize,
    h: usize,
    start: f64,
    fps: f64,
    region: (f64, f64, f64),
) -> Vec<[f64; 3]> {
    let (cx, cy, size) = region;
    let tw = ((size * w as f64).round() as usize).clamp(8, w);
    let th = ((size * h as f64).round() as usize).clamp(8, h);
    let place = |c: f64, side: usize, full: usize| {
        ((c * full as f64 - side as f64 / 2.0).round().max(0.0) as usize).min(full - side)
    };
    let (mut x, mut y) = (place(cx, tw, w), place(cy, th, h));
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let mut template = Template::cut(&Gray { data: first, w, h }, x, y, tw, th);
    let radius = ((SEARCH * w as f64) as usize).max(4);
    let center = |x: usize, y: usize| {
        [
            (x as f64 + tw as f64 / 2.0) / w as f64,
            (y as f64 + th as f64 / 2.0) / h as f64,
        ]
    };
    let mut path = vec![[start, cx, cy]];
    for (i, frame) in frames.iter().enumerate().skip(1) {
        let img = Gray { data: frame, w, h };
        let (nx, ny, score) = search(&template, &img, x, y, radius);
        if score >= LOST {
            x = nx;
            y = ny;
            if score > 0.7 {
                template.blend(&img, x, y, 0.15);
            }
        }
        let [px, py] = center(x, y);
        path.push([start + i as f64 / fps, px, py]);
    }
    smooth(&mut path);
    path
}

/// Titremeyi azaltmak için 5 noktalı kayan ortalama (uçlar korunur).
fn smooth(path: &mut [[f64; 3]]) {
    if path.len() < 5 {
        return;
    }
    let original: Vec<[f64; 3]> = path.to_vec();
    for i in 2..path.len() - 2 {
        for k in 1..3 {
            path[i][k] = original[i - 2..=i + 2].iter().map(|p| p[k]).sum::<f64>() / 5.0;
        }
    }
}

fn work_height(width: u32, height: u32) -> u32 {
    let h = (WORK_WIDTH as f64 * height.max(1) as f64 / width.max(1) as f64).round() as u32;
    (h.max(16) + 1) & !1
}

fn run(
    exe: &std::path::Path,
    path: &str,
    start: f64,
    end: f64,
    region: (f64, f64, f64),
    width: u32,
    height: u32,
) -> Result<Vec<[f64; 3]>, String> {
    let (w, h) = (WORK_WIDTH, work_height(width, height));
    let mut child = Command::new(exe)
        .args(frame_args(path, start, end - start, FPS, w, h))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    crate::process_guard::attach(child.id());
    let mut stdout = child.stdout.take().ok_or("stdout yok")?;
    let mut frames = Vec::new();
    let mut frame = vec![0u8; (w * h) as usize];
    while stdout.read_exact(&mut frame).is_ok() {
        frames.push(frame.clone());
    }
    let _ = child.wait();
    if frames.is_empty() {
        return Err("kare okunamadı".into());
    }
    Ok(track_frames(
        &frames, w as usize, h as usize, start, FPS, region,
    ))
}

/// `x`, `y`: bölgenin merkezi, `size`: kenarı (karenin oranı); `start`–`end`
/// kaynak saniyesi; `width`/`height`: kaynağın boyutu.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn editor_track_box(
    app: AppHandle,
    path: String,
    start: f64,
    end: f64,
    x: f64,
    y: f64,
    size: f64,
    width: u32,
    height: u32,
) -> Result<Vec<[f64; 3]>, AppError> {
    if !std::path::Path::new(&path).is_file() {
        return Err(AppError::new("Dosya bulunamadı.", Some(path)));
    }
    let valid = [start, end, x, y, size].iter().all(|v| v.is_finite());
    if !valid || start < 0.0 || end <= start || !(0.02..=1.0).contains(&size) {
        return Err(AppError::new(ERROR_MESSAGE, None));
    }
    let end = end.min(start + MAX_SECONDS);
    let exe = ffmpeg::binary::ensure_ffmpeg(&app)
        .await?
        .join("ffmpeg.exe");
    let region = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), size);
    tokio::task::spawn_blocking(move || run(&exe, &path, start, end, region, width, height))
        .await
        .map_err(|e| AppError::new(ERROR_MESSAGE, Some(e.to_string())))?
        .map_err(|detail| AppError::new(ERROR_MESSAGE, Some(detail)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gürültülü arka planda kayan parlak bir kare: takip onu izlemeli.
    fn scene(w: usize, h: usize, frames: usize) -> Vec<Vec<u8>> {
        let mut seed = 7u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 40) as u8
        };
        (0..frames)
            .map(|i| {
                let mut img: Vec<u8> = (0..w * h).map(|_| noise()).collect();
                // 20×20'lik nesne her karede 3 piksel sağa, 1 piksel aşağı.
                let (ox, oy) = (40 + i * 3, 30 + i);
                for y in oy..oy + 20 {
                    for x in ox..ox + 20 {
                        // Desenli nesne (düz renk her yerde eşleşebilirdi).
                        img[y * w + x] = if (x / 4 + y / 4) % 2 == 0 { 230 } else { 160 };
                    }
                }
                img
            })
            .collect()
    }

    #[test]
    fn kayan_nesne_takip_edilir() {
        let (w, h) = (320, 180);
        let frames = scene(w, h, 20);
        let size = 20.0 / w as f64;
        // Başlangıç: nesnenin merkezi (50, 40), kutu kenarı 20 px (y oranı farklı).
        let region = (50.0 / w as f64, 40.0 / h as f64, size);
        let path = track_frames(&frames, w, h, 3.0, 10.0, region);
        assert_eq!(path.len(), 20);
        assert_eq!(path[0][0], 3.0);
        let last = path.last().unwrap();
        // 19 karede 57 px sağa, 19 px aşağı: merkez ≈ (107, 59) — kayan ortalama uçta değil.
        assert!(
            (last[1] * w as f64 - 107.0).abs() < 4.0,
            "x {}",
            last[1] * w as f64
        );
        assert!((last[0] - 4.9).abs() < 1e-9);
    }

    #[test]
    fn duz_alanda_kutu_yerinde_kalir() {
        let (w, h) = (64, 64);
        let frames = vec![vec![100u8; w * h]; 5];
        let path = track_frames(&frames, w, h, 0.0, 10.0, (0.5, 0.5, 0.25));
        assert!(path
            .iter()
            .all(|p| (p[1] - 0.5).abs() < 0.02 && (p[2] - 0.5).abs() < 0.02));
    }
}
