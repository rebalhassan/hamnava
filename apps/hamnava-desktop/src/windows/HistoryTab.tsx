import { useCallback, useEffect, useRef, useState, type JSX } from "react";
import { AlertTriangleIcon, ShieldIcon, Trash2Icon, WrenchIcon } from "lucide-react";
import {
  threadDelete,
  threadFiles,
  threadRead,
  type ThreadEntry,
  type Thread,
  type ThreadFile,
} from "../bridge/coreCommands";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

/** Human-readable file size. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** How often the live session's transcript is re-read while it is open. */
const LIVE_REFRESH_MS = 3000;

const time = (ms: number): string =>
  new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
const date = (ms: number): string =>
  new Date(ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

/** Gap that earns a centred timestamp, as in Messages. */
const STAMP_GAP_MS = 15 * 60 * 1000;

/** "Today 3:42 PM", "Yesterday 9:10 AM", or a full date. */
function stamp(ms: number): string {
  const day = new Date(ms).setHours(0, 0, 0, 0);
  const today = new Date().setHours(0, 0, 0, 0);
  if (day === today) return `Today ${time(ms)}`;
  if (day === today - 86_400_000) return `Yesterday ${time(ms)}`;
  return date(ms);
}

const isSpeech = (entry: ThreadEntry): boolean => entry.kind === "user" || entry.kind === "assistant";

/** One transcript entry: speech as iMessage bubbles, everything else as a slim centred note. */
function Line({ entry, tail, showStamp, tight }: { entry: ThreadEntry; tail: boolean; showStamp: boolean; tight: boolean }): JSX.Element {
  const stampRow = showStamp && (
    <p className="mt-3 mb-1 text-center text-[11px] font-medium text-muted-foreground" aria-hidden>
      {stamp(entry.at_ms)}
    </p>
  );
  if (entry.kind === "user" || entry.kind === "assistant") {
    const mine = entry.kind === "user";
    return (
      <li className={cn("flex flex-col", mine ? "items-end" : "items-start", tight ? "mt-0.5" : "mt-2")}>
        {stampRow}
        <p
          data-side={mine ? "mine" : "theirs"}
          data-tail={tail}
          title={time(entry.at_ms)}
          className={cn(
            "imsg-bubble max-w-[72%] rounded-[19px] px-3.5 py-[7px] text-[14px] leading-[19px] [overflow-wrap:anywhere] whitespace-pre-wrap",
            mine ? "text-[#3B2A00]" : "text-white [text-shadow:0_1px_1px_rgba(0,0,0,0.25)]",
          )}
        >
          <span className="sr-only">{mine ? "You: " : "Hamnava: "}</span>
          {entry.text}
        </p>
      </li>
    );
  }
  if (entry.kind === "worker") {
    return (
      <li className="mt-2 flex flex-col items-center">
        {stampRow}
        <details
          title={time(entry.at_ms)}
          className="max-w-[84%] rounded-2xl bg-card px-3 py-1 text-[11px] text-muted-foreground"
        >
          <summary className="cursor-pointer font-medium select-none">
            Message from {entry.from?.trim() || "a helper"}
          </summary>
          <p className="mt-1 pb-1 text-[12px] leading-4 whitespace-pre-wrap text-foreground [overflow-wrap:anywhere]">
            {entry.text}
          </p>
        </details>
      </li>
    );
  }
  const event = {
    tool: { label: "Tool", Icon: WrenchIcon, className: "text-muted-foreground" },
    permission: { label: "Permission", Icon: ShieldIcon, className: "text-amber-700" },
    error: { label: "Error", Icon: AlertTriangleIcon, className: "text-destructive" },
  }[entry.kind];
  return (
    <li className="mt-2 flex flex-col items-center">
      {stampRow}
      <div className={cn("flex max-w-[84%] items-center gap-1.5 rounded-full bg-card px-3 py-1 text-[11px]", event.className)}>
        <event.Icon aria-hidden className="size-3 shrink-0" />
        <span className="font-medium">{event.label}</span>
        <span className={cn("min-w-0 truncate text-muted-foreground", entry.kind === "tool" && "font-mono")} title={entry.text}>
          {entry.text}
        </span>
      </div>
    </li>
  );
}

/** Every app session's transcript: sessions on the left, the chosen one on the right. */
export function HistoryTab(): JSX.Element {
  const [dir, setDir] = useState("");
  const [current, setCurrent] = useState<string | null>(null);
  const [threads, setThreads] = useState<ThreadFile[]>([]);
  const [open, setOpen] = useState<Thread | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<ThreadFile | null>(null);
  const endRef = useRef<HTMLLIElement>(null);

  const load = useCallback(async (): Promise<void> => {
    try {
      const result = await threadFiles();
      setDir(result.dir);
      setCurrent(result.current);
      setThreads(result.threads);
      setError(null);
    } catch {
      setError("Couldn't read conversations.");
    } finally {
      setLoaded(true);
    }
  }, []);

  const show = useCallback(async (id: string): Promise<void> => {
    try {
      setOpen(await threadRead(id));
    } catch {
      setError("Couldn't open that conversation.");
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // The live session keeps growing: re-read it while it is on screen.
  const liveOpen = open !== null && open.id === current;
  useEffect(() => {
    if (!liveOpen || !current) return;
    const timer = setInterval(() => void show(current), LIVE_REFRESH_MS);
    return () => clearInterval(timer);
  }, [liveOpen, current, show]);

  const count = open?.entries.length ?? 0;
  useEffect(() => {
    // Scroll only the transcript: scrollIntoView would also scroll the window and hide the nav.
    const list = endRef.current?.parentElement;
    if (list) list.scrollTop = list.scrollHeight;
  }, [open?.id, count]);

  const confirmDelete = async (): Promise<void> => {
    if (!pending) return;
    const thread = pending;
    setPending(null);
    try {
      await threadDelete(thread.id);
      if (open?.id === thread.id) setOpen(null);
      await load();
    } catch {
      setError("Couldn't delete that conversation. Try again.");
    }
  };

  return (
    <div className="flex min-h-0 min-w-0 flex-1">
      <aside className="flex w-80 shrink-0 flex-col border-r">
        <div className="px-5 pt-5 pb-2">
          <h2 className="text-[26px] leading-8 font-bold tracking-[-0.03em]">Conversations</h2>
          <p className="mt-1 text-xs leading-4 text-muted-foreground">
            One per launch, kept on this computer.
          </p>
        </div>
        {error && (
          <p role="alert" className="px-5 pb-2 text-xs text-destructive">
            {error}
          </p>
        )}
        {loaded && !error && threads.length === 0 && (
          <p className="px-5 py-4 text-[13px] text-muted-foreground">No conversations saved yet.</p>
        )}
        <ul className="min-h-0 flex-1 space-y-0.5 overflow-y-auto px-2.5 py-2">
          {threads.map((thread) => {
            const title = thread.title || "Untitled";
            const live = thread.id === current;
            const selected = open?.id === thread.id;
            return (
              <li key={thread.id} className="group relative">
                <button
                  type="button"
                  onClick={() => void show(thread.id)}
                  className={cn(
                    "flex w-full flex-col gap-0.5 rounded-xl px-3.5 py-2.5 pr-11 text-left transition-colors duration-200",
                    selected ? "bg-primary text-white" : "hover:bg-accent",
                  )}
                >
                  <span className="flex items-center gap-2 text-[14px] font-semibold">
                    {live && <span aria-hidden className="size-2 shrink-0 rounded-full bg-success" />}
                    <span className="truncate">{title}</span>
                    {live && <span className="sr-only">Now</span>}
                  </span>
                  <span className={cn("text-[12px] tabular-nums", selected ? "text-white/75" : "text-muted-foreground")}>
                    {date(thread.started_ms)} · {thread.entries} entries · {formatBytes(thread.bytes)}
                  </span>
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label={`Delete ${title}`}
                  disabled={live}
                  onClick={() => setPending(thread)}
                  className={cn(
                    "absolute top-1/2 right-2 -translate-y-1/2 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 disabled:hidden",
                    selected && "text-white/80 hover:bg-white/20 hover:text-white",
                  )}
                >
                  <Trash2Icon />
                </Button>
              </li>
            );
          })}
        </ul>
        {dir && (
          <p className="border-t px-5 py-3 text-[11px] leading-4 text-muted-foreground">
            Stored in <code className="break-all select-all">{dir}</code>
          </p>
        )}
      </aside>

      <section className="flex min-w-0 flex-1 flex-col">
        {open ? (
          <>
            <header className="flex flex-col items-center border-b bg-background/70 px-6 py-2.5 backdrop-blur-2xl">
              <h3 className="text-[14px] font-semibold">
                {open.id === current ? "This session" : date(open.started_ms)}
              </h3>
              <span className="text-[11px] text-muted-foreground">
                {open.id === current ? "Updates live" : `${open.entries.length} entries`}
              </span>
            </header>
            {open.entries.length === 0 ? (
              <p className="m-auto text-[13px] text-muted-foreground">Nothing said yet.</p>
            ) : (
              <ol key={open.id} className="flex min-h-0 flex-1 flex-col overflow-y-auto px-8 pt-2 pb-5">
                {open.entries.map((entry, index) => {
                  const prev = open.entries[index - 1];
                  const next = open.entries[index + 1];
                  const showStamp = !prev || entry.at_ms - prev.at_ms > STAMP_GAP_MS;
                  const sameRun = (other?: ThreadEntry) => other !== undefined && other.kind === entry.kind;
                  const tight = isSpeech(entry) && sameRun(prev) && !showStamp;
                  const tail = isSpeech(entry) && !(sameRun(next) && next!.at_ms - entry.at_ms <= STAMP_GAP_MS);
                  return <Line key={index} entry={entry} tail={tail} showStamp={showStamp} tight={tight} />;
                })}
                <li ref={endRef} aria-hidden />
              </ol>
            )}
          </>
        ) : (
          <p className="m-auto text-[13px] text-muted-foreground">Pick a conversation to read it.</p>
        )}
      </section>

      <AlertDialog open={pending !== null} onOpenChange={(next) => !next && setPending(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete this conversation?</AlertDialogTitle>
            <AlertDialogDescription>
              "{pending?.title || "Untitled"}" and its {pending?.entries} entries will be removed from
              this computer. This can't be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => void confirmDelete()}>
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
