// The result row's icon tile (SPEC-0014-R90): the generic glyph at once, the
// OS file-type icon once the store has it. The image is decorative (the R87
// badge names the type) and fills the same fixed tile, so a row never moves.
import { useEffect, useSyncExternalStore } from "react";
import { Icon } from "../components/Icon.tsx";
import type { FileIconStore } from "./fileIcons.ts";

const NO_STORE = {
  iconFor: () => null,
  request: () => undefined,
  subscribe: () => () => undefined,
} satisfies FileIconStore;

export function ResultIcon({
  extension,
  icons,
}: {
  extension: string;
  icons?: FileIconStore;
}) {
  const store = icons ?? NO_STORE;
  const url = useSyncExternalStore(
    store.subscribe,
    () => store.iconFor(extension),
    () => null,
  );

  useEffect(() => {
    store.request(extension);
  }, [store, extension]);

  return (
    <div className={url === null ? "result-icon" : "result-icon os-icon"}>
      {url === null ? (
        <Icon name="file" />
      ) : (
        <img src={url} alt="" aria-hidden="true" draggable={false} />
      )}
    </div>
  );
}
