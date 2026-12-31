// @fantasycorp/superb/daw for a browser or a webview (the "browser" entry):
// everything index.ts has, with web.ts's createRoot, which draws on a
// <canvas> and connects to Tauri by itself.

export * from "./index";
export { connect, createRoot } from "./web";
