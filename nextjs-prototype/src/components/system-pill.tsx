"use client";

import { useEffect, useState } from "react";
import type { SystemInfo } from "@/lib/system";

/** Индикация доступности внешних инструментов (в футере). */
export function SystemPill() {
  const [info, setInfo] = useState<SystemInfo | null>(null);

  useEffect(() => {
    let alive = true;
    fetch("/api/system")
      .then((response) => (response.ok ? response.json() : null))
      .then((data: SystemInfo | null) => {
        if (alive && data) setInfo(data);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  if (!info) {
    return <span className="caps">окружение · …</span>;
  }

  const missing = info.tools.filter((tool) => !tool.available);
  const ready = missing.length === 0;

  return (
    <span
      className="caps"
      title={info.tools
        .map((tool) => `${tool.label}: ${tool.available ? "есть" : "нет"}`)
        .join("\n")}
    >
      окружение ·{" "}
      <span style={{ color: ready ? "var(--color-good)" : "var(--color-warn)" }}>
        {ready ? "все инструменты на месте" : `нет: ${missing.map((t) => t.name).join(", ")}`}
      </span>
    </span>
  );
}
