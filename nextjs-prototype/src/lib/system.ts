/**
 * Диагностика окружения: внешние инструменты и шрифты.
 *
 * Внешние инструменты опциональны — при отсутствии возвращаем честный
 * статус `unavailable`, а не скрытый fallback.
 */
import { execFile } from "node:child_process";
import fs from "node:fs";
import { promisify } from "node:util";

const run = promisify(execFile);

async function probe(command: string, args: string[]): Promise<boolean> {
  try {
    await run(command, args, { timeout: 4000, windowsHide: true });
    return true;
  } catch {
    return false;
  }
}

export interface ToolStatus {
  name: string;
  label: string;
  available: boolean;
  purpose: string;
}

export interface SystemInfo {
  tools: ToolStatus[];
  fonts: { regular: string | null; bold: string | null };
  version: string;
}

let cached: SystemInfo | null = null;

const FONT_PATHS = {
  regular: [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "C:/Windows/Fonts/arial.ttf",
  ],
  bold: [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "C:/Windows/Fonts/arialbd.ttf",
  ],
};

function firstFont(paths: string[]): string | null {
  for (const path of paths) {
    try {
      if (fs.existsSync(path)) return path;
    } catch {
      /* продолжаем */
    }
  }
  return null;
}

/** Проверяет внешние инструменты (кэшируется на время процесса). */
export async function getSystemInfo(force = false): Promise<SystemInfo> {
  if (cached && !force) return cached;

  const [tesseract, soffice, java] = await Promise.all([
    probe("tesseract", ["--version"]),
    probe("soffice", ["--version"]),
    probe("java", ["-version"]),
  ]);

  cached = {
    tools: [
      {
        name: "tesseract",
        label: "Tesseract OCR",
        available: tesseract,
        purpose: "Оцифровка сканов на сервере (в браузере работает Tesseract.js)",
      },
      {
        name: "soffice",
        label: "LibreOffice",
        available: soffice,
        purpose: "DOCX → PDF (продуктовый конвертер)",
      },
      {
        name: "java",
        label: "Java + EPUBCheck",
        available: java,
        purpose: "Проверка собранного EPUB 3",
      },
    ],
    fonts: {
      regular: firstFont(FONT_PATHS.regular),
      bold: firstFont(FONT_PATHS.bold),
    },
    version: process.env.npm_package_version ?? "0.1.0",
  };

  return cached;
}
