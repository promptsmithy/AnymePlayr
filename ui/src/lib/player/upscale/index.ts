// Sharper video with filters made for mpv: Anime4K, Anime4K-Ultra and ArtCNN
// (all MIT, see their folders). This runs them with WebGL 2. Loaded only when
// it's turned on.
//
// The result is drawn behind the <video>, whose own picture is moved out of
// sight: its subtitles stay where they are, on top.
import type { Upscale, UpscaleColours, Upscaling } from '../backend'
import { helpLog } from '../../bridge'

type Status = Exclude<Upscaling, 'off'>
type Filters = () => Promise<{ default: string }>[]

const light: Filters = () => [import('./anime4k/restore-S.glsl?raw'), import('./anime4k/upscale-S.glsl?raw')]
/** The chosen filters. If they're too slow here, the light ones are next. */
const CHOICES: Record<Exclude<Upscale, 'off'>, Filters> = {
  anime4k: () => [import('./anime4k/restore-M.glsl?raw'), import('./anime4k/upscale-M.glsl?raw')],
  ultra: () => [import('./anime4k-ultra/Anime4K-Ultra_DbL.glsl?raw')],
  artcnn: () => [import('./artcnn/ArtCNN_C4F16_DS.glsl?raw')],
}

/** The picture is filtered in strips, one after the other, which takes a
 *  fraction of the graphics memory. They overlap by more than the filters
 *  look around, so the result is the same. */
const STRIPS = 4
const OVERLAP = 16

/** The filters' own limit: below this nothing is gained. */
const MIN_SCALE = 1.2
/** Frames looked at before deciding that this device is too slow. */
const WINDOW = 72
const MAX_MISSED = 0.25

type Texture = { tex: WebGLTexture; w: number; h: number; exact: boolean }
type Pass = { program: WebGLProgram; inputs: string[]; uniforms: (WebGLUniformLocation | null)[][]; saves: string[]; from: string; times: number; done: string[] }

const VERTEX = `#version 300 es
out vec2 uv;
uniform float flip;
uniform vec2 part;
void main() {
  vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  uv = vec2(p.x, mix(p.y, (1.0 - p.y) * part.x - part.y, flip));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`
