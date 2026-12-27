// Screenshot mode only: ?w=popup / ?w=choose / ?w=split picks the window to show.
const w = new URLSearchParams(location.search).get("w");
export const getCurrentWebviewWindow = () => ({ label: w === "choose" || w === "split" ? "popup" : w ?? "main", onFocusChanged: async () => () => {} });
