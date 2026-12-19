// Decodifica vídeo com WebCodecs (aceleração por hardware quando disponível) e desenha em <canvas>.
// Enfileira pacotes recebidos enquanto `VideoDecoder.configure()` aguarda a GPU, evitando perder o 1º keyframe!
import { api, type StreamInfo } from './api';

/** Perfil/nível H.264 real do SPS ("avc1.PPCCLL"); encoders antigos nem sempre usam High 4.2. */
export function h264CodecFromAnnexB(data: Uint8Array): string | null {
  for (let i = 0; i + 7 < data.length; i++) {
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1 && (data[i + 3] & 0x1f) === 7) {
      const hex = (b: number) => b.toString(16).padStart(2, '0').toUpperCase();
      return `avc1.${hex(data[i + 4])}${hex(data[i + 5])}${hex(data[i + 6])}`;
    }
  }
  return null;
}

function codecString(v: NonNullable<StreamInfo['video']>): string {
  const big = v.width * v.height > 1920 * 1088;
  switch (v.codec) {
    case 'Av1': return big ? 'av01.0.12M.08' : 'av01.0.08M.08';
    case 'Hevc': return 'hvc1.1.6.L153.B0';
    default: return big ? 'avc1.640033' : 'avc1.64002A';
  }
}

export async function probeSupportedCodecs(): Promise<string[]> {
  if (typeof VideoDecoder === 'undefined') return ['h264'];
  const out = ['h264'];
  const checks: [string, string][] = [
    ['hevc', 'hvc1.1.6.L153.B0'],
    ['av1', 'av01.0.08M.08'],
  ];
  for (const [name, codec] of checks) {
    try {
      // Só conta decodificação pela placa: o WebView2 decodifica AV1 no processador, e anunciar isso
      // faria a sala escolher AV1 para quem decodificaria 1080p60 na CPU.
      const r = await VideoDecoder.isConfigSupported({
        codec, codedWidth: 1920, codedHeight: 1080, optimizeForLatency: true, hardwareAcceleration: 'prefer-hardware',
      });
      if (r?.supported) out.push(name);
    } catch {
      // Codec não suportado
    }
  }
  return out;
}

export interface PlayerStats { decoded: number; dropped: number; decodeMs: number; hardware: boolean; errors: number }

export class VideoPlayer {
  private decoder: VideoDecoder | null = null;
  private ctx: CanvasRenderingContext2D;
  private waitingKey = true;
  private configuring = false;
  private pendingChunks: ArrayBuffer[] = [];
  private info: NonNullable<StreamInfo['video']> | null = null;
  private submitted = new Map<number, number>();
  private configSeq = 0;
  stats: PlayerStats = { decoded: 0, dropped: 0, decodeMs: 0, hardware: false, errors: 0 };
  /** Depois de erros repetidos no decodificador da placa, decodifica no processador. */
  private forceSoftware = false;
  private errorTimes: number[] = [];
  private codecOverride: string | null = null;
  private config: VideoDecoderConfig | null = null;
  onNeedKeyframe: () => void = () => {};

  constructor(private canvas: HTMLCanvasElement) {
    this.ctx = canvas.getContext('2d', { alpha: false })!;
  }

