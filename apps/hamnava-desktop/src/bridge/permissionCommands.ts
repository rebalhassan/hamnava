import { invoke } from "@tauri-apps/api/core";

export type PermissionKind = "screen_recording" | "accessibility";
export type PermissionState = "granted" | "missing" | "not_needed";

export interface SystemPermissions {
  screenRecording: PermissionState;
  accessibility: PermissionState;
}

export const systemPermissions = () => invoke<SystemPermissions>("system_permissions");
/** Shows the system prompt; resolves to whether the permission is granted now. */
export const requestSystemPermission = (kind: PermissionKind) =>
  invoke<boolean>("request_system_permission", { kind });
/** Opens the page of System Settings where the permission is granted. */
export const openSystemPermissionSettings = (kind: PermissionKind) =>
  invoke<void>("open_system_permission_settings", { kind });
