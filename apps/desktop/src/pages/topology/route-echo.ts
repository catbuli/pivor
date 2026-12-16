import {
  Color,
  DoubleSide,
  Matrix4,
  MathUtils,
  Mesh,
  PlaneGeometry,
  ShaderMaterial,
  Vector2,
  Vector3,
  type Camera,
  type Group,
} from 'three'
import { clamp01, easeOut } from './motion'
import { providerRimSurface } from './node-visual'

const agentDuration = 420
const rimDelay = 220
const rimDuration = 450

export function echoBeat(age: number, reduced: boolean) {
  if (reduced)
    return {
      halo: 0,
      agentWave: 0,
      agentProgress: 0,
      rim: 0.28,
      rimWave: 0,
      rimProgress: 0,
    }
  if (age < 0 || age >= rimDelay + rimDuration) return
  const agentProgress = clamp01(age / agentDuration)
  const rimProgress = clamp01((age - rimDelay) / rimDuration)
  const agentFade = (1 - agentProgress) ** 2
  const rimFade = age >= rimDelay ? (1 - rimProgress) ** 2 : 0
  return {
    halo: 0.34 * agentFade,
    agentWave:
      (0.18 + 0.82 * Math.sin(Math.PI * agentProgress)) * agentFade * 0.56,
    agentProgress: easeOut(agentProgress),
    rim: 0.58 * rimFade,
    rimWave: (0.22 + 0.78 * Math.sin(Math.PI * rimProgress)) * rimFade * 0.58,
    rimProgress: easeOut(rimProgress),
  }
}

export type RouteEchoFrame = NonNullable<ReturnType<typeof echoBeat>> & {
  tint: string
  opacity: number
}

const vertex = `
  uniform vec2 viewport;
  uniform vec2 center;
  uniform float extent;
  uniform bool screenSpace;
  varying vec2 local;

  void main() {
    local = position.xy * extent;
    if (screenSpace) {
      vec2 pixel = center + local;
      gl_Position = vec4(pixel.x * 2.0 / viewport.x - 1.0, 1.0 - pixel.y * 2.0 / viewport.y, 0.0, 1.0);
    } else {
      gl_Position = projectionMatrix * modelViewMatrix * vec4(local, 0.0, 1.0);
    }
  }
`

const fragment = `
  uniform vec3 tint;
  uniform vec2 bearing;
  uniform float opacity;
  uniform float halo;
  uniform float rim;
  uniform float wave;
  uniform float rimRadius;
  uniform float waveRadius;
  uniform float waveAngle;
  uniform float thickness;
  varying vec2 local;

  float arc(float distance, float facing, float radius, float angle, float width) {
    float sector = smoothstep(cos(angle), cos(angle * 0.82), facing);
    float edge = abs(distance - radius);
    float aa = max(fwidth(distance) * 0.65, width * 0.25);
    return sector * (1.0 - smoothstep(max(0.0, width - aa), width + aa, edge));
  }

  void main() {
    float distance = length(local);
    float facing = dot(local / max(distance, 0.0001), bearing);
    float glow = halo * exp(-distance * distance / 103.0) * (1.0 - smoothstep(13.0, 19.0, distance));
    float surface = rim * (0.72 * arc(distance, facing, rimRadius, 0.436332, thickness) +
      0.28 * arc(distance, facing, rimRadius, 0.436332, thickness * 2.7));
    float ripple = wave * arc(distance, facing, waveRadius, waveAngle, thickness * 0.83);
    gl_FragColor = vec4(tint, opacity * max(glow, max(surface, ripple)));
    #include <colorspace_fragment>
  }
`

function echoMaterial(screenSpace: boolean, waveAngle: number) {
  return new ShaderMaterial({
    vertexShader: vertex,
    fragmentShader: fragment,
    side: DoubleSide,
    transparent: true,
    depthTest: !screenSpace,
    depthWrite: false,
    uniforms: {
      screenSpace: { value: screenSpace },
      viewport: { value: new Vector2() },
      center: { value: new Vector2() },
      bearing: { value: new Vector2() },
      extent: { value: 0 },
      tint: { value: new Color() },
      opacity: { value: 0 },
      halo: { value: 0 },
      rim: { value: 0 },
      wave: { value: 0 },
      rimRadius: { value: providerRimSurface.radius },
      waveRadius: { value: 0 },
      waveAngle: { value: MathUtils.degToRad(waveAngle) },
      thickness: { value: 0 },
    },
  })
}

