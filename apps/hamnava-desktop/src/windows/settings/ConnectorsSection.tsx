import { useCallback, useEffect, useState, type JSX, type ReactNode } from "react";
import { Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import {
  connectorCancel,
  connectorConnect,
  connectorDisconnect,
  connectorResetPermissions,
  connectorsList,
  openHelpLink,
  type ConnectorCard,
} from "../../bridge/coreCommands";
import { CONNECTOR_GUIDES, failureText } from "./connectorGuides";

export interface ConnectorsSectionProps {
  /** Manual setup, shown only once Advanced is opened. */
  children: ReactNode;
}

type Problem = { id: string; text: string; steps: boolean };

/**
 * The apps Hamnava can work in, each connected with one button. Connecting
 * and disconnecting are saved at once and do not wait for Save changes.
 */
export function ConnectorsSection({ children }: ConnectorsSectionProps): JSX.Element {
  const [cards, setCards] = useState<ConnectorCard[] | null>(null);
  const [unloaded, setUnloaded] = useState(false);
  const [connecting, setConnecting] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [advanced, setAdvanced] = useState(false);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      setCards(await connectorsList());
      setUnloaded(false);
    } catch {
      setUnloaded(true);
    }
  }, []);

  useEffect(() => {
    const onFocus = (): void => void refresh();
    onFocus();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refresh]);

  // An attempt outlives this page: it may have been left and opened again.
  const earlier = cards?.find((card) => card.connecting)?.id ?? null;
  const active = connecting ?? earlier;
  const watching = connecting === null && earlier !== null;
  useEffect(() => {
    if (!watching) return;
    const timer = setInterval(() => void refresh(), 1000);
    return () => clearInterval(timer);
  }, [watching, refresh]);

  const connect = async ({ id, name }: ConnectorCard): Promise<void> => {
    setProblem(null);
    setConnecting(id);
    try {
      await connectorConnect(id);
    } catch (failure) {
      const text = failureText(failure, name);
      if (text) setProblem({ id, text, steps: failure === "not_reachable" });
    } finally {
      setConnecting(null);
      await refresh();
    }
  };

  const change = async (id: string, work: Promise<void>, sorry: string): Promise<void> => {
    setProblem(null);
    try {
      await work;
    } catch {
      setProblem({ id, text: sorry, steps: false });
    }
    await refresh();
  };

  return (
    <>
      <Section
        id="connectors-heading"
        title="Connectors"
        description="Let Hamnava work inside the apps you use. It asks before changing anything."
      >
        {unloaded && (
          <p role="alert" className="bg-card px-4 py-3 text-[13px] text-destructive">
            Your apps couldn't be loaded.
          </p>
        )}
        <ul aria-label="Apps" className="flex flex-col gap-px">
          {cards?.map((card) => (
            <App
              key={card.id}
              card={card}
              connecting={active === card.id}
              disabled={active !== null}
              problem={problem?.id === card.id ? problem : null}
              onConnect={() => void connect(card)}
              onCancel={() => void connectorCancel().catch(() => {})}
              onDisconnect={() =>
                void change(card.id, connectorDisconnect(card.id), `Couldn't fully disconnect ${card.name}. Try again.`)
              }
              onReset={() =>
                void change(card.id, connectorResetPermissions(card.id), "Couldn't save that change. Try again.")
              }
            />
          ))}
        </ul>
      </Section>
      <p className="mt-3 max-w-[640px] text-[13px] text-muted-foreground">
        What Hamnava reads from a connected app is sent to the AI model you chose.
      </p>
      <div className="mt-8">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          aria-expanded={advanced}
          onClick={() => setAdvanced((open) => !open)}
        >
          Advanced: add your own MCP server
        </Button>
        {advanced && <div className="mt-4">{children}</div>}
      </div>
    </>
  );
}

interface AppProps {
  card: ConnectorCard;
  connecting: boolean;
  disabled: boolean;
  problem: Problem | null;
  onConnect: () => void;
  onCancel: () => void;
  onDisconnect: () => void;
  onReset: () => void;
}

function App({ card, connecting, disabled, problem, onConnect, onCancel, onDisconnect, onReset }: AppProps): JSX.Element {
  const { name, connected, needs_sign_in: needsSignIn } = card;
  const guide = CONNECTOR_GUIDES[card.id];
  const retry = problem?.steps === true;
  return (
    <li className="setting-row flex flex-col gap-2 bg-card px-4 py-3">
      <div className="flex flex-wrap items-center gap-3">
        <span
          aria-hidden
          className="flex size-9 shrink-0 items-center justify-center rounded-md bg-muted text-[15px] font-semibold"
        >
          {name.charAt(0)}
        </span>
        <div className="min-w-[180px] flex-1">
          <h3 className="text-[14px] font-bold">{name}</h3>
          {guide && <p className="text-[13px] text-muted-foreground">{guide.description}</p>}
          {guide?.note && <p className="text-[12px] text-muted-foreground">{guide.note}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {connected && !connecting && (
            <span className="text-[13px] text-muted-foreground">{needsSignIn ? "Signed out" : "Connected"}</span>
          )}
          {connecting ? (
            <Button type="button" variant="outline" size="sm" onClick={onCancel}>
              Cancel
            </Button>
          ) : (
            <>
              {(!connected || needsSignIn) && !retry && (
                <Button
                  type="button"
                  size="sm"
                  disabled={disabled}
                  aria-label={needsSignIn ? `Sign in again to ${name}` : `Connect ${name}`}
                  onClick={onConnect}
                >
                  {needsSignIn ? "Sign in again" : "Connect"}
                </Button>
              )}
              {connected && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={disabled}
                  aria-label={`Disconnect ${name}`}
                  onClick={onDisconnect}
                >
                  Disconnect
                </Button>
              )}
            </>
          )}
        </div>
      </div>
      {connecting && (
        <p role="status" className="text-[13px]">
          {guide?.waiting ?? "Connecting…"}
        </p>
      )}
      {connected && card.always_allowed > 0 && (
        <div className="flex flex-wrap items-center gap-2 text-[13px] text-muted-foreground">
          <span>
            {card.always_allowed === 1 ? "1 action runs" : `${card.always_allowed} actions run`} without asking.
          </span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={disabled}
            aria-label={`Ask me again before ${name} acts`}
            onClick={onReset}
          >
            Ask me again
          </Button>
        </div>
      )}
      {problem && (
        <div role="alert" className="flex flex-col gap-2 text-[13px]">
          <p className={retry ? undefined : "text-destructive"}>{problem.text}</p>
          {retry && (
            <>
              <ol className="list-decimal space-y-1 pl-5">
                {guide?.steps?.map((step) => <li key={step}>{step}</li>)}
              </ol>
              <div className="flex flex-wrap gap-2">
                <Button type="button" size="sm" disabled={disabled} onClick={onConnect}>
                  Try again
                </Button>
                {guide?.copy && <CopyButton text={guide.copy} />}
                {guide?.link && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void openHelpLink(guide.link?.key ?? "").catch(() => {})}
                  >
                    {guide.link.label}
                  </Button>
                )}
              </div>
            </>
          )}
        </div>
      )}
    </li>
  );
}

function CopyButton({ text }: { text: string }): JSX.Element {
  const [copied, setCopied] = useState(false);
  const copy = async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      // The code stays visible in the steps, so it can be typed instead.
    }
  };
  return (
    <Button type="button" variant="outline" size="sm" onClick={() => void copy()}>
      {copied ? "Copied" : `Copy ${text}`}
    </Button>
  );
}
