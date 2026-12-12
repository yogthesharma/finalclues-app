import type { SVGProps } from "react";

export interface AiMarkProps
  extends Omit<SVGProps<SVGSVGElement>, "width" | "height"> {
  /** Square size in px, matching the Lucide icons it replaces. */
  size?: number;
}

/**
 * The FinalClues AI mark: a speech bubble with a four-point spark inside.
 *
 * It replaces Lucide's generic `Sparkles` wherever the UI talks about the AI
 * (Assist mode, a general answer, the assistant). Drawn on a 24x24 viewBox and
 * painted with `currentColor`, so it inherits the surrounding text colour and
 * sits at the same sizes as the icon it stands in for.
 */
export function AiMark({ size = 16, ...props }: AiMarkProps): React.ReactElement {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      width={size}
      height={size}
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      <path
        d="M7 4h10a3 3 0 0 1 3 3v7a3 3 0 0 1-3 3h-5l-4 3v-3H7a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3Z"
        stroke="currentColor"
        strokeWidth={1.75}
        strokeLinejoin="round"
      />
      <path
        d="M12 7.25l1.15 2.45 2.45 1.15-2.45 1.15L12 14.45l-1.15-2.45-2.45-1.15 2.45-1.15Z"
        fill="currentColor"
      />
    </svg>
  );
}
