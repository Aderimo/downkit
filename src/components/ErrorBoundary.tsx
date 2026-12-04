import { Component, type ErrorInfo, type ReactNode } from "react";
import { RotateCcw, TriangleAlert } from "lucide-react";
import i18n from "../i18n";
import { logEvent } from "../lib/log";

interface Props {
  children: ReactNode;
  /** Değişince (ör. başka sayfaya geçilince) hata ekranı kendiliğinden kapanır. */
  resetKey?: string;
}

interface State {
  error: Error | null;
}

/** Bir sayfa çizilirken hata olursa bütün program boş bir pencereye dönmesin:
 * yalnızca o sayfa yerine kısa bir açıklama ve "Yeniden dene" düğmesi gösterilir. */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    logEvent(
      "error",
      `Arayüz hatası: ${error.message}`,
      `${error.stack ?? ""}\n${info.componentStack ?? ""}`,
    );
  }

  componentDidUpdate(prev: Props) {
    if (prev.resetKey !== this.props.resetKey && this.state.error) this.setState({ error: null });
  }

  render() {
    if (!this.state.error) return this.props.children;
    const t = (key: string) => i18n.t(key);
    return (
      <div
        role="alert"
        className="mx-auto flex max-w-lg flex-col items-center gap-4 p-10 text-center"
      >
        <span className="flex h-14 w-14 items-center justify-center rounded-2xl bg-[var(--dk-error)]/15 text-[var(--dk-error)]">
          <TriangleAlert size={28} />
        </span>
        <h1 className="text-lg font-semibold">{t("crash.title")}</h1>
        <p className="text-sm text-[var(--dk-text-muted)]">{t("crash.body")}</p>
        <div className="flex gap-2">
          <button
            type="button"
            onClick={() => this.setState({ error: null })}
            className="flex items-center gap-2 rounded-xl border-2 border-[var(--dk-border-strong)] px-4 py-2 text-sm font-semibold hover:bg-white/5"
          >
            <RotateCcw size={16} />
            {t("crash.retry")}
          </button>
          <button
            type="button"
            onClick={() => window.location.reload()}
            className="rounded-xl px-4 py-2 text-sm text-[var(--dk-text-muted)] hover:text-white"
          >
            {t("crash.reload")}
          </button>
        </div>
        <pre className="max-h-32 w-full overflow-auto rounded-lg bg-[var(--dk-bg)] p-2 text-left text-[11px] text-[var(--dk-text-muted)]">
          {this.state.error.message}
        </pre>
      </div>
    );
  }
}
