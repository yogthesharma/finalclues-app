import { Calendar, Folder, Pencil, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { cn } from "../lib/cn";
import { formatDate } from "../lib/format";
import type { Folder as FolderType, Meeting } from "../lib/types";
import {
  closeFolderPicker,
  createFolder,
  createFolderAndStart,
  deleteFolder,
  deleteMeeting,
  folderPickerStore,
  moveMeeting,
  openFolderPicker,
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

type Editing =
  | { type: "meeting"; id: string }
  | { type: "folder"; id: string }
  | { type: "save-folder"; meeting: Meeting }
  | { type: "new-folder" }
  | { type: "confirm-meeting"; id: string }
  | { type: "confirm-folder"; id: string }
  | null;

function InlineEditor({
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

function InlineConfirm({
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

function MeetingRow({
  meeting,
  folders,
  editing,
  setEditing,
}: {
  meeting: Meeting;
  folders: FolderType[];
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
          placeholder="Folder name"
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
        "meeting-row flex items-center gap-2 rounded-[12px] border border-border bg-muted/45 px-2 py-1 transition-colors hover:border-input hover:bg-muted/65",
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
        <span className="max-w-full truncate font-mono text-sm text-muted-foreground">
          {bits.filter(Boolean).join(" · ")}
        </span>
      </button>
      <div className="meeting-actions flex shrink-0 items-center gap-1">
        <select
          aria-label={`Folder for ${meeting.title || "this meeting"}`}
          value={meeting.folderAuto ? "" : meeting.folderId || ""}
          onChange={(event) => moveMeeting(meeting.id, event.target.value || null)}
          className="max-w-[110px] rounded-[10px] border border-input bg-muted/65 px-1 py-0.5 text-xs text-muted-foreground"
        >
          <option value="">Automatic folder</option>
          {folders.map((folder) => (
            <option key={folder.id} value={folder.id}>
              {folder.name}
            </option>
          ))}
        </select>
        {meeting.folderAuto && (
          <IconButton
            label="Save as folder"
            size="sm"
            onClick={() => setEditing({ type: "save-folder", meeting })}
          >
            <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        <IconButton
          label="Rename meeting"
          size="sm"
          onClick={() => setEditing({ type: "meeting", id: meeting.id })}
        >
          <Pencil size={14} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
        <IconButton
          label="Delete meeting"
          size="sm"
          onClick={() => setEditing({ type: "confirm-meeting", id: meeting.id })}
        >
          <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
      </div>
    </div>
  );
}

function GroupSection({
  folder,
  items,
  folders,
  editing,
  setEditing,
}: {
  folder: FolderType | null;
  items: Meeting[];
  folders: FolderType[];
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
            placeholder="Folder name"
            onSave={(name) => {
              setEditing(null);
              renameFolder(folder.id, name);
            }}
            onCancel={() => setEditing(null)}
          />
        ) : confirmingHead && folder ? (
          <InlineConfirm
            question="Delete this folder? Its meetings stay in automatic folders."
            onConfirm={() => {
              setEditing(null);
              deleteFolder(folder.id);
            }}
            onCancel={() => setEditing(null)}
          />
        ) : (
          <>
            <div className="flex min-w-0 items-baseline gap-2">
              <span className="truncate font-mono text-sm font-medium tracking-[0.06em] text-muted-foreground uppercase">
                {folder ? folder.name : "Quick meetings"}
              </span>
              <span className="font-mono text-sm text-muted-foreground/80">
                {items.length}
              </span>
            </div>
            {folder && (
              <div className="meeting-group-actions flex shrink-0 items-center gap-1">
                <IconButton
                  label="Rename folder"
                  size="sm"
                  onClick={() => setEditing({ type: "folder", id: folder.id })}
                >
                  <Pencil size={14} strokeWidth={1.75} aria-hidden="true" />
                </IconButton>
                <IconButton
                  label="Delete folder"
                  size="sm"
                  onClick={() => setEditing({ type: "confirm-folder", id: folder.id })}
                >
                  <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
                </IconButton>
              </div>
            )}
          </>
        )}
      </div>
      {items.length === 0 ? (
        <p className="px-2 pb-1 text-sm text-muted-foreground">
          {folder ? "No meetings in this folder yet." : "Quick meetings appear here."}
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

/** The home route: the meetings list and the two ways to start a meeting. */
export function HomeRoute(): React.ReactElement {
  const meetings = useOverlay((s) => s.meetings);
  const homeError = useOverlay((s) => s.homeError);
  const [editing, setEditing] = useState<Editing>(null);

  const folders = (meetings.folders ?? []).slice().sort((a, b) =>
    String(a.name ?? "").localeCompare(String(b.name ?? "")),
  );
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];
  const visibleIds = new Set(folders.map((folder) => folder.id));
  const quick = list.filter(
    (meeting) => meeting.folderAuto || !visibleIds.has(meeting.folderId ?? ""),
  );

  return (
    <section aria-label="Meetings" className="route-home flex flex-col gap-3 overflow-y-auto pr-1">
      <div className="flex shrink-0 items-start justify-between gap-3">
        <div className="min-w-0">
          <h1 className="font-heading text-xl leading-tight font-medium">Meetings</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            Quick meetings start right away. Folder meetings keep related calls together.
          </p>
        </div>
        <div className="home-actions flex shrink-0 flex-wrap items-center justify-end gap-2">
          <Button variant="primary" onClick={() => void startMeeting(null)}>
            <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
            Quick meeting
          </Button>
          <Button
            variant="secondary"
            aria-haspopup="dialog"
            data-tooltip="Pick or create a folder, then start a meeting in it"
            onClick={openFolderPicker}
          >
            <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
            Folder meeting
          </Button>
        </div>
      </div>

      <FolderPickerDialog />

      {list.length === 0 && (
        <div className="flex flex-col items-center justify-center gap-2 px-4 py-6 text-center">
          <div className="empty-media grid size-9 place-items-center rounded-[10px] border border-border bg-muted/65 text-foreground shadow-sm">
            <Calendar size={18} strokeWidth={1.75} aria-hidden="true" />
          </div>
          <p className="font-heading text-lg font-medium">No meetings yet</p>
          <p className="max-w-[34ch] text-sm text-muted-foreground">
            Press <strong>Quick meeting</strong> (or <code>fclues listen</code>) to start one.
          </p>
        </div>
      )}

      {homeError && (
        <p role="alert" className="text-sm text-destructive">
          {homeError}
        </p>
      )}

      <div aria-live="polite" className="flex flex-col gap-3">
        {editing?.type === "new-folder" && (
          <InlineEditor
            value=""
            placeholder="Folder name"
            onSave={(name) => {
              setEditing(null);
              createFolder(name);
            }}
            onCancel={() => setEditing(null)}
          />
        )}
        {quick.length > 0 && (
          <GroupSection
            folder={null}
            items={quick}
            folders={folders}
            editing={editing}
            setEditing={setEditing}
          />
        )}
        {folders.map((folder) => (
          <GroupSection
            key={folder.id}
            folder={folder}
            items={list.filter(
              (meeting) => !meeting.folderAuto && meeting.folderId === folder.id,
            )}
            folders={folders}
            editing={editing}
            setEditing={setEditing}
          />
        ))}
      </div>

      <div className="flex shrink-0 gap-2">
        <Button variant="secondary" onClick={() => setEditing({ type: "new-folder" })}>
          <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
          New folder
        </Button>
      </div>
    </section>
  );
}

/** The "Folder meeting" dialog: pick a folder or name a new one. */
export function FolderPickerDialog(): React.ReactElement | null {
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
      aria-labelledby="folder-picker-title"
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          closeFolderPicker();
        }
      }}
      className="flex flex-col gap-3 rounded-[16px] border border-border bg-muted/65 p-4 shadow-lg"
    >
      <h2 id="folder-picker-title" className="font-heading text-xl leading-tight font-medium">
        Start a folder meeting
      </h2>
      <p className="text-sm text-muted-foreground">
        Pick a folder or name a new one. Its meetings stay grouped together.
      </p>
      <div className="folder-picker-list flex max-h-42 flex-col gap-1 overflow-y-auto" role="group" aria-label="Folders">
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
              <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{folder.name}</span>
              <span className="text-xs text-muted-foreground">{count}</span>
            </button>
          );
        })}
      </div>
      {folders.length === 0 && (
        <p className="text-sm text-muted-foreground">No folders yet. Create one below.</p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Input
          ref={inputRef}
          value={name}
          placeholder="New folder name"
          aria-label="New folder name"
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
        <Button variant="secondary" onClick={closeFolderPicker}>
          Cancel
        </Button>
      </div>
    </div>
  );
}
