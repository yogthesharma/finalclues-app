/**
 * The FinalClues glyph (the same path as `public/logo.svg`), painted with
 * `currentColor` so it takes the surrounding ink. Sizing is left to the caller.
 */
export function BrandMark({ className }: { className?: string }): React.ReactElement {
  return (
    <svg
      viewBox="0 0 56 48"
      fill="none"
      className={className}
      aria-hidden="true"
      focusable="false"
    >
      <path
        d="M56 11.8L46.4 0H21.8L31.4 11.8L21.8 23.6L12.2 11.8L21.8 0H9.59999L0 11.8L9.59999 23.6L0 35.4L9.59999 47.2H34.3L24.6 35.4L34.3 23.6L43.9 35.4L34.3 47.2H46.4L56 35.4L46.4 23.6L56 11.8Z"
        fill="currentColor"
      />
    </svg>
  );
}
