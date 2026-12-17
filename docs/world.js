// The 3D Christmas village at the top of the website. index.html loads this only
// when the browser can draw 3D; without it the flat snowy hill shows instead.
import * as T from "https://cdn.jsdelivr.net/npm/three@0.170.0/build/three.module.min.js";

const TAU = Math.PI * 2, BULBS = [0xff4d5e, 0xffc857, 0x3ddc84, 0x4db8ff, 0xc08bff];
const rng = s => () => (s = (s * 16807) % 2147483647) / 2147483647;

// ---------- small modelling kit: colored pieces merged into one mesh
const at = (x = 0, y = 0, z = 0, rx = 0, ry = 0, rz = 0, s = 1) => new T.Matrix4().compose(new T.Vector3(x, y, z), new T.Quaternion().setFromEuler(new T.Euler(rx, ry, rz)), typeof s === "number" ? new T.Vector3(s, s, s) : new T.Vector3(...s));
class Model {
  constructor() { this.p = []; this.n = []; this.c = []; }
  add(geo, color, m) {
    const g = geo.index ? geo.toNonIndexed() : geo.clone(); if (m) g.applyMatrix4(m);
    const c = new T.Color(color), P = g.attributes.position.array, N = g.attributes.normal.array;
    for (let i = 0; i < P.length; i += 3) { this.p.push(P[i], P[i + 1], P[i + 2]); this.n.push(N[i], N[i + 1], N[i + 2]); this.c.push(c.r, c.g, c.b); }
    return this;
  }
  geometry() { const g = new T.BufferGeometry(); for (const [k, a] of [["position", this.p], ["normal", this.n], ["color", this.c]]) g.setAttribute(k, new T.Float32BufferAttribute(a, 3)); return g; }
}
const box = (w, h, d) => new T.BoxGeometry(w, h, d), cyl = (a, b, h, n = 10) => new T.CylinderGeometry(a, b, h, n), cone = (r, h, n = 9) => new T.ConeGeometry(r, h, n), ball = (r, n = 14) => new T.SphereGeometry(r, n, Math.max(6, n * .7 | 0));
const roof = (w, h, d) => { const s = new T.Shape([new T.Vector2(-w / 2, 0), new T.Vector2(w / 2, 0), new T.Vector2(0, h)]); const g = new T.ExtrudeGeometry(s, {depth: d, bevelEnabled: false}); g.translate(0, 0, -d / 2); return g; };

// ground height: flat village green and path, rolling hills further out
const rise = (x, z) => {
  const r = Math.hypot(x, z * .8), path = Math.exp(-(x * x) / 20) * (z > 0 ? 1 : 0), k = Math.min(1, Math.max(0, (r - 15) / 30)) * (1 - path);
  return k * (2.4 + Math.sin(x * .11 + 1.3) * 1.7 + Math.cos(z * .09 - .6) * 1.9 + Math.sin((x + z) * .21) * .7) + Math.max(0, r - 48) * .13 + Math.sin(x * .9) * Math.cos(z * .8) * .05;
};

const TIERS = [0, 1, 2, 3, 4, 5, 6].map(i => ({y: 1.7 + i * 1.85, r: 6.3 - i * .84, h: 4.1 - i * .23}));
const treeR = y => Math.max(...TIERS.map(t => y >= t.y && y <= t.y + t.h ? t.r * (1 - (y - t.y) / t.h) : 0));
const TOP = TIERS[6].y + TIERS[6].h;

