//! The graphics card, and a picture to draw into that is copied to the memory the window's process shows.

use ruffle_render_wgpu::backend::{create_wgpu_instance, request_adapter_and_device};
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::{RenderTarget, RenderTargetFrame};
use std::cell::Cell;
use std::sync::{Arc, Mutex, mpsc};

use crate::movie::Kind;
use crate::wire::{MOST_HEIGHT, MOST_WIDTH, Shared};

pub struct Graphics {
    /// What Flash games are drawn with. Shockwave games have a context of their own (gles.rs), and only need the maker
    pub descriptors: Option<Arc<Descriptors>>,
    /// The card's maker, as PCI numbers them
    pub vendor: u32,
    /// Drivers don't like to be loaded, unloaded and loaded again
    _instance: wgpu::Instance,
}

impl Graphics {
    pub fn open(card: &str, kind: Kind) -> Result<Self, String> {
        let mut wrong = String::new();
        for backend in [wgpu::Backends::VULKAN, wgpu::Backends::GL] {
            let instance = create_wgpu_instance(backend, wgpu::BackendOptions::default(), None);
            let power = if card == "saving" { wgpu::PowerPreference::LowPower } else { wgpu::PowerPreference::HighPerformance };
            if kind == Kind::Shockwave {
                // (asked for as below. Nothing is made on it)
                let options = wgpu::RequestAdapterOptions { power_preference: power, ..Default::default() };
                match futures::executor::block_on(instance.request_adapter(&options)) {
                    Ok(adapter) => return Ok(Self { descriptors: None, vendor: adapter.get_info().vendor, _instance: instance }),
                    Err(error) => wrong = error.to_string(),
                }
                continue;
            }
            match futures::executor::block_on(request_adapter_and_device(backend, &instance, None, power)) {
                Ok((adapter, device, queue)) => {
                    let about = adapter.get_info();
                    tracing::info!("graphics: {}, {:?}, {}", about.name, about.backend, about.driver_info);
                    let descriptors = Arc::new(Descriptors::new(instance.clone(), adapter, device, queue));
                    return Ok(Self { descriptors: Some(descriptors), vendor: about.vendor, _instance: instance });
                }
                Err(error) => wrong = error.to_string(),
            }
        }
        Err(format!("no graphics card with Vulkan or OpenGL can be used: {wrong}"))
    }
}

pub struct Target {
    texture: wgpu::Texture,
    buffer: wgpu::Buffer,
    row: u32,
    /// The last picture came out of the card
    whole: Cell<bool>,
    out: Arc<Mutex<Shared>>,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Target({}x{})", self.texture.width(), self.texture.height())
    }
}

#[derive(Debug)]
pub struct Frame(wgpu::TextureView);

impl RenderTargetFrame for Frame {
    fn into_view(self) -> wgpu::TextureView {
        self.0
    }
    fn view(&self) -> &wgpu::TextureView {
        &self.0
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Target {
    pub fn new(device: &wgpu::Device, width: u32, height: u32, out: Arc<Mutex<Shared>>) -> Self {
        let most = device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, most.min(MOST_WIDTH)), height.clamp(1, most.min(MOST_HEIGHT)));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            view_formats: &[FORMAT],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        });
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { texture, buffer, row, whole: Cell::new(false), out }
    }

    /// Waits for the picture, and copies it out if it is another than the last
    fn hand_over(&self, device: &wgpu::Device, index: wgpu::SubmissionIndex) {
        let all = self.buffer.slice(..);
        let (tell, told) = mpsc::channel();
        all.map_async(wgpu::MapMode::Read, move |result| drop(tell.send(result)));
        if let Err(error) = device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None }) {
            tracing::error!("the graphics card doesn't answer: {error}");
            return;
        }
        if !matches!(told.recv(), Ok(Ok(()))) {
            return;
        }
        if let Ok(mapped) = all.get_mapped_range() {
            let (width, height) = (self.texture.width(), self.texture.height());
            let line = width as usize * 4;
            let mut out = self.out.lock().unwrap();
            // A game that stands still is drawn for each of its frames
            if !out.same(width, height, |old| old.chunks_exact(line).zip(mapped.chunks(self.row as usize)).all(|(old, new)| *old == new[..line])) {
                out.put(width, height, |out| {
                    for (to, from) in out.chunks_exact_mut(line).zip(mapped.chunks(self.row as usize)) {
                        to.copy_from_slice(&from[..line]);
                    }
                });
            }
            self.whole.set(true);
        }
        self.buffer.unmap();
    }
}

impl RenderTarget for Target {
    type Frame = Frame;

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        *self = Self::new(device, width, height, self.out.clone());
    }
    fn format(&self) -> wgpu::TextureFormat {
        FORMAT
    }
    fn width(&self) -> u32 {
        self.texture.width()
    }
    fn height(&self) -> u32 {
        self.texture.height()
    }
    fn get_next_texture(&mut self) -> Option<Frame> {
        Some(Frame(self.texture.create_view(&Default::default())))
    }
    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(&self, device: &wgpu::Device, queue: &wgpu::Queue, commands: I, _: Frame) -> wgpu::SubmissionIndex {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.row), rows_per_image: None },
            },
            self.texture.size(),
        );
        self.whole.set(false);
        let index = queue.submit(commands.into_iter().chain([encoder.finish()]));
        self.hand_over(device, index.clone());
        index
    }
    fn repeat(&self) -> bool {
        // (it is counted as drawn)
        self.whole.get() && self.out.lock().unwrap().same(self.texture.width(), self.texture.height(), |_| true)
    }
}
