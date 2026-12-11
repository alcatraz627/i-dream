// Runs inside a sub-frame and asks Swift for the manifest. Swift must refuse
// it, because only the main frame may use the bridge. The answer is left on
// the parent (same origin) for the probe to read.
(async () => {
  try { parent.__subRan = true; } catch (e) { /* cross-origin parent: nothing to record */ }
  let reply;
  try {
    reply = await window.webkit.messageHandlers.idream.postMessage({ action: "manifest" });
  } catch (e) {
    reply = { thrown: String(e) };
  }
  try { parent.__subReply = reply; } catch (e) { /* as above */ }
})();
