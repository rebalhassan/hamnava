import type { JSX } from "react";
import { Field, Section } from "@/components/field";
import { NativeSelect } from "@/components/ui/native-select";
import { HotkeyRecorder } from "../../settings/HotkeyRecorder";
import type { HotkeyStatus } from "../../bridge/coreCommands";
import type { AppConfig } from "../../types/core";

export interface Hotkeys {
  chat: HotkeyStatus;
  snip: HotkeyStatus;
  voice: HotkeyStatus;
  abort: HotkeyStatus;
}

/** Explains the effective shortcut: the failure if any, else what is registered. */
export function hotkeyHint(
  status: HotkeyStatus | undefined,
  idle: string,
): string {
  if (status?.error) return status.error;
  if (status?.active) return `Active: ${status.accelerator}. ${idle}`;
  return "Click, then press the new combination. Esc cancels.";
}

interface Props {
  config: AppConfig;
  hotkeys: Hotkeys | null;
  onChange: (config: AppConfig) => void;
}

/** Pet shortcuts and where the pet sits until it is dragged. */
export function PetSection({ config, hotkeys, onChange }: Props): JSX.Element {
  const panel = (patch: Partial<AppConfig["panel"]>): void =>
    onChange({ ...config, panel: { ...config.panel, ...patch } });
  return (
    <Section
      id="pet-heading"
      title="Pet"
      description="Shortcuts that work from anywhere, and where the pet appears."
    >
      <Field
        label="Talk hotkey"
        hint={hotkeyHint(
          hotkeys?.snip,
          "Hold it and talk to Hamnava; circle part of the screen if it helps. Let go to send.",
        )}
      >
        <HotkeyRecorder
          value={config.panel.snip_hotkey}
          onChange={(snip_hotkey) => panel({ snip_hotkey })}
        />
      </Field>
      <Field
        label="Stop/abort hotkey"
        hint={hotkeyHint(
          hotkeys?.abort,
          "Stops the active response or agent run, even outside Hamnava.",
        )}
      >
        <HotkeyRecorder
          value={config.panel.abort_hotkey}
          onChange={(abort_hotkey) => panel({ abort_hotkey })}
        />
      </Field>
      <Field
        label="Default corner"
        htmlFor="pet-anchor"
        hint="Used until you drag the pet somewhere."
      >
        <NativeSelect
          id="pet-anchor"
          value={config.panel.anchor}
          onChange={(evt) => panel({ anchor: evt.target.value })}
        >
          <option value="top-left">Top left</option>
          <option value="top-right">Top right</option>
          <option value="bottom-left">Bottom left</option>
          <option value="bottom-right">Bottom right</option>
        </NativeSelect>
      </Field>
    </Section>
  );
}
