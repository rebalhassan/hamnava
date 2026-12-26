import { useEffect, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  filesGrant,
  filesGranted,
  filesPickFolder,
  filesRevoke,
  searchKeyClear,
  searchKeySet,
  searchKeyStatus,
} from "../../bridge/coreCommands";

/** The sentence a refused command carries, or a fallback. */
function sentence(error: unknown, fallback: string): string {
  return typeof error === "string" && error.length > 0 ? error : fallback;
}

/**
 * The folders Hamnava and its background helpers may read and save in,
 * and the user's own web-search key. Changes are saved at once; runs that
 * start afterwards use them.
 */
export function FoldersSection(): JSX.Element {
  const [folders, setFolders] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [keySaved, setKeySaved] = useState<boolean | null>(null);
  const [key, setKey] = useState("");
  const [keyError, setKeyError] = useState<string | null>(null);

  useEffect(() => {
    filesGranted()
      .then(setFolders)
      .catch(() => setError("Couldn't load the folder list."));
    searchKeyStatus()
      .then(setKeySaved)
      .catch(() => setKeySaved(false));
  }, []);

  const add = async (): Promise<void> => {
    setError(null);
    setBusy(true);
    try {
      const picked = await filesPickFolder();
      if (picked) setFolders(await filesGrant(picked));
    } catch (refusal) {
      setError(sentence(refusal, "That folder could not be added."));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (folder: string): Promise<void> => {
    setError(null);
    try {
      setFolders(await filesRevoke(folder));
    } catch (refusal) {
      setError(sentence(refusal, "That folder could not be removed."));
    }
  };

  const saveKey = async (): Promise<void> => {
    setKeyError(null);
    try {
      await searchKeySet(key);
      setKey("");
      setKeySaved(true);
    } catch (refusal) {
      setKeyError(sentence(refusal, "The search key could not be saved."));
    }
  };

  const clearKey = async (): Promise<void> => {
    setKeyError(null);
    try {
      await searchKeyClear();
      setKeySaved(false);
    } catch (refusal) {
      setKeyError(sentence(refusal, "The search key could not be removed."));
    }
  };

  return (
    <Section
      id="folders-heading"
      title="Folders Hamnava can work in"
      description="Hamnava and its background helpers can read and save files only inside these folders."
    >
      <Field label="Folders">
        <div className="flex flex-col gap-2">
          {folders === null ? (
            <p className="text-[13px] text-muted-foreground">Loading…</p>
          ) : folders.length === 0 ? (
            <p className="text-[13px] text-muted-foreground">
              None chosen yet, so Hamnava uses Documents/Hamnava, made the first time it needs it.
            </p>
          ) : (
            <ul className="flex flex-col gap-1">
              {folders.map((folder) => (
                <li key={folder} className="flex items-center justify-between gap-3">
                  <span className="truncate text-[13px]" title={folder}>
                    {folder}
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    aria-label={`Remove ${folder}`}
                    onClick={() => void remove(folder)}
                  >
                    Remove
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <div>
            <Button type="button" variant="outline" disabled={busy} onClick={() => void add()}>
              Add folder
            </Button>
          </div>
          {error && (
            <p role="alert" className="text-[13px] text-destructive">
              {error}
            </p>
          )}
        </div>
      </Field>
      <Field
        label="Web search key"
        htmlFor={keySaved ? undefined : "search-key"}
        description="Your own Tavily key, used for web search when Hamnava credits are off."
      >
        <div className="flex flex-col gap-2">
          {keySaved ? (
            <div className="flex items-center justify-between gap-3">
              <span className="text-[13px]">Saved</span>
              <Button type="button" variant="ghost" size="sm" onClick={() => void clearKey()}>
                Remove key
              </Button>
            </div>
          ) : (
            <div className="flex gap-2">
              <Input
                id="search-key"
                type="password"
                aria-label="Tavily API key"
                autoComplete="off"
                value={key}
                onChange={(event) => setKey(event.target.value)}
              />
              <Button
                type="button"
                variant="outline"
                disabled={keySaved === null || key.trim().length === 0}
                onClick={() => void saveKey()}
              >
                Save key
              </Button>
            </div>
          )}
          {keyError && (
            <p role="alert" className="text-[13px] text-destructive">
              {keyError}
            </p>
          )}
        </div>
      </Field>
    </Section>
  );
}
