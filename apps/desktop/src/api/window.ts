// The narrow native window surface (SPEC-0014 §4.5, R13). It is not an IPC
// command, so it lives beside the command client rather than in it. Importing
// the Tauri module touches no global; `getCurrentWindow` reads the runtime only
// when called, so with no Tauri runtime (a component test) the throw becomes a
// rejected promise the caller catches. The import is static because the theme
// adapter already bundles this module eagerly, so a dynamic import would not
// split it into its own chunk.
import { getCurrentWindow } from "@tauri-apps/api/window";

export async function setWindowTitle(title: string): Promise<void> {
  await getCurrentWindow().setTitle(title);
}
