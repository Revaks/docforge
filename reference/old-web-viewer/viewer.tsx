"use client";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  PanelLeft,
  Search,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Minus,
  Plus,
  RotateCw,
  Maximize,
  Minimize,
  FolderOpen,
  Download,
  Scan,
  FileText,
  X,
  Copy,
  Image as Photo,
  Check,
  TextSelect,
  ChevronsLeftRight,
  FileDown,
  LoaderCircle,
} from "lucide-react";
import type { PDFDocumentProxy } from "pdfjs-dist";

type Doc = PDFDocumentProxy;
type Panel = "text" | "search" | null;
const sample = "Современная архитектура.pdf";
const levels = [25, 50, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300];
function Button({
  name,
  children,
  action,
  active = false,
  disabled = false,
  styleName = "",
}: {
  name: string;
  children: ReactNode;
  action: () => void;
  active?: boolean;
  disabled?: boolean;
  styleName?: string;
}) {
  return (
    <button
      type="button"
      title={name}
      aria-label={name}
      disabled={disabled}
      className={`${styleName} ${active ? "active" : ""}`}
      onClick={action}
    >
      {children}
    </button>
  );
}
function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
}
async function readText(doc: Doc, num: number) {
  const content = await (await doc.getPage(num)).getTextContent();
  return content.items
    .map((i) => ("str" in i ? i.str + (i.hasEOL ? "\n" : " ") : ""))
    .join("")
    .trim();
}
async function draw(
  doc: Doc,
  n: number,
  width: number,
  rotation: number,
  density: number,
) {
  const page = await doc.getPage(n);
  const angle = (page.rotate + rotation) % 360;
  const base = page.getViewport({ scale: 1, rotation: angle });
  const scale = Math.min(
    (width * density) / base.width,
    Math.sqrt(16000000 / (base.width * base.height)),
    8192 / Math.max(base.width, base.height),
  );
  const viewport = page.getViewport({ scale, rotation: angle });
  const canvas = document.createElement("canvas");
  canvas.width = Math.ceil(viewport.width);
  canvas.height = Math.ceil(viewport.height);
  await page.render({ canvas, viewport }).promise;
  return canvas;
}
function Sheet({
  doc,
  n,
  width,
  rotation = 0,
  thumb = false,
}: {
  doc: Doc;
  n: number;
  width: number;
  rotation?: number;
  thumb?: boolean;
}) {
  const holder = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = holder.current!;
    let gone = false;
    const io = new IntersectionObserver(
      (entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        io.disconnect();
        draw(
          doc,
          n,
          width,
          rotation,
          thumb ? 1.6 : Math.max(1.5, devicePixelRatio),
        )
          .then((c) => {
            if (!gone) {
              c.setAttribute("aria-label", `Страница ${n}`);
              el.replaceChildren(c);
            }
          })
          .catch(() => {
            if (!gone) el.textContent = "Не удалось отобразить страницу";
          });
      },
      { rootMargin: "220px" },
    );
    io.observe(el);
    return () => {
      gone = true;
      io.disconnect();
    };
  }, [doc, n, width, rotation, thumb]);
  return <div ref={holder} style={{ width }} className="sheet" />;
}
export default function Viewer() {
  const [doc, setDoc] = useState<Doc>();
  const [file, setFile] = useState<File>();
  const [page, setPage] = useState(1);
  const [input, setInput] = useState("1");
  const [zoom, setZoom] = useState(100);
  const [rotation, setRotation] = useState(0);
  const [side, setSide] = useState(true);
  const [panel, setPanel] = useState<Panel>(null);
  const [menu, setMenu] = useState("");
  const [full, setFull] = useState(false);
  const [size, setSize] = useState([800, 1120]);
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<{ n: number; line: string }[]>([]);
  const [searching, setSearching] = useState(false);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState("");
  const [drag, setDrag] = useState(false);
  const [copied, setCopied] = useState(false);
  const upload = useRef<HTMLInputElement>(null);
  const area = useRef<HTMLElement>(null);
  const serial = useRef(0);
  const current = useRef<Doc | null>(null);
  const count = doc?.numPages || 0;
  const name = file?.name || sample;
  function go(n: number) {
    n = Math.min(count, Math.max(1, n || 1));
    setInput(String(n));
    setPage(n);
  }
  async function load(f?: File) {
    const id = ++serial.current;
    setBusy(true);
    setMenu("");
    setNotice("");
    try {
      const pdf = await import("pdfjs-dist");
      pdf.GlobalWorkerOptions.workerSrc = "/pdf.worker.min.mjs";
      const next = await pdf.getDocument(
        f ? { data: await f.arrayBuffer() } : { url: "/sample.pdf" },
      ).promise;
      if (serial.current !== id) {
        await next.destroy();
        return;
      }
      const old = current.current;
      current.current = next;
      setDoc(next);
      setFile(f);
      setPage(1);
      setInput("1");
      setRotation(0);
      setZoom(
        innerWidth < 1100
          ? Math.min(
              100,
              Math.floor((innerWidth - (innerWidth < 850 ? 24 : 240)) / 8),
            )
          : 100,
      );
      setPanel(null);
      setQuery("");
      setResults([]);
      void old?.destroy();
    } catch (e) {
      if (serial.current === id)
        setNotice(
          e instanceof Error && e.name === "PasswordException"
            ? "PDF защищён паролем. Откройте незашифрованную копию."
            : "Не удалось открыть файл. Выберите корректный PDF.",
        );
    } finally {
      if (serial.current === id) setBusy(false);
    }
  }
  useEffect(() => {
    if (window.innerWidth < 850) setSide(false);
    void load();
    const handle = () => setFull(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", handle);
    return () => {
      serial.current++;
      void current.current?.destroy();
      document.removeEventListener("fullscreenchange", handle);
    };
  }, []);
  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(""), 4500);
    return () => clearTimeout(t);
  }, [notice]);
  useEffect(() => {
    let gone = false;
    if (doc) {
      doc
        .getPage(page)
        .then((p) => {
          if (gone) return;
          const viewport = p.getViewport({
            scale: 4 / 3,
            rotation: (p.rotate + rotation) % 360,
          });
          setSize([viewport.width, viewport.height]);
        })
        .catch(() => {});
      setText("");
      setCopied(false);
      readText(doc, page)
        .then((t) => {
          if (!gone) setText(t);
        })
        .catch(() => {});
    }
    area.current?.scrollTo(0, 0);
    document
      .querySelector(".thumb.selected")
      ?.scrollIntoView({ block: "nearest" });
    return () => {
      gone = true;
    };
  }, [doc, page, rotation, side]);
  useEffect(() => {
    if (!doc || panel !== "search" || !query.trim()) {
      setSearching(false);
      setResults([]);
      return;
    }
    let stop = false;
    setSearching(true);
    setResults([]);
    const q = query.trim().toLowerCase();
    const id = setTimeout(async () => {
      try {
        for (let n = 1; n <= doc.numPages && !stop; n++) {
          const t = (await readText(doc, n)).replace(/\s+/g, " ");
          const at = t.toLowerCase().indexOf(q);
          if (!stop && at >= 0)
            setResults((r) => [
              ...r,
              { n, line: t.slice(Math.max(0, at - 25), at + q.length + 55) },
            ]);
        }
      } catch {
        if (!stop) setNotice("Ошибка поиска");
      } finally {
        if (!stop) setSearching(false);
      }
    }, 250);
    return () => {
      stop = true;
      clearTimeout(id);
    };
  }, [doc, panel, query]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") {
        setMenu("");
        setPanel(null);
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "f") {
        e.preventDefault();
        setPanel("search");
        return;
      }
      if (e.target instanceof HTMLInputElement || !count) return;
      if (e.key === "ArrowRight" || e.key === "PageDown") go(page + 1);
      if (e.key === "ArrowLeft" || e.key === "PageUp") go(page - 1);
    }
    function close(e: MouseEvent) {
      if (!(e.target as Element).closest(".dropdown")) setMenu("");
    }
    window.addEventListener("keydown", key);
    window.addEventListener("click", close);
    return () => {
      window.removeEventListener("keydown", key);
      window.removeEventListener("click", close);
    };
  });
  function toggle(m: string) {
    setMenu(menu === m ? "" : m);
  }
  function showPanel(p: Panel) {
    setPanel(p === panel ? null : p);
    if (innerWidth < 1000) setSide(false);
  }
  function fit(both: boolean) {
    const el = area.current!;
    setZoom(
      Math.max(
        5,
        Math.min(
          300,
          Math.floor(
            100 *
              Math.min(
                (el.clientWidth - 48) / size[0],
                both ? (el.clientHeight - 56) / size[1] : Infinity,
              ),
          ),
        ),
      ),
    );
    setMenu("");
  }
  async function download(kind: string) {
    if (!doc) return;
    setBusy(true);
    setMenu("");
    const stem = name.replace(/\.pdf$/i, "");
    try {
      if (kind === "pdf")
        save(
          file ||
            new Blob([new Uint8Array(await doc.getData())], {
              type: "application/pdf",
            }),
          name,
        );
      else if (kind === "txt") {
        const all = [];
        for (let n = 1; n <= count; n++) all.push(await readText(doc, n));
        if (!all.join("").trim()) setNotice("В документе нет текстового слоя");
        else
          save(
            new Blob([all.join("\n\n")], { type: "text/plain;charset=utf-8" }),
            stem + ".txt",
          );
      } else {
        const c = await draw(doc, page, 1800, rotation, 1);
        c.toBlob((b) => {
          if (b) save(b, `${stem}-${page}.png`);
        });
      }
    } catch {
      setNotice("Не удалось сохранить файл");
    } finally {
      setBusy(false);
    }
  }
  return (
    <div
      className="app"
      onDragOver={(e) => {
        e.preventDefault();
        setDrag(true);
      }}
      onDragLeave={(e) => {
        if (!e.relatedTarget) setDrag(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setDrag(false);
        const f = e.dataTransfer.files[0];
        if (f) void load(f);
      }}
    >
      <header>
        <div className="brand">
          <svg width="34" height="36" viewBox="0 0 36 36" fill="none">
            <path fill="#90b6ff" d="M2 7 16 1l16 7-14 7z" />
            <path fill="#5389ff" d="M2 11l16 7 14-6v6l-14 6-16-7z" />
            <path fill="#225cf4" d="M2 21l16 7 14-6v6l-14 7-16-7z" />
            <path fill="#225cf4" d="M2 7l16 7 14-6v6l-14 6-16-7z" />
          </svg>
          DocForge
        </div>
        <i />
        <div className="filename" title={name}>
          <svg viewBox="0 0 26 30" width="24" height="28">
            <path
              d="M4 1h12l7 7v19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V3Z"
              fill="#ffe5e5"
            />
            <path d="M16 1v7h7" fill="#ff9c9d" />
            <rect x="0" y="12" width="23" height="12" rx="2.5" fill="#ef4749" />
            <text x="3" y="21" fontSize="8.3" fill="white" fontWeight="700">
              PDF
            </text>
          </svg>
          <span>{name}</span>
        </div>
        <div className="actions">
          <input
            hidden
            type="file"
            accept="application/pdf,.pdf"
            ref={upload}
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void load(f);
              e.target.value = "";
            }}
          />
          <Button
            name="Открыть файл"
            styleName="open"
            action={() => upload.current?.click()}
          >
            <FolderOpen />
            <span>Открыть файл</span>
          </Button>
          <div className="dropdown">
            <Button
              styleName="primary"
              name="Экспорт"
              action={() => toggle("export")}
              disabled={!doc || busy}
            >
              <Download />
              <span>Экспорт</span>
              <ChevronDown size={15} />
            </Button>
            {menu === "export" && (
              <div className="menu right">
                <button onClick={() => download("pdf")}>
                  <FileDown />
                  Исходный PDF
                </button>
                <button onClick={() => download("txt")}>
                  <FileText />
                  Текст документа (.txt)
                </button>
                <button onClick={() => download("png")}>
                  <Photo />
                  Страница (.png)
                </button>
              </div>
            )}
          </div>
        </div>
      </header>
      <nav>
        <div className="controls">
          <Button
            name="Панель страниц"
            active={side}
            action={() => {
              setSide(!side);
              if (innerWidth < 1000) setPanel(null);
            }}
          >
            <PanelLeft />
          </Button>
          <i />
          <Button
            name="Поиск в документе"
            active={panel === "search"}
            action={() => showPanel("search")}
          >
            <Search />
          </Button>
        </div>
        <div className="controls middle">
          <Button
            name="Предыдущая страница"
            action={() => go(page - 1)}
            disabled={page <= 1}
          >
            <ChevronLeft />
          </Button>
          <input
            aria-label="Номер страницы"
            className="number"
            value={input}
            onFocus={(e) => e.target.select()}
            onChange={(e) => setInput(e.target.value.replace(/\D/g, ""))}
            onBlur={() => go(+input)}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
            }}
          />
          <span className="total">из {count || "—"}</span>
          <Button
            name="Следующая страница"
            action={() => go(page + 1)}
            disabled={page >= count}
          >
            <ChevronRight />
          </Button>
          <i />
          <Button
            name="Уменьшить"
            disabled={zoom <= 10}
            action={() =>
              setZoom([...levels].reverse().find((z) => z < zoom) || 10)
            }
          >
            <Minus />
          </Button>
          <div className="dropdown">
            <Button
              name="Масштаб"
              styleName="scale"
              action={() => toggle("zoom")}
            >
              {zoom}%<ChevronDown size={14} />
            </Button>
            {menu === "zoom" && (
              <div className="menu zoom">
                <button onClick={() => fit(false)}>
                  <ChevronsLeftRight />
                  По ширине
                </button>
                <button onClick={() => fit(true)}>
                  <Scan />
                  Вся страница
                </button>
                {levels.map((z) => (
                  <button
                    className={zoom === z ? "active" : ""}
                    key={z}
                    onClick={() => {
                      setZoom(z);
                      setMenu("");
                    }}
                  >
                    {z}%
                  </button>
                ))}
              </div>
            )}
          </div>
          <Button
            name="Увеличить"
            disabled={zoom >= 300}
            action={() => setZoom(levels.find((z) => z > zoom) || 300)}
          >
            <Plus />
          </Button>
          <i />
          <Button
            styleName="desktop"
            name="Вписать страницу"
            action={() => fit(true)}
          >
            <Scan />
          </Button>
          <Button
            name="Повернуть вправо"
            action={() => setRotation((rotation + 90) % 360)}
          >
            <RotateCw />
          </Button>
        </div>
        <div className="controls end">
          <Button
            styleName="textBtn"
            name="Текст страницы"
            active={panel === "text"}
            action={() => showPanel("text")}
          >
            <TextSelect />
            <span>Текст</span>
          </Button>
          <i />
          <Button
            styleName="desktop"
            name={full ? "Выйти из полноэкранного режима" : "На весь экран"}
            action={async () => {
              try {
                if (full) await document.exitFullscreen();
                else await document.documentElement.requestFullscreen();
              } catch {
                setNotice("Полноэкранный режим недоступен");
              }
            }}
          >
            {full ? <Minimize /> : <Maximize />}
          </Button>
        </div>
      </nav>
      <div className="workspace">
        {side && (
          <aside>
            <h2>
              Страницы <small>{count}</small>
            </h2>
            <div className="thumbs">
              {doc &&
                Array.from({ length: count }, (_, i) => (
                  <button
                    className={`thumb ${page === i + 1 ? "selected" : ""}`}
                    key={i}
                    onClick={() => {
                      go(i + 1);
                      if (innerWidth < 850) setSide(false);
                    }}
                  >
                    <Sheet doc={doc} n={i + 1} width={128} thumb />
                    <span>{i + 1}</span>
                  </button>
                ))}
            </div>
          </aside>
        )}
        <main ref={area}>
          {doc && (
            <Sheet
              key={page + name}
              doc={doc}
              n={page}
              width={Math.round((size[0] * zoom) / 100)}
              rotation={rotation}
            />
          )}
        </main>
        {panel && (
          <section className="panel">
            <h2>
              {panel === "text" ? "Текст страницы " + page : "Поиск"}
              <Button name="Закрыть" action={() => setPanel(null)}>
                <X />
              </Button>
            </h2>
            {panel === "text" ? (
              <>
                <pre>{text || "На странице нет текстового слоя."}</pre>
                <Button
                  name="Копировать текст"
                  disabled={!text}
                  styleName="open"
                  action={async () => {
                    try {
                      await navigator.clipboard.writeText(text);
                      setCopied(true);
                      setTimeout(() => setCopied(false), 2000);
                    } catch {
                      setNotice("Выделите текст и скопируйте вручную");
                    }
                  }}
                >
                  {copied ? <Check /> : <Copy />}
                  {copied ? "Скопировано" : "Копировать текст"}
                </Button>
              </>
            ) : (
              <>
                <input
                  autoFocus
                  placeholder="Найти в документе"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
                {query.trim() && (
                  <p>
                    {searching
                      ? "Поиск…"
                      : `Найдено страниц: ${results.length}`}
                  </p>
                )}
                {results.map((r) => (
                  <button
                    key={r.n}
                    onClick={() => {
                      go(r.n);
                      if (innerWidth < 850) setPanel(null);
                    }}
                    className="result"
                  >
                    <b>Страница {r.n}</b>
                    {r.line}
                  </button>
                ))}
              </>
            )}
          </section>
        )}
      </div>
      {busy && (
        <div className="loading">
          <LoaderCircle />
        </div>
      )}
      {drag && <div className="drag">Отпустите PDF здесь</div>}
      {notice && (
        <div role="status" className="notice">
          {notice}
        </div>
      )}
    </div>
  );
}
