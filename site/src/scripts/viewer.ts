// The 3D viewer of the Assets page. Drag to turn, pinch or scroll to come closer.
import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { HDRLoader } from 'three/addons/loaders/HDRLoader.js';
import { GLTFLoader, type GLTFParser } from 'three/addons/loaders/GLTFLoader.js';
import { MeshoptDecoder } from 'three/addons/libs/meshopt_decoder.module.js';

// Half the side of the baked floor picture, in metres, as in models/shade.py.
const FLOOR = 1.6;

/** Takes away the light that can't reach a place. `shade` is baked for every corner by models/shade.mjs. */
function shaded(material: THREE.Material) {
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace('#include <common>', '#include <common>\nattribute float shade;\nvarying float vShade;')
      .replace('#include <begin_vertex>', '#include <begin_vertex>\nvShade = shade;');
    shader.fragmentShader = shader.fragmentShader
      .replace('#include <common>', '#include <common>\nvarying float vShade;')
      .replace('#include <aomap_fragment>', `
        float open = clamp(vShade, 0.0, 1.0);
        // Bright surfaces pass light on to each other in the gaps (Jimenez et al., 2016).
        vec3 tint = material.diffuseColor + material.specularColor * 0.6;
        vec3 bounced = max(vec3(open), ((open * (2.0404 * tint - 0.3324) - 4.7951 * tint + 0.6417) * open + 2.7552 * tint + 0.6903) * open);
        reflectedLight.indirectDiffuse *= bounced;
        float facing = saturate(dot(geometryNormal, geometryViewDir));
        reflectedLight.indirectSpecular *= bounced * mix(1.0, computeSpecularOcclusion(facing, open, material.roughness), 0.6);`);
  };
}

export class Viewer {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(32, 1, 0.01, 100);
  private controls: OrbitControls;
  private loader = new GLTFLoader().setMeshoptDecoder(MeshoptDecoder);
  private shown?: THREE.Object3D;
  private shownId = '';
  private wanted = '';
  private wire = false;
  private queued = false;

  private key = new THREE.DirectionalLight(0xfff1e0, 2.6);
  private floor?: THREE.Mesh;
  private lit?: Promise<void>;

  constructor(private box: HTMLElement, private base: string, private shades: string) {
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    // The lamp's shadow is only drawn when the model or its wireframe changes, because nothing moves.
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFShadowMap;
    this.renderer.shadowMap.autoUpdate = false;
    this.key.position.set(1.4, 2.6, 1.0);
    this.key.castShadow = true;
    this.key.shadow.mapSize.set(2048, 2048);
    this.key.shadow.bias = -0.0004;
    this.key.shadow.normalBias = 0.004;
    this.key.shadow.radius = 5;
    this.scene.add(this.key, this.key.target);
    this.scene.environmentIntensity = 0.95;
    const canvas = this.renderer.domElement;
    canvas.tabIndex = 0;
    canvas.setAttribute('role', 'img');
    box.append(canvas);

    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enablePan = false;
    this.controls.enableDamping = !matchMedia('(prefers-reduced-motion: reduce)').matches;
    // The page still scrolls: the wheel comes closer only after a click on the model, and on a
    // phone a finger moving up or down scrolls.
    this.controls.enableZoom = matchMedia('(pointer: coarse)').matches;
    canvas.style.touchAction = 'pan-y';
    canvas.addEventListener('pointerdown', () => { this.controls.enableZoom = true; canvas.focus({ preventScroll: true }); });
    canvas.addEventListener('blur', () => { this.controls.enableZoom = matchMedia('(pointer: coarse)').matches; });
    canvas.addEventListener('keydown', (e) => this.press(e));
    this.controls.addEventListener('change', () => this.draw());
    new ResizeObserver(() => this.resize()).observe(box);
  }

  /** Loads the studio light, once, also if two models are asked for at the same time. If it fails, the
   * next model tries again. */
  private light(): Promise<void> {
    this.lit ??= this.loadLight().catch((error) => {
      this.lit = undefined;
      throw error;
    });
    return this.lit;
  }

  private async loadLight() {
    const picture = await new HDRLoader().loadAsync(this.base + 'studio.hdr');
    const maker = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = maker.fromEquirectangular(picture).texture;
    picture.dispose();
    maker.dispose();
  }

  /** Shows a level of detail of a model. Resolves to false if something else was chosen meanwhile. */
  async show(id: string, name: string, lod: number): Promise<boolean> {
    const wanted = this.wanted = `${id}/lod${lod}`;
    const [{ scene, parser }, shade, floor] = await Promise.all([
      this.loader.loadAsync(`${this.base}${wanted}.gltf`),
      this.shade(`${this.shades}${wanted}.bin`),
      new THREE.TextureLoader().loadAsync(`${this.shades}${id}/floor.webp`),
      this.light(),
    ]);
    if (wanted !== this.wanted) {
      this.free(scene);
      floor.dispose();
      return false;
    }
    if (this.shown) {
      this.scene.remove(this.shown);
      this.free(this.shown);
    }
    this.shown = scene;
    this.scene.add(scene);
    this.cover(scene, parser, shade);
    this.stand(floor);
    this.fitShadow(scene);
    this.wireframe(this.wire);
    this.renderer.domElement.setAttribute('aria-label', `${name} in 3D. Drag it or use the arrow keys to turn it.`);
    if (id !== this.shownId) this.frame();
    this.shownId = id;
    this.draw();
    return true;
  }

