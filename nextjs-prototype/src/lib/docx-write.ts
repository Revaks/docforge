/**
 * Запись `DocumentSpec` → DOCX (собственный OPC-writer на `docx`).
 *
 * Поддерживаемые блоки: title, heading, paragraph, list, quote, table,
 * figure, footnote, caption. Таблица в модели хранится как текст: строки —
 * `\n`, ячейки — `\t`.
 */
import {
  AlignmentType,
  BorderStyle,
  Document,
  HeadingLevel,
  LevelFormat,
  Packer,
  Paragraph,
  Table,
  TableCell,
  TableRow,
  TextRun,
  WidthType,
} from "docx";
import type { Block, DocumentSpec, PageSpec } from "./spec";

function runsFor(block: Block, sizeHalfPoints?: number): TextRun[] {
  const spans = block.spans.length > 0 ? block.spans : [{ text: block.text, bold: false, italic: false, lang: null, note_ref: null }];
  return spans.map(
    (span) =>
      new TextRun({
        text: span.text,
        bold: span.bold,
        italics: span.italic,
        size: sizeHalfPoints,
      }),
  );
}

function tableFrom(block: Block): Table {
  const rows = block.text
    .split("\n")
    .map((row) => row.split("\t"))
    .filter((row) => row.some((cell) => cell.trim().length > 0));

  return new Table({
    width: { size: 100, type: WidthType.PERCENTAGE },
    rows: rows.map(
      (cells) =>
        new TableRow({
          children: cells.map(
            (cell) =>
              new TableCell({
                children: [
                  new Paragraph({ children: [new TextRun({ text: cell.trim() })] }),
                ],
              }),
          ),
        }),
    ),
  });
}

function blockToChildren(block: Block, pageBreakBefore: boolean): (Paragraph | Table)[] {
  const common = { pageBreakBefore };

  switch (block.kind) {
    case "title":
      return [
        new Paragraph({
          ...common,
          heading: HeadingLevel.TITLE,
          children: runsFor(block),
        }),
      ];
    case "heading":
      return [
        new Paragraph({
          ...common,
          heading: HeadingLevel.HEADING_2,
          spacing: { before: 240, after: 120 },
          children: runsFor(block),
        }),
      ];
    case "list":
      return [
        new Paragraph({
          ...common,
          bullet: { level: 0 },
          spacing: { after: 60 },
          children: runsFor(block),
        }),
      ];
    case "quote":
      return [
        new Paragraph({
          ...common,
          indent: { left: 720, right: 480 },
          spacing: { before: 80, after: 80 },
          children: runsFor(block, 22).map((run) => run),
        }),
      ];
    case "table":
      return [tableFrom(block)];
    case "footnote":
      return [
        new Paragraph({
          ...common,
          spacing: { after: 40 },
          children: runsFor(block, 16),
        }),
      ];
    case "caption":
    case "figure":
      return [
        new Paragraph({
          ...common,
          alignment: AlignmentType.CENTER,
          spacing: { before: 60, after: 160 },
          children: runsFor(block, 18),
        }),
      ];
    default:
      return [
        new Paragraph({
          ...common,
          alignment: AlignmentType.JUSTIFIED,
          spacing: { after: 140, line: 300 },
          children: runsFor(block),
        }),
      ];
  }
}

/** Собирает DOCX из модели документа. */
export async function writeDocx(spec: DocumentSpec): Promise<Uint8Array> {
  const children: (Paragraph | Table)[] = [];

  spec.pages.forEach((page: PageSpec, index) => {
    page.blocks.forEach((block, blockIndex) => {
      const pageBreak = index > 0 && blockIndex === 0;
      children.push(...blockToChildren(block, pageBreak));
    });
  });

  if (children.length === 0) {
    children.push(
      new Paragraph({
        children: [new TextRun({ text: "Документ не содержит текста.", italics: true })],
      }),
    );
  }

  const doc = new Document({
    title: spec.title || "Документ DocForge",
    creator: spec.author || "DocForge",
    description: "Собрано в DocForge",
    styles: {
      default: {
        document: {
          run: { font: "Times New Roman", size: 24 },
        },
      },
    },
    numbering: {
      config: [
        {
          reference: "docforge-bullets",
          levels: [
            {
              level: 0,
              format: LevelFormat.BULLET,
              text: "•",
              alignment: AlignmentType.LEFT,
              style: {
                paragraph: {
                  indent: { left: 720, hanging: 360 },
                },
              },
            },
          ],
        },
      ],
    },
    sections: [
      {
        properties: {
          page: {
            margin: {
              top: 1134,
              right: 1134,
              bottom: 1134,
              left: 1134,
            },
          },
        },
        children,
      },
    ],
  });

  const buffer = await Packer.toBuffer(doc);
  return new Uint8Array(buffer);
}

/** Простая проверка пустой таблицы/стилей (для тестов). */
export const DOCX_SUPPORTED_KINDS = [
  "title",
  "heading",
  "paragraph",
  "list",
  "quote",
  "table",
  "figure",
  "footnote",
  "caption",
] as const;

export { BorderStyle };
