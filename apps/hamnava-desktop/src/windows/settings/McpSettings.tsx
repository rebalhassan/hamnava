import { useState } from "react";
import { homeDir } from "@tauri-apps/api/path";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { mcpImportJson, mcpInstallPreset, mcpProbeTools, mcpSetEnv, type McpProbeTool } from "../../bridge/coreCommands";
import type { McpConfig, McpServerConfig } from "../../types/core";

/** One-click servers. Packages are pinned in the backend, installed once, and run with node (npx fails on Windows). */
export const MCP_PRESETS = [
  { name: "files", label: "Files", description: "Read, search and write files in your home folder.", extra: async () => [await homeDir()], tools: [] },
  { name: "web", label: "Web fetch", description: "Read web pages as text without opening a browser.", extra: async () => [] as string[], tools: [] },
  // Read-only lookups the canvas uses, so they start on; every use still asks until Always allow.
  { name: "threejs", label: "three.js guides", description: "Verified three.js code snippets and guides from threejsresources.com, so 3D models use the current API.",
    extra: async () => ["https://threejsresources.com/api/mcp"], tools: ["threejs_get_code_snippet", "threejs_search_guides"] },
] as const;

export interface McpSettingsProps { config: McpConfig; onChange: (config: McpConfig) => void }
export function McpSettings({ config, onChange }: McpSettingsProps) {
  const [name,setName] = useState("");
  const [command,setCommand] = useState("");
  const [args,setArgs] = useState("");
  const [env,setEnv] = useState([{name:"",value:""}]);
  const [json,setJson] = useState("");
  const [tools,setTools] = useState<Record<string,McpProbeTool[]>>({});
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState<string | null>(null);
  const update = (server: McpServerConfig): void => onChange({...config,servers:config.servers.map((current) => current.name === server.name ? server : current)});
  const act = (work: () => Promise<void>): void => {
    if (busy) return;
    setBusy(true); setError(null);
    void work().catch((error: unknown) => {
      // Tauri sends WindowError as `{ InvalidInput: "reason" }`.
      const reason = error !== null && typeof error === "object" ? Object.values(error).find((value) => typeof value === "string") : undefined;
      setError(reason ?? "The MCP settings operation failed. Check the server name, command and stored environment values.");
    }).finally(() => setBusy(false));
  };
  const add = (): void => act(async () => {
    if (!/^[a-z0-9_-]{1,32}$/.test(name) || !command.trim() || config.servers.length >= 20 || config.servers.some((server) => server.name === name)) throw new Error("invalid server");
    const values: Record<string,string> = {};
    for (const entry of env) {
      if (!entry.name && !entry.value) continue;
      if (!entry.name || /[=\0]/.test(entry.name) || /\0/.test(entry.value)) throw new Error("invalid environment");
      values[entry.name] = entry.value;
    }
    if (Object.keys(values).length) await mcpSetEnv(name,values);
    onChange({...config,servers:[...config.servers,{name,command:command.trim(),args:args.split("\n").filter((arg) => arg.length > 0),env_keys:Object.keys(values).filter((key) => values[key] !== ""),enabled_tools:[],auto_tools:[]}]});
    setName(""); setCommand(""); setArgs(""); setEnv([{name:"",value:""}]);
  });
  const addPreset = (preset: (typeof MCP_PRESETS)[number]): void => act(async () => {
    if (config.servers.length >= 20) throw new Error("too many servers");
    const installed = await mcpInstallPreset(preset.name);
    const server: McpServerConfig = {name:preset.name,command:installed.command,args:[installed.entry,...await preset.extra()],env_keys:[],enabled_tools:[...preset.tools],auto_tools:[]};
    onChange({...config,servers:[...config.servers,server]});
    const probed = await mcpProbeTools(server);
    setTools((current) => ({...current,[server.name]:probed}));
  });
  const check = "size-4 accent-foreground";
  return <Section id="mcp-heading" title="Tools" description="Tools from MCP servers can do anything their authors built them to do. Each tool stays off until you turn it on, and asks before every use unless you choose Always allow.">
    {error && <p role="alert" className="mb-4 text-[13px] text-destructive">{error}</p>}

    {MCP_PRESETS.some((preset) => !config.servers.some((server) => server.name === preset.name)) && <div className="mb-5 border-b pb-5">
      <h3 className="text-[15px] font-semibold">Quick add</h3>
      <p className="mt-1 text-xs text-muted-foreground">Hamnava downloads Node.js and the server automatically on first use. This can take a minute. Turn on the tools you want after adding; each asks before use.</p>
      <div className="mt-3 flex flex-wrap gap-2">
        {MCP_PRESETS.filter((preset) => !config.servers.some((server) => server.name === preset.name)).map((preset) => <Button key={preset.name} type="button" variant="outline" size="sm" disabled={busy} title={preset.description} onClick={() => addPreset(preset)}>Add {preset.label}</Button>)}
      </div>
    </div>}

    {config.servers.map((server) => <div className="border-b py-5 first:pt-0" key={server.name}>
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <h3 className="text-[15px] font-semibold">{server.name}</h3>
          <code className="mt-1 block font-mono text-xs break-all whitespace-pre-wrap text-muted-foreground">{server.command} {server.args.join(" ")}</code>
          {server.env_keys.length > 0 && <p className="mt-1 text-xs text-muted-foreground">Stored environment names: {server.env_keys.join(", ")}. Values stay in the keychain.</p>}
        </div>
        <div className="flex shrink-0 gap-2">
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => act(async () => { const probed = await mcpProbeTools(server); setTools((current) => ({...current,[server.name]:probed})); })}>Show tools</Button>
          <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={() => onChange({...config,servers:config.servers.filter((current) => current.name !== server.name)})}>Remove</Button>
        </div>
      </div>
      {tools[server.name]?.map((tool) => {
        const enabled = server.enabled_tools.includes(tool.name);
        return <div className="mt-3 rounded-xl bg-card p-4" key={tool.name}>
          <label className="flex items-center gap-2 text-[13px] font-medium"><input type="checkbox" className={check} aria-label={`Enable ${tool.name}`} checked={enabled} disabled={busy || !tool.usable} onChange={(event) => update({...server,enabled_tools:event.target.checked ? [...server.enabled_tools,tool.name] : server.enabled_tools.filter((name) => name !== tool.name),auto_tools:event.target.checked ? server.auto_tools : server.auto_tools.filter((name) => name !== tool.name)})} />{tool.name}</label>
          <p className="mt-1 text-xs text-muted-foreground">{tool.description}</p>
          {!tool.usable && <p className="mt-1 text-xs text-destructive">This tool's name or schema cannot be used by the model.</p>}
          {enabled && tool.usable && <label className="mt-2 flex items-center gap-2 text-[13px]"><input type="checkbox" className={check} aria-label={`Always allow ${tool.name}`} checked={server.auto_tools.includes(tool.name)} disabled={busy} onChange={(event) => update({...server,auto_tools:event.target.checked ? [...server.auto_tools,tool.name] : server.auto_tools.filter((name) => name !== tool.name)})} />Always allow</label>}
        </div>;
      })}
    </div>)}

    <fieldset disabled={busy} className="mt-6 space-y-0 border-0 p-0">
      <legend className="text-[15px] font-semibold">Add local stdio server</legend>
      <Field label="Server name" htmlFor="mcp-name" className="mt-4"><Input id="mcp-name" value={name} onChange={(event) => setName(event.target.value)} maxLength={32} /></Field>
      <Field label="Command" htmlFor="mcp-command"><Input id="mcp-command" value={command} onChange={(event) => setCommand(event.target.value)} /></Field>
      <Field label="Arguments, one per line" htmlFor="mcp-args"><Textarea id="mcp-args" value={args} onChange={(event) => setArgs(event.target.value)} /></Field>
      {env.map((entry,index) => <div className="grid grid-cols-2 gap-3 border-b py-5" key={index}>
        <div className="space-y-2"><Label htmlFor={`mcp-env-name-${index}`}>{index === 0 ? "Environment name" : `Environment name ${index+1}`}</Label><Input id={`mcp-env-name-${index}`} value={entry.name} onChange={(event) => setEnv(env.map((item,i) => i === index ? {...item,name:event.target.value} : item))} /></div>
        <div className="space-y-2"><Label htmlFor={`mcp-env-value-${index}`}>{index === 0 ? "Environment value" : `Environment value ${index+1}`}</Label><Input id={`mcp-env-value-${index}`} type="password" autoComplete="new-password" value={entry.value} onChange={(event) => setEnv(env.map((item,i) => i === index ? {...item,value:event.target.value} : item))} /></div>
      </div>)}
      <div className="flex gap-2 pt-5">
        <Button type="button" variant="outline" size="sm" onClick={() => setEnv([...env,{name:"",value:""}])}>Add environment variable</Button>
        <Button type="button" size="sm" onClick={add}>Add server</Button>
      </div>
    </fieldset>

    <Field label="Claude Desktop JSON" htmlFor="mcp-json" className="mt-6 border-t pt-5" hint="Save changes to apply server tool changes. Environment values are saved immediately to the keychain.">
      <Textarea id="mcp-json" value={json} onChange={(event) => setJson(event.target.value)} disabled={busy} />
      <Button type="button" variant="outline" size="sm" disabled={busy || !json.trim()} onClick={() => act(async () => { const imported = await mcpImportJson(json,config.servers.map((server) => server.name)); const servers = [...config.servers,...imported]; if (servers.length > 20 || new Set(servers.map((server) => server.name)).size !== servers.length) throw new Error("duplicate server names"); onChange({...config,servers}); setJson(""); })}>Import JSON</Button>
    </Field>
  </Section>;
}
