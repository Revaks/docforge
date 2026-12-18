import fs from "node:fs";
import path from "node:path";

/** Корневой каталог данных: загрузки и экспорты. */
export const DATA_DIR = path.join(process.cwd(), "data");
export const UPLOADS_DIR = path.join(DATA_DIR, "uploads");
export const EXPORTS_DIR = path.join(DATA_DIR, "exports");

let ensured = false;

export function ensureDirs(): void {
  if (ensured) return;
  fs.mkdirSync(UPLOADS_DIR, { recursive: true });
  fs.mkdirSync(EXPORTS_DIR, { recursive: true });
  ensured = true;
}

/** Безопасное имя файла: без пути, только [A-Za-z0-9._-]. */
export function safeName(name: string): string {
  const base = path.basename(name).replace(/[^\w.\-]+/g, "_");
  return base.length > 0 ? base.slice(-120) : "file";
}

export interface StoredFile {
  /** Путь относительно DATA_DIR (хранится в БД). */
  relative: string;
  absolute: string;
}

/** Сохраняет исходный файл в `data/uploads/`. */
export function saveUpload(name: string, data: Uint8Array): StoredFile {
  ensureDirs();
  const unique = `${Date.now().toString(36)}-${safeName(name)}`;
  const absolute = path.join(UPLOADS_DIR, unique);
  fs.writeFileSync(absolute, data);
  return { relative: path.join("uploads", unique), absolute };
}

/** Сохраняет экспорт в `data/exports/<scope>/`. */
export function saveExport(scope: string, name: string, data: Uint8Array): StoredFile {
  ensureDirs();
  const dir = path.join(EXPORTS_DIR, safeName(scope));
  fs.mkdirSync(dir, { recursive: true });
  const file = safeName(name);
  const absolute = path.join(dir, file);
  fs.writeFileSync(absolute, data);
  return { relative: path.join("exports", safeName(scope), file), absolute };
}

/** Читает файл из каталога данных (защита от выхода за пределы `data/`). */
export function readDataFile(relative: string): Buffer {
  ensureDirs();
  const absolute = path.resolve(DATA_DIR, relative);
  const root = path.resolve(DATA_DIR);
  if (absolute !== root && !absolute.startsWith(root + path.sep)) {
    throw new Error(`путь вне каталога данных: ${relative}`);
  }
  return fs.readFileSync(absolute);
}

export function dataFileExists(relative: string): boolean {
  try {
    readDataFile(relative);
    return true;
  } catch {
    return false;
  }
}
