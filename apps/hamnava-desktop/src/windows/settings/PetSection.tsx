import type { JSX } from "react";
import { useState } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { HotkeyRecorder } from "../../settings/HotkeyRecorder";
import type { HotkeyStatus } from "../../bridge/coreCommands";
import { helloOn, loadTune, setHelloOn } from "../../stage/tune";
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
  /** Plays the welcome again. */
  onReplay?: () => void;
}

/** Pet shortcuts, where the pet sits until it is dragged, and who else sees it. */
export function PetSection({ config, hotkeys, onChange, onReplay }: Props): JSX.Element {
  const [hello, setHello] = useState(helloOn);
  const [tune] = useState(loadTune);
  const panel = (patch: Partial<AppConfig["panel"]>): void =>
    onChange({ ...config, panel: { ...config.panel, ...patch } });
  // Linux can neither hide a window from captures nor place one over the whole screen.
  const canHide = !/Linux/i.test(navigator.userAgent);
  return (
    <Section
      id="pet-heading"
      title="Pet"
      description="Shortcuts that work from anywhere, where the pet appears, and who can see it."
    >
      <Field
        label="Talk hotkey"
        guide="pet-talk"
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
        guide="pet-stop"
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
      {tune && (
        <Field label="Our tune" htmlFor="pet-hello" hint="The one you made with Hamnava in the welcome.">
          <div className="flex items-center gap-3">
            <Switch
              id="pet-hello"
              checked={hello}
              onCheckedChange={(on) => {
                setHelloOn(on);
                setHello(on);
              }}
            />
            <label htmlFor="pet-hello" className="text-[13px]">
              Play it when Hamnava starts
            </label>
          </div>
        </Field>
      )}
      {canHide && onReplay && (
        <Field label="Welcome" hint="Your settings stay as they are. You can make a new tune.">
          <Button type="button" variant="outline" size="sm" onClick={onReplay}>
            Play the welcome again
          </Button>
        </Field>
      )}
    </Section>
  );
}
