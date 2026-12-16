import {
  Color,
  DoubleSide,
  ExtrudeGeometry,
  Group,
  LatheGeometry,
  MathUtils,
  Mesh,
  MeshPhysicalMaterial,
  MeshStandardMaterial,
  PlaneGeometry,
  ShaderMaterial,
  Shape,
  Vector2,
  Vector3,
} from 'three'
import { projectedOutline, type ScreenCoordinate } from './layout'
import { FocusOpacity, nodeRotationMs } from './motion'
import type { TopologyPalette } from './palette'
import type { NodeVisualModel } from './types'

const planeVertex = `
  varying vec2 positionOnPlane;
  void main() {
    positionOnPlane = position.xy;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`

const outlineDistance = `
  uniform float rounded;
  uniform float corner;
  uniform float halfSize;
  uniform float radius;

  float outline(vec2 p) {
    if (rounded < 0.5) return length(p) - radius;
    float r = corner + radius - halfSize;
    vec2 q = abs(p) - vec2(halfSize - corner);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }
`

const shadowFragment = `
  uniform vec3 tint;
  uniform float strength;
  varying vec2 positionOnPlane;
  ${outlineDistance}
  void main() {
    float d = max(0.0, outline(positionOnPlane));
    float alpha = exp(-12.0 * d * d) * (1.0 - smoothstep(0.10, 0.40, d));
    gl_FragColor = vec4(tint, strength * alpha);
    #include <colorspace_fragment>
  }
`

const ringFragment = `
  uniform vec3 tint;
  uniform float strength;
  uniform float thickness;
  uniform float angle;
  uniform float arc;
  uniform float pauseMarks;
  varying vec2 positionOnPlane;
  ${outlineDistance}
  void main() {
    vec2 p = positionOnPlane;
    float distance = outline(p);
    float aa = clamp(fwidth(distance) * 0.5, 0.003, 0.022);
    float ring = 1.0 - smoothstep(max(0.0, thickness - aa), thickness + aa, abs(distance));
    float phase = mod(atan(-p.y, p.x + 0.000001) - angle + 6.283185, 6.283185);
    float energy = arc > 6.28 ? 1.0 : smoothstep(0.0, 0.22, phase) * (1.0 - smoothstep(arc - 0.32, arc, phase));
    vec2 marks = vec2(abs(p.x - radius + 0.035), abs(abs(p.y) - 0.047));
    float pause = (1.0 - smoothstep(0.018, 0.027, marks.x)) * (1.0 - smoothstep(0.009, 0.021, marks.y));
    gl_FragColor = vec4(tint, strength * max(ring * energy, pause * pauseMarks));
    #include <colorspace_fragment>
  }
`

const callerRim = {
  half: 0.9,
  corner: 0.3,
  depth: 0.04,
  bevel: 0.024,
  y: 0.085,
}
const callerBase = { half: 0.84, corner: 0.28, depth: 0.08, bevel: 0.036 }
const callerGlass = {
  half: 0.76,
  corner: 0.24,
  depth: 0.042,
  bevel: 0.024,
  y: 0.125,
}
const providerRim = { radius: 0.99, height: 0.064, y: 0.095 }
export const providerRimSurface = {
  radius: providerRim.radius - 0.014,
  y: providerRim.y + providerRim.height + 0.002,
}

function roundedSquare(
  half: number,
  corner: number,
  depth: number,
  bevelSize: number,
) {
  const side = half - corner
  const shape = new Shape()
  shape.absarc(side, -side, corner, -Math.PI / 2, 0)
  shape.absarc(side, side, corner, 0, Math.PI / 2)
  shape.absarc(-side, side, corner, Math.PI / 2, Math.PI)
  shape.absarc(-side, -side, corner, Math.PI, Math.PI * 1.5)
  shape.closePath()
  const geometry = new ExtrudeGeometry(shape, {
    depth,
    bevelEnabled: true,
    bevelSegments: 4,
    steps: 1,
    bevelSize,
    bevelThickness: bevelSize,
    curveSegments: 16,
  })
  geometry.rotateX(-Math.PI / 2)
  geometry.translate(0, bevelSize, 0)
  return geometry
}

