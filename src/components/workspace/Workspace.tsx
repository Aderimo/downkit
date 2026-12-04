import { useEffect, useMemo, useRef } from "react";
import {
  DockviewDefaultTab,
  DockviewReact,
  type DockviewReadyEvent,
  type DockviewTheme,
  type IDockviewPanelHeaderProps,
} from "dockview-react";
import "dockview-react/dist/styles/dockview.css";
import i18n from "../../i18n";
import {
  PANEL_IDS,
  buildSimpleLayout,
  setWorkspaceApi,
  useWorkspaceStore,
} from "../../lib/workspaces";
import {
  InspectorPanel,
  PhoneDockPanel,
  TimelinePanel,
  ToolsPanel,
  TranscriptPanel,
  ViewerPanel,
} from "./EditorPanels";

// Düzenleyicinin çalışma alanı: paneller sekmelerinden sürüklenip başka yere bırakılır
// (yan yana, alt alta, aynı grupta sekme ya da yüzen pencere), aradaki çizgilerden
// boyutlandırılır, kapatılır; "Düzen" menüsünden geri açılır. Tauri'de HTML5 sürükleme
// güvenilmez olduğundan işaretçi (pointer) olaylarıyla çalışır.

const THEME: DockviewTheme = {
  name: "downkit",
  className: "dockview-theme-downkit",
  colorScheme: "dark",
  gap: 6,
  dndOverlayMounting: "absolute",
  dndPanelOverlay: "group",
  dndTabIndicator: "line",
};

/** Sekme: basit düzende hiçbir panel kapatılamaz (kaybolan panel geri
 * bulunamıyordu). */
function Tab(props: IDockviewPanelHeaderProps) {
  return <DockviewDefaultTab {...props} hideClose data-panel-tab={props.api.id} />;
}

export function Workspace() {
  const hostRef = useRef<HTMLDivElement>(null);
  const disposers = useRef<(() => void)[]>([]);
  const components = useMemo(
    () => ({
      tools: ToolsPanel,
      viewer: ViewerPanel,
      phone: PhoneDockPanel,
      inspector: InspectorPanel,
      timeline: TimelinePanel,
      transcript: TranscriptPanel,
    }),
    [],
  );

  useEffect(
    () => () => {
      for (const d of disposers.current) d();
      disposers.current = [];
      setWorkspaceApi(null);
    },
    [],
  );

  function onReady({ api }: DockviewReadyEvent) {
    setWorkspaceApi(api);
    const width = hostRef.current?.clientWidth ?? window.innerWidth;
    buildSimpleLayout(api, width);
    const syncOpen = () =>
      useWorkspaceStore
        .getState()
        .setOpen(PANEL_IDS.filter((id) => api.getPanel(id)?.api.isVisible));
    syncOpen();
    let timer = 0;
    const changed = api.onDidLayoutChange(() => syncOpen());
    const active = api.onDidActivePanelChange(syncOpen);
    disposers.current.push(
      () => changed.dispose(),
      () => active.dispose(),
      () => window.clearTimeout(timer),
    );
  }

  return (
    <div ref={hostRef} className="min-h-0 flex-1" data-workspace>
      <DockviewReact
        className="h-full"
        components={components}
        defaultTabComponent={Tab}
        theme={THEME}
        dndStrategy="pointer"
        disableDnd
        floatingGroupDragHandle="titlebar"
        onReady={onReady}
        // Ekran okuyucu duyuruları uygulamanın dilinde.
        getAnnouncement={(e) =>
          i18n.t(`workspace.announce.${e.kind}`, { panel: e.panel.title ?? "" })
        }
      />
    </div>
  );
}
