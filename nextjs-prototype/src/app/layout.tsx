import type { Metadata } from "next";
import Link from "next/link";
import { Nav } from "@/components/nav";
import { SystemPill } from "@/components/system-pill";
import "./globals.css";

export const metadata: Metadata = {
  title: {
    default: "DocForge — верстак документов",
    template: "%s · DocForge",
  },
  description:
    "Оцифровка, конвертация, редактирование и сравнение документов — локально, без облака.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="ru">
      <head>
        <link rel="preconnect" href="https://fonts.googleapis.com" />
        <link rel="preconnect" href="https://fonts.gstatic.com" crossOrigin="anonymous" />
        <link
          href="https://fonts.googleapis.com/css2?family=IBM+Plex+Mono:wght@400;500&family=IBM+Plex+Sans:wght@400;500;600&family=Playfair+Display:ital,wght@0,700;0,900;1,700&display=swap"
          rel="stylesheet"
        />
      </head>
      <body className="min-h-screen">
        <Nav />

        <div className="mx-auto max-w-6xl px-5">
          <div className="flex items-center justify-between gap-4 border-b border-rule py-2">
            <span className="caps">цифровая типография · локальный стенд</span>
            <SystemPill />
          </div>
        </div>

        <main className="mx-auto max-w-6xl px-5 pb-24">{children}</main>

        <footer className="mx-auto max-w-6xl px-5 pb-10">
          <div className="flex flex-col gap-3 border-t border-rule pt-5 sm:flex-row sm:items-center sm:justify-between">
            <span className="caps">
              DocForge · данные не покидают машину · этап «каркас и ядро»
            </span>
            <span className="caps flex gap-4">
              <Link href="/convert" className="hover:text-accent">
                конвертация
              </Link>
              <Link href="/digitize" className="hover:text-accent">
                оцифровка
              </Link>
              <Link href="/jobs" className="hover:text-accent">
                задачи
              </Link>
            </span>
          </div>
        </footer>
      </body>
    </html>
  );
}
