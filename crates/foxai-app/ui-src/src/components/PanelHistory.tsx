import {
  ChevronDown,
  Code,
  FolderTree,
  History,
  MessageSquareText,
  Network,
  Presentation,
} from "lucide-react";

import {
  panelViewLabel,
  type PanelHistoryItem,
} from "../state/panel";
import { restorePanel, useOverlay } from "../state/overlay";
import { Menu } from "./ui/Menu";

function ViewIcon({ view }: { view: string }): React.ReactElement {
  const Icon =
    view === "board"
      ? Network
      : view === "code"
        ? Code
        : view === "project"
          ? FolderTree
          : view === "story"
            ? Presentation
            : MessageSquareText;
  return <Icon size={13} strokeWidth={1.75} aria-hidden="true" />;
}

/**
 * The "Earlier" control in the detail header (C15 §1).
 *
 * It appears only when the server's archive has items and lists each archived
 * topic with its title and view icon. Picking one sends `panel.restore`; the
 * server then sends the board or window frames that refill the panel.
 */
export function EarlierMenu(): React.ReactElement | null {
  const items = useOverlay((s) => s.panelHistory);
  if (!items.length) return null;

  return (
    <Menu
      label="Earlier topics"
      tooltip="Earlier topics"
      align="end"
      className="shrink-0"
      triggerClassName="h-7 gap-1 px-2 text-xs text-muted-foreground"
      popupClassName="menu-surface"
      trigger={
        <>
          <History size={13} strokeWidth={1.75} aria-hidden="true" />
          <span>Earlier</span>
          <ChevronDown size={11} strokeWidth={1.75} aria-hidden="true" />
        </>
      }
      items={items.map((item: PanelHistoryItem) => ({
        label: item.title || "Earlier topic",
        icon: <ViewIcon view={item.view} />,
        hint: panelViewLabel(item.view),
        onSelect: () => restorePanel(item),
      }))}
    />
  );
}
