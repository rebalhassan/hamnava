// Effects ported from AirsupHQ/machine-skill kit/lab-kit.js (classes Sparks and Plume, commit e0bd066), MIT:
// see vendor/LICENSE-machine-skill.txt. Changes: no Lab (the caller passes ground height, pixel height and
// time), no FX layer or paper theme, typed, and the plume's direction comes from its part's rotation.
import * as THREE from "three";
import { rng } from "./vendor/lab-kit";

/** Hot sparks: points thrown from an emitter that fall, bounce on the ground and fade. */
export class Sparks {
  readonly obj: THREE.Points;
  private n = 0;
  private p: Float32Array;
  private v: Float32Array;
  private life: Float32Array;
  private age: Float32Array;
  private R = rng(7);

  constructor(private max = 1600, size = 0.012) {
    this.p = new Float32Array(max * 3); this.v = new Float32Array(max * 3);
    this.life = new Float32Array(max); this.age = new Float32Array(max);
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(new Float32Array(max * 3), 3));
    g.setAttribute("aK", new THREE.BufferAttribute(new Float32Array(max), 1));
    const m = new THREE.ShaderMaterial({
      uniforms: { uSize: { value: size }, uPx: { value: 720 } },
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      vertexShader: `attribute float aK; varying float vK; uniform float uSize, uPx;
        void main(){ vK = aK; vec4 mv = modelViewMatrix * vec4(position, 1.0); gl_Position = projectionMatrix * mv; gl_PointSize = uSize * uPx / -mv.z * (0.4 + aK); }`,
      fragmentShader: `varying float vK; void main(){ vec2 q = gl_PointCoord - 0.5; float a = smoothstep(0.5, 0.0, length(q)); vec3 c = mix(vec3(1.0, 0.25, 0.04), vec3(1.0, 0.85, 0.5), vK); gl_FragColor = vec4(c * 4.0 * a * vK, 1.0); }`,
    });
    this.obj = new THREE.Points(g, m);
    this.obj.frustumCulled = false;
    this.obj.userData.fx = true;
  }

  /** Throws `n` sparks from `pos` (local to the sparks' parent) at speed `s` m/s, biased toward `dir`. */
  emit(pos: THREE.Vector3, n = 80, s = 3, dir: THREE.Vector3 | null = null): void {
    const R = this.R;
    for (let i = 0; i < n; i++) {
      const j = this.n++ % this.max;
      this.p.set([pos.x, pos.y, pos.z], j * 3);
      const d = new THREE.Vector3(R() - 0.5, R() - 0.2, R() - 0.5).normalize();
      if (dir) d.lerp(dir, 0.6).normalize();
      const sp = s * (0.3 + R());
      this.v.set([d.x * sp, d.y * sp, d.z * sp], j * 3);
      this.life[j] = 0.4 + R() * 1.1; this.age[j] = 0;
    }
  }

  /** Moves the sparks on by `dt` seconds; they bounce at height `groundY`. `px` is the canvas height in pixels. */
  update(dt: number, groundY: number, px: number): void {
    const g = this.obj.geometry, P = g.getAttribute("position").array as Float32Array, K = g.getAttribute("aK").array as Float32Array;
    for (let j = 0; j < this.max; j++) {
      if (this.life[j] <= 0) { K[j] = 0; continue; }
      this.age[j] += dt;
      if (this.age[j] > this.life[j]) { this.life[j] = 0; K[j] = 0; continue; }
      this.v[j * 3 + 1] -= 9.8 * 0.5 * dt;
      for (let a = 0; a < 3; a++) this.p[j * 3 + a] += this.v[j * 3 + a] * dt;
      if (this.p[j * 3 + 1] < groundY) { this.p[j * 3 + 1] = groundY; this.v[j * 3 + 1] *= -0.35; this.v[j * 3] *= 0.6; this.v[j * 3 + 2] *= 0.6; }
      P[j * 3] = this.p[j * 3]; P[j * 3 + 1] = this.p[j * 3 + 1]; P[j * 3 + 2] = this.p[j * 3 + 2];
      K[j] = 1 - this.age[j] / this.life[j];
    }
    (this.obj.material as THREE.ShaderMaterial).uniforms.uPx.value = px;
    g.getAttribute("position").needsUpdate = true;
    g.getAttribute("aK").needsUpdate = true;
  }
}

