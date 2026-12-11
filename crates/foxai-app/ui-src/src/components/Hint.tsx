import { cn } from "../lib/cn";
import { hintHtml } from "../lib/pretty";

/** A help paragraph whose `inline code` spans render as `<code>`. */
export function Hint({
  text,
  className,
}: {
  text: string;
  className?: string;
}): React.ReactElement {
  return (
    <p
      className={cn("text-sm text-muted-foreground", className)}
      dangerouslySetInnerHTML={{ __html: hintHtml(text) }}
    />
  );
}
