import type { ChatTuiHandle } from "./chat-tui.js";
import type { SettingsSelectorComponent } from "./settings-selector.js";

export function startGuide(ui: ChatTuiHandle, openSettings: () => SettingsSelectorComponent | undefined) {
  const key = process.env.JAIT_GUIDE_KEY;
  if (!key || !/^[a-f0-9]{64}$/.test(key)) throw Error("Set JAIT_GUIDE_KEY before starting terminal chat.");
  const socket = new WebSocket("ws://127.0.0.1:" + Number(process.env.JAIT_GUIDE_PORT || 17846) + "/tui");
  let selector: SettingsSelectorComponent | undefined;
  let stopped = false;
  const remove = ui.tui.addInputListener((input) => {
    if (selector || input === "\x1b") stop();
    return undefined;
  });
  function stop() {
    if (stopped) return;
    stopped = true;
    remove();
    socket.close();
    ui.status("Jait guidance stopped. You have control.", "warning");
  }
  socket.onclose = stop;
  socket.onopen = () => socket.send(key);
  socket.onmessage = ({ data }) => {
    if (stopped) return;
    if (data === "ready") {
      ui.status("Jait can guide Settings. Esc stops guidance. Any key in Settings takes over.");
      return;
    }
    const { id, action, target } = JSON.parse(String(data));
    if (selector?.guideClosed) selector = undefined;
    const fail = (error: string) => socket.send(JSON.stringify({ id, error }));
    if (ui.isSelectorOpen() && !selector) return fail("User controls this selector.");
    if (action === "navigate" && target === "settings") {
      selector ??= openSettings();
      if (!selector) return fail("Settings unavailable.");
    } else if (action === "navigate" && target === "chat") {
      selector?.leaveGuide();
      selector = undefined;
    } else if (action === "show" || action === "activate") {
      if (action === "activate" && !selector?.guideActions().includes(target)) return fail("Inspect the available Settings actions.");
      if (!selector?.guideTo(target)) return fail("Inspect the available Settings rows.");
      if (action === "activate") {
        selector.openGuidedPicker();
        socket.send(JSON.stringify({ id, state: { requestedPicker: target, takeover: true } }));
        stop();
        return;
      }
    } else if (action !== "inspect") return fail("Unsupported terminal operation.");
    socket.send(JSON.stringify({ id, state: {
      pages: ["chat", "settings"], page: selector ? "settings" : "chat",
      targets: selector?.guideTargets() ?? [], actions: selector?.guideActions() ?? [], selected: selector?.guideSelection,
    } }));
  };
  return stop;
}
