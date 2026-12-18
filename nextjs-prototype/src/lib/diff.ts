/**
 * Сравнение документов: попараграфный diff (добавлено / удалено / изменено)
 * и оценка схожести.
 */
import { diffArrays } from "diff";
import type { DocumentSpec } from "./spec";
import { paragraphs } from "./spec";

export type DiffOp = "equal" | "added" | "removed" | "changed";

export interface DiffEntry {
  op: DiffOp;
  /** Текст до (для removed/changed/equal). */
  before: string | null;
  /** Текст после (для added/changed/equal). */
  after: string | null;
  /** 0..1 — для changed/equal. */
  similarity: number;
}

export interface DiffSummary {
  totalBefore: number;
  totalAfter: number;
  equal: number;
  added: number;
  removed: number;
  changed: number;
  /** Доля совпавших/похожих абзацев от общего числа (0..100). */
  similarityPercent: number;
}

export interface DiffResult {
  entries: DiffEntry[];
  summary: DiffSummary;
}

function normalize(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/** Оценка близости двух строк по общим словам (0..1). */
export function textSimilarity(a: string, b: string): number {
  const left = normalize(a).toLowerCase().split(" ").filter(Boolean);
  const right = normalize(b).toLowerCase().split(" ").filter(Boolean);
  if (left.length === 0 && right.length === 0) return 1;
  if (left.length === 0 || right.length === 0) return 0;

  const counts = new Map<string, number>();
  for (const word of left) counts.set(word, (counts.get(word) ?? 0) + 1);

  let common = 0;
  for (const word of right) {
    const available = counts.get(word) ?? 0;
    if (available > 0) {
      common += 1;
      counts.set(word, available - 1);
    }
  }
  return (2 * common) / (left.length + right.length);
}

/** Попараграфный diff двух списков абзацев. */
export function diffParagraphs(before: string[], after: string[]): DiffResult {
  const normBefore = before.map(normalize);
  const normAfter = after.map(normalize);

  const parts = diffArrays(normBefore, normAfter);
  const entries: DiffEntry[] = [];

  for (let i = 0; i < parts.length; i++) {
    const part = parts[i];

    if (part.added && part.removed) continue; // обрабатывается ниже

    if (!part.added && !part.removed) {
      for (const text of part.value) {
        entries.push({ op: "equal", before: text, after: text, similarity: 1 });
      }
      continue;
    }

    if (part.removed && !part.added) {
      // Возможно, соседний added — это «изменено»
      const next = parts[i + 1];
      if (next && next.added && !next.removed) {
        pairChanged(part.value, next.value, entries);
        i += 1;
      } else {
        for (const text of part.value) {
          entries.push({ op: "removed", before: text, after: null, similarity: 0 });
        }
      }
      continue;
    }

    if (part.added && !part.removed) {
      for (const text of part.value) {
        entries.push({ op: "added", before: null, after: text, similarity: 0 });
      }
    }
  }

  const summary: DiffSummary = {
    totalBefore: normBefore.length,
    totalAfter: normAfter.length,
    equal: entries.filter((entry) => entry.op === "equal").length,
    added: entries.filter((entry) => entry.op === "added").length,
    removed: entries.filter((entry) => entry.op === "removed").length,
    changed: entries.filter((entry) => entry.op === "changed").length,
    similarityPercent: 0,
  };

  const matched = summary.equal + summary.changed;
  const total = Math.max(1, Math.max(summary.totalBefore, summary.totalAfter));
  summary.similarityPercent = Math.round((matched / total) * 100);

  return { entries, summary };
}

function pairChanged(
  removed: string[],
  added: string[],
  entries: DiffEntry[],
): void {
  const count = Math.max(removed.length, added.length);
  for (let index = 0; index < count; index++) {
    const before = removed[index] ?? null;
    const after = added[index] ?? null;
    if (before !== null && after !== null) {
      const similarity = textSimilarity(before, after);
      if (similarity >= 0.35) {
        entries.push({ op: "changed", before, after, similarity });
      } else {
        entries.push({ op: "removed", before, after: null, similarity: 0 });
        entries.push({ op: "added", before: null, after, similarity: 0 });
      }
    } else if (before !== null) {
      entries.push({ op: "removed", before, after: null, similarity: 0 });
    } else if (after !== null) {
      entries.push({ op: "added", before: null, after, similarity: 0 });
    }
  }
}

/** Сравнивает два документа по абзацам. */
export function compareSpecs(a: DocumentSpec, b: DocumentSpec): DiffResult {
  return diffParagraphs(paragraphs(a), paragraphs(b));
}

/** Построчная разметка `+ / − / ~` для консольного/текстового отчёта. */
export function toUnifiedLines(result: DiffResult): string {
  const lines: string[] = [];
  for (const entry of result.entries) {
    if (entry.op === "equal") lines.push(`  ${entry.before}`);
    else if (entry.op === "added") lines.push(`+ ${entry.after}`);
    else if (entry.op === "removed") lines.push(`- ${entry.before}`);
    else {
      lines.push(`~ было: ${entry.before}`);
      lines.push(`~ стало: ${entry.after}`);
    }
  }
  return lines.join("\n");
}