  private async shade(file: string) {
    const answer = await fetch(file);
    if (!answer.ok) throw new Error(`${file}: ${answer.status}`);
    return new Uint8Array(await new Response(answer.body!.pipeThrough(new DecompressionStream('gzip'))).arrayBuffer());
  }

  /** Gives every corner its shade. They are in the order of the meshes in the file. */
  private cover(scene: THREE.Object3D, parser: GLTFParser, shade: Uint8Array) {
    const meshes: THREE.Mesh[] = [];
    scene.traverse((o) => {
      if (!(o instanceof THREE.Mesh)) return;
      for (const map of this.maps(o)) map.anisotropy = 8;
      o.castShadow = o.receiveShadow = true;
      meshes[parser.associations.get(o)!.meshes!] = o;
      shaded(o.material as THREE.Material);
    });
    let first = 0;
    for (const { geometry } of meshes) {
      const { count } = geometry.attributes.position;
      geometry.setAttribute('shade', new THREE.BufferAttribute(shade.subarray(first, first += count), 1, true));
    }
    if (first !== shade.length) throw new Error('The shade belongs to another version of the model');
  }

  /** A dark floor that fades into the background. From below it can't be seen, so it hides nothing. */
  private stand(shade: THREE.Texture) {
    if (!this.floor) {
      const material = new THREE.MeshStandardMaterial({ color: 0x3c3e42, roughness: 0.62, transparent: true, depthWrite: false });
      material.onBeforeCompile = (shader) => {
        shader.fragmentShader = shader.fragmentShader.replace('#include <opaque_fragment>',
          'diffuseColor.a = 1.0 - smoothstep(0.35, 1.0, length(vAoMapUv * 2.0 - 1.0));\n#include <opaque_fragment>');
      };
      this.floor = new THREE.Mesh(new THREE.PlaneGeometry(FLOOR * 2, FLOOR * 2).rotateX(-Math.PI / 2), material);
      this.floor.receiveShadow = true;
      this.scene.add(this.floor);
    }
    const material = this.floor.material as THREE.MeshStandardMaterial;
    material.aoMap?.dispose();
    material.aoMap = shade;
    material.needsUpdate = true;
  }

  /** Fits the lamp's shadow around the model. */
  private fitShadow(scene: THREE.Object3D) {
    const ball = new THREE.Box3().setFromObject(scene).getBoundingSphere(new THREE.Sphere());
    this.key.target.position.copy(ball.center);
    const { camera } = this.key.shadow;
    camera.left = camera.bottom = -ball.radius * 1.1;
    camera.right = camera.top = ball.radius * 1.1;
    camera.near = 0.1;
    camera.far = 6;
    camera.updateProjectionMatrix();
    this.renderer.shadowMap.needsUpdate = true;
  }

  wireframe(on: boolean) {
    this.wire = on;
    this.shown?.traverse((o) => { if (o instanceof THREE.Mesh) (o.material as THREE.MeshStandardMaterial).wireframe = on; });
    this.renderer.shadowMap.needsUpdate = true; // Wires cast thin shadows.
    this.draw();
  }

  /** Puts the camera where the whole model is in view. */
  private frame() {
    const ball = new THREE.Box3().setFromObject(this.shown!).getBoundingSphere(new THREE.Sphere());
    const half = THREE.MathUtils.degToRad(this.camera.fov / 2);
    const narrow = Math.min(1, this.camera.aspect);
    const distance = (ball.radius / Math.sin(Math.atan(Math.tan(half) * narrow))) * 0.88;
    this.controls.target.copy(ball.center);
    this.camera.position.copy(ball.center).add(new THREE.Vector3(0.62, 0.32, 0.72).normalize().multiplyScalar(distance));
    this.camera.near = distance / 100;
    this.camera.far = distance * 10;
    this.camera.updateProjectionMatrix();
    this.controls.minDistance = ball.radius * 0.5;
    this.controls.maxDistance = distance * 2;
    this.controls.update();
  }

  private press(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const turn = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    const closer = { '+': 0.85, '=': 0.85, '-': 1.18 }[e.key];
    if (!turn && !closer) return;
    e.preventDefault();
    const at = new THREE.Spherical().setFromVector3(this.camera.position.clone().sub(this.controls.target));
    if (turn) {
      at.theta += turn[0] * 0.2;
      at.phi += turn[1] * 0.15;
      at.makeSafe();
    } else at.radius = THREE.MathUtils.clamp(at.radius * closer!, this.controls.minDistance, this.controls.maxDistance);
    this.camera.position.setFromSpherical(at).add(this.controls.target);
    this.controls.update();
    this.draw();
  }

  private resize() {
    const { clientWidth: w, clientHeight: h } = this.box;
    if (!w || !h) return;
    this.renderer.setSize(w, h);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.draw();
  }

  /** Draws once. Nothing is drawn while nothing moves. */
  private draw() {
    if (this.queued) return;
    this.queued = true;
    requestAnimationFrame(() => {
      this.queued = false;
      this.controls.update();
      this.renderer.render(this.scene, this.camera);
    });
  }

  private maps(o: THREE.Object3D): THREE.Texture[] {
    if (!(o instanceof THREE.Mesh)) return [];
    return Object.values(o.material as object).filter((v): v is THREE.Texture => v instanceof THREE.Texture);
  }

  private free(model: THREE.Object3D) {
    model.traverse((o) => {
      if (!(o instanceof THREE.Mesh)) return;
      for (const map of this.maps(o)) map.dispose();
      o.geometry.dispose();
      (o.material as THREE.Material).dispose();
    });
  }
}
