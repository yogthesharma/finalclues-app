/**
 * Join class names, dropping falsy values. The components in `ui/` are written
 * by hand and never fight over the same utility, so a full `tailwind-merge`
 * pass is not worth its weight in the bundle.
 */
export type ClassValue = string | number | false | null | undefined;

export function cn(...values: ClassValue[]): string {
  return values.filter(Boolean).join(" ");
}
