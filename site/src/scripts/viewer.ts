// The 3D viewer of the Assets page. Drag to turn, pinch or scroll to come closer.
import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { HDRLoader } from 'three/addons/loaders/HDRLoader.js';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { MeshoptDecoder } from 'three/addons/libs/meshopt_decoder.module.js';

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

  constructor(private box: HTMLElement, private base: string) {
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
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
    canvas.addEventListener('keydown', (e) => this.key(e));
    this.controls.addEventListener('change', () => this.draw());
    new ResizeObserver(() => this.resize()).observe(box);

  }

  /** Loads the studio light, once. */
  private async light() {
    if (this.scene.environment) return;
    const picture = await new HDRLoader().loadAsync(this.base + 'studio.hdr');
    const maker = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = maker.fromEquirectangular(picture).texture;
    picture.dispose();
    maker.dispose();
  }

  /** Shows a level of detail of a model. Resolves to false if something else was chosen meanwhile. */
  async show(id: string, name: string, lod: number): Promise<boolean> {
    const wanted = this.wanted = `${id}/lod${lod}`;
    const [{ scene }] = await Promise.all([this.loader.loadAsync(`${this.base}${wanted}.gltf`), this.light()]);
    if (wanted !== this.wanted) {
      this.free(scene);
      return false;
    }
    if (this.shown) {
      this.scene.remove(this.shown);
      this.free(this.shown);
    }
    this.shown = scene;
    this.scene.add(scene);
    scene.traverse((o) => {
      for (const map of this.maps(o)) map.anisotropy = 8;
    });
    this.wireframe(this.wire);
    this.renderer.domElement.setAttribute('aria-label', `${name} in 3D. Drag it or use the arrow keys to turn it.`);
    if (id !== this.shownId) this.frame();
    this.shownId = id;
    this.draw();
    return true;
  }

  wireframe(on: boolean) {
    this.wire = on;
    this.shown?.traverse((o) => { if (o instanceof THREE.Mesh) (o.material as THREE.MeshStandardMaterial).wireframe = on; });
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

  private key(e: KeyboardEvent) {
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
