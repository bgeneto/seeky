// The narrow native window surface (SPEC-0014 §4.5, R13). It is not an IPC
// command, so it lives beside the command client rather than in it. The Tauri
// import is dynamic so a provider can be mounted by a component test with no
// Tauri runtime: the module resolves without touching a global, and a missing
// runtime becomes a rejected promise the caller catches.
export async function setWindowTitle(title: string): Promise<void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  await getCurrentWindow().setTitle(title);
}
