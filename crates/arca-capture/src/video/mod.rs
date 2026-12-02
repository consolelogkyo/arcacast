//! Captura de vídeo: WGC -> textura BGRA -> NV12 na GPU (zero cópia para a CPU).

mod camera;
mod convert;
mod d3d;
mod snapshot;
mod targets;
mod wgc;

pub use convert::Nv12Converter;
pub use snapshot::{snapshot, snapshot_with, Downscaler};
pub use d3d::{describe_adapters, D3D};
pub use targets::{list_monitors, list_windows, CaptureTarget};
pub use camera::{list_cameras, CameraCapture, CameraInfo, CameraProblem};
pub use wgc::{CapturedFrame, ScreenCapture};

/// Fonte de quadros da transmissão: tela/janela (WGC) ou câmera (Media Foundation).
pub enum VideoSource {
    Screen(ScreenCapture),
    Camera(CameraCapture),
}

impl VideoSource {
    pub fn start(d3d: &D3D, target: &CaptureTarget, show_cursor: bool) -> anyhow::Result<Self> {
        Ok(match target {
            CaptureTarget::Camera { id, .. } => Self::Camera(CameraCapture::start(d3d, id)?),
            _ => Self::Screen(ScreenCapture::start(d3d, target, show_cursor)?),
        })
    }

    pub fn next_frame(&mut self, timeout: std::time::Duration) -> anyhow::Result<Option<CapturedFrame>> {
        match self {
            Self::Screen(s) => s.next_frame(timeout),
            Self::Camera(c) => c.next_frame(timeout),
        }
    }
}

/// Tamanho de saída que cabe em `max_h` linhas preservando a proporção da fonte.
/// Largura múltipla de 16 e altura par: encoders de GPUs antigas (ex.: AMD Polaris) corrompem ou
/// travam com larguras "tortas" como 1282 (janelas costumam ter tamanhos assim).
pub fn output_size(src_w: u32, src_h: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = if src_h <= max_h {
        (src_w, src_h)
    } else {
        ((src_w as u64 * max_h as u64 / src_h as u64) as u32, max_h)
    };
    ((w & !15).max(16), (h & !1).max(16))
}

#[cfg(test)]
mod tests {
    #[test]
    fn output_size_aligns_width_to_16() {
        assert_eq!(super::output_size(1920, 1080, 1080), (1920, 1080));
        assert_eq!(super::output_size(1282, 752, 1080), (1280, 752));
        assert_eq!(super::output_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(super::output_size(1366, 768, 720), (1280, 720));
    }
}
