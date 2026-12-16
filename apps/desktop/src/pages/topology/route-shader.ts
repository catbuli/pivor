import { Color, DoubleSide, ShaderMaterial, Vector2 } from 'three'

const ribbonVertex = `
  uniform vec2 viewport;
  uniform float glowWidth;
  attribute vec3 before;
  attribute vec3 after;
  attribute float side;
  attribute float arcDistance;
  attribute float progress;
  varying float pathDistance;
  varying float pathProgress;
  varying float across;

  void main() {
    vec4 vertex = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
    vec4 a = projectionMatrix * modelViewMatrix * vec4(before, 1.0);
    vec4 b = projectionMatrix * modelViewMatrix * vec4(after, 1.0);
    vec2 direction = normalize((b.xy / b.w - a.xy / a.w) * viewport + vec2(0.00001, 0.0));
    vec2 normal = vec2(-direction.y, direction.x);
    across = side * max(glowWidth, 17.0);
    vertex.xy += normal * across * (2.0 / viewport) * vertex.w;
    gl_Position = vertex;
    pathDistance = arcDistance;
    pathProgress = progress;
  }
`

const ribbonFragment = `
  uniform vec3 bodyColor;
  uniform vec3 flowColor;
  uniform vec3 coreColor;
  uniform float opacity;
  uniform float width;
  uniform float glowWidth;
  uniform float glowOpacity;
  uniform float breakDistance;
  uniform float dashGap;
  uniform float minProgress;
  uniform float maxProgress;
  uniform float breakWidth;
  uniform float pathLength;
  uniform float headOne;
  uniform float headTwo;
  uniform float tailLength;
  uniform float flowStrength;
  uniform float doubleTail;
  varying float pathDistance;
  varying float pathProgress;
  varying float across;

  float gaussian(float d) {
    return exp(-d * d);
  }

  vec4 flow(float head, float decay) {
    if (head < 0.0) return vec4(0.0);
    float d = head - pathDistance;
    float tail = exp(-max(d, 0.0) / decay) * (1.0 - smoothstep(0.0, 3.0, -d));
    float beam = mix(gaussian(across / 1.35),
      gaussian((abs(across) - 2.6) / 0.85), doubleTail);
    float core = gaussian(d / 5.0) * gaussian(across / 1.2);
    float radius = length(vec2(d, across));
    float spark = 1.0 - smoothstep(1.6, 2.2, radius);
    float halo = gaussian(radius / 4.2) * (1.0 - smoothstep(7.0, 8.0, radius));
    float light = max(core, spark);
    return vec4(flowColor * (tail * beam * 0.9 + halo * 0.26) + coreColor * light,
      max(light, max(tail * beam * 0.94, halo * 0.3)));
  }

  void main() {
    if (pathProgress < minProgress || pathProgress > maxProgress ||
      (breakWidth > 0.0 && abs(pathDistance - breakDistance) < breakWidth * 0.5)) discard;
    float alongDash = mod(pathDistance, 10.0);
    float dash = dashGap > 0.0 ? 1.0 - smoothstep(10.0 - dashGap - 0.65, 10.0 - dashGap + 0.15, alongDash) : 1.0;
    dash = mix(dash, 1.0, 1.0 - smoothstep(2.0, 5.0, min(pathDistance, pathLength - pathDistance)));
    float body = (1.0 - smoothstep(width * 0.5 - 0.4, width * 0.5 + 0.55, abs(across))) * dash;
    float glow = gaussian(across / (glowWidth * 0.26)) * (1.0 - smoothstep(glowWidth * 0.45, glowWidth * 0.5, abs(across))) * glowOpacity * dash;
    vec4 beam = (flow(headOne, tailLength) + flow(headTwo, 18.0) * 0.55) * flowStrength;
    float alpha = max(max(body, glow), beam.a);
    vec3 color = (bodyColor * max(body, glow) * (1.0 - clamp(beam.a, 0.0, 1.0)) + beam.rgb) / max(alpha, 0.001);
    gl_FragColor = vec4(color, clamp(alpha, 0.0, 1.0) * opacity);
    #include <colorspace_fragment>
  }
`

