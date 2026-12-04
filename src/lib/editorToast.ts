import { create } from "zustand";

/** Düzenleyicide kısa bilgi (ör. "Ses ayrıldı" / "Bu klibin sesi ayrılamaz"):
 * sağ tık menüsü gibi kendi mesaj yeri olmayan eylemler için. */
export const useEditorToast = create<{ message: string | null }>(() => ({ message: null }));

let timer: ReturnType<typeof setTimeout> | undefined;

export function showEditorToast(message: string) {
  if (!message) return;
  clearTimeout(timer);
  useEditorToast.setState({ message });
  timer = setTimeout(() => useEditorToast.setState({ message: null }), 3500);
}
