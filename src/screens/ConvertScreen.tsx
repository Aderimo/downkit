import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Film, Music2, RefreshCw } from "lucide-react";
import { useConvertFile } from "../store/localFileStore";
import { enqueueLocal } from "../lib/jobEngine";
import { AUDIO_FORMATS, VIDEO_FORMATS, type OutputFormat } from "../types/media";
import { LocalToolShell } from "../components/LocalToolShell";
import { ChoiceCards } from "../components/ui/ChoiceCards";
import { Tabs } from "../components/ui/Tabs";
import type { LocalMediaInfo } from "../types/convert";

const DESC_KEYS: Record<OutputFormat, string> = {
  mp4: "presets.mp4Desc",
  webm: "presets.webmDesc",
  mkv: "presets.mkvDesc",
  mov: "presets.movDesc",
  avi: "presets.aviDesc",
  mp3: "presets.mp3Desc",
  m4a: "presets.m4aDesc",
  wav: "presets.wavDesc",
  aac: "presets.aacDesc",
  flac: "presets.flacDesc",
};

/** Dönüştürmeye özel hedef: videodan hareketli GIF (indirme biçimlerinde yok). */
type ConvertTarget = OutputFormat | "gif";

const isAudio = (t: ConvertTarget) => (AUDIO_FORMATS as readonly string[]).includes(t);

/** Seçili dosyaya uymayan hedef düzeltilir: ses dosyası MP4'e, sessiz video
 * MP3'e dönüştürülemez (eskiden seçim olduğu gibi kalıp iş hata veriyordu). */
function fitTarget(target: ConvertTarget, info: LocalMediaInfo | null): ConvertTarget {
  if (!info) return target;
  if (info.width === null && !isAudio(target)) return "mp3";
  if (info.audioCodec === null && isAudio(target)) return "mp4";
  return target;
}

export function ConvertScreen() {
  const { t } = useTranslation();
  const [chosen, setTarget] = useState<ConvertTarget>("mp4");
  // Seçim dosyaya uymuyorsa uyan hedef kullanılır (ör. ses dosyasında MP3).
  const target = fitTarget(
    chosen,
    useConvertFile((s) => s.info),
  );
  const choice = (f: OutputFormat) => ({ value: f, title: f.toUpperCase(), desc: t(DESC_KEYS[f]) });
  const gifChoice = { value: "gif" as const, title: "GIF", desc: t("presets.gifDesc") };

  return (
    <LocalToolShell
      title={t("convert.title")}
      subtitle={t("convert.subtitle")}
      icon={<RefreshCw size={24} />}
      useFile={useConvertFile}
      startLabel={t("convert.convertButton")}
      startIcon={<RefreshCw size={18} />}
      summary={(info) =>
        t("convert.summary", { from: info.container.toUpperCase(), to: target.toUpperCase() })
      }
      renderOptions={(info) => {
        const video = info.width !== null;
        const hasAudio = info.audioCodec !== null;
        const audioMode = isAudio(target);
        return (
          <>
            {/* Video dosyasında önce ne istendiği sorulur: video mu kalsın, yoksa
                yalnızca sesi mi çıkarılsın (MP3…). Eskiden ses biçimleri altta
                küçük bir başlıkla duruyor, gözden kaçıyordu. */}
            {video ? (
              <div className="space-y-1.5">
                <Tabs
                  stretch
                  value={audioMode ? "audio" : "video"}
                  onChange={(mode) => setTarget(mode === "audio" ? "mp3" : "mp4")}
                  items={[
                    {
                      value: "video" as const,
                      label: t("convert.modeVideo"),
                      icon: <Film size={15} />,
                    },
                    ...(hasAudio
                      ? [
                          {
                            value: "audio" as const,
                            label: t("convert.modeAudio"),
                            icon: <Music2 size={15} />,
                          },
                        ]
                      : []),
                  ]}
                />
                {!hasAudio ? (
                  <p className="text-xs text-[var(--dk-text-muted)]">{t("convert.noAudio")}</p>
                ) : null}
              </div>
            ) : null}
            {video && !audioMode ? (
              <ChoiceCards<ConvertTarget>
                label={t("convert.videoFormats")}
                value={target}
                choices={[...VIDEO_FORMATS.map(choice), gifChoice]}
                onChange={setTarget}
                columns={6}
              />
            ) : null}
            {hasAudio && (audioMode || !video) ? (
              <ChoiceCards<ConvertTarget>
                label={video ? t("convert.extractAudio") : t("convert.audioFormats")}
                value={target}
                choices={AUDIO_FORMATS.map(choice)}
                onChange={setTarget}
                columns={5}
              />
            ) : null}
          </>
        );
      }}
      onStart={(info, destinationDir) =>
        enqueueLocal(
          { kind: "convert", inputPath: info.filePath, destinationDir, targetContainer: target },
          info,
        )
      }
    />
  );
}
