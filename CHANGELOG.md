# Changelog

The notes shown in the app (Settings → Patch notes) live in `src/lib/releaseNotes.ts`; this
file is the same history for GitHub.

## v0.5.0 — 2026-12-04

**Recording**

- Microphone audio no longer goes missing: late audio packets (USB, Bluetooth, virtual mics, busy
  PCs) were dropped; the capture thread is now real-time priority and event driven.
- A briefly disconnected microphone no longer switches the recording to another mic for good.
- Audio problems are reported (access blocked, device in use, no device, silent, unsupported
  format, switched) with a button to the right Windows setting.
- Live microphone test on the Record page; mic on by default for new installs; "Windows default"
  shows the device name; communications-default microphone preferred.
- Faster start: encoder/capture checks run in the background ahead of time, shorter probe
  timeout, no probing of vendors the PC doesn't have, single preparation step.
- Pause / resume, mute microphone, push to talk, time limit, optional countdown, minimise on start.
- Stop always finalises the file first; disk space checks; repair only deletes DownKit's own MKVs;
  AltGr no longer triggers Ctrl+Alt hotkeys; start guard against double starts.

**Editor**

- One simple mode with labelled tools and a fixed layout; rarely used pro tools removed from the
  interface (old projects still open and export).
- New Zoom tool with "Follow object" tracking.
- Detached audio is kept on export and follows its clip on split/delete/duplicate.

**Stability**

- Tray "Quit"/"Show" could stop working after long uptime: window calls from background threads
  no longer wait on the UI thread, several commands moved off it, shutdown has a time limit and
  quitting always ends the process; a watchdog logs if the UI thread stops responding.
- Instant replay that stalls (e.g. right after boot or a lock screen) restarts itself; at boot it
  starts after a short delay and retries quietly.
- Microphone warnings: once per recording, configurable silence delay, can be turned off.

**General**

- One-click updates: "Update now" downloads the new installer (or portable exe), verifies it
  against the release's SHA256SUMS.txt, closes, updates and reopens; "Open release page" too.
- Convert: "As video / Extract audio only (MP3…)" choice at the top; clear error for silent videos.
- Tool downloads: timeouts, retries, streamed to disk, SHA-256 verified; tools in Local app data;
  "Repair tools".
- Window fits the screen and remembers its position; smaller interface sizes; error boundary;
  CSP; WebView2 bootstrapper in the installer.

## v0.4.0 — 2026-10-16

DownKit is back as one free, open-source (MIT) app. Everything that was paid is gone: no Pro,
no licences, no purchases, no account.

**One app**

- Download from YouTube, TikTok, Instagram, X and hundreds of sites: format and quality,
  playlists, section download, subtitles, SponsorBlock, speed limit, history.
- Convert page: format (video, audio, image), compress to a target size, social media sizes,
  batch jobs on many files.
- Open a downloaded video in the editor with one click.
- Clip editor, screen recording, instant replay and screenshots are all in the same window.

**New**

- Motion titles drawn by the [EffectCraft](https://github.com/storytold/effectcraft) engine:
  lower third, title card, logo reveal, kinetic type, social square, vertical story, 3D text
  orbit; Lottie (`.json`) animations too. Transparent, positioned like an image layer.
- Audio: bass / mid / treble equaliser, compressor and limiter, with before/after preview.
- New default theme "Calm" (low saturation, soft contrast) and an interface size setting
  (Normal / Large / Extra large).

**Changed**

- Bug reports open a pre-filled GitHub issue (or Discord); there is no support server.
- Update check uses GitHub Releases.
- Settings, downloaded tools, projects and autosave move over from ClipKit and DownKit 0.3
  automatically on first launch; `.clipkit` project files still open.

## v0.3.0 and earlier

The original DownKit downloader (v0.1–v0.3). Its history is in this repository's earlier
commits.

---

## Türkçe

**v0.4.0** — DownKit tek, ücretsiz ve açık kaynak (MIT) program olarak geri döndü: Pro, lisans
ve satın alma kalktı. Linkten indirme, dönüştürme/sıkıştırma/boyutlandırma/toplu iş,
düzenleyici, ekran kaydı ve ekran görüntüsü aynı pencerede. Yeni: EffectCraft hareketli
başlıklar ve Lottie, ses eşitleyici/sıkıştırıcı/sınırlayıcı, "Sakin" tema ve arayüz boyutu.
Hata bildirimleri GitHub ve Discord'dan; eski ClipKit ve DownKit 0.3 verisi kendiliğinden
taşınır.
