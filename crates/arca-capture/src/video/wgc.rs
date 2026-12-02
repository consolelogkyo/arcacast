//! Windows Graphics Capture: frames de uma janela ou monitor como texturas D3D11.

use std::time::Duration;

use anyhow::{Context, Result};
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use super::d3d::D3D;
use super::targets::CaptureTarget;

/// Um frame capturado. A textura só é válida enquanto este valor existir.
pub struct CapturedFrame {
    pub texture: ID3D11Texture2D,
    pub width: u32,
    pub height: u32,
    /// Relógio QPC do sistema em unidades de 100 ns.
    pub system_time_100ns: i64,
    _frame: Option<windows::Graphics::Capture::Direct3D11CaptureFrame>,
}

impl CapturedFrame {
    /// Quadro de outra fonte (ex.: webcam) já numa textura BGRA própria.
    pub fn from_texture(texture: ID3D11Texture2D, width: u32, height: u32) -> Self {
        let system_time_100ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_nanos() / 100) as i64)
            .unwrap_or(0);
        Self { texture, width, height, system_time_100ns, _frame: None }
    }
}

struct EventHandle(HANDLE);
unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}

pub struct ScreenCapture {
    d3d: D3D,
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    event: std::sync::Arc<EventHandle>,
}

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 3;

impl ScreenCapture {
    pub fn is_supported() -> bool {
        GraphicsCaptureSession::IsSupported().unwrap_or(false)
    }

    pub fn start(d3d: &D3D, target: &CaptureTarget, show_cursor: bool) -> Result<Self> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match target {
                CaptureTarget::Window { handle, .. } => interop.CreateForWindow(HWND(*handle as _)),
                CaptureTarget::Monitor { handle, .. } => interop.CreateForMonitor(HMONITOR(*handle as _)),
                CaptureTarget::Camera { .. } => anyhow::bail!("câmera não usa captura de tela"),
            }
        }
        .context("criando GraphicsCaptureItem")?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d.winrt_device, PIXEL_FORMAT, BUFFERS, size)?;

        let event = std::sync::Arc::new(EventHandle(unsafe { CreateEventW(None, false, false, None)? }));
        let ev = event.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            unsafe {
                let _ = SetEvent(ev.0);
            }
            Ok(())
        }))?;

        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(show_cursor);
        // Só funciona no Windows 11; no Windows 10 a borda amarela continua.
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;
        Ok(Self { d3d: d3d.clone(), _item: item, pool, session, pool_size: size, event })
    }

    /// Espera até `timeout` por um frame novo. Devolve o mais recente disponível (descarta os antigos).
    pub fn next_frame(&mut self, timeout: Duration) -> Result<Option<CapturedFrame>> {
        let mut latest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            latest = Some(f);
        }
        if latest.is_none() {
            if unsafe { WaitForSingleObject(self.event.0, timeout.as_millis() as u32) } != WAIT_OBJECT_0 {
                return Ok(None);
            }
            while let Ok(f) = self.pool.TryGetNextFrame() {
                latest = Some(f);
            }
        }
        let Some(frame) = latest else { return Ok(None) };

        let content = frame.ContentSize()?;
        if content.Width != self.pool_size.Width || content.Height != self.pool_size.Height {
            // Janela redimensionada: recria o pool no tamanho novo; o próximo frame já vem certo.
            self.pool_size = content;
            self.pool.Recreate(&self.d3d.winrt_device, PIXEL_FORMAT, BUFFERS, content)?;
        }
        let surface = frame.Surface()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let time = frame.SystemRelativeTime()?.Duration;
        // A textura do pool pode ser maior que o conteúdo; usamos só o retângulo válido. No quadro em que
        // a janela cresce, o conteúdo já tem o tamanho novo, mas a textura ainda é do pool antigo: sem
        // limitar ao tamanho dela, o conversor lia fora da textura e a GPU recusava com "Parâmetro
        // incorreto" (0x80070057), derrubando o vídeo por 2–10 s a cada vez que a janela crescia
        // (ex.: vídeo do navegador entrando em tela cheia).
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        Ok(Some(CapturedFrame {
            texture,
            width: (content.Width.max(1) as u32).min(desc.Width.max(1)),
            height: (content.Height.max(1) as u32).min(desc.Height.max(1)),
            system_time_100ns: time,
            _frame: Some(frame),
        }))
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        unsafe {
            let _ = CloseHandle(self.event.0);
        }
    }
}
