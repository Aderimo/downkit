import { create } from "zustand";
import { getAppVersion, installUpdate, updateKind } from "./tauri-api";
import { localizeError } from "./errors";
import { getSettings } from "./appSettings";
import { LATEST_RELEASE_API, REPO_URL } from "./links";

// Yeni sürüm denetimi. Yeni sürüm bulununca durum çubuğunda haber verilir;
// kullanıcı "Şimdi güncelle"ye basarsa yeni sürüm indirilip doğrulanır ve program
// kapanıp güncellenmiş olarak yeniden açılır. İsteyen sürüm sayfasını açıp elle
// indirebilir. Kendiliğinden (sormadan) hiçbir şey kurulmaz.
// Son sürüm GitHub'dan okunur (taslak ve ön sürümler sayılmaz).

export interface UpdateInfo {
  version: string;
  url: string;
  /** Sürüm notları (GitHub sürüm açıklaması; düz metne çevrilmiş, kısaltılmış). */
  notes?: string;
}

/** GitHub sürüm açıklamasını (Markdown) pencerede okunacak düz metne çevirir. */
export function plainNotes(body: unknown): string | undefined {
  if (typeof body !== "string") return undefined;
  const text = body
    .replace(/\r/g, "")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^#{1,6}[ \t]*/gm, "")
    .replace(/\*\*|__|`/g, "")
    .replace(/^[ \t]*[-*][ \t]+/gm, "• ")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (!text) return undefined;
  return text.length > 1500 ? `${text.slice(0, 1500).trimEnd()}…` : text;
}

type UpdateStatus = "idle" | "checking" | "upToDate" | "available" | "error";

/** Güncelleme penceresinin adımı: sor → (indiriliyor) → hata. */
export type UpdateDialogStep = "ask" | "installing" | "error";

export type UpdateKind = "installed" | "portable" | "manual";

interface UpdateState {
  status: UpdateStatus;
  latest: UpdateInfo | null;
  /** Onay penceresi bu adımla açık; null: kapalı. */
  dialog: UpdateDialogStep | null;
  /** Bu kopya kendiliğinden güncellenebilir mi (pencere açılınca öğrenilir). */
  kind: UpdateKind | null;
  /** Güncelleme hatası (pencerede gösterilir). */
  installError: string | null;
  check: () => Promise<void>;
  install: () => Promise<void>;
  openDialog: () => void;
  setDialog: (step: UpdateDialogStep | null) => void;
}

/** "v0.2.0" > "0.1.9" gibi karşılaştırma; ilk üç sayısal parça kullanılır. */
export function isNewerVersion(latest: string, current: string): boolean {
  const parse = (version: string) =>
    version
      .trim()
      .replace(/^v/i, "")
      .split(/[.+-]/)
      .slice(0, 3)
      .map((part) => Number.parseInt(part, 10) || 0);
  const a = parse(latest);
  const b = parse(current);
  for (let i = 0; i < 3; i += 1) {
    if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
  }
  return false;
}

/** GitHub "son sürüm" yanıtı: { tag_name, html_url, draft, prerelease }. Sayfa yalnızca
 * kendi depomuzdan kabul edilir; değilse sürümler sayfası. */
export function parseLatest(raw: unknown): UpdateInfo | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  if (r.draft === true || r.prerelease === true) return null;
  if (typeof r.tag_name !== "string" || !/^v?\d+\.\d+\.\d+/.test(r.tag_name)) return null;
  const page =
    typeof r.html_url === "string" && r.html_url.startsWith(`${REPO_URL}/releases/`)
      ? r.html_url
      : `${REPO_URL}/releases/latest`;
  const notes = plainNotes(r.body);
  return { version: r.tag_name.replace(/^v/i, ""), url: page, ...(notes ? { notes } : {}) };
}

export const useUpdateStore = create<UpdateState>((set) => ({
  status: "idle",
  latest: null,
  dialog: null,
  kind: null,
  installError: null,
  install: async () => {
    const latest = useUpdateStore.getState().latest;
    if (!latest) return;
    set({ dialog: "installing", installError: null });
    try {
      // Başarılıysa program kapanır; buraya dönülmez.
      await installUpdate(latest.version);
    } catch (err) {
      set({ dialog: "error", installError: localizeError(err, "update.installFailed").message });
    }
  },
  check: async () => {
    set({ status: "checking" });
    try {
      const [current, response] = await Promise.all([
        getAppVersion(),
        fetch(LATEST_RELEASE_API, {
          cache: "no-store",
          headers: { Accept: "application/vnd.github+json" },
          // Takılan bağlantıda "denetleniyor" sonsuza dek kalmasın.
          signal: AbortSignal.timeout(15_000),
        }),
      ]);
      // Henüz yayınlanmış sürüm yoksa GitHub 404 döner: güncel sayılır.
      if (response.status === 404) {
        set({ status: "upToDate", latest: null });
        return;
      }
      // Okul/iş yeri ağlarında GitHub'ın saatlik sınırı dolabilir (403/429):
      // bu bir hata değil, sonra yeniden denenir.
      if (response.status === 403 || response.status === 429) {
        set({ status: "idle" });
        return;
      }
      if (!response.ok) {
        set({ status: "error" });
        return;
      }
      const latest = parseLatest(await response.json());
      if (latest && isNewerVersion(latest.version, current)) {
        set({ status: "available", latest });
      } else {
        set({ status: "upToDate", latest: null });
      }
    } catch {
      set({ status: "error" });
    }
  },
  openDialog: () => {
    // Yalnızca bulunmuş bir sürüm varken açılır.
    if (!useUpdateStore.getState().latest) return;
    set({ dialog: "ask", installError: null });
    updateKind()
      .then((kind) => set({ kind }))
      .catch(() => set({ kind: "manual" }));
  },
  setDialog: (dialog) => set({ dialog }),
}));

export async function initUpdateCheck(): Promise<void> {
  if (getSettings().checkUpdates) await useUpdateStore.getState().check();
}
