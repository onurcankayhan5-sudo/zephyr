// CFG = {reject:[selectors], hide:[selectors], maxMs:number} Rust tarafından öne eklenir.
(function () {
  if (window.__zephyrCookie) return;
  window.__zephyrCookie = 1;
  if (CFG.hide.length) {
    var st = document.createElement("style");
    st.textContent = CFG.hide.join(",") + "{display:none!important}";
    (document.head || document.documentElement).appendChild(st);
  }
  var done = false, t0 = Date.now(), scheduled = false;
  function tryReject() {
    scheduled = false;
    for (var i = 0; i < CFG.reject.length; i++) {
      var el = document.querySelector(CFG.reject[i]);
      if (el) { el.click(); done = true; stop(); return; }
    }
    if (Date.now() - t0 > CFG.maxMs) stop();
  }
  var mo;
  function stop() { if (mo) mo.disconnect(); mo = null; }
  function schedule() {
    if (done || scheduled) return;
    scheduled = true;
    (window.requestAnimationFrame || setTimeout)(tryReject);
  }
  mo = new MutationObserver(schedule);
  mo.observe(document.documentElement, { childList: true, subtree: true });
  schedule();
  setTimeout(stop, CFG.maxMs);
})();
