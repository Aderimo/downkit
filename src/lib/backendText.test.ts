import { describe, expect, it } from "vitest";
import { BACKEND_TEXT_EN } from "./backendText";

// Rust kaynakları metin olarak okunur: kod taşımayan her kullanıcı mesajının
// İngilizcesi olmalı, yoksa İngilizce arayüzde Türkçe hata görünür.
const sources = import.meta.glob("../../src-tauri/src/**/*.rs", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

function messages(): Set<string> {
  const found = new Set<string>();
  for (const text of Object.values(sources)) {
    const code = text.split("#[cfg(test)]")[0];
    for (const m of code.matchAll(/\b(?:err|AppError::new)\(\s*"([^"]*)"/g)) found.add(m[1]);
    for (const m of code.matchAll(/message:\s*"([^"]*)"\s*\.into\(\)/g)) found.add(m[1]);
  }
  return found;
}

describe("arka uç mesajları", () => {
  it("Rust kaynakları okunabiliyor", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(20);
  });

  it("kod taşımayan her mesajın İngilizcesi var", () => {
    const missing = [...messages()].filter((m) => !(m in BACKEND_TEXT_EN));
    expect(missing).toEqual([]);
  });
});
