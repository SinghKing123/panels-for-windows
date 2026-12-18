// Liquid glass renderer.
//
// One WebGL canvas sits behind the page. Every element marked [data-glass]
// becomes a rounded glass shape; nearby shapes melt into each other (smooth
// union), so a hover "droplet" bulges out of the dock like liquid.
// The backdrop texture is exactly what is behind the window (wallpaper crop or
// a screen snapshot), so the refraction lines up with the real screen.

const VS = `#version 300 es
in vec2 a_pos;
void main() { gl_Position = vec4(a_pos, 0.0, 1.0); }`;

const FS = `#version 300 es
precision highp float;
uniform sampler2D u_tex;
uniform vec2 u_res;
uniform float u_dpr;
uniform int u_n;
uniform vec4 u_rect[16];
uniform vec4 u_prm[16];
uniform float u_k;
uniform float u_blur;
uniform float u_refract;
uniform float u_bevel;
uniform float u_has;
uniform float u_shadow;
uniform float u_sat;
uniform float u_bright;
uniform float u_rim;
uniform float u_chroma;
uniform vec4 u_tint;
out vec4 outColor;

float sdRB(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}
float smin(float a, float b, float k) {
  float h = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - h * h * k * 0.25;
}
float scene(vec2 p) {
  float d = 1e5;
  for (int i = 0; i < 16; i++) {
    if (i >= u_n) break;
    vec4 r = u_rect[i];
    vec2 hs = r.zw * 0.5;
    float rad = min(u_prm[i].x, min(hs.x, hs.y));
    float di = sdRB(p - (r.xy + hs), hs, rad);
    d = (u_k > 0.5) ? smin(d, di, u_k) : min(d, di);
  }
  return d;
}
vec3 tap(vec2 px, float lod) {
  return textureLod(u_tex, clamp(px / u_res, vec2(0.0), vec2(1.0)), lod).rgb;
}
vec3 blurAt(vec2 px, float r) {
  if (r < 0.75) return tap(px, 0.0);
  float lod = log2(max(r * 0.45, 1.0));
  vec3 acc = tap(px, lod) * 0.2;
  for (int i = 0; i < 8; i++) {
    float a = float(i) * 0.7853982 + 0.39;
    float rr = (i % 2 == 0) ? 0.55 : 1.0;
    acc += tap(px + vec2(cos(a), sin(a)) * r * rr, lod) * 0.1;
  }
  return acc;
}
void main() {
  vec2 p = vec2(gl_FragCoord.x, u_res.y - gl_FragCoord.y);
  float d = scene(p);

  float sh = 0.0;
  if (u_shadow > 0.0) {
    float ds = scene(p - vec2(0.0, 3.0 * u_dpr));
    sh = u_shadow * (1.0 - smoothstep(-4.0 * u_dpr, 12.0 * u_dpr, ds));
  }
  float cov = clamp(0.5 - d, 0.0, 1.0);
  if (cov <= 0.0) { outColor = vec4(0.0, 0.0, 0.0, sh); return; }

  float t = -d;                       // depth inside the shape, px
  float bev = max(u_bevel, 1.0);
  vec2 n = vec2(0.0);                 // outward surface direction
  if (t < bev + 3.0 * u_dpr) {
    float e = 0.75 * u_dpr;
    vec2 g = vec2(scene(p + vec2(e, 0.0)) - scene(p - vec2(e, 0.0)),
                  scene(p + vec2(0.0, e)) - scene(p - vec2(0.0, e)));
    float gl = length(g);
    if (gl > 1e-5) n = g / gl;
  }
  float x = clamp(t / bev, 0.0, 1.0);
  // Convex bevel: strongest bend right at the rim, flat in the middle.
  float bend = pow(1.0 - x, 2.4);
  vec2 off = n * u_refract * bend;

  vec3 col;
  if (u_has > 0.5) {
    float c = u_chroma;
    vec3 cr = blurAt(p + off * (1.0 + c), u_blur);
    vec3 cg = blurAt(p + off, u_blur);
    vec3 cb = blurAt(p + off * (1.0 - c), u_blur);
    col = vec3(cr.r, cg.g, cb.b);
  } else {
    col = vec3(0.13, 0.14, 0.17);
  }
  float l = dot(col, vec3(0.2126, 0.7152, 0.0722));
  col = mix(vec3(l), col, u_sat) * u_bright;
  col = mix(col, u_tint.rgb, u_tint.a);

  // Light from the top left: bright rim facing it, a dimmer one opposite.
  vec2 L = normalize(vec2(-0.45, -0.89));
  float facing = max(dot(n, L), 0.0);
  float back = max(dot(n, -L), 0.0);
  float rim = 1.0 - smoothstep(0.0, 1.5 * u_dpr, t);
  float glow = pow(1.0 - x, 3.0);
  col += u_rim * (rim * (0.07 + 0.55 * facing + 0.30 * back)
                + glow * (0.09 * facing + 0.035 * back));
  col = clamp(col, 0.0, 1.0);

  float a = cov * (u_has > 0.5 ? 1.0 : 0.86);
  outColor = vec4(col * a, a) + vec4(0.0, 0.0, 0.0, sh) * (1.0 - a);
}`;

function compile(gl, type, src) {
  const s = gl.createShader(type);
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
  return s;
}

