import { ChevronLeft, Folder, Pencil, Plus, Trash2 } from "lucide-react";
import { useState } from "react";

import {
  createFolder,
  deleteFolder,
  openFolderPicker,
  renameFolder,
  startMeeting,
  useOverlay,
} from "../../state/overlay";
import {
  EmptyState,
} from "./HomePage";
import {
  InlineConfirm,
  InlineEditor,
  MeetingRow,
  SeriesRow,
  type Editing,
} from "../MeetingList";
import { Button } from "../ui/Button";
import { Stagger, StaggerItem } from "../ui/Stagger";

const NAME = (a: { name?: string }, b: { name?: string }) =>
  String(a.name ?? "").localeCompare(String(b.name ?? ""));

/**
 * Series: the list of recurring meetings, and (when one is drilled open from
 * the sidebar) that Series' meetings. A Series remembers earlier meetings, so
 * it is the place to see a recurring meeting's history.
 */
export function SeriesPage({
  seriesId,
  onOpenSeries,
  onClose,
}: {
  seriesId: string | null;
  onOpenSeries: (id: string) => void;
  onClose: () => void;
}): React.ReactElement {
  const meetings = useOverlay((s) => s.meetings);
  const [editing, setEditing] = useState<Editing>(null);
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];
  const folders = (meetings.folders ?? []).slice().sort(NAME);

  if (seriesId) {
    const series = folders.find((folder) => folder.id === seriesId);
    if (!series) {
      return (
        <section aria-label="Series" className="shell-page flex flex-col gap-3">
          <p className="text-sm text-muted-foreground">This series is no longer available.</p>
          <div>
            <Button variant="secondary" onClick={onClose}>
              <ChevronLeft size={14} strokeWidth={1.75} aria-hidden="true" />
              All series
            </Button>
          </div>
        </section>
      );
    }
    const items = list.filter(
      (meeting) => !meeting.folderAuto && meeting.folderId === series.id,
    );
    const renaming = editing?.type === "folder" && editing.id === series.id;
    const confirming = editing?.type === "confirm-folder" && editing.id === series.id;
    return (
      <section
        aria-label={`Series ${series.name}`}
        className="shell-page flex flex-col gap-3"
      >
        <button
          type="button"
          onClick={onClose}
          className="inline-flex w-fit cursor-pointer items-center gap-1 rounded-full px-1 text-sm font-medium text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <ChevronLeft size={14} strokeWidth={1.75} aria-hidden="true" />
          All series
        </button>

        {renaming ? (
          <InlineEditor
            value={series.name}
            placeholder="Series name"
            onSave={(name) => {
              setEditing(null);
              renameFolder(series.id, name);
            }}
            onCancel={() => setEditing(null)}
          />
        ) : confirming ? (
          <InlineConfirm
            question="Delete this series? Its meetings stay in automatic series."
            onConfirm={() => {
              setEditing(null);
              deleteFolder(series.id);
              onClose();
            }}
            onCancel={() => setEditing(null)}
          />
        ) : (
          <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div className="min-w-0">
              <h1 className="font-heading text-xl leading-tight font-medium">
                {series.name || "Series"}
              </h1>
              <p className="mt-1 text-sm text-muted-foreground">
                This Series remembers earlier meetings and keeps them together.
              </p>
            </div>
            <div className="home-actions flex shrink-0 flex-wrap items-center gap-2">
              <Button variant="primary" onClick={() => void startMeeting(series.id)}>
                <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
                New meeting
              </Button>
              <Button
                variant="secondary"
                onClick={() => setEditing({ type: "folder", id: series.id })}
              >
                <Pencil size={14} strokeWidth={1.75} aria-hidden="true" />
                Rename
              </Button>
              <Button
                variant="danger"
                onClick={() => setEditing({ type: "confirm-folder", id: series.id })}
              >
                <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
                Delete
              </Button>
            </div>
          </div>
        )}

        {items.length === 0 ? (
          <EmptyState
            title="No meetings yet"
            hint="Start a meeting in this series to build its history."
          />
        ) : (
          <Stagger className="flex flex-col gap-1.5">
            {items.map((meeting) => (
              <StaggerItem key={meeting.id}>
                <MeetingRow
                  meeting={meeting}
                  folders={folders}
                  editing={editing}
                  setEditing={setEditing}
                />
              </StaggerItem>
            ))}
          </Stagger>
        )}
      </section>
    );
  }

  return (
    <section aria-label="Series" className="shell-page flex flex-col gap-3">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0">
          <h1 className="font-heading text-xl leading-tight font-medium">Series</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            A Series is a recurring meeting — a daily scrum, a weekly review — that remembers
            earlier meetings.
          </p>
        </div>
        <div className="home-actions flex shrink-0 flex-wrap items-center gap-2">
          <Button variant="primary" onClick={() => void startMeeting(null)}>
            <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
            Quick meeting
          </Button>
          <Button
            variant="secondary"
            aria-haspopup="dialog"
            data-tooltip="Pick or create a series, then start a meeting in it"
            onClick={openFolderPicker}
          >
            <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
            Series meeting
          </Button>
        </div>
      </div>

      {editing?.type === "new-folder" && (
        <InlineEditor
          value=""
          placeholder="Series name"
          onSave={(name) => {
            setEditing(null);
            createFolder(name);
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      {folders.length === 0 ? (
        <EmptyState
          title="No series yet"
          hint="Create a series to group a recurring meeting and remember its earlier calls."
        />
      ) : (
        <Stagger className="flex flex-col gap-1.5">
          {folders.map((folder) => (
            <StaggerItem key={folder.id}>
              <SeriesRow
                series={folder}
                count={
                  list.filter(
                    (meeting) => !meeting.folderAuto && meeting.folderId === folder.id,
                  ).length
                }
                onOpen={() => onOpenSeries(folder.id)}
                startInSeries={() => void startMeeting(folder.id)}
              />
            </StaggerItem>
          ))}
        </Stagger>
      )}

      <div>
        <Button variant="secondary" onClick={() => setEditing({ type: "new-folder" })}>
          <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
          New series
        </Button>
      </div>
    </section>
  );
}