export function start(canvas, {covers = [], phone = false} = {}) {
  const gl = new T.WebGLRenderer({canvas, antialias: !phone, alpha: true, powerPreference: "high-performance"});
  gl.toneMapping = T.ACESFilmicToneMapping; gl.toneMappingExposure = 1.15;
  const scene = new T.Scene(), cam = new T.PerspectiveCamera(46, 1, .1, 700);
  scene.fog = new T.FogExp2(0x162251, .0115);
  const solid = new T.MeshStandardMaterial({vertexColors: true, roughness: .85, flatShading: true}), smooth = new T.MeshStandardMaterial({vertexColors: true, roughness: .45});
  const put = (m, mat = solid, x = 0, y = 0, z = 0, ry = 0) => { const o = new T.Mesh(m.geometry ? m.geometry() : m, mat); o.position.set(x, y, z); o.rotation.y = ry; o.castShadow = o.receiveShadow = true; scene.add(o); return o; };
  const uni = {uT: {value: 0}, uLit: {value: 0}, uBeat: {value: 0}, uS: {value: 600}};

  // ---- light
  scene.add(new T.HemisphereLight(0x9db8ff, 0x2a3566, 1.25));
  const moonL = new T.DirectionalLight(0xc4d4ff, 2.3); moonL.position.set(34, 44, -22); scene.add(moonL);
  if (!phone) { moonL.castShadow = true; moonL.shadow.mapSize.set(2048, 2048); Object.assign(moonL.shadow.camera, {left: -46, right: 46, top: 46, bottom: -46, near: 1, far: 140}); moonL.shadow.bias = -.0012; moonL.shadow.normalBias = .06; gl.shadowMap.enabled = true; gl.shadowMap.type = T.PCFSoftShadowMap; gl.shadowMap.autoUpdate = false; gl.shadowMap.needsUpdate = true; } // drawn once, so it costs almost nothing
  const front = new T.DirectionalLight(0x7c93dd, .55); front.position.set(-12, 14, 40); scene.add(front);
  const warm = (x, y, z, i, d, c = 0xffb45e) => { const l = new T.PointLight(c, i, d); l.position.set(x, y, z); scene.add(l); return l; };
  const treeL = [warm(6, 4.500, 8, 60, 26), warm(-7, 8, 6, 40, 26, 0xff8a70)];
  warm(-8, 2.500, 21, 55, 15); warm(8.500, 2.500, 16.500, 55, 15);

  // ---- sky: stars and northern lights
  const sky = new T.Mesh(new T.SphereGeometry(420, 32, 20), new T.ShaderMaterial({side: T.BackSide, depthWrite: false, fog: false, uniforms: uni,
    vertexShader: "varying vec3 d;void main(){d=position;gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);}",
    fragmentShader: `varying vec3 d;uniform float uT,uBeat;
      float h(vec2 p){return fract(sin(dot(p,vec2(127.1,311.7)))*43758.5453);}
      float n(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);return mix(mix(h(i),h(i+vec2(1,0)),f.x),mix(h(i+vec2(0,1)),h(i+vec2(1,1)),f.x),f.y);}
      vec3 curtain(float a,float e,float s,float base,vec3 lo,vec3 hi){
        vec2 q=vec2(cos(a),sin(a));float c=base+.07*sin(a*2.+uT*.07+s)+.09*(n(q*3.+s*7.+uT*.05)-.5);
        float k=e-c,b=smoothstep(0.,.018,k)*exp(-max(k,0.)*6.5)*(.35+.65*n(q*34.+s*9.+vec2(uT*.3,0.)))*(.4+.6*n(q*2.+s+uT*.07));
        return mix(lo,hi,clamp(k*3.4,0.,1.))*b;}
      void main(){vec3 v=normalize(d);float e=v.y,a=atan(v.x,-v.z);
        vec3 col=mix(vec3(.105,.16,.40),vec3(.022,.035,.115),smoothstep(-.02,.55,e));
        col+=vec3(.20,.16,.32)*exp(-abs(e)*9.)*.55;
        if(e>0.){col+=curtain(a,e,1.,.17,vec3(.10,.95,.50),vec3(.45,.25,.95))*(.95+uBeat*.5);col+=curtain(a,e,4.3,.30,vec3(.10,.65,.95),vec3(.75,.25,.85))*(.6+uBeat*.4);
          vec2 g=vec2(a*70.028,e*95.),i=floor(g);float r=h(i);vec2 o=fract(g)-vec2(.3+.4*h(i+3.),.3+.4*h(i+7.));
          if(r>.93)col+=vec3(.9,.95,1.)*smoothstep(.16,.0,length(o))*(.45+.55*sin(uT*1.7+r*400.))*smoothstep(.02,.2,e);}
        gl_FragColor=vec4(col,1.);
        #include <colorspace_fragment>
      }`})); sky.renderOrder = -2; scene.add(sky);

  const glowTex = (() => { const c = document.createElement("canvas"); c.width = c.height = 128; const q = c.getContext("2d"), g = q.createRadialGradient(64, 64, 0, 64, 64, 64); g.addColorStop(0, "rgba(255,255,255,1)"); g.addColorStop(.25, "rgba(255,255,255,.42)"); g.addColorStop(1, "rgba(255,255,255,0)"); q.fillStyle = g; q.fillRect(0, 0, 128, 128); return new T.CanvasTexture(c); })();
  const glow = (x, y, z, s, color, o = 1, fog = true) => { const p = new T.Sprite(new T.SpriteMaterial({map: glowTex, color, opacity: o, transparent: true, blending: T.AdditiveBlending, depthWrite: false, fog})); p.position.set(x, y, z); p.scale.setScalar(s); scene.add(p); return p; };
  const moonTex = (() => { const c = document.createElement("canvas"); c.width = 512; c.height = 256; const q = c.getContext("2d"), r = rng(44); q.fillStyle = "#fff6dc"; q.fillRect(0, 0, 512, 256); for (let i = 0; i < 70; i++) { q.fillStyle = `rgba(190,165,120,${.07 + r() * .12})`; q.beginPath(); q.arc(r() * 512, 30 + r() * 196, 4 + r() * r() * 34, 0, TAU); q.fill(); } const t = new T.CanvasTexture(c); t.colorSpace = T.SRGBColorSpace; return t; })();
  const moon = new T.Mesh(new T.SphereGeometry(13, 40, 28), new T.MeshBasicMaterial({map: moonTex, fog: false, toneMapped: false})); moon.position.set(70, 92, -210); scene.add(moon);
  glow(70, 92, -212, 90, 0xffe9b8, .6, false);

  // ---- snow on the ground
  { const g = new T.PlaneGeometry(230, 230, 130, 130); g.rotateX(-Math.PI / 2); const p = g.attributes.position, col = [];
    const a = new T.Color(0xe6eeff), b = new T.Color(0xa9bde9), k = new T.Color();
    for (let i = 0; i < p.count; i++) { const x = p.getX(i), z = p.getZ(i), y = rise(x, z), path = z > 8 && z < 60 ? Math.exp(-Math.pow(x - Math.sin(z * .16) * 1.1, 2) / 3.2) : 0; p.setY(i, y - path * .12); k.copy(a).lerp(b, Math.min(1, path * .8 + (Math.sin(x * 1.7) * Math.cos(z * 1.3) * .5 + .5) * .12)); col.push(k.r, k.g, k.b); }
    g.setAttribute("color", new T.Float32BufferAttribute(col, 3)); g.computeVertexNormals(); put(g, new T.MeshStandardMaterial({vertexColors: true, roughness: .92})); }

  // ---- pine forest, one shape drawn many times
  { const m = new Model().add(cyl(.22, .3, 1.2, 6), 0x4a3024, at(0, .5, 0));
    for (let i = 0; i < 4; i++) { const r = 2 - i * .42, y = 1 + i * 1.15, h = 2; m.add(cone(r, h, 8), [0x12493a, 0x15533f, 0x196046, 0x1c6b4d][i], at(0, y + h / 2, 0, 0, i)); m.add(cone(r * .62, h * .64, 8), 0xeaf1ff, at(0, y + h * .71, 0, 0, i)); }
    const r = rng(19), spots = []; while (spots.length < (phone ? 150 : 250)) { const a = r() * TAU, d = 17 + Math.pow(r(), .8) * 66, x = Math.cos(a) * d, z = Math.sin(a) * d; if (Math.abs(x) < 6 + Math.max(0, z - 30) * .1 && z > 0) continue; if ([[-9.500, 23], [10, 18], [-13.500, 9], [14, 5.500], [-11, -13], [12, -12]].some(([a, b]) => Math.hypot(x - a, z - b) < 5.4)) continue; spots.push([x, z, .7 + r() * .95, r() * TAU]); }
    const f = new T.InstancedMesh(m.geometry(), solid, spots.length); spots.forEach(([x, z, s, a], i) => f.setMatrixAt(i, at(x, rise(x, z) - .15, z, 0, a, 0, [s, s * (1 + (i % 5) * .07), s]))); f.castShadow = f.receiveShadow = true; scene.add(f); }

  // ---- every little light: one cloud of glowing points
  const L = {p: [], c: [], s: [], a: [], h: []}, kol = new T.Color();
  const bulb = (x, y, z, color, size = 1, on = -1) => { kol.set(color); L.p.push(x, y, z); L.c.push(kol.r, kol.g, kol.b); L.s.push(size); L.a.push(on); L.h.push(Math.random() * TAU); };

  // ---- cabins
  const win = new T.MeshBasicMaterial({color: 0xffc766});
  const cabin = (x, z, ry, wall, door, s = 1) => {
    const m = new Model(), y = rise(x, z) - .1; m.add(box(5, 2.9, 4), wall, at(0, 1.45, 0));
    for (let i = 0; i < 5; i++) m.add(box(5.14, .1, 4.14), 0x3d2419, at(0, .5 + i * .54, 0));
    m.add(roof(6, 2.5, 4.6), wall, at(0, 2.85, 0)); m.add(box(4.1, .38, 5.3), 0xf1f6ff, at(-1.63, 4.18, 0, 0, 0, .694)); m.add(box(4.1, .38, 5.3), 0xf1f6ff, at(1.63, 4.18, 0, 0, 0, -.694));
    m.add(box(.8, 2, .8), 0x7a3b34, at(1.5, 4.9, -.9)); m.add(box(1, .26, 1), 0xf1f6ff, at(1.5, 5.96, -.9));
    m.add(box(1.1, 1.95, .12), door, at(0, .98, 2.05)); m.add(new T.TorusGeometry(.3, .09, 6, 14), 0x2f9e62, at(0, 1.4, 2.15)); m.add(box(1.7, .22, .9), 0xe3ebff, at(0, .1, 2.5));
    for (const a of [-1.65, 1.65]) { m.add(box(1.24, 1.24, .1), 0xf1f6ff, at(a, 1.65, 2.02)); m.add(box(1.44, .17, .32), 0xf1f6ff, at(a, 1, 2.12)); }
    const o = put(m, solid, x, y, z, ry); o.scale.setScalar(s);
    const w = new Model(); for (const a of [-1.65, 1.65]) for (const [i, j] of [[-.25, -.25], [.25, -.25], [-.25, .25], [.25, .25]]) w.add(box(.42, .42, .06), 0xffffff, at(a + i, 1.65 + j, 2.09)); for (const a of [-1, 1]) w.add(box(.06, .95, 1.1), 0xffffff, at(a * 2.53, 1.65, 0));
    const ws = new T.Mesh(w.geometry(), win); o.add(ws);
    o.updateMatrixWorld(); const v = new T.Vector3(), L2 = (a, b, c, k) => { v.set(a, b, c).applyMatrix4(o.matrixWorld); bulb(v.x, v.y, v.z, BULBS[k % 5], .62); };
    for (let i = 0; i <= 13; i++) { const t = i / 13; L2(-3.1 + t * 3.1, 2.75 + t * 2.62, 2.68, i); if (i) L2(t * 3.1, 5.37 - t * 2.62, 2.68, i + 2); } // along the roof edge
    v.set(0, 1.5, 3.4).applyMatrix4(o.matrixWorld); glow(v.x, v.y, v.z, 8 * s, 0xff9d3c, .34);
    v.set(1.5, 6.3, -.9).applyMatrix4(o.matrixWorld); smoke.push([v.x, v.y, v.z]);
  };
  const smoke = [];
  cabin(-9.500, 23, .95, 0x7a4a30, 0xc81e3a); cabin(10, 18, -1, 0x6a3f2c, 0x1f8a5b, 1.05); cabin(-13.500, 9, 1.15, 0x83523a, 0x2c62b8, 1.1); cabin(14, 5.500, -1.25, 0x74452f, 0xc81e3a); cabin(-11, -13, .75, 0x7a4a30, 0x1f8a5b, 1.15); cabin(12, -12, -.7, 0x6a3f2c, 0xc81e3a, 1.1);

  // ---- lamp posts with lights strung across the path, candy canes along it
  { const m = new Model(), zs = [36, 29.5, 23, 16.5]; let k = 0;
    for (const z of zs) { for (const x of [-3.7, 3.7]) { const y = rise(x, z); m.add(cyl(.09, .15, 4.4, 8), 0x1d2745, at(x, y + 2.2, z)); m.add(cyl(.34, .24, .62, 6), 0xffdf9a, at(x, y + 4.6, z)); m.add(cone(.5, .42, 6), 0xf1f6ff, at(x, y + 5.1, z)); glow(x, y + 4.6, z, 3.6, 0xffb85c, .75); }
      for (let i = 0; i <= 18; i++) { const t = i / 18; bulb(-3.7 + t * 7.4, 4.9 - Math.sin(t * Math.PI) * 1.05, z, BULBS[k++ % 5], .85); } }
    const cane = (x, z, flip) => { const c = new T.CatmullRomCurve3([[0, 0], [0, .9], [0, 1.7], [.16, 2.16], [.52, 2.3], [.84, 2.08], [.88, 1.72]].map(([a, b]) => new T.Vector3(a * flip, b, 0))); const n = 13; for (let i = 0; i < n; i++) { const a = c.getPoint(i / n), b = c.getPoint((i + 1) / n), l = a.distanceTo(b), q = new T.Quaternion().setFromUnitVectors(new T.Vector3(0, 1, 0), b.clone().sub(a).normalize()), o = a.clone().add(b).multiplyScalar(.5); m.add(cyl(.13, .13, l * 1.12, 8), i % 2 ? 0xffffff : 0xe0243f, new T.Matrix4().compose(new T.Vector3(x + o.x, rise(x, z) + o.y, z + o.z), q, new T.Vector3(1, 1, 1))); } };
    for (const z of [32.7, 26.2, 19.7, 13.4]) { cane(-3.3, z, 1); cane(3.3, z, -1); }
    put(m); }

  // ---- snowman
  { const m = new Model(), w = 0xf4f8ff; m.add(ball(1.15), w, at(0, .95, 0)).add(ball(.82), w, at(0, 2.35, 0)).add(ball(.6), w, at(0, 3.4, 0)).add(cone(.12, .75, 8), 0xff8a3c, at(0, 3.4, .85, Math.PI / 2)).add(cyl(.62, .62, .09, 14), 0x161a2c, at(0, 3.83, 0, 0, 0, .08)).add(cyl(.42, .44, .72, 14), 0x161a2c, at(-.03, 4.2, 0, 0, 0, .08)).add(cyl(.45, .46, .16, 14), 0xe0243f, at(-.01, 3.96, 0, 0, 0, .08)).add(new T.TorusGeometry(.56, .16, 8, 18), 0xe0243f, at(0, 2.95, 0, Math.PI / 2)).add(box(.28, 1, .14), 0xe0243f, at(.34, 2.5, .78, -.15, 0, -.12));
    for (const x of [-.22, .22]) m.add(ball(.075, 8), 0x161a2c, at(x, 3.56, .53)); for (let i = 0; i < 5; i++) m.add(ball(.045, 6), 0x161a2c, at((i - 2) * .12, 3.2 + Math.abs(i - 2) * .035, .55)); for (const y of [2.15, 2.5]) m.add(ball(.08, 8), 0x161a2c, at(0, y, .83)); for (const s of [-1, 1]) m.add(cyl(.04, .06, 1.5, 5), 0x5a3a26, at(s * 1.25, 2.7, 0, 0, 0, s * -1)); put(m, smooth, 5.200, 0, 11.800, -.5); }

  // ---- the big tree
  { const m = new Model().add(cyl(.7, .95, 2.2, 10), 0x4a3024, at(0, .9, 0)); TIERS.forEach((t, i) => { m.add(cone(t.r, t.h, 22), [0x0e4a36, 0x10543c, 0x125e42, 0x146848, 0x17724e, 0x197b54, 0x1c855a][i], at(0, t.y + t.h / 2, 0, 0, i * .7)); const n = 22; for (let k = 0; k < n; k++) { const a = k / n * TAU + i * .7; m.add(ball(.3, 7), 0xeaf2ff, at(Math.cos(a) * t.r * .965, t.y + .06, Math.sin(a) * t.r * .965, 0, -a, 0, [1, .42, 1.5])); } }); put(m);
    const N = phone ? 260 : 420; for (let i = 0; i < N; i++) { const t = i / N, y = 1.9 + t * (TOP - 2.5), a = t * TAU * 11, r = treeR(y) + .1; bulb(Math.cos(a) * r, y, Math.sin(a) * r, BULBS[i % 5], .74, t * .985); }
    const g = ball(.34, 16), o = new T.InstancedMesh(g, new T.MeshStandardMaterial({roughness: .22, metalness: .25}), 84), r = rng(5); for (let i = 0; i < 84; i++) { const t = TIERS[i % 7], a = i * 2.4 + r(), s = .75 + r() * .5; o.setMatrixAt(i, at(Math.cos(a) * (t.r * .9), t.y + .28, Math.sin(a) * (t.r * .9), 0, 0, 0, s)); o.setColorAt(i, kol.set([0xe0243f, 0xffc857, 0xdfe8fb, 0x8b5cf6, 0xe0243f][i % 5])); } scene.add(o); }
  // album covers hang on it
  const hang = []; covers.forEach((u, i) => { const tex = new T.TextureLoader().load(u); tex.colorSpace = T.SRGBColorSpace; const n = covers.length * 2; for (let k = 0; k < 2; k++) { const j = i + k * covers.length, t = TIERS[[1, 2, 3, 2, 3, 1, 2, 4][j % 8]], a = j / n * TAU + .5, g = new T.Group(); g.position.set(Math.sin(a) * (t.r + .55), t.y + .2, Math.cos(a) * (t.r + .55)); g.rotation.y = a; const d = new T.Mesh(new T.CircleGeometry(.95, 36), new T.MeshBasicMaterial({map: tex})); g.scale.setScalar(.86); d.position.set(0, -1, .06); const ring = new T.Mesh(new T.TorusGeometry(.98, .09, 8, 36), new T.MeshStandardMaterial({color: 0xffc857, roughness: .3, emissive: 0x6b4a10})); ring.position.y = -1; g.add(d, ring); scene.add(g); hang.push(g); } });
  const star = (() => { const s = new T.Shape(); for (let i = 0; i < 10; i++) { const a = Math.PI / 2 + i * Math.PI / 5, r = i % 2 ? .52 : 1.2; s[i ? "lineTo" : "moveTo"](Math.cos(a) * r, Math.sin(a) * r); } const g = new T.ExtrudeGeometry(s, {depth: .22, bevelSize: .12, bevelThickness: .16, bevelSegments: 2}); g.translate(0, 0, -.11); const o = new T.Mesh(g, new T.MeshStandardMaterial({color: 0xffd873, emissive: 0xffb52e, emissiveIntensity: .2, roughness: .35, flatShading: true})); o.position.y = TOP + .85; scene.add(o); return o; })(), starG = glow(0, TOP + .85, 0, 4, 0xffc45a, .2);

  // ---- presents
  { const m = new Model(), r = rng(91), cs = [[0xe0243f, 0xffc857], [0x2c62b8, 0xffffff], [0x1f8a5b, 0xffc857], [0x8b5cf6, 0xffe9a8], [0xf4f6ff, 0xe0243f]]; for (let i = 0; i < 22; i++) { const a = i / 22 * TAU + r() * .2, d = 4.8 + r() * 1.5, w = .8 + r() * .75, h = .6 + r() * .9, [c, q] = cs[i % 5], x = Math.cos(a) * d, z = Math.sin(a) * d, ry = r() * 3, M = new T.Matrix4().multiplyMatrices(at(x, 0, z, 0, ry), at()); const add = (g, k, b) => m.add(g, k, M.clone().multiply(b)); add(box(w, h, w), c, at(0, h / 2, 0)); add(box(w * .2, h + .02, w + .02), q, at(0, h / 2, 0)); add(box(w + .02, h + .02, w * .2), q, at(0, h / 2, 0)); for (const s of [-1, 1]) add(new T.TorusGeometry(.17, .05, 6, 12), q, at(s * .17, h + .12, 0, 0, 0, s * .5)); } put(m, smooth); }

  // ---- toy train going around the tree
  const RT = 8.3, cars = []; { const m = new Model(); for (const r of [RT - .42, RT + .42]) m.add(new T.TorusGeometry(r, .06, 5, 90), 0x8d9bbd, at(0, .16, 0, Math.PI / 2)); for (let i = 0; i < 76; i++) { const a = i / 76 * TAU; m.add(box(1.4, .08, .26), 0x5a3a26, at(Math.cos(a) * RT, .09, Math.sin(a) * RT, 0, -a)); } put(m);
    const wheels = (m, l) => { for (const x of [-.5, .5]) for (const z of [-l, 0, l]) m.add(cyl(.25, .25, .12, 12), 0x161a2c, at(x, .42, z, 0, 0, Math.PI / 2)); return m; };
    const e = wheels(new Model(), .7); e.add(box(1, .3, 2.3), 0x7d0c20, at(0, .62, 0)).add(cyl(.46, .46, 1.5, 14), 0xe0243f, at(0, 1.18, .35, Math.PI / 2)).add(box(1.05, 1.3, .85), 0xe0243f, at(0, 1.4, -.75)).add(box(1.3, .14, 1.1), 0xf1f6ff, at(0, 2.1, -.75)).add(cyl(.2, .13, .62, 10), 0xffc857, at(0, 1.85, .8)).add(ball(.17, 10), 0xffc857, at(0, 1.7, .25)).add(cyl(.15, .15, .12, 12), 0xfff1c0, at(0, 1.25, 1.15, Math.PI / 2)).add(cone(.5, .5, 4), 0xffc857, at(0, .5, 1.3, Math.PI / 2, 0, 0)); cars.push(e);
    for (const [c, a, b, d] of [[0x1f8a5b, 0xffc857, 0xe0243f, 0x4db8ff], [0x2c62b8, 0xe0243f, 0xf4f6ff, 0xffc857], [0x8b5cf6, 0x3ddc84, 0xffc857, 0xe0243f]]) cars.push(wheels(new Model(), .55).add(box(1.1, .22, 1.9), 0x3d2419, at(0, .62, 0)).add(box(1.1, .62, .12), c, at(0, .98, .9)).add(box(1.1, .62, .12), c, at(0, .98, -.9)).add(box(.12, .62, 1.9), c, at(.5, .98, 0)).add(box(.12, .62, 1.9), c, at(-.5, .98, 0)).add(box(.6, .75, .6), a, at(-.1, 1.15, .45, 0, .3)).add(box(.5, .6, .5), b, at(.12, 1.1, -.3, 0, -.4)).add(ball(.28, 10), d, at(-.2, 1.35, -.45)));
    cars.forEach((m, i) => cars[i] = put(m, smooth)); }
  const puffs = Array.from({length: phone ? 10 : 22}, (_, i) => { const p = glow(0, 0, 0, 1, 0xaebde6, .2); p.material.blending = T.NormalBlending; return {p, i}; });

  // ---- Santa, drawn flat, crossing in front of the moon
  const santa = new T.Mesh(new T.PlaneGeometry(17, 6.7), new T.MeshBasicMaterial({transparent: true, fog: false, depthWrite: false, opacity: 0})); santa.position.set(0, 60, -120); scene.add(santa);
  { const s = document.querySelector("#sleigh"); if (s) { const c = s.cloneNode(true); c.removeAttribute("id"); c.setAttribute("xmlns", "http://www.w3.org/2000/svg"); c.setAttribute("width", 860); c.setAttribute("height", 340); const im = new Image(); im.onload = () => { const k = document.createElement("canvas"); k.width = 860; k.height = 340; k.getContext("2d").drawImage(im, 0, 0, 860, 340); const t = new T.CanvasTexture(k); t.colorSpace = T.SRGBColorSpace; santa.material.map = t; santa.material.opacity = 1; santa.material.needsUpdate = true; }; im.src = "data:image/svg+xml," + encodeURIComponent(c.outerHTML); } }

  // ---- upload the lights
  { const g = new T.BufferGeometry(); for (const [k, a, n] of [["position", L.p, 3], ["aC", L.c, 3], ["aS", L.s, 1], ["aOn", L.a, 1], ["aH", L.h, 1]]) g.setAttribute(k, new T.Float32BufferAttribute(a, n));
    const o = new T.Points(g, new T.ShaderMaterial({transparent: true, depthWrite: false, blending: T.AdditiveBlending, uniforms: uni,
      vertexShader: "attribute vec3 aC;attribute float aS,aOn,aH;uniform float uT,uLit,uBeat,uS;varying vec3 vC;varying float vO;void main(){vec4 m=modelViewMatrix*vec4(position,1.);float on=aOn<0.?1.:smoothstep(aOn-.004,aOn+.012,uLit),fresh=aOn<0.?0.:on*exp(-max(uLit-aOn,0.)*26.);vO=mix(.05,(.62+.38*sin(uT*2.2+aH))*(1.+uBeat*1.1)+fresh*1.6,on);vC=aC;gl_Position=projectionMatrix*m;gl_PointSize=clamp(aS*uS*(.62+fresh*.5+uBeat*.16)/-m.z,2.,150.);}",
      fragmentShader: "varying vec3 vC;varying float vO;void main(){float d=length(gl_PointCoord-.5)*2.;if(d>1.)discard;float c=smoothstep(.3,.1,d),h=pow(1.-d,2.4);gl_FragColor=vec4((vC*(h*.62+c*.95)+vec3(c*.42))*vO,1.);\n#include <colorspace_fragment>\n}"})); o.frustumCulled = false; scene.add(o); }

  // ---- falling snow that always surrounds the camera
  { const n = phone ? 700 : 1700, p = [], h = []; for (let i = 0; i < n; i++) { p.push(Math.random() * 44, Math.random() * 30, Math.random() * 44); h.push(Math.random()); } const g = new T.BufferGeometry(); g.setAttribute("position", new T.Float32BufferAttribute(p, 3)); g.setAttribute("aH", new T.Float32BufferAttribute(h, 1));
    const o = new T.Points(g, new T.ShaderMaterial({transparent: true, depthWrite: false, uniforms: {...uni, uC: {value: cam.position}, uW: {value: 0}}, vertexShader: "attribute float aH;uniform float uT,uS,uW;uniform vec3 uC;varying float a;void main(){vec3 b=vec3(44.,30.,44.),q=position+vec3(sin(uT*.6+aH*40.)*.8+uW,-uT*(1.1+aH*1.5),cos(uT*.5+aH*30.)*.8);q=mod(q-uC+b*.5,b)-b*.5+uC;vec4 m=modelViewMatrix*vec4(q,1.);a=smoothstep(22.,12.,-m.z)*smoothstep(.6,2.5,-m.z)*(.5+.5*aH);gl_Position=projectionMatrix*m;gl_PointSize=clamp((.05+aH*.075)*uS/-m.z,1.,26.);}", fragmentShader: "varying float a;void main(){float d=length(gl_PointCoord-.5)*2.;gl_FragColor=vec4(1.,1.,1.,smoothstep(1.,.1,d)*a);}"})); o.frustumCulled = false; scene.add(o); var wind = o.material.uniforms.uW; }

  // ---- the flight: where the camera is and what it looks at, from the top of the page to the end
  const V = a => a.map(p => new T.Vector3(...p));
  const way = new T.CatmullRomCurve3(V([[-3, 11, 54], [-.8, 6.500, 41], [.3, 3.100, 31], [.2, 2.900, 22.500], [3.800, 3.100, 16], [12.300, 4.200, 8.500], [13, 6.500, -5], [1, 9, -15], [-12.500, 11.500, -4], [-10, 14, 12], [-1, 15.500, 25], [1.500, 17.500, 41]]), false, "centripetal");
  const look = new T.CatmullRomCurve3(V([[-1.500, 9.500, 0], [0, 7.500, 0], [0, 5.600, 0], [0, 5.200, 0], [0, 3.800, 1], [0, 3.800, 0], [0, 6, 0], [0, 8, 0], [0, 9.500, 0], [0, 12, 0], [0, 12, 0], [0, 10.500, 0]]), false, "centripetal");
  const eye = new T.Vector3(), aim = new T.Vector3(), tilt = {x: 0, y: 0};
  let w = 0, h = 0, ratio = Math.min(devicePixelRatio || 1, phone ? 1.5 : 1.75), slow = 0, seen = 0, last = 0;
  const size = () => { w = canvas.clientWidth; h = canvas.clientHeight; if (!w || !h) return; gl.setPixelRatio(ratio); gl.setSize(w, h, false); cam.aspect = w / h; cam.fov = w < h ? 64 : 46; cam.updateProjectionMatrix(); uni.uS.value = h * ratio / (2 * Math.tan(cam.fov * Math.PI / 360)); };
  size();

  return {
    size,
    where() { const v = santa.position.clone().project(cam); return {x: (v.x + 1) / 2 * w, y: (1 - v.y) / 2 * h}; }, // where Santa is on the screen
    // p: how far along the flight (0 to 1), lit: how much of the tree is on, beat: music pulse
    draw(now, p, lit, beat, mouse) {
      const t = now / 1000, dt = now - last; last = now;
      if (dt > 4 && dt < 300) { seen++; slow += dt > 27 ? 1 : 0; if (seen >= 50) { if (slow > 25 && ratio > .7) { ratio = Math.max(.65, ratio * .8); size(); } seen = slow = 0; } } // draws fewer pixels on slower PCs
      uni.uT.value = t; uni.uLit.value += (lit - uni.uLit.value) * .16; uni.uBeat.value = beat; wind.value += mouse.wind * .0009;
      const L3 = uni.uLit.value; treeL[0].intensity = 25 + L3 * 150 + beat * 60; treeL[1].intensity = 12 + L3 * 120 + beat * 50;
      const full = lit >= 1 ? 1 : 0; star.material.emissiveIntensity += ((full ? 1.9 + Math.sin(t * 3) * .3 : .18) - star.material.emissiveIntensity) * .08; star.rotation.y = Math.atan2(cam.position.x, cam.position.z) + Math.sin(t * 1.1) * .55; starG.material.opacity += ((full ? .95 : .12) - starG.material.opacity) * .08; starG.scale.setScalar(4 + starG.material.opacity * 10);
      cars.forEach((c, i) => { const a = -t * .26 + i * .278; c.position.set(Math.cos(a) * RT, .05, Math.sin(a) * RT); c.rotation.y = -a + Math.PI; });
      puffs.forEach(({p, i}) => { const k = (t * .16 + i / puffs.length * (i % 2 ? 5 : 1)) % 1; if (i % 4 === 0) { const a = -t * .26, b = a + k * .5; p.position.set(Math.cos(b) * RT, 2.3 + k * 2.4, Math.sin(b) * RT); p.scale.setScalar(.6 + k * 2); } else { const c = smoke[i % smoke.length]; p.position.set(c[0] + k * 2.4 + Math.sin(k * 5 + i) * .3, c[1] + k * 5, c[2]); p.scale.setScalar(.9 + k * 3.4); } p.material.opacity = .34 * Math.sin(Math.min(1, k * 1.15) * Math.PI); });
      hang.forEach((g, i) => g.rotation.z = Math.sin(t * 1.3 + i * 1.7) * .09);
      const s = (t % 34) / 34; santa.position.set(-115 + s * 230, 52 + Math.sin(s * Math.PI) * 20 + Math.sin(t * 1.8) * .8, -130); santa.rotation.z = Math.cos(s * Math.PI) * .2;
      way.getPoint(p, eye); look.getPoint(p, aim); tilt.x += (mouse.nx - tilt.x) * .05; tilt.y += (mouse.ny - tilt.y) * .05;
      cam.position.copy(eye); cam.position.y += Math.sin(t * .5) * .08; cam.lookAt(aim); cam.translateX(tilt.x * .9); cam.translateY(-tilt.y * .5); cam.rotateY(-tilt.x * .025);
      if (w >= h) cam.setViewOffset(w, h, (p < .12 ? -.12 * (1 - p / .12) : 0) * w + (p > .12 && p < .96 ? -.15 * Math.min(1, (p - .12) / .06) * Math.min(1, (.96 - p) / .05) : 0) * w, 0, w, h); else cam.setViewOffset(w, h, 0, h * .12, w, h);
      gl.render(scene, cam);
    },
  };
}
