import { useEffect, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { Switch } from "@/components/ui/switch";
import {
  telemetrySetEnabled,
  telemetryStatus,
  type TelemetryStatus,
} from "../../bridge/telemetry";

/** The anonymous-reports switch. Applies at once, unlike the rest of the form. */
export function PrivacySection(): JSX.Element {
  const [status, setStatus] = useState<TelemetryStatus | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    telemetryStatus()
      .then(setStatus)
      .catch(() => setFailed(true));
  }, []);

  const change = async (enabled: boolean): Promise<void> => {
    setFailed(false);
    try {
      await telemetrySetEnabled(enabled);
    } catch {
      setFailed(true);
    }
    await telemetryStatus()
      .then(setStatus)
      .catch(() => setFailed(true));
  };

  return (
    <Section
      id="privacy-heading"
      title="Privacy"
      description="Anonymous reports show us what breaks and which features get used."
    >
      <Field
        label="Anonymous reports"
        htmlFor="telemetry-enabled"
        hint={
          status?.available === false
            ? "This build doesn't send reports."
            : "Sent: app and system version, which features and tools were used, and where in our code an error happened, under a random id. Never sent: prompts, replies, screenshots, files, keys or your account. Turning this off deletes the id."
        }
      >
        <div className="flex items-center gap-3">
          <Switch
            id="telemetry-enabled"
            checked={status?.enabled ?? false}
            disabled={!status?.available}
            onCheckedChange={(enabled) => void change(enabled)}
          />
          <label htmlFor="telemetry-enabled" className="text-[13px]">
            Send usage and error reports
          </label>
        </div>
        {failed && (
          <p role="alert" className="text-[13px] text-destructive">
            Couldn't read or save this setting.
          </p>
        )}
      </Field>
    </Section>
  );
}