/** The plume's shader inputs: time, power 0..1, shock spacing, colour kind and tint. */
export type PlumeUniforms = Record<"uT" | "uP" | "uShock" | "uKind" | "uR" | "uL" | "uSpread", { value: number }> & { uTint: { value: THREE.Color } };

/**
 * An exhaust plume with turbulence and shock diamonds, from the nozzle exit at the origin down -Y.
 * kind "rocket" (blue core, orange tail) or "jet" (fainter, warmer). Returns the group and its uniforms.
 */
export function plume(o: { radius: number; length: number; kind?: "rocket" | "jet"; shocks?: number; spread?: number }): { obj: THREE.Group; u: PlumeUniforms } {
  const geo = new THREE.CylinderGeometry(1, 1, 1, 64, 64, true).translate(0, -0.5, 0);
  const u: PlumeUniforms = {
    uT: { value: 0 }, uP: { value: 1 }, uShock: { value: o.shocks ?? 1.4 }, uKind: { value: o.kind === "jet" ? 1 : 0 },
    uR: { value: o.radius }, uL: { value: o.length }, uTint: { value: new THREE.Color(1, 1, 1) }, uSpread: { value: o.spread ?? 1 },
  };
  const m = new THREE.ShaderMaterial({
    uniforms: u, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide,
    vertexShader: `uniform float uR, uL, uP, uSpread; varying vec3 vP; varying vec3 vN; varying vec3 vV;
      void main(){ vec3 p = position; float y = -p.y;
        float r = uR * (1.0 + y * (0.35 + 1.4 * y) * mix(0.6, 1.0, uP) * uSpread); p.xz *= r; p.y = -y * uL * mix(0.35, 1.0, uP);
        vP = vec3(p.x / uR, y, p.z / uR); vec4 mv = modelViewMatrix * vec4(p, 1.0); vN = normalize(normalMatrix * vec3(p.x, 0.0, p.z)); vV = -mv.xyz; gl_Position = projectionMatrix * mv; }`,
    fragmentShader: `uniform float uT, uP, uShock, uKind; uniform vec3 uTint; varying vec3 vP; varying vec3 vN; varying vec3 vV;
      float h(vec3 p){ return fract(sin(dot(p, vec3(127.1, 311.7, 74.7))) * 43758.5453); }
      float n3(vec3 p){ vec3 i = floor(p), f = fract(p); f = f * f * (3.0 - 2.0 * f);
        return mix(mix(mix(h(i), h(i + vec3(1,0,0)), f.x), mix(h(i + vec3(0,1,0)), h(i + vec3(1,1,0)), f.x), f.y), mix(mix(h(i + vec3(0,0,1)), h(i + vec3(1,0,1)), f.x), mix(h(i + vec3(0,1,1)), h(i + vec3(1,1,1)), f.x), f.y), f.z); }
      void main(){ float y = vP.y; float f = abs(dot(normalize(vN), normalize(vV)));
        float core = pow(f, 1.6);
        float turb = n3(vec3(vP.x * 3.0, y * 9.0 - uT * 14.0, vP.z * 3.0)) * 0.6 + n3(vec3(vP.x * 7.0, y * 22.0 - uT * 30.0, vP.z * 7.0)) * 0.4;
        float diam = 0.5 + 0.5 * cos(y * 6.2831 * uShock * 2.2);
        float shock = pow(diam, 6.0) * smoothstep(0.75, 0.05, y) * core;
        float fade = smoothstep(1.0, 0.25, y) * smoothstep(0.0, 0.02, y);
        vec3 a = uKind > 0.5 ? vec3(0.55, 0.65, 1.0) : vec3(0.35, 0.45, 1.0);
        vec3 b = uKind > 0.5 ? vec3(1.0, 0.55, 0.25) : vec3(1.0, 0.45, 0.2);
        vec3 c = mix(a, b, smoothstep(0.05, 0.6, y)) * (0.35 + 0.9 * turb) * core * fade;
        c += vec3(1.0, 0.85, 0.65) * shock * 2.4 * (uKind > 0.5 ? 0.2 : 1.0);
        gl_FragColor = vec4(c * uP * uTint, 1.0); }`,
  });
  const mesh = new THREE.Mesh(geo, m);
  mesh.renderOrder = 4;
  mesh.frustumCulled = false;
  mesh.userData.open = true; // a glowing gas surface, not a solid
  const obj = new THREE.Group();
  obj.add(mesh);
  obj.userData.fx = true;
  return { obj, u };
}
