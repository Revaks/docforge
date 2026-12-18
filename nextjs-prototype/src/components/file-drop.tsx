"use client";

import { useRef, useState } from "react";

interface Props {
  label?: string;
  hint?: string;
  accept?: string;
  disabled?: boolean;
  onFile: (file: File) => void;
}

/** Область перетаскивания файла (drag & drop + выбор через диалог). */
export function FileDrop({ label, hint, accept, disabled, onFile }: Props) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [active, setActive] = useState(false);
  const [fileName, setFileName] = useState<string | null>(null);

  const take = (file: File | undefined | null) => {
    if (!file || disabled) return;
    setFileName(file.name);
    onFile(file);
  };

  return (
    <div
      className="dropzone flex flex-col items-center justify-center gap-2 px-6 py-10 text-center"
      data-active={active}
      onDragOver={(event) => {
        event.preventDefault();
        if (!disabled) setActive(true);
      }}
      onDragLeave={() => setActive(false)}
      onDrop={(event) => {
        event.preventDefault();
        setActive(false);
        take(event.dataTransfer.files?.[0]);
      }}
    >
      <input
        ref={inputRef}
        type="file"
        accept={accept}
        className="sr-only"
        onChange={(event) => take(event.target.files?.[0])}
      />

      <p className="caps">{label ?? "перетащите файл сюда"}</p>
      <p className="max-w-md text-[15px] text-ink-soft">
        {fileName ?? hint ?? "или"}
      </p>

      <button
        type="button"
        className="btn btn-ghost btn-sm mt-2"
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
      >
        выбрать файл
      </button>
    </div>
  );
}
