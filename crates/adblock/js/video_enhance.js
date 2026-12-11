// Zephyr video netlestirme: WebGPU, 3 gecis: kopya -> Catmull-Rom (9 okuma) -> CAS (tek video, ust canvas).
// Gercek detay EKLEMEZ; ekran cozunurlugune daha iyi olceklendirir ve keskinlestirir. DRM'li icerikte calismaz.
// Durum: window.__zephyrEnhance  |  Alt+E: orijinal/iyilestirilmis karsilastirma
(function () {
  if (window.__zephyrEnhance) return;
  var SHARP = {{enhance_sharpness}};
  var st = window.__zephyrEnhance = { state: "init", msg: "", frames: 0, submit_ms: 0, src: "", out: "", on: true };

  // Harici doku (video) her okumada YUV->RGB donusumu yapar: bu yuzden videoyu BIR kez normal dokuya kopyalariz.
  var WGSL_COPY = /* wgsl-copy */ `
struct U { src: vec2f, dst: vec2f, off: vec2f, sharp: f32, pad: f32 };
@group(0) @binding(0) var tex: texture_external;
@group(0) @binding(1) var<uniform> u: U;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let q = clamp(vec2i(pos.xy), vec2i(0), vec2i(u.src) - vec2i(1));
  return vec4f(textureLoad(tex, vec2u(q)).rgb, 1.0);
}
`;

  // Catmull-Rom, donanim bilineer orneklemesiyle 16 yerine 9 okuma (tam esdeger).
  var WGSL_UP = /* wgsl-up */ `
struct U { src: vec2f, dst: vec2f, off: vec2f, sharp: f32, pad: f32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: U;
@group(0) @binding(2) var smp: sampler;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}

fn tap(p: vec2f) -> vec3f {
  return textureSampleLevel(src, smp, p / u.src, 0.0).rgb;
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let sp = (pos.xy / u.dst) * u.src;
  let t1 = floor(sp - vec2f(0.5)) + vec2f(0.5);
  let f = sp - t1;
  let w0 = f * (vec2f(-0.5) + f * (vec2f(1.0) - 0.5 * f));
  let w1 = vec2f(1.0) + f * f * (vec2f(-2.5) + 1.5 * f);
  let w2 = f * (vec2f(0.5) + f * (vec2f(2.0) - 1.5 * f));
  let w3 = f * f * (vec2f(-0.5) + 0.5 * f);
  let w12 = w1 + w2;
  let o12 = w2 / w12;
  let t0 = t1 - vec2f(1.0);
  let t3 = t1 + vec2f(2.0);
  let t12 = t1 + o12;
  var c = vec3f(0.0);
  c += tap(vec2f(t0.x, t0.y)) * w0.x * w0.y;
  c += tap(vec2f(t12.x, t0.y)) * w12.x * w0.y;
  c += tap(vec2f(t3.x, t0.y)) * w3.x * w0.y;
  c += tap(vec2f(t0.x, t12.y)) * w0.x * w12.y;
  c += tap(vec2f(t12.x, t12.y)) * w12.x * w12.y;
  c += tap(vec2f(t3.x, t12.y)) * w3.x * w12.y;
  c += tap(vec2f(t0.x, t3.y)) * w0.x * w3.y;
  c += tap(vec2f(t12.x, t3.y)) * w12.x * w3.y;
  c += tap(vec2f(t3.x, t3.y)) * w3.x * w3.y;
  return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), 1.0);
}
`;

  var WGSL_CAS = /* wgsl-cas */ `
struct U { src: vec2f, dst: vec2f, off: vec2f, sharp: f32, pad: f32 };
@group(0) @binding(0) var mid: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: U;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}

fn m(p: vec2i) -> vec3f {
  let q = clamp(p, vec2i(0), vec2i(u.dst) - vec2i(1));
  return textureLoad(mid, q, 0).rgb;
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let p = vec2i(pos.xy);
  let b = m(p + vec2i(0, -1));
  let d = m(p + vec2i(-1, 0));
  let e = m(p);
  let f = m(p + vec2i(1, 0));
  let h = m(p + vec2i(0, 1));
  let mn = min(min(b, d), min(e, min(f, h)));
  let mx = max(max(b, d), max(e, max(f, h)));
  let amp = sqrt(clamp(min(mn, vec3f(1.0) - mx) / max(mx, vec3f(0.0001)), vec3f(0.0), vec3f(1.0)));
  let peak = -1.0 / mix(8.0, 5.0, clamp(u.sharp, 0.0, 1.0));
  let w = amp * peak;
  let rcp = vec3f(1.0) / (vec3f(1.0) + 4.0 * w);
  return vec4f(clamp((b * w + d * w + f * w + h * w + e) * rcp, vec3f(0.0), vec3f(1.0)), 1.0);
}
`;

  function fail(state, msg) { st.state = state; st.msg = String(msg); try { console.warn("[zephyr-enhance] " + state + ": " + msg); } catch (e) {} }
  if (!navigator.gpu) { fail("unsupported", "WebGPU yok"); return; }

  var device, ctx, canvas, format, pipeCopy, pipeUp, pipeCas, ubuf, smp, srcTex, srcView, mid, midView, bgUp, bgCas, video = null, W = 0, H = 0, SW = 0, SH = 0, running = false;

  function pickVideo() {
    var vs = document.querySelectorAll("video"), best = null, ba = 0;
    for (var i = 0; i < vs.length; i++) {
      var v = vs[i], a = (v.videoWidth || 0) * (v.videoHeight || 0);
      if (a > ba && !v.paused) { ba = a; best = v; }
    }
    return best;
  }

  function place() {
    var par = video.parentElement, vr = video.getBoundingClientRect(), pr = par.getBoundingClientRect();
    var vw = video.videoWidth, vh = video.videoHeight, k = Math.min(vr.width / vw, vr.height / vh);
    var cw = vw * k, ch = vh * k, cx = vr.left + (vr.width - cw) / 2, cy = vr.top + (vr.height - ch) / 2;
    if (getComputedStyle(par).position === "static") par.style.position = "relative";
    canvas.style.cssText = "position:absolute;pointer-events:none;z-index:1;left:" + (cx - pr.left - par.clientLeft) + "px;top:" + (cy - pr.top - par.clientTop) + "px;width:" + cw + "px;height:" + ch + "px;display:" + (st.on ? "block" : "none");
    var dpr = window.devicePixelRatio || 1, w = Math.min(3840, Math.round(cw * dpr)), h = Math.min(2160, Math.round(ch * dpr));
    return { w: w, h: h, upscale: w >= vw * 1.05 };
  }

  function resize(w, h, sw, sh) {
    if (w === W && h === H && sw === SW && sh === SH) return;
    var RA = GPUTextureUsage.RENDER_ATTACHMENT, TB = GPUTextureUsage.TEXTURE_BINDING;
    if (sw !== SW || sh !== SH) {
      SW = sw; SH = sh;
      if (srcTex) srcTex.destroy();
      srcTex = device.createTexture({ size: [sw, sh], format: "rgba8unorm", usage: RA | TB });
      srcView = srcTex.createView();
    }
    if (w !== W || h !== H) {
      W = w; H = h; canvas.width = w; canvas.height = h;
      ctx.configure({ device: device, format: format, alphaMode: "opaque" });
      if (mid) mid.destroy();
      mid = device.createTexture({ size: [w, h], format: "rgba8unorm", usage: RA | TB });
      midView = mid.createView();
      st.out = w + "x" + h;
    }
    bgUp = device.createBindGroup({ layout: pipeUp.getBindGroupLayout(0), entries: [{ binding: 0, resource: srcView }, { binding: 1, resource: { buffer: ubuf } }, { binding: 2, resource: smp }] });
    bgCas = device.createBindGroup({ layout: pipeCas.getBindGroupLayout(0), entries: [{ binding: 0, resource: midView }, { binding: 1, resource: { buffer: ubuf } }] });
  }

  function render() {
    var g = place();
    if (!g.upscale || !st.on) { canvas.style.display = "none"; return; }   // yukseltme gerekmiyorsa GPU'yu bos birak
    resize(g.w, g.h, video.videoWidth, video.videoHeight);
    var t0 = performance.now();
    device.queue.writeBuffer(ubuf, 0, new Float32Array([video.videoWidth, video.videoHeight, W, H, 0, 0, SHARP, 0]));
    var bgCopy = device.createBindGroup({ layout: pipeCopy.getBindGroupLayout(0), entries: [{ binding: 0, resource: device.importExternalTexture({ source: video }) }, { binding: 1, resource: { buffer: ubuf } }] });
    var enc = device.createCommandEncoder(), clr = { r: 0, g: 0, b: 0, a: 1 };
    var p0 = enc.beginRenderPass({ colorAttachments: [{ view: srcView, loadOp: "clear", storeOp: "store", clearValue: clr }] });
    p0.setPipeline(pipeCopy); p0.setBindGroup(0, bgCopy); p0.draw(3); p0.end();
    var p1 = enc.beginRenderPass({ colorAttachments: [{ view: midView, loadOp: "clear", storeOp: "store", clearValue: clr }] });
    p1.setPipeline(pipeUp); p1.setBindGroup(0, bgUp); p1.draw(3); p1.end();
    var p2 = enc.beginRenderPass({ colorAttachments: [{ view: ctx.getCurrentTexture().createView(), loadOp: "clear", storeOp: "store", clearValue: clr }] });
    p2.setPipeline(pipeCas); p2.setBindGroup(0, bgCas); p2.draw(3); p2.end();
    device.queue.submit([enc.finish()]);
    st.frames++; st.submit_ms += performance.now() - t0; st.src = video.videoWidth + "x" + video.videoHeight;
  }

  function onFrame() {
    if (!running || !video) return;
    video.requestVideoFrameCallback(onFrame);
    if (document.hidden || video.paused || video.readyState < 2) return;
    try { render(); } catch (e) { stop(); fail("error", e && e.message || e); }
  }

  function attach() {
    var v = pickVideo();
    if (!v || v === video) return;
    video = v;
    if (canvas && canvas.parentNode) canvas.parentNode.removeChild(canvas);
    canvas.style.display = "none"; video.parentElement.appendChild(canvas);
    W = 0; H = 0; running = true; st.state = "running";
    video.requestVideoFrameCallback(onFrame);
  }

  function stop() { running = false; if (canvas && canvas.parentNode) canvas.parentNode.removeChild(canvas); if (st.state === "running") st.state = "stopped"; }
  st.stop = stop;
  st.toggle = function () { st.on = !st.on; if (canvas) canvas.style.display = st.on ? "block" : "none"; return st.on; };
  window.addEventListener("keydown", function (e) { if (e.altKey && (e.key === "e" || e.key === "E")) st.toggle(); });

  navigator.gpu.requestAdapter({ powerPreference: "high-performance" }).then(function (adapter) {
    if (!adapter) { fail("no-adapter", "adaptör yok"); return; }
    return adapter.requestDevice().then(function (dev) {
      device = dev;
      device.addEventListener("uncapturederror", function (e) { stop(); fail("error", e.error && e.error.message); });
      device.lost.then(function (info) { stop(); fail("device-lost", info && info.message); });
      canvas = document.createElement("canvas");
      ctx = canvas.getContext("webgpu");
      format = navigator.gpu.getPreferredCanvasFormat();
      var mods = [WGSL_COPY, WGSL_UP, WGSL_CAS].map(function (c) { return device.createShaderModule({ code: c }); });
      mods.forEach(function (m) { m.getCompilationInfo().then(function (i) { i.messages.forEach(function (x) { if (x.type === "error") { stop(); fail("shader", x.message); } }); }); });
      function pipe(m, fmt) { return device.createRenderPipeline({ layout: "auto", vertex: { module: m, entryPoint: "vs" }, fragment: { module: m, entryPoint: "fs", targets: [{ format: fmt }] }, primitive: { topology: "triangle-list" } }); }
      pipeCopy = pipe(mods[0], "rgba8unorm"); pipeUp = pipe(mods[1], "rgba8unorm"); pipeCas = pipe(mods[2], format);
      smp = device.createSampler({ magFilter: "linear", minFilter: "linear", addressModeU: "clamp-to-edge", addressModeV: "clamp-to-edge" });
      ubuf = device.createBuffer({ size: 32, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
      attach(); setInterval(attach, 2000);
    });
  }).catch(function (e) { fail("error", e && e.message || e); });
})();
