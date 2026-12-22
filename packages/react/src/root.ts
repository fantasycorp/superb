// createRoot as a plugin editor or a native app (Hermes) sees it: the
// renderer and the session are the host's, so the root connects itself.
// In a browser, the package's "browser" entry gives web.ts's instead.

import { createRoot as hostRoot, type Root } from "./host";
import { rootOptions, type RootOptions, type Send } from "./link";
import { connect } from "./session";

/** A root for `root.render(<App />)`. Natively it draws in the host's
 * window and shows the host's session; in a browser or Tauri, see
 * RootOptions. */
export function createRoot(given: RootOptions | Send = {}): Root {
  const options = rootOptions(given);
  if (!options.send) connect();
  return hostRoot(options.send);
}
