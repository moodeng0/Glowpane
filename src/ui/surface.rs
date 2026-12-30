//! Puts a canvas on a window, using the graphics card. Dropping it gives all of that memory back, which is what
//! happens whenever the window is hidden.

use std::rc::Rc;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, Result};

use super::canvas::{Canvas, Tools};

const FORMAT: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

pub struct Surface {
    // Kept in this order on purpose: things are let go from top to bottom.
    canvas: Canvas,
    context: ID2D1DeviceContext,
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    _screen: IDCompositionDevice,
    chain: IDXGISwapChain1,
    size: (i32, i32),
    dpi: f32,
}

impl Surface {
    pub fn new(window: HWND, size: (i32, i32), dpi: f32, tools: Rc<Tools>) -> Result<Surface> {
        // Without a working graphics card, Windows can still draw everything with the processor.
        Self::with(window, size, dpi, tools.clone(), D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| Self::with(window, size, dpi, tools, D3D_DRIVER_TYPE_WARP))
    }

    fn with(window: HWND, size: (i32, i32), dpi: f32, tools: Rc<Tools>, kind: D3D_DRIVER_TYPE) -> Result<Surface> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT
                | D3D11_CREATE_DEVICE_SINGLETHREADED
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
            let device: IDXGIDevice = device.expect("Windows said it made one").cast()?;
            let factory: IDXGIFactory2 = device.GetAdapter()?.GetParent()?;
            let about = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0.max(1) as u32,
                Height: size.1.max(1) as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, // lets the glass show through
                ..Default::default()
            };
            let chain = factory.CreateSwapChainForComposition(&device, &about, None)?;
            let context = tools.d2d.CreateDevice(&device)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            context.SetDpi(dpi, dpi);

            let screen: IDCompositionDevice = DCompositionCreateDevice(&device)?;
            let target = screen.CreateTargetForHwnd(window, true)?;
            let visual = screen.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            screen.Commit()?;

            let canvas = Canvas::new(context.cast()?, tools)?;
            let surface = Surface { canvas, context, _visual: visual, _target: target, _screen: screen, chain, size, dpi };
            surface.aim()?;
            Ok(surface)
        }
    }

    // Points the drawing at the next picture to be shown.
    fn aim(&self) -> Result<()> {
        unsafe {
            let about = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: FORMAT,
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let sheet: IDXGISurface = self.chain.GetBuffer(0)?;
            self.context.SetTarget(&self.context.CreateBitmapFromDxgiSurface(&sheet, Some(&about))?);
            Ok(())
        }
    }

    pub fn resize(&mut self, size: (i32, i32)) -> Result<()> {
        if size == self.size || size.0 < 1 || size.1 < 1 {
            return Ok(());
        }
        self.size = size;
        unsafe {
            self.context.SetTarget(None);
            self.chain.ResizeBuffers(0, size.0 as u32, size.1 as u32, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.aim()
    }

    /// Draws one frame and shows it. An error means the graphics card went away (for example after a driver
    /// update), and this surface has to be made again.
    pub fn draw(&mut self, frame: impl FnOnce(&mut Canvas)) -> Result<()> {
        unsafe {
            self.context.BeginDraw();
            self.canvas.clear();
            frame(&mut self.canvas);
            self.context.EndDraw(None, None)?;
            self.chain.Present(0, DXGI_PRESENT(0)).ok()
        }
    }
}