function bevel(radius: number, height: number, rounding: number) {
  const corner = Array.from({ length: 7 }, (_, index) => (index * Math.PI) / 12)
  return new LatheGeometry(
    [
      new Vector2(0, 0),
      ...corner.map(
        (angle) =>
          new Vector2(
            radius - rounding + rounding * Math.sin(angle),
            rounding - rounding * Math.cos(angle),
          ),
      ),
      ...corner.map(
        (angle) =>
          new Vector2(
            radius - rounding + rounding * Math.cos(angle),
            height - rounding + rounding * Math.sin(angle),
          ),
      ),
      new Vector2(0, height),
    ],
    96,
  )
}

function glassSurface() {
  return new LatheGeometry(
    [
      new Vector2(0, 0.225),
      new Vector2(0.79, 0.225),
      ...Array.from({ length: 7 }, (_, index) => {
        const angle = (index * Math.PI) / 12
        return new Vector2(
          0.79 + 0.035 * Math.cos(angle),
          0.225 + 0.034 * Math.sin(angle),
        )
      }),
      new Vector2(0.55, 0.275),
      new Vector2(0.31, 0.284),
      new Vector2(0, 0.287),
    ],
    96,
  )
}

function horizontalPlane(material: ShaderMaterial, size: number) {
  const mesh = new Mesh(new PlaneGeometry(size, size), material)
  mesh.rotation.x = -Math.PI / 2
  return mesh
}

function outlineUniforms(rounded: boolean, radius: number, corner: number) {
  return {
    rounded: { value: rounded ? 1 : 0 },
    radius: { value: radius },
    halfSize: { value: radius },
    corner: { value: corner },
  }
}

function ring(caller: boolean) {
  const material = new ShaderMaterial({
    vertexShader: planeVertex,
    fragmentShader: ringFragment,
    transparent: true,
    depthWrite: false,
    uniforms: {
      tint: { value: new Color() },
      strength: { value: 0 },
      ...outlineUniforms(caller, callerRim.half, callerRim.corner),
      thickness: { value: 0.016 },
      angle: { value: 0 },
      arc: { value: Math.PI * 2 },
      pauseMarks: { value: 0 },
    },
  })
  const mesh = horizontalPlane(material, caller ? 4.2 : 3.4)
  mesh.renderOrder = 4
  return mesh
}

function setRing(
  mesh: ReturnType<typeof ring>,
  color: string,
  strength: number,
  radius: number,
  thickness: number,
) {
  const { uniforms } = mesh.material
  mesh.visible = strength > 0
  uniforms.tint.value.set(color)
  uniforms.strength.value = strength
  uniforms.radius.value = radius
  uniforms.thickness.value = thickness
}

const fresnelVertex = `
  varying vec3 viewNormal;
  varying vec3 viewPosition;
  void main() {
    viewNormal = normalize(normalMatrix * normal);
    vec4 vertex = modelViewMatrix * vec4(position, 1.0);
    viewPosition = -vertex.xyz;
    gl_Position = projectionMatrix * vertex;
  }
`

const fresnelFragment = `
  uniform vec3 tint;
  uniform float strength;
  varying vec3 viewNormal;
  varying vec3 viewPosition;
  void main() {
    vec3 N = normalize(viewNormal);
    vec3 V = normalize(viewPosition);
    float edge = pow(1.0 - max(dot(N, V), 0.0), 3.2);
    gl_FragColor = vec4(tint, edge * strength);
    #include <colorspace_fragment>
  }
`

export type NodeFeedback = {
  strength: number
  radius: number
  secondRadius?: number
  color: string
}

export class NodeVisual {
  readonly group = new Group()
  readonly body = new Group()
  readonly shadow: Mesh<PlaneGeometry, ShaderMaterial>
  readonly top: number

  private readonly base: Mesh<
    LatheGeometry | ExtrudeGeometry,
    MeshStandardMaterial
  >
  private readonly metal: Mesh<
    LatheGeometry | ExtrudeGeometry,
    MeshStandardMaterial
  >
  private readonly inner?: Mesh<LatheGeometry, MeshStandardMaterial>
  private readonly glass: Mesh<
    LatheGeometry | ExtrudeGeometry,
    MeshPhysicalMaterial
  >
  private readonly edge: Mesh<LatheGeometry | ExtrudeGeometry, ShaderMaterial>
  private readonly status: ReturnType<typeof ring>
  private readonly selection: ReturnType<typeof ring>
  private readonly waves: ReturnType<typeof ring>[]
  private readonly outlineMeshes: { mesh: Mesh; points: Vector3[] }[]
  private readonly focusOpacity = new FocusOpacity()
  private lift = 0

