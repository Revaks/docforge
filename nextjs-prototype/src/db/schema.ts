import {
  integer,
  jsonb,
  pgTable,
  text,
  timestamp,
  uuid,
  varchar,
} from "drizzle-orm/pg-core";
import type { DocumentSpec } from "@/lib/spec";

/** Документ: загруженный файл, разобранный в единую модель `DocumentSpec`. */
export const documents = pgTable("documents", {
  id: uuid("id").defaultRandom().primaryKey(),
  name: varchar("name", { length: 255 }).notNull(),
  /** pdf | docx | image */
  kind: varchar("kind", { length: 16 }).notNull(),
  title: varchar("title", { length: 512 }).notNull().default(""),
  language: varchar("language", { length: 16 }).notNull().default("ru"),
  spec: jsonb("spec").$type<DocumentSpec>().notNull(),
  pageCount: integer("page_count").notNull().default(0),
  blockCount: integer("block_count").notNull().default(0),
  /** Путь к исходному файлу относительно каталога данных. */
  sourcePath: text("source_path"),
  createdAt: timestamp("created_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
});

/** Ревизии документа: снимок `DocumentSpec` до/после правки в редакторе. */
export const revisions = pgTable("revisions", {
  id: uuid("id").defaultRandom().primaryKey(),
  documentId: uuid("document_id")
    .notNull()
    .references(() => documents.id, { onDelete: "cascade" }),
  spec: jsonb("spec").$type<DocumentSpec>().notNull(),
  note: text("note"),
  createdAt: timestamp("created_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
});

/** Задачи: convert | digitize | compare. */
export const jobs = pgTable("jobs", {
  id: uuid("id").defaultRandom().primaryKey(),
  /** convert | digitize | compare | export */
  kind: varchar("kind", { length: 16 }).notNull(),
  /** queued | running | done | failed */
  status: varchar("status", { length: 16 }).notNull().default("queued"),
  stage: text("stage"),
  progress: integer("progress").notNull().default(0),
  input: jsonb("input").$type<Record<string, unknown>>(),
  output: jsonb("output").$type<Record<string, unknown>>(),
  error: text("error"),
  createdAt: timestamp("created_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
  updatedAt: timestamp("updated_at", { withTimezone: true })
    .notNull()
    .defaultNow(),
});

export type DocumentRow = typeof documents.$inferSelect;
export type RevisionRow = typeof revisions.$inferSelect;
export type JobRow = typeof jobs.$inferSelect;
