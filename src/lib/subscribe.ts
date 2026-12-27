/**
 * Subscribe to a Tauri/preview event and guarantee cleanup even if unmount
 * happens before the listen promise resolves.
 */
export function subscribeSafely<T>(
  subscribe: (onChange: (value: T) => void) => Promise<() => void>,
  onChange: (value: T) => void,
): () => void {
  let cancelled = false;
  let unlisten: (() => void) | undefined;

  void subscribe((value) => {
    if (!cancelled) {
      onChange(value);
    }
  }).then((fn) => {
    if (cancelled) {
      fn();
      return;
    }
    unlisten = fn;
  });

  return () => {
    cancelled = true;
    unlisten?.();
  };
}