  constructor(readonly model: NodeVisualModel) {
    const caller = model.participant.kind === 'caller'
    this.top = caller
      ? callerGlass.y + callerGlass.depth + callerGlass.bevel * 2
      : 0.247
    this.status = ring(caller)
    this.selection = ring(caller)
    this.waves = [ring(caller), ring(caller)]
    this.shadow = horizontalPlane(
      new ShaderMaterial({
        vertexShader: planeVertex,
        fragmentShader: shadowFragment,
        transparent: true,
        depthWrite: false,
        side: DoubleSide,
        uniforms: {
          tint: { value: new Color() },
          strength: { value: 0 },
          ...outlineUniforms(
            caller,
            caller ? callerBase.half : 0.95,
            callerBase.corner,
          ),
        },
      }),
      2.9,
    )
    this.base = new Mesh(
      caller
        ? roundedSquare(
            callerBase.half,
            callerBase.corner,
            callerBase.depth,
            callerBase.bevel,
          )
        : bevel(0.95, 0.135, 0.044),
      new MeshStandardMaterial({
        metalness: 0.52,
        roughness: 0.34,
        transparent: true,
      }),
    )
    this.metal = new Mesh(
      caller
        ? roundedSquare(
            callerRim.half,
            callerRim.corner,
            callerRim.depth,
            callerRim.bevel,
          )
        : bevel(providerRim.radius, providerRim.height, 0.028),
      new MeshStandardMaterial({
        metalness: 0.72,
        roughness: 0.22,
        transparent: true,
      }),
    )
    if (!caller) {
      this.inner = new Mesh(
        bevel(0.88, 0.036, 0.015),
        new MeshStandardMaterial({
          metalness: 0.64,
          roughness: 0.24,
          transparent: true,
        }),
      )
      this.inner.position.y = 0.142
      this.body.add(this.inner)
    }
    const glassGeometry = caller
      ? roundedSquare(
          callerGlass.half,
          callerGlass.corner,
          callerGlass.depth,
          callerGlass.bevel,
        )
      : glassSurface()
    this.glass = new Mesh(
      glassGeometry,
      new MeshPhysicalMaterial({
        metalness: 0.04,
        roughness: 0.14,
        clearcoat: 0.88,
        clearcoatRoughness: 0.1,
        ior: 1.46,
        transmission: 0,
        transparent: true,
      }),
    )
    this.edge = new Mesh(
      glassGeometry,
      new ShaderMaterial({
        vertexShader: fresnelVertex,
        fragmentShader: fresnelFragment,
        transparent: true,
        depthWrite: false,
        polygonOffset: true,
        polygonOffsetFactor: -1,
        uniforms: { tint: { value: new Color() }, strength: { value: 0 } },
      }),
    )
    this.body.rotation.x = MathUtils.degToRad(10)
    this.metal.position.y = caller ? callerRim.y : providerRim.y
    this.glass.position.y = caller ? callerGlass.y : -0.04
    this.edge.position.y = this.glass.position.y
    this.edge.renderOrder = 3
    this.status.position.y = caller
      ? callerRim.y + callerRim.depth + callerRim.bevel * 2 + 0.002
      : 0.18
    this.selection.position.y = 0.095
    this.waves.forEach((wave) => {
      wave.position.y = 0.17
    })
    this.body.add(
      this.base,
      this.metal,
      this.glass,
      this.edge,
      this.status,
      this.selection,
      ...this.waves,
    )
    this.shadow.renderOrder = -1
    this.shadow.rotation.order = 'YXZ'
    this.group.add(this.shadow, this.body)
    this.outlineMeshes = [
      this.base,
      this.metal,
      this.glass,
      ...(this.inner ? [this.inner] : []),
    ].map((mesh) => {
      const unique = new Map<string, Vector3>()
      const positions = mesh.geometry.attributes.position
      for (let index = 0; index < positions.count; index++) {
        const point = new Vector3().fromBufferAttribute(positions, index)
        unique.set(point.toArray().join(','), point)
      }
      return { mesh, points: [...unique.values()] }
    })
  }