const markerVertex = `
  attribute vec2 center;
  attribute vec2 direction;
  attribute vec2 offset;
  attribute float style;
  attribute float strength;
  attribute vec3 tint;
  uniform vec2 viewport;
  varying vec2 local;
  varying float glyph;
  varying float alpha;
  varying vec3 color;

  void main() {
    vec2 normal = vec2(-direction.y, direction.x);
    vec2 screen = center + direction * offset.x + normal * offset.y;
    gl_Position = vec4(screen.x / viewport.x * 2.0 - 1.0, 1.0 - screen.y / viewport.y * 2.0, 0.0, 1.0);
    local = offset;
    glyph = style;
    alpha = strength;
    color = tint;
  }
`

const markerFragment = `
  varying vec2 local;
  varying float glyph;
  varying float alpha;
  varying vec3 color;

  float stroke(vec2 p, vec2 a, vec2 b) {
    vec2 side = b - a;
    return length(p - a - side * clamp(dot(p - a, side) / dot(side, side), 0.0, 1.0));
  }

  void main() {
    float mask;
    if (glyph < 0.5) {
      float d = stroke(vec2(local.x, abs(local.y)), vec2(0.0), vec2(-6.2916, 3.0686));
      mask = (1.0 - smoothstep(0.45, 1.15, d)) * step(local.x, 0.0);
    } else if (glyph < 1.5) {
      float d = abs(abs(local.x) + abs(local.y) - 3.5) * 0.7071;
      mask = 1.0 - smoothstep(0.36, 1.04, d);
    } else if (glyph < 2.5) {
      float d = abs(local.x) + abs(local.y);
      mask = max(1.0 - smoothstep(3.3, 4.15, d), exp(-d * d / 35.0) * 0.45);
    } else if (glyph < 3.5) {
      float d = stroke(vec2(abs(local.x), local.y), vec2(2.5, -4.5), vec2(2.5, 4.5));
      mask = 1.0 - smoothstep(0.65, 1.35, d);
    } else if (glyph < 4.5) {
      float d = stroke(local, vec2(-5.2), vec2(5.2));
      d = min(d, stroke(local, vec2(-5.2, 5.2), vec2(5.2, -5.2)));
      mask = 1.0 - smoothstep(0.65, 1.30, d);
    } else if (glyph > 5.5) {
      vec2 p = vec2(local.x, abs(local.y));
      float d = min(stroke(p, vec2(-1.0, 0.0), vec2(-4.5, 3.0)),
        stroke(p, vec2(4.0, 0.0), vec2(0.5, 3.0)));
      mask = 1.0 - smoothstep(0.35, 1.05, d);
    } else {
      float d = length(local);
      mask = max(1.0 - smoothstep(0.7, 1.55, d), exp(-d * d / 6.0) * 0.45);
    }
    gl_FragColor = vec4(color, alpha * mask);
    #include <colorspace_fragment>
  }
`

export function ribbonMaterial() {
  return new ShaderMaterial({
    vertexShader: ribbonVertex,
    fragmentShader: ribbonFragment,
    side: DoubleSide,
    transparent: true,
    depthWrite: false,
    uniforms: {
      viewport: { value: new Vector2(1, 1) },
      bodyColor: { value: new Color() },
      flowColor: { value: new Color() },
      coreColor: { value: new Color() },
      opacity: { value: 1 },
      width: { value: 1.8 },
      glowWidth: { value: 10 },
      glowOpacity: { value: 0.09 },
      breakDistance: { value: 0 },
      dashGap: { value: 0 },
      minProgress: { value: 0 },
      maxProgress: { value: 1 },
      breakWidth: { value: 0 },
      pathLength: { value: 0 },
      headOne: { value: -1 },
      headTwo: { value: -1 },
      tailLength: { value: 26 },
      flowStrength: { value: 1 },
      doubleTail: { value: 0 },
    },
  })
}

export function markerMaterial() {
  return new ShaderMaterial({
    vertexShader: markerVertex,
    fragmentShader: markerFragment,
    side: DoubleSide,
    transparent: true,
    depthTest: false,
    depthWrite: false,
    uniforms: { viewport: { value: new Vector2(1, 1) } },
  })
}
