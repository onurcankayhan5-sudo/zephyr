// Zephyr: YouTube hover onizlemesini video koselerinden boyutlandirir (karsi kose sabit, oran korunur).
// Boyut localStorage'da hatirlanir; sag tik veya cift dokunus = varsayilan. Ekran disina tasmaz.
(function () {
  if (window.__zephyrYtPreview) return;
  var DEF = {{preview_scale}}, MARGIN = {{preview_margin}}, MIN = 1.0, MAX = 3.0, KEY = "zephyr.ytPreview.scale";
  var SEL = ".ytdVideoPreviewLoaderVideoPreviewContainer", ACTIVE = "ytdVideoPreviewLoaderActive", M = 8;

  function clamp(v, a, b) { return Math.min(b, Math.max(a, v)); }

  // Saf geometri -----------------------------------------------------------
  // Kosegene izdusumle olcek (eski yontem, testler icin duruyor).
  function projectScale(anchor, corner0, p, s0, lo, hi) {
    var vx = corner0.x - anchor.x, vy = corner0.y - anchor.y, d = vx * vx + vy * vy;
    if (!d) return s0;
    var k = ((p.x - anchor.x) * vx + (p.y - anchor.y) * vy) / d;
    return clamp(s0 * k, lo, hi);
  }
  // Baskin eksen: fare hangi yonde daha cok hareket ettiyse O kenar fareye tam yapisir.
  function axisScale(anchor, corner0, p, s0, lo, hi) {
    var dx = corner0.x - anchor.x, dy = corner0.y - anchor.y;
    var kx = dx ? (p.x - anchor.x) / dx : 1, ky = dy ? (p.y - anchor.y) / dy : 1;
    return clamp(s0 * (Math.abs(kx - 1) >= Math.abs(ky - 1) ? kx : ky), lo, hi);
  }
  // Olcek buyurken tutulan kose ekran disina cikmasin.
  function limitToViewport(anchor, corner0, s, s0, vw, vh, m) {
    var r = s / s0, dx = corner0.x - anchor.x, dy = corner0.y - anchor.y;
    if (dx > 0) r = Math.min(r, (vw - m - anchor.x) / dx); else if (dx < 0) r = Math.min(r, (m - anchor.x) / dx);
    if (dy > 0) r = Math.min(r, (vh - m - anchor.y) / dy); else if (dy < 0) r = Math.min(r, (m - anchor.y) / dy);
    return s0 * Math.max(r, 0);
  }
  // Dikdortgen ekran disina tasiyorsa icine kaydirma (dx, dy).
  function shiftIntoViewport(r, vw, vh, m) {
    var dx = 0, dy = 0;
    if (r.width > vw - 2 * m || r.left < m) dx = m - r.left; else if (r.right > vw - m) dx = vw - m - r.right;
    if (r.height > vh - 2 * m || r.top < m) dy = m - r.top; else if (r.bottom > vh - m) dy = vh - m - r.bottom;
    return { dx: dx, dy: dy };
  }
  // Ardisik iki dokunus (kisa aralik, yakin nokta) = cift dokunus.
  function isDoubleTap(prev, cur, maxMs, maxDist) {
    return !!prev && cur.t - prev.t <= maxMs && Math.sqrt(Math.pow(cur.x - prev.x, 2) + Math.pow(cur.y - prev.y, 2)) <= maxDist;
  }
  window.__zephyrYtPreview = { projectScale: projectScale, axisScale: axisScale, limitToViewport: limitToViewport, shiftIntoViewport: shiftIntoViewport, isDoubleTap: isDoubleTap, clamp: clamp };

  // DOM yapistirmasi ---------------------------------------------------------
  var cont = null, obs = null, scale = load(), tx = 0, ty = 0, dragging = false, wasActive = false, lastTap = null, holdUntil = 0;
  function load() { try { var v = parseFloat(localStorage.getItem(KEY)); return isFinite(v) ? clamp(v, MIN, MAX) : DEF; } catch (e) { return DEF; } }
  function save(v) { try { localStorage.setItem(KEY, String(v)); } catch (e) {} }

  // Videonun kendisi (kapsayici degil): tum olcumler bunun dikdortgenine gore.
  function vrect() { var v = cont.querySelector("ytd-video-preview"); return (v || cont).getBoundingClientRect(); }

  // Video kenarlarinin kapsayici kenarlarina uzakligi (yerlesim px'i, olcekten bagimsiz).
  function insets() {
    var v = cont.querySelector("ytd-video-preview");
    if (!v) return { l: 12, t: 12, r: 12, b: 12 };
    var c = cont.getBoundingClientRect(), r = v.getBoundingClientRect(), s = scale || 1;
    function q(x) { return clamp(x, 0, 40); }
    return { l: q((r.left - c.left) / s), t: q((r.top - c.top) / s), r: q((c.right - r.right) / s), b: q((c.bottom - r.bottom) / s) };
  }

  function addCss() {
    if (document.getElementById("zephyr-ytprev-css")) return;
    var st = document.createElement("style");
    st.id = "zephyr-ytprev-css";
    var br = "border:0 solid rgba(255,255,255,.95);filter:drop-shadow(0 0 2px rgba(0,0,0,.6));opacity:0;transition:opacity .12s;";
    st.textContent =
      // Gorunmez tolerans payi: fare onizlemeden biraz uzaklasinca YouTube hemen kapatmasin.
      SEL + "." + ACTIVE + "::before{content:'';position:absolute;inset:-" + MARGIN + "px}" +
      ".zephyr-h{position:absolute;width:36px;height:36px;z-index:2147483647;touch-action:none;scale:calc(1 / var(--zs,1))}" +
      ".zephyr-h::after{content:'';position:absolute;width:22px;height:22px;" + br + "}" +
      ".zephyr-h:hover::after,.zephyr-h.zephyr-on::after{opacity:1}" +
      ".zephyr-h[data-h=tl]{left:var(--zil,12px);top:var(--zit,12px);cursor:nwse-resize;transform-origin:0 0}" +
      ".zephyr-h[data-h=tl]::after{left:0;top:0;border-left-width:3px;border-top-width:3px;border-top-left-radius:var(--zrad,12px)}" +
      ".zephyr-h[data-h=tr]{right:var(--zir,12px);top:var(--zit,12px);cursor:nesw-resize;transform-origin:100% 0}" +
      ".zephyr-h[data-h=tr]::after{right:0;top:0;border-right-width:3px;border-top-width:3px;border-top-right-radius:var(--zrad,12px)}" +
      ".zephyr-h[data-h=bl]{left:var(--zil,12px);bottom:var(--zib,12px);cursor:nesw-resize;transform-origin:0 100%}" +
      ".zephyr-h[data-h=bl]::after{left:0;bottom:0;border-left-width:3px;border-bottom-width:3px;border-bottom-left-radius:var(--zrad,12px)}" +
      ".zephyr-h[data-h=br]{right:var(--zir,12px);bottom:var(--zib,12px);cursor:nwse-resize;transform-origin:100% 100%}" +
      ".zephyr-h[data-h=br]::after{right:0;bottom:0;border-right-width:3px;border-bottom-width:3px;border-bottom-right-radius:var(--zrad,12px)}";
    (document.head || document.documentElement).appendChild(st);
  }

  function apply() {
    if (!cont) return;
    var s = cont.style;
    s.setProperty("transform", "none", "important");
    s.setProperty("scale", String(scale));
    s.setProperty("translate", tx + "px " + ty + "px");
    s.setProperty("--zs", String(scale));
    s.setProperty("--zrad", clamp(12 * scale, 8, 22) + "px");   // videonun yuvarlak koseleriyle uyumlu
  }

  function setInsets() {
    var i = insets(), s = cont.style;
    s.setProperty("--zil", i.l + "px"); s.setProperty("--zit", i.t + "px");
    s.setProperty("--zir", i.r + "px"); s.setProperty("--zib", i.b + "px");
  }

  function fit() {
    if (!cont || dragging) return;
    tx = 0; ty = 0;
    cont.style.setProperty("transform-origin", "center center");
    apply(); setInsets();
    var d = shiftIntoViewport(vrect(), window.innerWidth, window.innerHeight, M);
    tx = d.dx; ty = d.dy;
    apply();
  }

  function reset() { scale = DEF; save(DEF); fit(); }

  function startDrag(e, h) {
    e.preventDefault(); e.stopPropagation();
    var el = e.currentTarget;
    try { el.setPointerCapture(e.pointerId); } catch (x) {}
    setInsets();
    var R = vrect();
    var pt = { tl: [R.left, R.top], tr: [R.right, R.top], bl: [R.left, R.bottom], br: [R.right, R.bottom] };
    var opp = { tl: "br", tr: "bl", bl: "tr", br: "tl" }[h];
    var c0 = { x: pt[h][0], y: pt[h][1] }, an = { x: pt[opp][0], y: pt[opp][1] }, s0 = scale;
    var off = { x: e.clientX - c0.x, y: e.clientY - c0.y };          // tikladigin yer kosenin neresi: sicrama olmasin
    var down = { t: Date.now(), x: e.clientX, y: e.clientY };
    el.classList.add("zephyr-on");
    var cr = cont.getBoundingClientRect();
    cont.style.setProperty("transform-origin", ((an.x - cr.left) / scale) + "px " + ((an.y - cr.top) / scale) + "px");  // sabit kose = VIDEONUN kosesi
    apply();
    var R2 = vrect();
    var a2 = { tl: [R2.left, R2.top], tr: [R2.right, R2.top], bl: [R2.left, R2.bottom], br: [R2.right, R2.bottom] }[opp];
    tx += an.x - a2[0]; ty += an.y - a2[1];
    apply();
    dragging = true;
    function mv(ev) {
      var p = { x: ev.clientX - off.x, y: ev.clientY - off.y };
      var s = axisScale(an, c0, p, s0, MIN, MAX);
      scale = clamp(limitToViewport(an, c0, s, s0, window.innerWidth, window.innerHeight, M), MIN, MAX);
      apply();
    }
    function up() {
      try { el.releasePointerCapture(e.pointerId); } catch (x) {}
      el.removeEventListener("pointermove", mv); el.removeEventListener("pointerup", up); el.removeEventListener("pointercancel", up);
      dragging = false; holdUntil = Date.now() + 400; el.classList.remove("zephyr-on");
      var cur = { t: Date.now(), x: e.clientX, y: e.clientY }, moved = Math.abs(scale - s0) > 0.01;
      if (!moved && cur.t - down.t < 300) {          // surukleme degil, dokunus
        if (isDoubleTap(lastTap, cur, 450, 14)) { lastTap = null; reset(); return; }
        lastTap = cur;
      } else { lastTap = null; }
      save(scale);
    }
    el.addEventListener("pointermove", mv); el.addEventListener("pointerup", up); el.addEventListener("pointercancel", up);
  }

  function makeHandles() {
    if (cont.querySelector(".zephyr-h")) return;
    ["tl", "tr", "bl", "br"].forEach(function (h) {
      var d = document.createElement("div");
      d.className = "zephyr-h"; d.setAttribute("data-h", h);
      d.title = "Sürükle: boyutlandır · Sağ tık veya çift tık: varsayılan";
      d.addEventListener("pointerdown", function (e) { if (e.button !== 0) return; startDrag(e, h); });
      d.addEventListener("contextmenu", function (e) { e.preventDefault(); e.stopPropagation(); reset(); });
      cont.appendChild(d);
    });
  }

  function onActive() {
    requestAnimationFrame(function () { makeHandles(); fit(); });
    setTimeout(fit, 120); setTimeout(fit, 320);   // konumlama (anchor) oturunca tekrar sigdir
  }

  // Surukleme sirasinda ve hemen sonrasinda YouTube "fare ayrildi" sanip onizlemeyi kapatmasin.
  ["mouseleave", "pointerleave", "mouseout", "pointerout"].forEach(function (t) {
    window.addEventListener(t, function (e) { if (dragging || Date.now() < holdUntil) e.stopImmediatePropagation(); }, true);
  });

  function attach() {
    var c = document.querySelector(SEL);
    if (!c || c === cont) return;
    cont = c; addCss();
    if (obs) obs.disconnect();
    obs = new MutationObserver(function () {
      var a = cont.classList.contains(ACTIVE);
      if (a && !wasActive && !dragging) onActive();
      wasActive = a;
    });
    obs.observe(cont, { attributes: true, attributeFilter: ["class"] });
    wasActive = cont.classList.contains(ACTIVE);
    if (wasActive) onActive();
  }
  setInterval(attach, 1000);
  attach();
})();