  outline(project: (point: Vector3) => ScreenCoordinate) {
    this.group.updateMatrixWorld(true)
    const world = new Vector3()
    return projectedOutline(
      this.outlineMeshes.flatMap(({ mesh, points }) =>
        points.map((point) =>
          project(world.copy(point).applyMatrix4(mesh.matrixWorld)),
        ),
      ),
    )
  }

  render(
    now: number,
    delta: number,
    radiusPixels: number,
    palette: TopologyPalette,
    hovered: boolean,
    reduced: boolean,
    feedback?: NodeFeedback,
    muted = false,
    elapsed = delta,
    reduceOpacityMotion = reduced,
  ) {
    const { state, selected } = this.model
    const running = state === 'running'
    const desired = selected ? 0.15 : hovered ? 0.08 : 0
    const moving = Math.abs(desired - this.lift) > 0.001
    const fading = this.focusOpacity.advance(muted, elapsed, reduceOpacityMotion)
    const opacity = this.focusOpacity.value
    if (fading)
      for (const { mesh } of this.outlineMeshes)
        if (!Array.isArray(mesh.material)) mesh.material.opacity = opacity
    this.lift =
      reduced || !moving
        ? desired
        : MathUtils.lerp(this.lift, desired, 1 - Math.exp(-delta / 58))
    this.body.position.y = this.lift
    this.shadow.scale.setScalar(1 + this.lift * 0.9)
    this.shadow.material.uniforms.tint.value.set(palette.shadow)
    this.shadow.material.uniforms.strength.value =
      opacity * palette.shadowOpacity * (1 - this.lift * 1.6)
    const caller = this.model.participant.kind === 'caller'
    this.base.material.color.set(caller ? palette.callerBase : palette.base)
    this.base.material.metalness = palette.baseMetalness
    this.metal.material.color.set(caller ? palette.callerMetal : palette.metal)
    this.metal.material.metalness = palette.rimMetalness
    if (this.inner) {
      this.inner.material.color.set(palette.metal)
      this.inner.material.metalness = palette.rimMetalness
    }
    this.glass.material.color.set(caller ? palette.callerGlass : palette.glass)
    this.edge.material.uniforms.tint.value.set(palette.fresnel)
    this.edge.material.uniforms.strength.value =
      opacity *
      (running
        ? palette.fresnelRunning
        : hovered
          ? palette.fresnelHover
          : palette.fresnelIdle)

    const amber = state === 'waiting' || state === 'approval'
    setRing(
      this.status,
      amber ? palette.waiting : palette.stream,
      opacity * (amber || running ? 0.94 : 0.13),
      caller ? callerRim.half - 0.041 : 0.842,
      0.015,
    )
    this.status.material.uniforms.angle.value =
      reduced || amber
        ? 0
        : ((now % nodeRotationMs) / nodeRotationMs) * Math.PI * 2
    this.status.material.uniforms.arc.value = running
      ? MathUtils.degToRad(110)
      : Math.PI * 2
    this.status.material.uniforms.pauseMarks.value = amber ? 1 : 0
    setRing(
      this.selection,
      palette.succeeded,
      selected ? opacity : 0,
      caller ? callerRim.half + callerRim.bevel + 0.075 : 1.075,
      0.75 / Math.max(radiusPixels, 1),
    )
    this.waves.forEach((wave, index) => {
      const radius = index ? feedback?.secondRadius : feedback?.radius
      setRing(
        wave,
        feedback?.color ?? palette.stream,
        radius ? opacity * (feedback?.strength ?? 0) : 0,
        radius ?? 1,
        0.017,
      )
    })
    return fading || (!reduced && moving)
  }

  dispose() {
    const geometries = new Set([this.glass.geometry])
    this.group.traverse((object) => {
      if (!(object instanceof Mesh)) return
      geometries.add(object.geometry)
      object.material.dispose()
    })
    geometries.forEach((geometry) => geometry.dispose())
    this.group.removeFromParent()
  }
}
