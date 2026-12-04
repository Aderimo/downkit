// Sürüm notları: programda Ayarlar → Yama notları bölümünde gösterilir; bir sürüme
// tıklayınca GitHub'daki sürüm sayfası (github.com/Aderimo/downkit/releases) açılır.
// Her sürümde en ÜSTE yeni kayıt eklenir; sürüm numarası "v" öneki olmadan yazılır.

export interface LocalizedNotes {
  /** Yeni özellikler ve iyileştirmeler. */
  added: string[];
  /** Düzeltilen hatalar. */
  fixed: string[];
}

export interface ReleaseNote {
  version: string;
  /** ISO gün: "2026-09-28". */
  date: string;
  tr: LocalizedNotes;
  en: LocalizedNotes;
}

export const RELEASE_NOTES: ReleaseNote[] = [
  {
    version: "0.5.0",
    date: "2026-12-04",
    tr: {
      added: [
        "Kayıt ekranında canlı mikrofon testi: kayda başlamadan sesin geliyor mu görürsün; hangi mikrofonun kullanıldığı yazar",
        "Ses sorunları söylenir: mikrofon izni kapalı, aygıt başka programda, ses gelmiyor, seçtiğin mikrofon bağlı değil — tek tıkla Windows ayarı",
        "Kaydı duraklat / devam et (Ctrl+Alt+F7), mikrofonu sustur (Ctrl+Alt+F6), bas-konuş kısayolu ve kayıt süre sınırı",
        "İsteğe bağlı 3-2-1 geri sayım; ekran kaydında DownKit kendini kaydetmesin diye küçülür",
        "Düzenleyici sadeleşti: tek, basit mod; simgelerin altında adları yazıyor; sabit yerleşim",
        'Yakınlaştır aracı ve "Nesneyi takip et": kutuyu bir şeyin üstüne koy, yakınlaştırma onu izlesin',
        'Ayarlar → "Araçları onar"; arayüz boyutuna Küçük / Çok küçük',
        "Pencere ekrana sığar, boyutu ve yeri hatırlanır",
        'Tek tıkla güncelleme: yeni sürüm gelince "Şimdi güncelle" ile indirilir, doğrulanır ve kurulur; istersen sürüm sayfasını açarsın',
        'Dönüştür: videodan sesi çıkarmak için üstte "Sadece sesi çıkar (MP3…)" seçeneği',
      ],
      fixed: [
        "Mikrofon sesi bazı bilgisayarlarda kayda girmiyordu (USB, Bluetooth ve sanal mikrofonlarda geç gelen ses atılıyordu)",
        "Seçilen mikrofon bir an kopunca kayıt sonuna kadar başka mikrofona geçiyordu",
        "Kayıt geç başlıyordu: kodlayıcı denemeleri artık önceden ve çok daha hızlı yapılır",
        'Kısayolla başlatınca hemen "başlatılıyor" bildirimi; çift basış iki kayıt açmıyor',
        "Türkçe klavyede AltGr ile @ yazarken kayıt başlıyordu",
        "Disk dolunca kayıt bozulmuyor: kendiliğinden durup kaydedilir",
        "Kaydet zili kayda giriyordu",
        "Düzenleyici: videodan ayrılan ses dışa aktarımda kayboluyordu",
        "Düzenleyici: ayrılan ses bölme, silme ve çoğaltmada klibiyle birlikte gider",
        "Yavaş ağda indirmeler ve araç kurulumu sonsuza dek bekliyordu",
        "Bir sayfa hata verince bütün program boş pencereye dönüyordu",
        "İngilizce arayüzde bazı hatalar Türkçe görünüyordu",
        'Uzun süre açık kalınca tepsiden "Çıkış" ve "Göster" bazen çalışmıyordu, program Görev Yöneticisi\'nden kapatılmak zorunda kalıyordu',
        "Bilgisayar açılışında anlık tekrar açık görünüp kaydetmiyordu: artık takılınca kendiliğinden yeniden başlar",
        "Mikrofon uyarısı her sessizlikte tekrar çıkıyordu: artık kayıt başına bir kez, süresi ayarlardan seçilir ya da kapatılır",
      ],
    },
    en: {
      added: [
        "Live microphone test on the Record page: see whether your voice comes through before recording, and which microphone is used",
        "Audio problems are explained: microphone access blocked, device used by another program, no sound, chosen microphone unplugged — with a one-click Windows setting",
        "Pause / resume recording (Ctrl+Alt+F7), mute the microphone (Ctrl+Alt+F6), push to talk and a recording time limit",
        "Optional 3-2-1 countdown; DownKit minimises so it doesn't record itself",
        "Simpler editor: one simple mode, labels under the icons, a fixed layout",
        'Zoom tool and "Follow object": put the box on something and the zoom follows it',
        'Settings → "Repair tools"; Small / Extra small interface sizes',
        "The window fits the screen and remembers its size and position",
        'One-click updates: when a new version is out, "Update now" downloads, verifies and installs it; or open the release page',
        'Convert: an "Extract audio only (MP3…)" option at the top for pulling the audio out of a video',
      ],
      fixed: [
        "Microphone audio was missing on some PCs (late audio from USB, Bluetooth and virtual mics was dropped)",
        "If the chosen microphone dropped out briefly, recording switched to another mic until the end",
        "Recording started late: encoder checks now run ahead of time and much faster",
        'Instant "starting" notice from the hotkey; a double press no longer opens two recordings',
        "Typing @ with AltGr on Turkish/German keyboards started recording",
        "A full disk no longer corrupts the recording: it stops and saves",
        "The save chime ended up in recordings",
        "Editor: audio detached from a video was lost on export",
        "Editor: detached audio now follows its clip when splitting, deleting and duplicating",
        "Downloads and tool setup could wait forever on slow networks",
        "An error on one page turned the whole app into a blank window",
        "Some errors appeared in Turkish in the English interface",
        'After running for a long time, the tray\'s "Quit" and "Show" sometimes did nothing and the app had to be ended in Task Manager',
        "After a PC restart, instant replay looked on but didn't save: it now restarts itself when it stalls",
        "The microphone warning repeated on every silence: now once per recording, with the delay chosen (or turned off) in settings",
      ],
    },
  },
  {
    version: "0.4.0",
    date: "2026-10-16",
    tr: {
      added: [
        "DownKit artık tamamen ücretsiz ve açık kaynak (MIT): Pro, lisans ve satın alma kalktı",
        "Tek program: linkten indir, dönüştür, sıkıştır, boyutlandır, toplu işle, düzenle, ekran kaydı ve ekran görüntüsü",
        "İndir: YouTube, TikTok, Instagram ve yüzlerce sitede link yapıştır, biçim ve kalite seç; oynatma listesi, bölüm indirme, altyazı, SponsorBlock",
        "Dönüştür sayfası: biçim, sıkıştırma (hedef MB), sosyal medya boyutları ve çok dosyada toplu iş",
        "İndirdiğin videoyu tek tıkla düzenleyicide aç",
        "Hareketli başlıklar (EffectCraft motoru): 7 hazır şablon ve Lottie (.json) animasyonları",
        "Ses: bas/orta/tiz eşitleyici, sıkıştırıcı ve sınırlayıcı",
        "Göz yormayan yeni varsayılan tema (Sakin) ve arayüz boyutu ayarı (Normal / Büyük / Çok büyük)",
        "Hatayı bildir: GitHub'da hazır doldurulmuş bildirim ya da Discord",
        "Eski ClipKit ve DownKit 0.3 kurulumlarından ayarlar, araçlar ve projeler kendiliğinden taşınır",
      ],
      fixed: [],
    },
    en: {
      added: [
        "DownKit is now completely free and open source (MIT): no Pro, licences or purchases",
        "One app: download from a link, convert, compress, resize, batch, edit, record the screen and take screenshots",
        "Download: paste a link from YouTube, TikTok, Instagram and hundreds of sites, pick format and quality; playlists, section download, subtitles, SponsorBlock",
        "Convert page: format, compression (target MB), social media sizes and batch jobs on many files",
        "Open a downloaded video in the editor with one click",
        "Motion titles (EffectCraft engine): 7 ready-made templates and Lottie (.json) animations",
        "Audio: bass/mid/treble equaliser, compressor and limiter",
        "New easy-on-the-eyes default theme (Calm) and an interface size setting (Normal / Large / Extra large)",
        "Report a bug: a pre-filled GitHub issue or Discord",
        "Settings, tools and projects move over automatically from ClipKit and DownKit 0.3 installs",
      ],
      fixed: [],
    },
  },
];

/** İstenen dilde notlar; sürüm bulunamazsa en yeni kayda, dil yoksa İngilizceye düşer. */
export function notesFor(version: string, lang: string): LocalizedNotes | null {
  const clean = version.replace(/^v/i, "");
  const entry = RELEASE_NOTES.find((n) => n.version === clean) ?? RELEASE_NOTES[0];
  if (!entry) return null;
  return lang.startsWith("tr") ? entry.tr : entry.en;
}