export class Glass {
  constructor(canvas, opts = {}) {
    this.canvas = canvas;
    this.opts = Object.assign(
      { blur: 4, refract: 16, bevel: 14, k: 0, shadow: 0.2, sat: 1.35, bright: 1, rim: 1, chroma: 0.12, tint: [0, 0, 0, 0.12] },
      opts,
    );
    const gl = canvas.getContext('webgl2', { alpha: true, premultipliedAlpha: true, antialias: false });
    this.gl = gl;
    if (!gl) { console.error('Glass: WebGL2 unavailable'); return; }
    const prog = gl.createProgram();
    gl.attachShader(prog, compile(gl, gl.VERTEX_SHADER, VS));
    gl.attachShader(prog, compile(gl, gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
    this.prog = prog;
    gl.useProgram(prog);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(prog, 'a_pos');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    this.u = {};
    for (const n of ['u_tex', 'u_res', 'u_dpr', 'u_n', 'u_rect', 'u_prm', 'u_k', 'u_blur', 'u_refract', 'u_bevel',
      'u_has', 'u_shadow', 'u_sat', 'u_bright', 'u_rim', 'u_chroma', 'u_tint']) {
      this.u[n] = gl.getUniformLocation(prog, n);
    }
    this.tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([30, 32, 40, 255]));
    this.has = 0;
    this.rects = new Float32Array(64);
    this.prms = new Float32Array(64);
    this.until = 0;
    this.raf = 0;
    this.frame = this.frame.bind(this);
    this.fit();
    addEventListener('resize', () => { this.fit(); this.kick(); });
    for (const e of ['pointermove', 'pointerdown', 'pointerup', 'pointerover', 'pointerout', 'keydown', 'wheel']) {
      addEventListener(e, () => this.kick(), { passive: true, capture: true });
    }
    addEventListener('transitionrun', () => this.kick(900), true);
    addEventListener('animationstart', () => this.kick(1600), true);
    // Only changes that can move a glass shape wake the renderer; tooltip and
    // text updates (window titles change all the time) do not.
    new MutationObserver(() => this.kick()).observe(document.documentElement, {
      subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'style', 'hidden'],
    });
  }

  fit() {
    const dpr = devicePixelRatio || 1;
    this.canvas.width = Math.max(1, Math.round(innerWidth * dpr));
    this.canvas.height = Math.max(1, Math.round(innerHeight * dpr));
  }

  set(opts) { Object.assign(this.opts, opts); this.kick(); }

  /** src: canvas / ImageBitmap / image, or raw RGBA bytes with w and h. */
  setSource(src, w, h) {
    const gl = this.gl;
    if (!gl) return;
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    if (ArrayBuffer.isView(src)) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, src);
    } else {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src);
    }
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    this.has = 1;
    this.kick();
  }

  /** Free the texture and drawing buffer while the window is hidden. */
  release() {
    const gl = this.gl;
    if (!gl) return;
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([30, 32, 40, 255]));
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    this.has = 0;
    this.canvas.width = 1;
    this.canvas.height = 1;
  }

  clear() {
    const gl = this.gl;
    if (!gl) return;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
  }

  kick(ms = 500) {
    this.until = Math.max(this.until, performance.now() + ms);
    if (!this.raf) this.raf = requestAnimationFrame(this.frame);
  }

  frame() {
    this.raf = 0;
    this.render();
    if (performance.now() < this.until) this.raf = requestAnimationFrame(this.frame);
  }

  collect() {
    const dpr = devicePixelRatio || 1;
    let n = 0;
    for (const el of document.querySelectorAll('[data-glass]')) {
      if (n >= 16) break;
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) continue;
      const cs = getComputedStyle(el);
      if (cs.visibility === 'hidden' || +cs.opacity < 0.02) continue;
      const scale = el.offsetWidth ? r.width / el.offsetWidth : 1;
      const rad = (parseFloat(cs.borderTopLeftRadius) || 0) * scale;
      this.rects.set([r.left * dpr, r.top * dpr, r.width * dpr, r.height * dpr], n * 4);
      this.prms.set([rad * dpr, 1, 0, 0], n * 4);
      n++;
    }
    return n;
  }

  render() {
    const gl = this.gl;
    if (!gl) return;
    const o = this.opts;
    const u = this.u;
    const dpr = devicePixelRatio || 1;
    const n = this.collect();
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (!n) return;
    gl.useProgram(this.prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.uniform1i(u.u_tex, 0);
    gl.uniform2f(u.u_res, this.canvas.width, this.canvas.height);
    gl.uniform1f(u.u_dpr, dpr);
    gl.uniform1i(u.u_n, n);
    gl.uniform4fv(u.u_rect, this.rects);
    gl.uniform4fv(u.u_prm, this.prms);
    gl.uniform1f(u.u_k, o.k * dpr);
    gl.uniform1f(u.u_blur, o.blur * dpr);
    gl.uniform1f(u.u_refract, o.refract * dpr);
    gl.uniform1f(u.u_bevel, o.bevel * dpr);
    gl.uniform1f(u.u_has, this.has);
    gl.uniform1f(u.u_shadow, o.shadow);
    gl.uniform1f(u.u_sat, o.sat);
    gl.uniform1f(u.u_bright, o.bright);
    gl.uniform1f(u.u_rim, o.rim);
    gl.uniform1f(u.u_chroma, o.chroma);
    gl.uniform4fv(u.u_tint, o.tint);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}

/** Average brightness (0..1) of a canvas or raw RGBA buffer. */
export function luminance(src, w, h) {
  let data;
  if (ArrayBuffer.isView(src)) {
    data = src;
  } else {
    const c = new OffscreenCanvas(32, 8);
    const g = c.getContext('2d');
    g.drawImage(src, 0, 0, 32, 8);
    data = g.getImageData(0, 0, 32, 8).data;
    w = 32; h = 8;
  }
  const step = Math.max(4, Math.floor((w * h) / 2000)) * 4;
  let sum = 0, cnt = 0;
  for (let i = 0; i < data.length; i += step) {
    sum += (0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]) / 255;
    cnt++;
  }
  return cnt ? sum / cnt : 0;
}
