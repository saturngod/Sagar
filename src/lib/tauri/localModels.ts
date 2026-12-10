import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type { LocalModelDownloadEvent, LocalModelList } from "../../types/ai";
import { toCommandError } from "./errors";

/** The agent key on-device models use in the translation selection. */
export const LOCAL_AGENT = "local";

/** Typed wrappers for on-device model management. No book text involved. */

export async function listLocalModels(): Promise<LocalModelList> {
  try {
    return await invoke<LocalModelList>("list_local_models");
  } catch (error) {
    throw toCommandError(error);
  }
}

/** Saves the Hugging Face token; null removes it. */
export async function setHfToken(token: string | null): Promise<void> {
  try {
    await invoke("set_hf_token", { token });
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function startLocalModelDownload(id: string): Promise<void> {
  try {
    await invoke("start_local_model_download", { id });
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function cancelLocalModelDownload(id: string): Promise<void> {
  try {
    await invoke("cancel_local_model_download", { id });
  } catch (error) {
    throw toCommandError(error);
  }
}

/** Asks for a .gguf file; null when the user cancels. */
export async function chooseModelFile(): Promise<string | null> {
  try {
    const selection = await open({
      multiple: false,
      directory: false,
      filters: [{ name: "GGUF model", extensions: ["gguf"] }],
    });
    return typeof selection === "string" ? selection : null;
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function importLocalModel(id: string, path: string): Promise<void> {
  try {
    await invoke("import_local_model", { id, path });
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function deleteLocalModel(id: string): Promise<void> {
  try {
    await invoke("delete_local_model", { id });
  } catch (error) {
    throw toCommandError(error);
  }
}

export function onLocalModelDownload(
  handler: (event: LocalModelDownloadEvent) => void,
): Promise<UnlistenFn> {
  return listen<LocalModelDownloadEvent>("local-model-download", (event) =>
    handler(event.payload),
  );
}