  async configure(v: NonNullable<StreamInfo['video']>) {
    // Mesmo vídeo (ex.: só o áudio ou o título mudou): segue decodificando. Esperar um keyframe aqui
    // congelava a imagem de todo mundo a cada troca de áudio. Perda de quadro quem trata é o backend.
    if (this.info && this.info.codec === v.codec && this.info.width === v.width && this.info.height === v.height) return;
    const token = ++this.configSeq;
    if (this.info && this.info.codec !== v.codec) this.codecOverride = null;
    this.info = v;
    // Mudar o tamanho do canvas apaga a imagem: só quando muda de verdade (um erro de decodificação
    // não pode deixar a tela preta enquanto espera o próximo keyframe).
    if (this.canvas.width !== v.width) this.canvas.width = v.width;
    if (this.canvas.height !== v.height) this.canvas.height = v.height;
    this.reset();
    if (typeof VideoDecoder === 'undefined') return;

    this.configuring = true;
    const base: VideoDecoderConfig = {
      codec: this.codecOverride ?? codecString(v), codedWidth: v.width, codedHeight: v.height, optimizeForLatency: true,
    };
    const hw = this.forceSoftware
      ? null
      : await VideoDecoder.isConfigSupported({ ...base, hardwareAcceleration: 'prefer-hardware' }).catch(() => null);
    if (token !== this.configSeq) return;
    this.stats.hardware = !!hw?.supported;
    const config: VideoDecoderConfig = hw?.supported
      ? { ...base, hardwareAcceleration: 'prefer-hardware' }
      : this.forceSoftware ? { ...base, hardwareAcceleration: 'prefer-software' } : base;
    this.config = config;

    this.decoder = new VideoDecoder({
      output: (frame) => {
        const t = this.submitted.get(frame.timestamp);
        if (t !== undefined) {
          this.stats.decodeMs = this.stats.decodeMs * 0.9 + (performance.now() - t) * 0.1;
          this.submitted.delete(frame.timestamp);
        }
        this.ctx.drawImage(frame, 0, 0, this.canvas.width, this.canvas.height);
        frame.close();
        this.stats.decoded++;
      },
      error: (e) => this.recover(e),
    });
    this.decoder.configure(config);
    this.waitingKey = true;
    this.configuring = false;

    // Decodifica imediatamente os quadros (incluindo o keyframe inicial!) que chegaram durante o await!
    const queued = this.pendingChunks.splice(0, this.pendingChunks.length);
    for (const chunk of queued) {
      this.push(chunk);
    }
    if (this.waitingKey) {
      this.onNeedKeyframe();
    }
  }

  /// Mensagem binária do backend: [key u8][layer u8][pts i64][seq u64] + access unit.
  push(buf: ArrayBuffer) {
    if (this.configuring || !this.decoder) {
      // Guarda na fila curta enquanto `configure()` está abrindo o decoder de hardware.
      const dv = new DataView(buf);
      if (dv.getUint8(0) === 1) {
        this.pendingChunks = [buf]; // Novo keyframe substitui pendentes antigos
      } else if (this.pendingChunks.length < 30) {
        this.pendingChunks.push(buf);
      }
      return;
    }
    if (this.decoder.state !== 'configured') return;
    const dv = new DataView(buf);
    const key = dv.getUint8(0) === 1;
    const pts = Number(dv.getBigInt64(2, true));
    if (this.waitingKey && !key) { this.stats.dropped++; return; }
    this.waitingKey = false;
    if (key && this.info?.codec === 'H264' && this.config) {
      const real = h264CodecFromAnnexB(new Uint8Array(buf, 18, Math.min(256, buf.byteLength - 18)));
      if (real && real !== this.config.codec) {
        this.codecOverride = real;
        this.config = { ...this.config, codec: real };
        try { this.decoder.configure(this.config); } catch (e) { this.recover(e); return; }
      }
    }
    // Só desiste se o decodificador ficou mesmo para trás (~meio segundo). Com 6, uma rajada depois de
    // uma oscilação da rede já congelava a imagem até o próximo keyframe.
    if (this.decoder.decodeQueueSize > 30 && !key) {
      this.stats.dropped++;
      this.waitingKey = true;
      this.onNeedKeyframe();
      return;
    }
    this.submitted.set(pts, performance.now());
    if (this.submitted.size > 120) this.submitted.clear();
    try {
      this.decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: pts, data: new Uint8Array(buf, 18) }));
    } catch (e) {
      this.recover(e);
    }
  }

  private recover(e: unknown) {
    const now = performance.now();
    this.errorTimes = this.errorTimes.filter((t) => now - t < 15000);
    this.errorTimes.push(now);
    this.stats.errors++;
    const where = this.stats.hardware ? 'placa de vídeo' : 'processador';
    void api.logUi('warn', `decodificador (${where}, ${this.config?.codec ?? '?'}): ${String(e)}`).catch(() => {});
    if (this.errorTimes.length >= 2 && !this.forceSoftware) {
      // O decodificador da placa não está aceitando este vídeo: o do processador é mais tolerante.
      this.forceSoftware = true;
      void api.logUi('warn', 'decodificador: erros repetidos, passando a decodificar no processador').catch(() => {});
    }
    const v = this.info;
    this.info = null;
    if (v) void this.configure(v);
  }

  private reset() {
    this.configuring = false;
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close();
    this.decoder = null;
    this.submitted.clear();
  }

  close() {
    this.configSeq++;
    this.pendingChunks = [];
    this.reset();
    this.info = null;
  }
}
