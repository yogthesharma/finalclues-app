import { Plus } from "lucide-react";
import { useState } from "react";

import { createFolder, useOverlay } from "../../state/overlay";
import { EmptyState } from "./HomePage";
import { GroupSection, InlineEditor, type Editing } from "../MeetingList";
import { Button } from "../ui/Button";
import { Stagger, StaggerItem } from "../ui/Stagger";

const NAME = (a: { name?: string }, b: { name?: string }) =>
  String(a.name ?? "").localeCompare(String(b.name ?? ""));

/**
 * Meetings: every meeting, grouped by Series (with the quick meetings first).
 * This is the fuller list the Home overview links to; the per-meeting controls
 * are the same shared rows.
 */
export function MeetingsPage(): React.ReactElement {
  const meetings = useOverlay((s) => s.meetings);
  const [editing, setEditing] = useState<Editing>(null);
  const folders = (meetings.folders ?? []).slice().sort(NAME);
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];
  const visibleIds = new Set(folders.map((folder) => folder.id));
  const quick = list.filter(
    (meeting) => meeting.folderAuto || !visibleIds.has(meeting.folderId ?? ""),
  );

  return (
    <section aria-label="Meetings" className="shell-page flex flex-col gap-3">
      <div className="min-w-0">
        <h1 className="font-heading text-xl leading-tight font-medium">Meetings</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          Quick meetings start right away. Series meetings keep related calls together.
        </p>
      </div>

      {list.length === 0 && (
        <EmptyState
          title="No meetings yet"
          hint={
            <>
              Press <strong>Quick meeting</strong> (or <code>fclues listen</code>) to start
              one.
            </>
          }
        />
      )}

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

      <Stagger className="flex flex-col gap-3">
        {quick.length > 0 && (
          <StaggerItem>
            <GroupSection
              folder={null}
              items={quick}
              folders={folders}
              editing={editing}
              setEditing={setEditing}
            />
          </StaggerItem>
        )}
        {folders.map((folder) => (
          <StaggerItem key={folder.id}>
            <GroupSection
              folder={folder}
              items={list.filter(
                (meeting) => !meeting.folderAuto && meeting.folderId === folder.id,
              )}
              folders={folders}
              editing={editing}
              setEditing={setEditing}
            />
          </StaggerItem>
        ))}
      </Stagger>

      <div>
        <Button variant="secondary" onClick={() => setEditing({ type: "new-folder" })}>
          <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
          New series
        </Button>
      </div>
    </section>
  );
}
