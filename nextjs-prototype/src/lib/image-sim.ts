/**
 * Схожесть страниц сканов: попиксельное сравнение изображений (MAD)
 * с приведением к общему размеру.
 */
import type { DocumentSpec } from "./spec";

export interface DecodedImage {
  data: Uint8Array;
  width: number;
  height: number;
}

function isPng(bytes: Uint8Array): boolean {
  return (
    bytes.length > 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47
  );
}

/** Декодирует PNG/JPEG в RGBA-пиксели. */
export async function decodeImage(bytes: Uint8Array): Promise<DecodedImage> {
  const buffer = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);

  if (isPng(bytes)) {
    const { PNG } = await import("pngjs");
    const png = PNG.sync.read(buffer);
    return {
      data: new Uint8Array(png.data.buffer, png.data.byteOffset, png.data.byteLength),
      width: png.width,
      height: png.height,
    };
  }

  const jpeg = await import("jpeg-js");
  const decoder = (jpeg as unknown as { decode: typeof import("jpeg-js").decode }).decode;
  const decoded = decoder(buffer, { useTArray: true, formatAsRGBA: true });
  return {
    data: new Uint8Array(decoded.data.buffer, decoded.data.byteOffset, decoded.data.byteLength),
    width: decoded.width,
    height: decoded.height,
  };
}

/** Серая карта из RGBA. */
function toGray(image: DecodedImage): Uint8ClampedArray {
  const { data } = image;
  const out = new Uint8ClampedArray(image.width * image.height);
  for (let i = 0, j = 0; i < out.length; i += 1, j += 4) {
    out[i] = (data[j] * 299 + data[j + 1] * 587 + data[j + 2] * 114) / 1000;
  }
  return out;
}

/** Приводит серую карту к размеру targetW × targetH (nearest neighbor). */
function resizeGray(
  gray: Uint8ClampedArray,
  width: number,
  height: number,
  targetW: number,
  targetH: number,
): Uint8ClampedArray {
  if (width === targetW && height === targetH) return gray;
  const out = new Uint8ClampedArray(targetW * targetH);
  for (let y = 0; y < targetH; y += 1) {
    const sy = Math.min(height - 1, Math.floor((y * height) / targetH));
    for (let x = 0; x < targetW; x += 1) {
      const sx = Math.min(width - 1, Math.floor((x * width) / targetW));
      out[y * targetW + x] = gray[sy * width + sx];
    }
  }
  return out;
}

/** Схожесть двух изображений: 1 − MAD/255 (0..1). */
export function imageSimilarity(a: DecodedImage, b: DecodedImage): number {
  const targetW = 160;
  const targetH = Math.max(
    1,
    Math.round((targetW * a.height) / Math.max(1, a.width)),
  );

  const grayA = resizeGray(toGray(a), a.width, a.height, targetW, targetH);
  const grayB = resizeGray(toGray(b), b.width, b.height, targetW, targetH);

  let sum = 0;
  for (let i = 0; i < grayA.length; i += 1) {
    sum += Math.abs(grayA[i] - grayB[i]);
  }
  const mad = sum / Math.max(1, grayA.length);
  return Math.max(0, Math.min(1, 1 - mad / 255));
}

/**
 * Постраничная схожесть двух документов, у которых есть растр страниц
 * (сканы). Страницы сравниваются попарно по индексу.
 */
export async function compareScanPages(
  a: DocumentSpec,
  b: DocumentSpec,
  load: (relative: string) => Promise<DecodedImage>,
): Promise<Array<{ page: number; similarity: number }>> {
  const count = Math.min(a.pages.length, b.pages.length);
  const out: Array<{ page: number; similarity: number }> = [];

  for (let index = 0; index < count; index += 1) {
    const left = a.pages[index].image;
    const right = b.pages[index].image;
    if (!left || !right) continue;
    try {
      const [imgA, imgB] = await Promise.all([load(left.path), load(right.path)]);
      const similarity = imageSimilarity(imgA, imgB);
      out.push({ page: index + 1, similarity: Math.round(similarity * 100) / 10 });
    } catch {
      /* страницу не удалось сравнить — пропускаем */
    }
  }

  return out;
}
