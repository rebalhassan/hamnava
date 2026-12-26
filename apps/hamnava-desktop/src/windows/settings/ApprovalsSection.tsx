import { Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import type { AppConfig } from "../../types/core";
import { FindOnScreenModel, type ModelCredentials } from "./FindOnScreenModel";

export interface ApprovalsSectionProps extends ModelCredentials {
  config: AppConfig;
  onChange: (next: AppConfig) => void;
}

/** Computer use is granted once per app session from a dialog, so this only
 * holds the find-on-screen model and the MCP tools set to Always allow. */
export function ApprovalsSection({ config, onChange, ...credentials }: ApprovalsSectionProps) {
  const servers = config.mcp?.servers ?? [];
  const mcp = servers.flatMap((server) => server.auto_tools.map((tool) => ({ server: server.name, tool })));
  const revokeMcp = (server: string, tool: string): void =>
    onChange({
      ...config,
      mcp: {
        ...config.mcp,
        servers: servers.map((current) =>
          current.name === server ? { ...current, auto_tools: current.auto_tools.filter((name) => name !== tool) } : current,
        ),
      },
    });

  return (
    <Section
      id="approvals-heading"
      title="Computer use"
      description="Hamnava asks once each time it starts before it clicks, types or opens things for you. Tools from servers you added ask before each use unless you allow them always."
    >
      <div role="group" aria-label="Finding and clicking things">
        <FindOnScreenModel config={config} onChange={onChange} {...credentials} />
      </div>
      {mcp.length > 0 && (
        <ul className="mt-6">
          {mcp.map(({ server, tool }) => {
            const label = `${server} · ${tool}`;
            return (
              <li key={label} className="flex items-center justify-between border-b py-3 first:pt-0">
                <span className="text-[13px]">{label}</span>
                <Button type="button" variant="ghost" size="sm" aria-label={`Revoke ${label}`} onClick={() => revokeMcp(server, tool)}>
                  Revoke
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </Section>
  );
}
