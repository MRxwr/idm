import { invoke } from "@tauri-apps/api/core";

/** Sends a command to the background engine process. */
export function engine<T = void>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  return invoke<T>("call", { command, args });
}
