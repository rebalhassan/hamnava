import { useId, useState } from "react";
import { MonitorCogIcon, PlugIcon, ShieldAlertIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { confirmAction } from "../bridge/coreCommands";
import type { ConfirmDecision, RiskLevel, ConfirmDetails, WorkerLabel } from "../types/core";

export interface ConfirmCardProps {
  actionId: string;
  summary: string;
  risk: RiskLevel;
  details?: ConfirmDetails | null;
  /** Asks the one-time permission to control the computer this session. */
  computerUse?: boolean;
  /** The background worker asking, absent for the main agent. */
  worker?: WorkerLabel;
  /** The planned steps in order; listed only when there are two or more. */
  steps?: string[];
  onDecide?: typeof confirmAction;
}

const RISK_TEXT: Record<RiskLevel, string> = {
  low: "text-emerald-600",
  medium: "text-amber-600",
  high: "text-destructive",
};

/** One permission request. A card carries a single decision: once either
 * button is used the card is spent. */
export function ConfirmCard({ actionId, summary, risk, details, computerUse = false, worker, steps = [], onDecide = confirmAction }: ConfirmCardProps) {
  const stepsLabel = useId();
  const [decided, setDecided] = useState(false);
  const [alwaysAllow, setAlwaysAllow] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const decide = (decision: ConfirmDecision): void => {
    if (decided) return;
    setDecided(true);
    void onDecide(actionId, decision, Boolean(details) && decision === "approve" && alwaysAllow).catch(() => {
      setDecided(false);
      setError("The decision could not be sent. Try again.");
    });
  };

  const Icon = computerUse ? MonitorCogIcon : details ? PlugIcon : ShieldAlertIcon;
  const title = computerUse
    ? "Let Hamnava use your computer?"
    : details?.label
      ? `${worker?.name ?? "Hamnava"} wants to ${details.label}`
    : details
      ? `Use ${details.server} · ${details.tool}?`
      : "Allow this action?";
  const listSteps = steps.length > 1;
  const request = (
    <pre className="mt-1 max-h-28 overflow-auto rounded-md bg-muted p-2 text-xs">{details?.arguments_json}</pre>
  );
  return (
    <div className="flex flex-col gap-3 rounded-2xl border bg-background p-5 text-foreground shadow-xl" role="group" aria-label="Confirm action">
      <div className="flex items-start gap-3">
        <Icon className="mt-0.5 size-5 shrink-0 text-muted-foreground" aria-hidden />
        <div className="min-w-0">
          <h2 className="text-[15px] font-semibold">{title}</h2>
          {worker && !details?.label && <p className="mt-1 text-[13px] font-medium">{`${worker.name} wants to:`}</p>}
          {!details?.label && (
            <p className="mt-1 text-[13px] text-muted-foreground">
              {computerUse
                ? "It will move the pointer, click, type and open apps to do what you ask, until you quit Hamnava."
                : summary}
            </p>
          )}
          {computerUse && !listSteps && <p className="mt-1 text-[13px]">First up: {summary}</p>}
          {listSteps && (
            <>
              <p id={stepsLabel} className="mt-2 text-[13px] font-medium">Planned steps</p>
              <ol aria-labelledby={stepsLabel} className="mt-1 max-h-28 list-decimal overflow-auto pl-6 text-[13px]">
                {steps.map((step, index) => <li key={index} className="break-words">{step}</li>)}
              </ol>
            </>
          )}
          {!computerUse && <p className={`mt-1 text-xs font-medium ${RISK_TEXT[risk]}`}>Risk: {risk}</p>}
        </div>
      </div>
      {details && (
        <>
          {details.label ? (
            <details className="text-[13px]">
              <summary className="cursor-pointer">Show details</summary>
              {request}
            </details>
          ) : (
            request
          )}
          {details.can_always_allow && (
            <label className="flex items-center gap-2 text-[13px]">
              <input type="checkbox" checked={alwaysAllow} disabled={decided} onChange={(event) => setAlwaysAllow(event.target.checked)} />
              {details.label ? "Always allow this" : "Always allow this tool"}
            </label>
          )}
        </>
      )}
      {error && <p role="alert" className="text-[13px] text-destructive">{error}</p>}
      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" disabled={decided} onClick={() => decide("deny")}>
          {computerUse ? "Don't allow" : "Reject"}
        </Button>
        <Button type="button" disabled={decided} onClick={() => decide("approve")}>
          {computerUse ? "Allow this session" : "Approve"}
        </Button>
      </div>
    </div>
  );
}
