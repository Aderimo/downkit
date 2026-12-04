import { clipEnd, clipFades, clipVolume, type SeqClip } from "./sequence";
import type { MusicItem } from "./layers";

// "Sesi ayır": klibin sesi aynı dosyanın aynı aralığından bir ses bloğu olarak
// A1'e konur, videonun kendi sesi kısılır. Böylece ses ayrı taşınır, kısaltılır
// (görüntüden önce/sonra başlayan ses: J/L kesim). "Sesi bağla" geri alır.
// Saf fonksiyonlar; düzenleyiciye uygulama editorActions'ta.

export const DETACHED_LANE = 0;

export interface DetachSource {
  id: string;
  path: string;
  title: string;
  duration: number;
  hasAudio: boolean;
}

export interface DetachResult {
  clips: SeqClip[];
  music: MusicItem[];
  detached: number;
  /** Hızı değişmiş klipler ayrılamaz (ses bloğu hız değiştirmez). */
  skippedSpeed: number;
  noAudio: number;
}

export function detachAudio(
  clips: readonly SeqClip[],
  music: readonly MusicItem[],
  ids: readonly string[],
  sources: readonly DetachSource[],
  newId: () => string,
): DetachResult {
  const added: MusicItem[] = [];
  let skippedSpeed = 0;
  let noAudio = 0;
  const already = new Set(music.map((m) => m.linkedClipId).filter(Boolean));
  const next = clips.map((clip) => {
    if (!ids.includes(clip.id) || already.has(clip.id)) return clip;
    const source = sources.find((s) => s.id === clip.sourceId) ?? sources[0];
    if (!source || !source.hasAudio) {
      noAudio += 1;
      return clip;
    }
    // Hızı değişmiş, ters ya da dondurulmuş klibin sesi düz bir ses bloğuyla
    // karşılanamaz (ters klipte ses ileri çalar, donmuş karede ses sürerdi).
    if (Math.abs(clip.speed - 1) > 1e-6 || clip.reverse || clip.freezeAt !== undefined) {
      skippedSpeed += 1;
      return clip;
    }
    const [fadeIn, fadeOut] = clipFades(clip);
    added.push({
      id: newId(),
      path: source.path,
      name: source.title,
      start: clip.start,
      srcStart: clip.srcStart,
      length: clip.srcEnd - clip.srcStart,
      sourceDuration: Math.max(source.duration, clip.srcEnd),
      volume: Math.min(2, clipVolume(clip)),
      fadeIn,
      fadeOut,
      lane: DETACHED_LANE,
      linkedClipId: clip.id,
    });
    return { ...clip, volume: 0 };
  });
  return {
    clips: next,
    music: [...music, ...added],
    detached: added.length,
    skippedSpeed,
    noAudio,
  };
}

/** Ayrılmış sesi klibe geri bağlar: ses bloğu silinir, klibin sesi bloğun ses düzeyiyle açılır. */
export function reattachAudio(
  clips: readonly SeqClip[],
  music: readonly MusicItem[],
  clipIds: readonly string[],
): { clips: SeqClip[]; music: MusicItem[]; reattached: number } {
  const linked = music.filter((m) => m.linkedClipId && clipIds.includes(m.linkedClipId));
  if (linked.length === 0) return { clips: [...clips], music: [...music], reattached: 0 };
  const volumeOf = new Map(linked.map((m) => [m.linkedClipId as string, m.volume]));
  return {
    clips: clips.map((c) => (volumeOf.has(c.id) ? { ...c, volume: volumeOf.get(c.id) } : c)),
    music: music.filter((m) => !linked.includes(m)),
    reattached: linked.length,
  };
}

/** Klibin sesi ayrılmış mı. */
export const isDetached = (music: readonly MusicItem[], clipId: string) =>
  music.some((m) => m.linkedClipId === clipId);

const EPS = 1e-6;

/**
 * Klip bölününce ona bağlı ayrılmış ses de aynı yerden bölünür; ikinci parça
 * yeni klibe bağlanır. Eskiden ses ilk parçada kalıyor, ikinci parça sessiz
 * (ses düzeyi 0) olarak kalıyordu.
 */
export function splitLinkedMusic(
  before: readonly SeqClip[],
  after: readonly SeqClip[],
  music: readonly MusicItem[],
  newId: () => string,
): MusicItem[] {
  const known = new Set(before.map((c) => c.id));
  const created = after.filter((c) => !known.has(c.id));
  if (created.length === 0) return [...music];
  let out = [...music];
  for (const tail of created) {
    // Bölünen klibin ilk parçası: aynı kaynak ve iz, sonu yeni parçanın başında.
    const head = after.find(
      (c) =>
        known.has(c.id) &&
        c.sourceId === tail.sourceId &&
        c.track === tail.track &&
        Math.abs(clipEnd(c) - tail.start) < 1e-3,
    );
    if (!head) continue;
    const t = tail.start;
    out = out.flatMap((m) => {
      if (m.linkedClipId !== head.id) return [m];
      const end = m.start + m.length;
      if (t <= m.start + EPS || t >= end - EPS) {
        // Ses bölme noktasının tamamen ötesindeyse yeni parçaya geçer.
        return m.start >= t - EPS ? [{ ...m, linkedClipId: tail.id }] : [m];
      }
      const first = t - m.start;
      return [
        { ...m, length: first, fadeOut: 0 },
        {
          ...m,
          id: newId(),
          start: t,
          srcStart: m.srcStart + first,
          length: end - t,
          fadeIn: 0,
          linkedClipId: tail.id,
        },
      ];
    });
  }
  return out;
}

/** Silinen kliplere bağlı ayrılmış sesler de gider (sahipsiz ses kalmasın). */
export function dropOrphanedMusic(
  clips: readonly SeqClip[],
  music: readonly MusicItem[],
): MusicItem[] {
  const ids = new Set(clips.map((c) => c.id));
  return music.filter((m) => !m.linkedClipId || ids.has(m.linkedClipId));
}

/** Çoğaltılan klibin ayrılmış sesi de kopyalanır (kopya sessiz kalmasın). */
export function duplicateLinkedMusic(
  music: readonly MusicItem[],
  fromClip: SeqClip,
  toClip: SeqClip,
  newId: () => string,
): MusicItem[] {
  const copies = music
    .filter((m) => m.linkedClipId === fromClip.id)
    .map((m) => ({
      ...m,
      id: newId(),
      start: m.start + (toClip.start - fromClip.start),
      linkedClipId: toClip.id,
    }));
  return [...music, ...copies];
}
