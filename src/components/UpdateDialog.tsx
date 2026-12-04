import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Download, ExternalLink, Loader2, Sparkles, TriangleAlert, X } from "lucide-react";
import { useUpdateStore } from "../lib/updateCheck";
import { useToolDownloads } from "../lib/toolDownloads";
import { formatBytes } from "../lib/format";
import { openExternalLink } from "../lib/tauri-api";
import { Button } from "./ui/Button";

/** "Güncelleme geldi" penceresi. "Şimdi güncelle": yeni sürüm indirilir,
 * doğrulanır, program kapanıp güncellenmiş olarak yeniden açılır. İsteyen
 * "Sürüm sayfasını aç" ile GitHub'daki sayfadan elle indirir. Bu kopya
 * kendiliğinden güncellenemiyorsa (yazılamayan klasör) yalnızca sayfa sunulur. */
export function UpdateDialog() {
  const { t } = useTranslation();
  const dialog = useUpdateStore((s) => s.dialog);
  const latest = useUpdateStore((s) => s.latest);
  const kind = useUpdateStore((s) => s.kind);
  const installError = useUpdateStore((s) => s.installError);
  const setDialog = useUpdateStore((s) => s.setDialog);
  const install = useUpdateStore((s) => s.install);
  const progress = useToolDownloads((s) => s.active.update);
  const installing = dialog === "installing";

  useEffect(() => {
    if (!dialog || installing) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setDialog(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog, installing, setDialog]);

  if (!dialog || !latest) return null;
  const close = () => {
    if (!installing) setDialog(null);
  };
  const openRelease = () => {
    void openExternalLink(latest.url);
    setDialog(null);
  };
  const percent =
    progress?.total && progress.state === "downloading"
      ? Math.round((progress.downloaded / progress.total) * 100)
      : null;
  const canAuto = kind === "installed" || kind === "portable";

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6 backdrop-blur-sm"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("update.askTitle")}
        className="dk-card w-full max-w-md p-5 shadow-2xl"
      >
        <div className="flex items-start gap-3">
          <span className="dk-gradient flex h-10 w-10 shrink-0 items-center justify-center rounded-xl text-white">
            {dialog === "error" ? <TriangleAlert size={20} /> : <Sparkles size={20} />}
          </span>
          <div className="min-w-0 flex-1">
            <h2 className="font-semibold text-white">
              {installing
                ? t("update.installingTitle", { version: latest.version })
                : dialog === "error"
                  ? t("update.installFailedTitle")
                  : t("update.askTitle")}
            </h2>
            <p className="mt-1 text-sm leading-relaxed text-[var(--dk-text-muted)]">
              {installing
                ? t("update.installingBody")
                : dialog === "error"
                  ? (installError ?? t("update.installFailed"))
                  : canAuto || kind === null
                    ? t("update.askBodyAuto", { version: latest.version })
                    : t("update.askBodyManual", { version: latest.version })}
            </p>
          </div>
          {!installing ? (
            <button
              type="button"
              onClick={close}
              aria-label={t("clipboard.dismiss")}
              className="rounded-md p-1 text-[var(--dk-text-muted)] hover:bg-white/5 hover:text-white"
            >
              <X size={17} />
            </button>
          ) : null}
        </div>

        {dialog === "ask" && latest.notes ? (
          <p className="dk-scroll mt-3 max-h-40 overflow-y-auto rounded-xl bg-[var(--dk-bg)]/50 p-3 text-xs whitespace-pre-line text-[var(--dk-text-muted)]">
            {latest.notes}
          </p>
        ) : null}

        {installing ? (
          <div className="mt-4 space-y-1.5" role="status">
            <div className="h-2 overflow-hidden rounded-full bg-[var(--dk-bg)]">
              <div
                className="h-full rounded-full bg-[var(--dk-accent)] transition-[width]"
                style={{ width: `${percent ?? 5}%` }}
              />
            </div>
            <p className="flex items-center gap-1.5 text-xs text-[var(--dk-text-muted)]">
              <Loader2 size={13} className="animate-spin" />
              {progress?.state === "done"
                ? t("update.restarting")
                : progress
                  ? `${formatBytes(progress.downloaded)}${progress.total ? ` / ${formatBytes(progress.total)}` : ""}`
                  : t("update.preparing")}
            </p>
          </div>
        ) : (
          <div className="mt-4 flex flex-wrap justify-end gap-2">
            <Button variant="ghost" size="sm" onClick={close}>
              {t("update.later")}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              icon={<ExternalLink size={14} />}
              onClick={openRelease}
            >
              {t("update.openPage")}
            </Button>
            {canAuto ? (
              <Button size="sm" icon={<Download size={14} />} onClick={() => void install()}>
                {dialog === "error" ? t("update.retry") : t("update.installNow")}
              </Button>
            ) : null}
          </div>
        )}
      </div>
    </div>
  );
}
