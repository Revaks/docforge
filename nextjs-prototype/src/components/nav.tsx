"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";

const ITEMS = [
  { href: "/convert", n: "01", label: "Конвертация" },
  { href: "/digitize", n: "02", label: "Оцифровка" },
  { href: "/compare", n: "03", label: "Сравнение" },
  { href: "/editor", n: "04", label: "Редактор" },
  { href: "/jobs", n: "05", label: "Задачи" },
];

export function Nav() {
  const pathname = usePathname();

  return (
    <header className="sticky top-0 z-40 border-b border-rule bg-paper/95 backdrop-blur-sm">
      <div className="mx-auto flex max-w-6xl items-center justify-between gap-5 px-5">
        <Link href="/" className="flex shrink-0 items-baseline gap-3 py-3">
          <span className="display text-[26px] leading-none">DocForge</span>
          <span className="caps hidden md:block">верстак документов</span>
        </Link>

        <nav className="-mr-3 flex items-center overflow-x-auto">
          {ITEMS.map((item) => {
            const active =
              pathname === item.href || pathname.startsWith(`${item.href}/`);
            return (
              <Link
                key={item.href}
                href={item.href}
                aria-current={active ? "page" : undefined}
                className={`group flex shrink-0 items-baseline gap-1.5 px-3 py-4 font-mono text-[12px] uppercase tracking-[0.12em] transition-colors ${
                  active ? "text-accent" : "text-ink-soft hover:text-ink"
                }`}
              >
                <span
                  className={`text-[10px] ${active ? "text-accent" : "text-muted group-hover:text-accent"}`}
                >
                  {item.n}
                </span>
                {item.label}
              </Link>
            );
          })}
        </nav>
      </div>
    </header>
  );
}
