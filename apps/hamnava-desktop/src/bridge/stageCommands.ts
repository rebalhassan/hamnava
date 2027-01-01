import { invoke } from "@tauri-apps/api/core";
import type { Area } from "../stage/line";

/** Opens the Duet over the whole screen; false where there is none. */
export const stageOpen = () => invoke<boolean>("stage_open");
/** Shows the stage; resolves with what is on the desktop under it. */
export const stageReady = () => invoke<{ clock: Area | null }>("stage_ready");
export const stageListen = () => invoke<void>("stage_listen");
export const stageHush = () => invoke<void>("stage_hush");
/** Stops covering other windows, for when the system gave the stage no focus. */
export const stageStepBack = () => invoke<void>("stage_step_back");
/** Ends the Duet: the pet comes back and Settings opens, or waits in the taskbar if someone `left` for another app. */
export const stageClose = (left = false) => invoke<void>("stage_close", { left });
/** One microphone reading during the Duet. */
export interface HumReading { hz: number | null; level: number }

/** Has the pet box something on this page, then click it if `click`. */
export const guidePoint = (target: Area & { click: boolean }) => invoke<void>("guide_point", { target });
export const guideClear = () => invoke<void>("guide_clear");
