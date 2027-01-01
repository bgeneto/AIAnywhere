/**
 * Custom image sizes
 * Image models take WIDTHxHEIGHT with both sides multiples of 16. The maximum depends on the
 * model and server, so it is left for the server to check.
 */

const STEP = 16;
const MIN_SIDE = 64;
const STORAGE_KEY = 'customImageSize';

/** Nearest valid side, or null when the text is not a number */
export function toValidSide(text: string): number | null {
  const side = parseInt(text, 10);
  return Number.isNaN(side) ? null : Math.max(MIN_SIDE, Math.round(side / STEP) * STEP);
}

/** Width and height of a size such as "1024x768 (4:3 Landscape)" */
export function parseSize(size: string): [number, number] | null {
  const match = size.match(/^(\d+)x(\d+)/);
  return match && [Number(match[1]), Number(match[2])];
}

/** The size as a valid custom one, without any label */
export function toCustomSize(size: string): string | null {
  const sides = parseSize(size)?.map(side => toValidSide(String(side)));
  return sides ? sides.join('x') : null;
}

export function getMegapixels(size: string): string {
  const [width, height] = parseSize(size) ?? [0, 0];
  return `${(width * height / 1e6).toFixed(1)} MP`;
}

export function loadCustomSize(): string | null {
  return toCustomSize(localStorage.getItem(STORAGE_KEY) ?? '');
}

export function saveCustomSize(size: string) {
  localStorage.setItem(STORAGE_KEY, size);
}
