import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";
import { SearchIcon, Trash2Icon } from "lucide-react";
import { memoryDelete, memoryList, memorySearch } from "../bridge/coreCommands";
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
import { Input } from "@/components/ui/input";
import type { MemoryNode } from "../types/core";

const SEARCH_DELAY_MS = 200;

/** Groups nodes by kind, keeping the backend's order within each group. */
function groupByKind(nodes: MemoryNode[]): [string, MemoryNode[]][] {
  const groups = new Map<string, MemoryNode[]>();
  for (const node of nodes) {
    const bucket = groups.get(node.kind);
    if (bucket) bucket.push(node);
    else groups.set(node.kind, [node]);
  }
  return [...groups.entries()].sort(([a], [b]) => a.localeCompare(b));
}

/** Browse, search and delete what Hamnava remembers. */
export function MemoryTab(): JSX.Element {
  const [nodes, setNodes] = useState<MemoryNode[]>([]);
  const [query, setQuery] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<MemoryNode | null>(null);
  const latest = useRef(0);

  const load = useCallback(async (text: string): Promise<void> => {
    const request = ++latest.current;
    try {
      const result = text.trim() ? await memorySearch(text) : await memoryList();
      if (request !== latest.current) return;
      setNodes(result);
      setError(null);
    } catch {
      if (request !== latest.current) return;
      setNodes([]);
      setError("Couldn't read memory. Check that the memory database is unlocked.");
    } finally {
      if (request === latest.current) setLoaded(true);
    }
  }, []);

  useEffect(() => {
    const timer = setTimeout(() => void load(query), query ? SEARCH_DELAY_MS : 0);
    return () => clearTimeout(timer);
  }, [query, load]);

  const confirmDelete = async (): Promise<void> => {
    if (!pending) return;
    const node = pending;
    setPending(null);
    try {
      await memoryDelete(node.id);
      await load(query);
    } catch {
      setError(`Couldn't delete "${node.name}". Try again.`);
    }
  };

  const groups = useMemo(() => groupByKind(nodes), [nodes]);

  return (
    <div className="mx-auto w-full max-w-[720px] px-8 py-8">
      <h2 className="text-[28px] leading-9 font-bold tracking-[-0.03em]">
        Memory
      </h2>
      <p className="mt-2 text-[13px] leading-5 text-muted-foreground">
        What Hamnava has learned about you and your work. Delete anything you
        don't want it to keep.
      </p>

      <div className="relative mt-6">
        <SearchIcon
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          type="search"
          aria-label="Search memory"
          placeholder="Search memory"
          className="pl-9"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
      </div>

      {error && (
        <p role="alert" className="mt-4 text-[13px] text-destructive">
          {error}
        </p>
      )}

      {loaded && !error && nodes.length === 0 && (
        <p className="mt-10 text-[13px] text-muted-foreground">
          {query.trim()
            ? `Nothing in memory matches "${query.trim()}".`
            : "Nothing remembered yet. Tell Hamnava something, or ask it to remember."}
        </p>
      )}

      <div className="mt-8 space-y-8">
        {groups.map(([kind, items]) => (
          <section key={kind} aria-label={kind}>
            <h3 className="flex items-baseline gap-2 text-[15px] font-semibold">
              {kind}
              <span className="text-xs font-normal text-muted-foreground tabular-nums">
                {items.length}
              </span>
            </h3>
            <ul className="mt-2 divide-y overflow-hidden rounded-2xl bg-card px-4">
              {items.map((node) => (
                <li
                  key={node.id}
                  className="flex items-center justify-between gap-4 py-2.5"
                >
                  <span className="min-w-0 truncate text-[13px]">{node.name}</span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={`Delete ${node.name}`}
                    onClick={() => setPending(node)}
                  >
                    <Trash2Icon />
                  </Button>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>

      <AlertDialog
        open={pending !== null}
        onOpenChange={(open) => !open && setPending(null)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete this memory?</AlertDialogTitle>
            <AlertDialogDescription>
              Hamnava will forget "{pending?.name}". This can't be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => void confirmDelete()}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
