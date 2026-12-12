import { Calendar, Folder, Pencil, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { cn } from "../lib/cn";
import { formatDate } from "../lib/format";
import type { Folder as Series, Meeting } from "../lib/types";
import {
  closeFolderPicker,
  createFolderAndStart,
  deleteFolder,
  deleteMeeting,
  folderPickerStore,
  moveMeeting,
  openMeeting,
  renameFolder,
  renameMeeting,
  saveMeetingAsFolder,
  setHomeError,
  startMeeting,
  useOverlay,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { IconButton } from "./ui/IconButton";
import { Input } from "./ui/Input";

/**
 * The meeting list pieces shared by the Home, Series and Meetings pages. The
 * UI calls a meeting group a "Series" (the data still calls it a folder), and
 * the inline rename/delete rows are the same everywhere so editing behaves
 * identically wherever a meeting or a Series is listed.
 */

export type Editing =
  | { type: "meeting"; id: string }
  | { type: "folder"; id: string }
  | { type: "save-folder"; meeting: Meeting }
  | { type: "new-folder" }
  | { type: "confirm-meeting"; id: string }
  | { type: "confirm-folder"; id: string }
  | null;

export function InlineEditor({
  value,
  placeholder,
  onSave,
  onCancel,
}: {
  value: string;
  placeholder: string;
  onSave: (value: string) => void;
  onCancel: () => void;
}): React.ReactElement {
  const [text, setText] = useState(value);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const save = () => {
    const next = text.trim();
    if (!next) {
      ref.current?.focus();
      return;
    }
    onSave(next);
  };
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2 p-1">
      <Input
        ref={ref}
        value={text}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            save();
          } else if (event.key === "Escape") {
            event.preventDefault();
            onCancel();
          }
        }}
      />
      <Button variant="primary" onClick={save}>
        Save
      </Button>
      <Button variant="secondary" onClick={onCancel}>
        Cancel
      </Button>
    </div>
  );
}

