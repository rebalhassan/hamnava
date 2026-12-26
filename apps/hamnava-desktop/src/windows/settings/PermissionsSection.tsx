import { useCallback, useEffect, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import {
  openSystemPermissionSettings,
  requestSystemPermission,
  systemPermissions,
  type PermissionKind,
  type SystemPermissions,
} from "../../bridge/permissionCommands";

const ROWS = [
  {
    kind: "screen_recording",
    key: "screenRecording",
    label: "Screen Recording",
    description: "Lets Hamnava see your screen when you ask about it.",
  },
  {
    kind: "accessibility",
    key: "accessibility",
    label: "Accessibility",
    description: 
      "Lets Hamnava click and type for you, and find buttons by name. Newer versions of macOS call this System & App Protection Override.",
  },
] as const;

/** The macOS privacy permissions Hamnava needs. Empty on systems without them. */
export function PermissionsSection(): JSX.Element | null {
  const [status, setStatus] = useState<SystemPermissions | null>(null);
  const [asked, setAsked] = useState<PermissionKind[]>([]);
  const [unread, setUnread] = useState(false);
  const [failed, setFailed] = useState(false);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      setStatus(await systemPermissions());
      setUnread(false);
    } catch {
      setUnread(true);
    }
  }, []);

  // The user grants these in System Settings, so look again on the way back.
  useEffect(() => {
    const reload = (): void => void refresh();
    reload();
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [refresh]);

  const allow = async (kind: PermissionKind): Promise<void> => {
    setFailed(false);
    try {
      if (!(await requestSystemPermission(kind))) {
        setAsked((kinds) => [...kinds, kind]);
        await openSystemPermissionSettings(kind);
      }
    } catch {
      setFailed(true);
    }
    await refresh();
  };

  const rows = status ? ROWS.filter(({ key }) => status[key] !== "not_needed") : [];
  if (rows.length === 0 && !unread) return null;

  return (
    <div className="mb-8">
      <Section id="permissions-heading" title="Permissions">
        {rows.map(({ kind, key, label, description }) => (
          <Field key={kind} label={label} description={description}>
            {status?.[key] === "granted" ? (
              <p className="text-[13px]">Allowed</p>
            ) : (
              <>
                <Button type="button" variant="outline" onClick={() => void allow(kind)}>
                  Allow {label}
                </Button>
                {asked.includes(kind) && (
                  <p className="text-[13px] text-muted-foreground">
                    Turn Hamnava on in System Settings, then quit and reopen Hamnava.
                  </p>
                )}
              </>
            )}
          </Field>
        ))}
        {(failed || unread) && (
          <p role="alert" className="mt-2 text-[13px] text-destructive">
            {failed
              ? "Couldn't open System Settings. Open it yourself and look under Privacy & Security."
              : "Couldn't check permissions."}
          </p>
        )}
      </Section>
    </div>
  );
}
