import type { JSX } from "react";
import { Field, Section } from "@/components/field";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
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

/** Pet shortcuts, where the pet sits until it is dragged, and who else sees it. */
export function PetSection({ config, hotkeys, onChange }: Props): JSX.Element {
  const panel = (patch: Partial<AppConfig["panel"]>): void =>
    onChange({ ...config, panel: { ...config.panel, ...patch } });
  // Linux has no way to hide a window from captures.
  const canHide = !/Linux/i.test(navigator.userAgent);
  return (
    <Section
      id="pet-heading"
      title="Pet"
      description="Shortcuts that work from anywhere, where the pet appears, and who can see it."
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
      {canHide && (
        <Field
          label="Screen sharing"
          htmlFor="pet-show-in-captures"
          hint="When off, only you see the pet, its replies and its drawings. When on, so does anyone who sees your screen: meetings, recordings and screenshots. They may blink for viewers when Hamnava looks at your screen. Permission prompts always stay hidden."
        >
          <div className="flex items-center gap-3">
            <Switch
              id="pet-show-in-captures"
              checked={config.panel.show_in_captures}
              onCheckedChange={(show_in_captures) => panel({ show_in_captures })}
            />
            <label htmlFor="pet-show-in-captures" className="text-[13px]">
              Show Hamnava in meetings and recordings
            </label>
          </div>
        </Field>
      )}
    </Section>
  );
}
