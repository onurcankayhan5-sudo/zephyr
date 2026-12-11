// Zephyr YouTube modülü v1: oynatıcı verisindeki reklam alanlarını temizler + yedek atlayıcı.
// Belgelenmemiş site davranışına dayanır; site değişince güncellenmelidir (imzalı paketle).
(function () {
  if (window.__zephyrYT) return;
  window.__zephyrYT = 1;
  var KEYS = ["adPlacements", "adSlots", "playerAds", "adBreakHeartbeatParams"];
  function looksLikePlayer(o) {
    return o && typeof o === "object" && ("playabilityStatus" in o || "streamingData" in o || "videoDetails" in o);
  }
  function prune(o) {
    if (!o || typeof o !== "object") return o;
    if (looksLikePlayer(o)) { for (var i = 0; i < KEYS.length; i++) if (KEYS[i] in o) delete o[KEYS[i]]; }
    if (o.playerResponse) prune(o.playerResponse);
    return o;
  }
  var origParse = JSON.parse;
  JSON.parse = function (text, reviver) { return prune(origParse.call(this, text, reviver)); };
  if (typeof Response !== "undefined" && Response.prototype.json) {
    var origJson = Response.prototype.json;
    Response.prototype.json = function () { return origJson.call(this).then(prune); };
  }
  var held;
  try {
    Object.defineProperty(window, "ytInitialPlayerResponse", {
      configurable: true,
      get: function () { return held; },
      set: function (v) { held = prune(v); }
    });
  } catch (e) {}
  // Yedek: reklam yine de görünürse hızlı sar + atla düğmesine bas.
  setInterval(function () {
    if (document.hidden) return;
    var p = document.querySelector(".html5-video-player.ad-showing");
    if (!p) return;
    var v = p.querySelector("video");
    if (v && isFinite(v.duration) && v.duration > 0) { v.muted = true; v.currentTime = v.duration; }
    var b = document.querySelector(".ytp-skip-ad-button, .ytp-ad-skip-button-modern, .ytp-ad-skip-button");
    if (b) b.click();
  }, 500);
})();