export function InlineConfirm({
  question,
  onConfirm,
  onCancel,
}: {
  question: string;
  onConfirm: () => void;
  onCancel: () => void;
}): React.ReactElement {
  return (
    <div className="flex min-w-0 flex-1 flex-col items-start gap-2 p-1">
      <p className="text-sm text-foreground">{question}</p>
      <div className="flex gap-2">
        <Button variant="danger" onClick={onConfirm}>
          Delete
        </Button>
        <Button variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** One meeting row with its Series picker and rename/delete controls. */
export function MeetingRow({
  meeting,
  folders,
  editing,
  setEditing,
}: {
  meeting: Meeting;
  folders: Series[];
  editing: Editing;
  setEditing: (editing: Editing) => void;
}): React.ReactElement {
  const editingThis =
    (editing?.type === "meeting" && editing.id === meeting.id) ||
    (editing?.type === "confirm-meeting" && editing.id === meeting.id) ||
    (editing?.type === "save-folder" && editing.meeting.id === meeting.id);

  if (editing?.type === "meeting" && editing.id === meeting.id) {
    return (
      <div className="meeting-row flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1">
        <InlineEditor
          value={meeting.title || ""}
          placeholder="Meeting name"
          onSave={(title) => {
            setEditing(null);
            renameMeeting(meeting.id, title);
          }}
          onCancel={() => setEditing(null)}
        />
      </div>
    );
  }
  if (editing?.type === "confirm-meeting" && editing.id === meeting.id) {
    return (
      <div className="meeting-row flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1">
        <InlineConfirm
          question="Delete this meeting?"
          onConfirm={() => {
            setEditing(null);
            deleteMeeting(meeting.id);
          }}
          onCancel={() => setEditing(null)}
        />
      </div>
    );
  }
  if (editing?.type === "save-folder" && editing.meeting.id === meeting.id) {
    return (
      <div className="meeting-row flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1">
        <InlineEditor
          value={meeting.folderName || meeting.title || ""}
          placeholder="Series name"
          onSave={(name) => {
            setEditing(null);
            void saveMeetingAsFolder(meeting.id, name).catch((error) =>
              setHomeError(String(error)),
            );
          }}
          onCancel={() => setEditing(null)}
        />
      </div>
    );
  }

  const bits = [formatDate(meeting.created)];
  if (meeting.turns) bits.push(`${meeting.turns} ${meeting.turns === 1 ? "turn" : "turns"}`);
  if (meeting.topic) bits.push(meeting.topic);

  return (
    <div
      className={cn(
        "meeting-row flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1 transition-[color,background-color,border-color,box-shadow] duration-150 hover:border-input hover:bg-muted/65 hover:shadow-sm",
        editingThis && "ring-1 ring-ring",
      )}
    >
      <button
        type="button"
        onClick={() => void openMeeting(meeting.id)}
        className="flex min-w-0 flex-1 cursor-pointer flex-col items-start gap-px rounded-sm px-1 py-1 text-left outline-none hover:bg-muted/65 focus-visible:ring-2 focus-visible:ring-ring"
      >
        <span className="max-w-full truncate text-sm font-semibold text-foreground">
          {meeting.title || "Meeting"}
        </span>
        <span className="max-w-full truncate text-sm text-muted-foreground tabular-nums">
          {bits.filter(Boolean).join(" · ")}
        </span>
      </button>
      <div className="meeting-actions flex shrink-0 items-center gap-1">
        <select
          aria-label={`Series for ${meeting.title || "this meeting"}`}
          value={meeting.folderAuto ? "" : meeting.folderId || ""}
          onChange={(event) => moveMeeting(meeting.id, event.target.value || null)}
          className="max-w-[110px] rounded-[10px] border border-input bg-muted/65 px-1 py-0.5 text-xs text-muted-foreground"
        >
          <option value="">Automatic series</option>
          {folders.map((folder) => (
            <option key={folder.id} value={folder.id}>
              {folder.name}
            </option>
          ))}
        </select>
        {meeting.folderAuto && (
          <IconButton
            label="Save as series"
            size="sm"
            onClick={() => setEditing({ type: "save-folder", meeting })}
          >
            <Folder size={16} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        <IconButton
          label="Rename meeting"
          size="sm"
          onClick={() => setEditing({ type: "meeting", id: meeting.id })}
        >
          <Pencil size={16} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
        <IconButton
          label="Delete meeting"
          size="sm"
          onClick={() => setEditing({ type: "confirm-meeting", id: meeting.id })}
        >
          <Trash2 size={16} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
      </div>
    </div>
  );
}

/** A compact, read-only meeting row for the Home overview. */
export function MeetingSummaryRow({ meeting }: { meeting: Meeting }): React.ReactElement {
  const bits = [formatDate(meeting.created)];
  if (meeting.turns) bits.push(`${meeting.turns} ${meeting.turns === 1 ? "turn" : "turns"}`);
  return (
    <button
      type="button"
      onClick={() => void openMeeting(meeting.id)}
      className="meeting-summary flex w-full cursor-pointer flex-col items-start gap-px rounded-[12px] border border-border bg-muted/45 px-3 py-2 text-left outline-none transition-[box-shadow,border-color,background-color] duration-150 hover:border-input hover:bg-muted/65 hover:shadow-sm focus-visible:ring-2 focus-visible:ring-ring"
    >
      <span className="max-w-full truncate text-sm font-semibold text-foreground">
        {meeting.title || "Meeting"}
      </span>
      <span className="max-w-full truncate text-sm text-muted-foreground tabular-nums">
        {bits.filter(Boolean).join(" · ")}
      </span>
    </button>
  );
}

/** A group of meetings: one Series, or the quick meetings when `folder` is null. */
export function GroupSection({
  folder,
  items,
  folders,
  editing,
  setEditing,
}: {
  folder: Series | null;
  items: Meeting[];
  folders: Series[];
  editing: Editing;
  setEditing: (editing: Editing) => void;
}): React.ReactElement {
  const editingHead = folder && editing?.type === "folder" && editing.id === folder.id;
  const confirmingHead =
    folder && editing?.type === "confirm-folder" && editing.id === folder.id;

  return (
    <div className="flex flex-col gap-1">
      <div className="meeting-group-head flex items-center justify-between gap-2 px-1">
        {editingHead && folder ? (
          <InlineEditor
            value={folder.name}
            placeholder="Series name"
            onSave={(name) => {
              setEditing(null);
              renameFolder(folder.id, name);
            }}
            onCancel={() => setEditing(null)}
          />
        ) : confirmingHead && folder ? (
          <InlineConfirm
            question="Delete this series? Its meetings stay in automatic series."
            onConfirm={() => {
              setEditing(null);
              deleteFolder(folder.id);
            }}
            onCancel={() => setEditing(null)}
          />
        ) : (
          <>
            <div className="flex min-w-0 items-baseline gap-2">
              <span className="truncate text-sm font-medium tracking-[0.06em] text-muted-foreground uppercase">
                {folder ? folder.name : "Quick meetings"}
              </span>
              <span className="text-sm text-muted-foreground/80 tabular-nums">
                {items.length}
              </span>
            </div>
            {folder && (
              <div className="meeting-group-actions flex shrink-0 items-center gap-1">
                <IconButton
                  label="Rename series"
                  size="sm"
                  onClick={() => setEditing({ type: "folder", id: folder.id })}
                >
                  <Pencil size={16} strokeWidth={1.75} aria-hidden="true" />
                </IconButton>
                <IconButton
                  label="Delete series"
                  size="sm"
                  onClick={() => setEditing({ type: "confirm-folder", id: folder.id })}
                >
                  <Trash2 size={16} strokeWidth={1.75} aria-hidden="true" />
                </IconButton>
              </div>
            )}
          </>
        )}
      </div>
      {items.length === 0 ? (
        <p className="px-2 pb-1 text-sm text-muted-foreground">
          {folder ? "No meetings in this series yet." : "Quick meetings appear here."}
        </p>
      ) : (
        items.map((meeting) => (
          <MeetingRow
            key={meeting.id}
            meeting={meeting}
            folders={folders}
            editing={editing}
            setEditing={setEditing}
          />
        ))
      )}
    </div>
  );
}

/** A Series row for the Series page and the sidebar: name, count, open chevron. */
export function SeriesRow({
  series,
  count,
  onOpen,
  startInSeries,
}: {
  series: Series;
  count: number;
  onOpen: () => void;
  startInSeries: () => void;
}): React.ReactElement {
  return (
    <div className="flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1 transition-[color,background-color,border-color,box-shadow] duration-150 hover:border-input hover:bg-muted/65 hover:shadow-sm">
      <button
        type="button"
        onClick={onOpen}
        className="flex min-w-0 flex-1 items-center gap-2 rounded-sm px-1 py-1 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <Folder size={16} strokeWidth={1.75} aria-hidden="true" className="shrink-0 text-muted-foreground" />
        <span className="min-w-0 flex-1 truncate text-sm font-semibold text-foreground">
          {series.name || "Series"}
        </span>
        <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
          {count}
        </span>
      </button>
      <IconButton label={`Start a meeting in ${series.name || "this series"}`} size="sm" onClick={startInSeries}>
        <Plus size={16} strokeWidth={1.75} aria-hidden="true" />
      </IconButton>
    </div>
  );
}

/** The "Series meeting" dialog: pick a Series or name a new one. */
export function SeriesPickerDialog(): React.ReactElement | null {
  const [isOpen, setIsOpen] = useState(false);
  const [name, setName] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const meetings = useOverlay((s) => s.meetings);

  useEffect(() => {
    const unsubscribe = folderPickerStore.subscribe(() => {
      const next = folderPickerStore.get().open;
      setIsOpen(next);
      if (next) {
        setName("");
        window.setTimeout(() => inputRef.current?.focus(), 0);
      }
    });
    setIsOpen(folderPickerStore.get().open);
    return unsubscribe;
  }, []);

  if (!isOpen) return null;

  const folders = Array.isArray(meetings.folders) ? meetings.folders : [];
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="series-picker-title"
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          closeFolderPicker();
        }
      }}
      className="flex flex-col gap-3 rounded-[16px] border border-border bg-muted/65 p-4 shadow-lg"
    >
      <h2 id="series-picker-title" className="font-heading text-xl leading-tight font-medium">
        Series or quick meeting?
      </h2>
      <p className="text-sm text-muted-foreground">
        Pick a series or name a new one. Its meetings stay grouped together and
        it remembers earlier ones.
      </p>
      <div
        className="folder-picker-list flex max-h-42 flex-col gap-1 overflow-y-auto"
        role="group"
        aria-label="Series"
      >
        {folders.map((folder) => {
          const count = list.filter(
            (meeting) => !meeting.folderAuto && meeting.folderId === folder.id,
          ).length;
          return (
            <button
              key={folder.id}
              type="button"
              onClick={() => void startMeeting(folder.id)}
              className="flex h-9 w-full cursor-pointer items-center gap-2 rounded-[10px] border border-border bg-muted/45 px-2 text-left text-sm font-medium outline-none hover:border-input hover:bg-muted/65 focus-visible:ring-2 focus-visible:ring-ring"
            >
              <Folder size={16} strokeWidth={1.75} aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{folder.name}</span>
              <span className="text-xs text-muted-foreground">{count}</span>
            </button>
          );
        })}
      </div>
      {folders.length === 0 && (
        <p className="text-sm text-muted-foreground">No series yet. Create one below.</p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Input
          ref={inputRef}
          value={name}
          placeholder="New series name"
          aria-label="New series name"
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              createFolderAndStart(name);
            } else if (event.key === "Escape") {
              event.preventDefault();
              closeFolderPicker();
            }
          }}
          className="flex-[1_1_160px]"
        />
        <Button variant="primary" onClick={() => createFolderAndStart(name)}>
          Create and start
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" onClick={() => void startMeeting(null)}>
          <Calendar size={16} strokeWidth={1.75} aria-hidden="true" />
          Quick meeting instead
        </Button>
        <Button variant="secondary" onClick={closeFolderPicker}>
          Cancel
        </Button>
      </div>
    </div>
  );
}
