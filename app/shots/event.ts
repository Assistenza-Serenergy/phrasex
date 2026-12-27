// Screenshot mode only: events the real backend would send (open a phrase, open Settings).
const q = new URLSearchParams(location.search);
const square = (color: string) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect x="1" y="1" width="18" height="18" rx="4" fill="${color}"/></svg>`)}`;
const windows = [
  { app: "Google Chrome", title: "Preventivo n. 418 - Documenti", icon: square("#2f7de1") }, { app: "Note", title: "Appunti riunione", icon: square("#e8b93a") },
  { app: "Mail", title: "Posta in arrivo - 12 messaggi, un titolo che non finisce più", icon: square("#3fa45b") }, { app: "", title: "Listino 2026 - Excel", icon: "" },
  { app: "Terminale", title: "Terminale", icon: square("#444") }, ...Array.from({ length: 7 }, (_, i) => ({ app: "Finder", title: `Cartella ${i + 1}`, icon: square("#999") })),
];
export async function listen(name: string, cb: (ev: { payload: unknown }) => void) {
  if (name === "open-entry" && q.get("entry")) setTimeout(() => cb({ payload: Number(q.get("entry")) }), 200);
  if (name === "open-settings" && q.get("view") === "settings") setTimeout(() => cb({ payload: null }), 200);
  if (name === "popup-show" && q.get("w") === "choose") setTimeout(() => cb({ payload: { mode: "choose", ids: [13, 14] } }), 200);
  if (name === "popup-show" && q.get("w") === "split") setTimeout(() => cb({ payload: { mode: "split", ids: [], windows: windows.slice(0, Number(q.get("n") ?? 5)) } }), 200);
  return () => {};
}
