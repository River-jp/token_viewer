import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { AppConfig, UsageDashboardPayload } from "../types";

export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function getUsageSnapshot(): Promise<UsageDashboardPayload> {
  return invoke<UsageDashboardPayload>("get_usage_snapshot");
}

export async function refreshUsage(): Promise<UsageDashboardPayload> {
  return invoke<UsageDashboardPayload>("refresh_usage");
}

export async function getConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_config");
}

export async function saveAppConfig(
  newConfig: AppConfig,
): Promise<UsageDashboardPayload | null> {
  return invoke<UsageDashboardPayload | null>("save_app_config", { newConfig });
}

export async function toggleProviderPin(providerId: string): Promise<boolean> {
  return invoke<boolean>("toggle_provider_pin", { providerId });
}

export async function togglePopover(): Promise<void> {
  return invoke("toggle_popover");
}

export async function toggleMinibar(): Promise<boolean> {
  return invoke<boolean>("toggle_minibar");
}

export async function saveMinibarPosition(): Promise<void> {
  return invoke("save_minibar_position");
}

export async function resizeMinibar(width: number, height: number): Promise<void> {
  return invoke("resize_minibar", { width, height });
}

export async function getConfigFilePath(): Promise<string> {
  return invoke<string>("get_config_file_path");
}

export async function openProviderLogin(providerId: string): Promise<string> {
  return invoke<string>("open_provider_login", { providerId });
}

export async function captureProviderLogin(providerId: string): Promise<boolean> {
  return invoke<boolean>("capture_provider_login", { providerId });
}

export async function launchCliLogin(providerId: string): Promise<string> {
  return invoke<string>("launch_cli_login", { providerId });
}

export async function logoutProvider(providerId: string): Promise<UsageDashboardPayload> {
  return invoke<UsageDashboardPayload>("logout_provider", { providerId });
}

export async function getLoggedInProviders(): Promise<string[]> {
  return invoke<string[]>("get_logged_in_providers");
}

export async function quitApp(): Promise<void> {
  return invoke("quit_app");
}

export async function startWindowDragging(): Promise<void> {
  if (!isTauri()) return;
  await getCurrentWindow().startDragging();
}

export async function listenUsageUpdates(
  cb: (payload: UsageDashboardPayload) => void,
): Promise<UnlistenFn> {
  return listen<UsageDashboardPayload>("usage-updated", (event) => {
    cb(event.payload);
  });
}

export async function listenConfigUpdates(
  cb: (cfg: AppConfig) => void,
): Promise<UnlistenFn> {
  return listen<AppConfig>("config-updated", (event) => {
    cb(event.payload);
  });
}

export async function listenAuthCompleted(
  cb: (providerId: string) => void,
): Promise<UnlistenFn> {
  return listen<string>("auth-completed", (event) => {
    cb(event.payload);
  });
}