export class RouteEcho {
  private readonly geometry = new PlaneGeometry(2, 2)
  private readonly agent = new Mesh(this.geometry, echoMaterial(true, 34))
  private readonly rim = new Mesh(this.geometry, echoMaterial(false, 46))
  private readonly plane = new Matrix4().makeRotationX(-Math.PI / 2)
  private readonly projectedAgent = new Vector3()
  private readonly projectedRim = new Vector3()
  private readonly projectedOuter = new Vector3()
  private readonly localCamera = new Vector3()
  private readonly localAgent = new Vector3()

  constructor(group: Group) {
    this.plane.setPosition(0, providerRimSurface.y, 0)
    this.agent.frustumCulled = this.rim.frustumCulled = false
    this.agent.renderOrder = 6
    this.rim.renderOrder = 5
    this.rim.matrixAutoUpdate = false
    group.add(this.agent, this.rim)
  }

  hide() {
    this.agent.visible = this.rim.visible = false
  }

  render(
    frame: RouteEchoFrame,
    agent: Vector3,
    body: Group,
    camera: Camera,
    width: number,
    height: number,
  ) {
    body.updateWorldMatrix(true, false)
    const { x, y, z } = this.projectedAgent.copy(agent).project(camera)
    const center = this.projectedRim
      .set(0, providerRimSurface.y, 0)
      .applyMatrix4(body.matrixWorld)
      .project(camera)
    this.agent.visible = frame.halo > 0 && Math.abs(z) <= 1
    this.rim.visible = frame.rim > 0
    if (this.agent.visible) {
      const { uniforms } = this.agent.material
      const bearing = uniforms.bearing.value.set(
        ((center.x - x) * width) / 2,
        ((y - center.y) * height) / 2,
      )
      const limit = Math.min(41, bearing.length() / 2 - 2)
      bearing.normalize()
      uniforms.tint.value.set(frame.tint)
      uniforms.opacity.value = frame.opacity
      uniforms.viewport.value.set(width, height)
      uniforms.center.value.set(((x + 1) * width) / 2, ((1 - y) * height) / 2)
      uniforms.extent.value = 44
      uniforms.halo.value = frame.halo
      uniforms.wave.value = limit > 13 ? frame.agentWave : 0
      uniforms.waveRadius.value = MathUtils.lerp(13, limit, frame.agentProgress)
      uniforms.thickness.value = 0.74
    }
    if (this.rim.visible) {
      const { uniforms } = this.rim.material
      const eye = body.worldToLocal(camera.getWorldPosition(this.localCamera))
      const target = body.worldToLocal(this.localAgent.copy(agent))
      const depth = target.y - eye.y
      if (Math.abs(depth) > 0.0001)
        target.lerpVectors(eye, target, (providerRimSurface.y - eye.y) / depth)
      const bearing = uniforms.bearing.value
        .set(target.x, -target.z)
        .normalize()
      const outer = this.projectedOuter
        .set(bearing.x, providerRimSurface.y, -bearing.y)
        .applyMatrix4(body.matrixWorld)
        .project(camera)
      const unit = Math.max(
        1,
        Math.hypot(
          ((outer.x - center.x) * width) / 2,
          ((outer.y - center.y) * height) / 2,
        ),
      )
      this.rim.matrix.multiplyMatrices(body.matrixWorld, this.plane)
      this.rim.matrixWorldNeedsUpdate = true
      uniforms.tint.value.set(frame.tint)
      uniforms.opacity.value = frame.opacity
      uniforms.extent.value = 1 + 15 / unit
      uniforms.rim.value = frame.rim
      uniforms.wave.value = frame.rimWave
      uniforms.waveRadius.value = 1 + (12 / unit) * frame.rimProgress
      uniforms.thickness.value = 0.86 / unit
    }
  }

  dispose() {
    this.agent.removeFromParent()
    this.rim.removeFromParent()
    this.agent.material.dispose()
    this.rim.material.dispose()
    this.geometry.dispose()
  }
}