const HEADER = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
in vec2 uv;
`
const COPY = `${HEADER}uniform sampler2D image;
out vec4 out0;
void main() { out0 = vec4(texture(image, uv).rgb, 1.0); }`

export class Upscaler {
  private canvas = document.createElement('canvas')
  private gl: WebGL2RenderingContext
  private copy: WebGLProgram
  private flip: WebGLUniformLocation | null
  private part: WebGLUniformLocation | null
  private passes: Pass[] = []
  private textures: Texture[] = []
  private source: Texture | null = null
  private strip: Texture | null = null
  /** By number of outputs. */
  private frameBuffers = new Map<number, WebGLFramebuffer>()
  private light = false
  private frame = 0
  private busy: WebGLSync | null = null
  private seen = 0
  private missed = 0
  private status: Status = 'idle'
  private resize = new ResizeObserver(() => this.draw())
  private stopped = false
  private wide = matchMedia('(color-gamut: p3)')

  static async create(video: HTMLVideoElement, choice: Exclude<Upscale, 'off'>, colours: UpscaleColours, onStatus: (s: Status) => void) {
    const files = async (f: Filters) => (await Promise.all(f())).map((m) => m.default)
    return new Upscaler(video, await files(CHOICES[choice]), await files(light), colours, onStatus)
  }

  private constructor(
    private video: HTMLVideoElement,
    private filters: string[],
    private lighter: string[],
    private colours: UpscaleColours,
    private onStatus: (s: Status) => void,
  ) {
    const gl = this.canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, powerPreference: 'high-performance' })
    if (!gl || !gl.getExtension('EXT_color_buffer_float')) throw new Error('no WebGL 2 with float textures')
    this.gl = gl
    this.copy = this.program(COPY)
    this.flip = gl.getUniformLocation(this.copy, 'flip')
    this.part = gl.getUniformLocation(this.copy, 'part')
    this.matchScreen()
    this.wide.addEventListener('change', this.matchScreen)
    this.canvas.setAttribute('aria-hidden', 'true')
    this.canvas.style.cssText =
      'position:absolute;inset:0;width:100%;height:100%;object-fit:contain;pointer-events:none;visibility:hidden;filter:var(--video-filter,none)'
    this.canvas.addEventListener('webglcontextlost', () => this.end('failed'))
    video.before(this.canvas)
    this.resize.observe(video)
    onStatus('idle')
    this.draw()
    this.next()
  }

  get ended() {
    return this.stopped
  }

  destroy() {
    if (this.stopped) return
    this.stopped = true
    this.video.cancelVideoFrameCallback(this.frame)
    this.resize.disconnect()
    this.wide.removeEventListener('change', this.matchScreen)
    this.show(false)
    this.canvas.remove()
    // Gives the graphics memory back now.
    this.gl.getExtension('WEBGL_lose_context')?.loseContext()
  }

  /** Windows shows a video on a wide-colour screen without converting it, so it
   *  looks stronger there. A canvas is converted and would look pale next to
   *  it. `vivid` makes them the same, `accurate` is what the video means. */
  private matchScreen = () => {
    this.gl.drawingBufferColorSpace = this.colours === 'vivid' && this.wide.matches ? 'display-p3' : 'srgb'
    if (this.status === 'on') this.draw()
  }

  setColours(colours: UpscaleColours) {
    this.colours = colours
    if (!this.stopped) this.matchScreen()
  }

  private end(status: Status) {
    if (this.stopped) return
    this.destroy()
    this.onStatus(status)
  }

  private next() {
    this.frame = this.video.requestVideoFrameCallback(() => {
      if (this.stopped) return
      this.next()
      if (this.ready()) this.draw()
    })
  }

  /** Is the last frame finished? If that's often not so, use lighter filters, or none. */
  private ready() {
    const { gl } = this
    if (!this.busy) return true
    const done = gl.clientWaitSync(this.busy, 0, 0) !== gl.TIMEOUT_EXPIRED
    if (done) {
      gl.deleteSync(this.busy)
      this.busy = null
    }
    // Faster playback has more frames than it needs to keep up with.
    if (this.video.playbackRate > 1) return done
    this.seen++
    if (!done) this.missed++
    if (this.seen >= WINDOW) {
      const slow = this.missed / this.seen > MAX_MISSED
      this.seen = this.missed = 0
      if (slow) {
        if (this.light) {
          this.end('slow')
          return false
        }
        this.light = true
        this.filters = this.lighter
        this.unload()
      }
    }
    return done
  }

  private show(on: boolean) {
    this.canvas.style.visibility = on ? '' : 'hidden'
    Object.assign(this.video.style, on ? { position: 'relative', objectPosition: '-100000px 0' } : { position: '', objectPosition: '' })
  }

  private set(status: Status) {
    if (status === this.status) return
    if (status === 'idle') this.freeTextures()
    this.status = status
    this.show(status === 'on')
    this.onStatus(status)
  }

  private draw() {
    const { gl, video } = this
    const { videoWidth: w, videoHeight: h } = video
    if (this.stopped || !w || !h || video.readyState < 2) return
    const scale = Math.min(video.clientWidth / w, video.clientHeight / h) * devicePixelRatio
    if (scale <= MIN_SCALE) return this.set('idle')
    try {
      if (!this.passes.length) this.load()
      if (this.source?.w !== w || this.source.h !== h) {
        this.freeTextures()
        this.source = this.texture(w, h, false)
      }
      gl.bindTexture(gl.TEXTURE_2D, this.source.tex)
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, video)
      const cw = Math.round(w * Math.min(scale, 2))
      const ch = Math.round(h * Math.min(scale, 2))
      if (this.canvas.width !== cw || this.canvas.height !== ch) Object.assign(this.canvas, { width: cw, height: ch })
      const tall = Math.min(h, Math.ceil(h / STRIPS) + 2 * OVERLAP)
      this.strip ??= this.texture(w, tall, false)
      for (let n = 0; n < STRIPS; n++) {
        const top = Math.max(0, Math.min(h - tall, Math.floor((h * n) / STRIPS) - OVERLAP))
        this.target([this.source])
        gl.bindTexture(gl.TEXTURE_2D, this.strip.tex)
        gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 0, top, w, tall)
        const result = this.run(this.strip)
        const from = Math.round((ch * n) / STRIPS)
        const to = Math.round((ch * (n + 1)) / STRIPS)
        gl.bindFramebuffer(gl.FRAMEBUFFER, null)
        gl.viewport(0, 0, cw, ch)
        gl.enable(gl.SCISSOR_TEST)
        gl.scissor(0, ch - to, cw, to - from)
        gl.useProgram(this.copy)
        gl.uniform1f(this.flip, 1)
        gl.uniform2f(this.part, h / tall, top / tall)
        gl.bindTexture(gl.TEXTURE_2D, result.tex)
        gl.drawArrays(gl.TRIANGLES, 0, 3)
        gl.disable(gl.SCISSOR_TEST)
      }
      if (this.busy) gl.deleteSync(this.busy)
      this.busy = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0)
      gl.flush()
      this.set('on')
    } catch (e) {
      // For example a video this page may show but not read.
      console.warn('upscaling failed', e)
      helpLog.line(`upscaling failed: ${e}`)
      this.end('failed')
    }
  }

  private run(source: Texture): Texture {
    const { gl } = this
    let main = source
    // Textures are used again within a frame as soon as nobody reads them anymore.
    const free = [...this.textures]
    const named = new Map([['NATIVE_RES', source]])
    const input = (name: string) => (name === 'MAIN' || name === 'HOOKED' ? main : named.get(name)!)
    for (const p of this.passes) {
      const from = input(p.from)
      const [w, h, exact] = [from.w * p.times, from.h * p.times, p.saves[0] !== 'MAIN']
      const to = p.saves.map(() => {
        const at = free.findIndex((t) => t.w === w && t.h === h && t.exact === exact)
        if (at >= 0) return free.splice(at, 1)[0]
        const t = this.texture(w, h, exact)
        this.textures.push(t)
        return t
      })
      this.target(to)
      gl.viewport(0, 0, w, h)
      gl.useProgram(p.program)
      p.inputs.forEach((name, n) => {
        const t = input(name)
        const [image, size, pt] = p.uniforms[n]
        gl.activeTexture(gl.TEXTURE0 + n)
        gl.bindTexture(gl.TEXTURE_2D, t.tex)
        gl.uniform1i(image, n)
        gl.uniform2f(size, t.w, t.h)
        gl.uniform2f(pt, 1 / t.w, 1 / t.h)
      })
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      free.push(...p.done.map((name) => named.get(name)!))
      if (exact) p.saves.forEach((name, n) => named.set(name, to[n]))
      else {
        if (main !== source) free.push(main)
        main = to[0]
      }
    }
    gl.activeTexture(gl.TEXTURE0)
    return main
  }

  private target(to: Texture[]) {
    const { gl } = this
    const places = to.map((_, n) => gl.COLOR_ATTACHMENT0 + n)
    const known = this.frameBuffers.get(to.length)
    const buffer = known ?? gl.createFramebuffer()
    gl.bindFramebuffer(gl.FRAMEBUFFER, buffer)
    if (!known) {
      this.frameBuffers.set(to.length, buffer)
      gl.drawBuffers(places)
    }
    to.forEach((t, n) => gl.framebufferTexture2D(gl.FRAMEBUFFER, places[n], gl.TEXTURE_2D, t.tex, 0))
  }

  /** Reads the filters: each pass starts with `//!DESC` and says what it reads and writes. */
  private load() {
    const { gl } = this
    this.passes = this.filters.flatMap((file) => {
      // NATIVE_RES is the video as it came, which is there already.
      const texts = file.split(/^\/\/!DESC.*$/m).slice(1).filter((t) => !/^\/\/!SAVE NATIVE_RES$/m.test(t))
      const parts = texts.map((text) => {
        const values = (key: string) => [...text.matchAll(new RegExp(`^//!${key} (.+)$`, 'gm'))].map((m) => m[1].trim())
        return { text, inputs: values('BIND'), saves: (values('SAVE')[0] ?? 'MAIN').split(' '), width: values('WIDTH')[0] ?? 'MAIN.w' }
      })
      return parts.map(({ text, inputs, saves, width }, at) => {
        const [from, times] = width.split(/\.w ?/)
        const bound = inputs.map(
          (n) => `uniform sampler2D ${n}_image; uniform vec2 ${n}_size, ${n}_pt;
#define ${n}_pos uv
#define ${n}_tex(p) texture(${n}_image, p)
#define ${n}_texOff(o) texture(${n}_image, uv + (o) * ${n}_pt)
`,
        )
        const outs = saves.map((_, n) => `layout(location = ${n}) out vec4 out${n};\n`)
        const main = saves.length > 1 ? 'hook();' : 'out0 = hook();'
        const program = this.program(`${HEADER}${outs.join('')}${bound.join('')}${text}\nvoid main() { ${main} }`)
        const uniforms = inputs.map((n) => ['image', 'size', 'pt'].map((u) => gl.getUniformLocation(program, `${n}_${u}`)))
        // What this pass reads and no later one does, unless it's written again first.
        const done = [...new Set(inputs)].filter((name) => {
          if (['MAIN', 'HOOKED', 'NATIVE_RES'].includes(name)) return false
          for (const next of saves.includes(name) ? [] : parts.slice(at + 1)) {
            if (next.inputs.includes(name)) return false
            if (next.saves.includes(name)) break
          }
          return true
        })
        return { program, inputs, uniforms, saves, from, times: parseInt(times) || 1, done }
      })
    })
  }

  private unload() {
    for (const p of this.passes) this.gl.deleteProgram(p.program)
    this.passes = []
    this.freeTextures()
  }

  private program(fragment: string) {
    const { gl } = this
    const program = gl.createProgram()
    for (const [type, text] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, fragment]] as const) {
      const shader = gl.createShader(type)!
      gl.shaderSource(shader, text)
      gl.compileShader(shader)
      gl.attachShader(program, shader)
      gl.deleteShader(shader)
    }
    gl.linkProgram(program)
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) || 'the filter was refused')
    return program
  }

  private texture(w: number, h: number, exact: boolean): Texture {
    const { gl } = this
    const tex = gl.createTexture()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, tex)
    gl.texStorage2D(gl.TEXTURE_2D, 1, exact ? gl.RGBA16F : gl.RGBA8, w, h)
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.LINEAR)
    for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE)
    return { tex, w, h, exact }
  }

  private freeTextures() {
    for (const t of [this.source, this.strip, ...this.textures]) if (t) this.gl.deleteTexture(t.tex)
    this.textures = []
    this.source = this.strip = null
  }
}
