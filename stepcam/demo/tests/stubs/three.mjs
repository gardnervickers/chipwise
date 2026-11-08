// Stands in for three.js and its addons when app.js runs under Node: every class makes an object
// that takes any property, method call or arithmetic, and keeps what is assigned to it. The page's
// state, worker and save paths run for real; nothing is drawn.
function anything() {
  const values = new Map();
  return new Proxy(function () {}, {
    get(_, key) {
      if (key === Symbol.toPrimitive) return () => 0;
      if (key === "then") return undefined;
      if (!values.has(key)) values.set(key, anything());
      return values.get(key);
    },
    set(_, key, value) { values.set(key, value); return true; },
    apply: () => anything(),
    construct: () => anything(),
  });
}

export const AmbientLight = anything(), ArrowHelper = anything(), Box3 = anything(), Box3Helper = anything();
export const BufferAttribute = anything(), BufferGeometry = anything(), CanvasTexture = anything(), Color = anything();
export const CylinderGeometry = anything(), DirectionalLight = anything(), Group = anything(), LineBasicMaterial = anything();
export const LineSegments = anything(), Mesh = anything(), MeshLambertMaterial = anything(), OrthographicCamera = anything();
export const Raycaster = anything(), Scene = anything(), Sprite = anything(), SpriteMaterial = anything();
export const Vector2 = anything(), Vector3 = anything(), WebGLRenderer = anything();
export const DoubleSide = 2;
// three/addons
export const OrbitControls = anything(), LineMaterial = anything(), LineSegments2 = anything(), LineSegmentsGeometry = anything();
