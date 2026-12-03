//! Backend Vulkan real (Vulkan 1.1 core + WSI), via `ash`.
//!
//! Fluxo atual (M0): criar instância/dispositivo/fila, criar a superfície
//! (`VK_KHR_xlib_surface`) ou operar offscreen, e limpar + apresentar / ler de
//! volta. O pipeline fixo é adicionado nos marcos seguintes; o trait
//! [`GpuBackend`] é o contrato que a camada D3D8 consome.

#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::CStr;

use ash::{vk, Entry, Instance};
use emu_api::gpu::{
    BufferDesc, ClearColor, Extent2D, GpuBackend, GpuCommand, GpuPipeline, GpuResource,
    PipelineKey, TextureDesc,
};
use emu_api::{EmuError, EmuResult};

/// Como o backend se apresenta.
#[derive(Debug, Clone, Copy)]
pub enum SurfaceKind {
    /// Sem superfície: renderiza offscreen e lê de volta.
    Headless,
    /// X11 sobre Xlib: `(Display*, Window)`.
    Xlib { display: usize, window: u64 },
    /// Android: `ANativeWindow*` (opaco).
    Android { window: usize },
}

/// Configuração de criação.
#[derive(Debug, Clone, Copy)]
pub struct VulkanConfig {
    pub surface: SurfaceKind,
    pub width: u32,
    pub height: u32,
}

/// Backend Vulkan.
pub struct VulkanGpu {
    _entry: Entry,
    instance: Instance,
    /// Guardado para recriar recursos/memória; usado nos marcos seguintes.
    _physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_family: u32,

    surface_loader: Option<ash::khr::surface::Instance>,
    swapchain_loader: Option<ash::khr::swapchain::Device>,
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    swap_images: Vec<vk::Image>,
    swap_views: Vec<vk::ImageView>,

    rt_image: vk::Image,
    rt_memory: vk::DeviceMemory,
    rt_view: vk::ImageView,
    rt_buffer: vk::Buffer,
    rt_buffer_memory: vk::DeviceMemory,
    rt_row_pitch: vk::DeviceSize,
    rt_extent: Extent2D,

    format: vk::Format,

    cmd_pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    image_available: vk::Semaphore,
    render_finished: vk::Semaphore,

    has_surface: bool,
    clear_pending: Option<ClearColor>,
    device_name: String,
    next_id: u32,
}

impl VulkanGpu {
    /// Cria e inicializa o backend.
    pub fn new(config: VulkanConfig) -> EmuResult<Self> {
        // SAFETY: carregar o loader Vulkan é seguro; só falha se ausente.
        let entry = unsafe { Entry::load() }
            .map_err(|e| EmuError::Gpu(format!("dlopen libvulkan: {e}")))?;

        let has_surface = !matches!(config.surface, SurfaceKind::Headless);
        let mut instance_exts: Vec<*const std::ffi::c_char> = Vec::new();
        if has_surface {
            instance_exts.push(ash::vk::KHR_SURFACE_NAME.as_ptr());
            if let SurfaceKind::Xlib { .. } = config.surface {
                instance_exts.push(ash::vk::KHR_XLIB_SURFACE_NAME.as_ptr());
            }
            if let SurfaceKind::Android { .. } = config.surface {
                instance_exts.push(ash::vk::KHR_ANDROID_SURFACE_NAME.as_ptr());
            }
        }

        let app_info = vk::ApplicationInfo::default()
            .application_name(c"mdg-emu")
            .application_version(vk::make_api_version(0, 0, 1, 0))
            .engine_name(c"emu-gpu")
            .engine_version(vk::make_api_version(0, 0, 1, 0))
            .api_version(vk::make_api_version(0, 1, 1, 0));
        let create_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_extension_names(&instance_exts);
        // SAFETY: create_info válido.
        let instance = unsafe { entry.create_instance(&create_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_instance: {e}")))?;

        // Escolhe o primeiro dispositivo físico com fila gráfica, preferindo GPU.
        // SAFETY: instância válida.
        let physicals = unsafe { instance.enumerate_physical_devices() }
            .map_err(|e| EmuError::Gpu(format!("enumerate_physical_devices: {e}")))?;
        let mut chosen: Option<(vk::PhysicalDevice, u32, String)> = None;
        for pd in &physicals {
            // SAFETY: pd válido.
            let props = unsafe { instance.get_physical_device_properties(*pd) };
            // SAFETY: ponteiro de nome de até 256 bytes terminado em NUL.
            let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            let is_cpu = props.device_type == vk::PhysicalDeviceType::CPU;
            // SAFETY: pd válido.
            let qfams = unsafe { instance.get_physical_device_queue_family_properties(*pd) };
            let qfam = qfams.iter().enumerate().find_map(|(i, q)| {
                q.queue_flags
                    .contains(vk::QueueFlags::GRAPHICS)
                    .then_some(i as u32)
            });
            if let Some(qfam) = qfam {
                if !is_cpu {
                    chosen = Some((*pd, qfam, name));
                    break;
                }
                if chosen.is_none() {
                    chosen = Some((*pd, qfam, name));
                }
            }
        }
        let (physical, queue_family, device_name) = chosen
            .ok_or_else(|| EmuError::Gpu("nenhum dispositivo Vulkan com fila gráfica".into()))?;

        let priorities = [1.0f32];
        let queue_info = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family)
            .queue_priorities(&priorities)];
        let mut device_exts: Vec<*const std::ffi::c_char> = Vec::new();
        if has_surface {
            device_exts.push(ash::vk::KHR_SWAPCHAIN_NAME.as_ptr());
        }
        let device_create = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_info)
            .enabled_extension_names(&device_exts);
        // SAFETY: create_info válido.
        let device = unsafe { instance.create_device(physical, &device_create, None) }
            .map_err(|e| EmuError::Gpu(format!("create_device: {e}")))?;
        // SAFETY: device e família válidos.
        let queue = unsafe { device.get_device_queue(queue_family, 0) };

        let mut surface = vk::SurfaceKHR::null();
        let mut surface_loader = None;
        let mut swapchain_loader = None;
        let mut swapchain = vk::SwapchainKHR::null();
        let mut swap_images = Vec::new();
        let mut swap_views = Vec::new();
        let mut format = vk::Format::B8G8R8A8_UNORM;
        let mut extent = Extent2D {
            width: config.width,
            height: config.height,
        };

        if has_surface {
            let sl = ash::khr::surface::Instance::new(&entry, &instance);
            match config.surface {
                SurfaceKind::Xlib { display, window } => {
                    let xlib = ash::khr::xlib_surface::Instance::new(&entry, &instance);
                    let ci = vk::XlibSurfaceCreateInfoKHR::default()
                        .dpy(display as *mut _)
                        .window(window as vk::Window);
                    // SAFETY: display/window do X11 válidos.
                    surface = unsafe { xlib.create_xlib_surface(&ci, None) }
                        .map_err(|e| EmuError::Gpu(format!("create_xlib_surface: {e}")))?;
                }
                SurfaceKind::Android { window } => {
                    #[cfg(target_os = "android")]
                    {
                        let android = ash::khr::android_surface::Instance::new(&entry, &instance);
                        let ci = vk::AndroidSurfaceCreateInfoKHR::default()
                            .window(window as *mut _);
                        // SAFETY: `ANativeWindow*` válido.
                        surface = unsafe { android.create_android_surface(&ci, None) }
                            .map_err(|e| EmuError::Gpu(format!("create_android_surface: {e}")))?;
                    }
                    #[cfg(not(target_os = "android"))]
                    {
                        let _ = window;
                        return Err(EmuError::Gpu(
                            "superfície Android só no alvo Android".into(),
                        ));
                    }
                }
                SurfaceKind::Headless => unreachable!(),
            }
            // SAFETY: superfície e physical válidos.
            let formats = unsafe { sl.get_physical_device_surface_formats(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_formats: {e}")))?;
            if let Some(f) = formats.iter().find(|f| {
                f.format == vk::Format::B8G8R8A8_UNORM
                    && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            }) {
                format = f.format;
            } else if let Some(f) = formats.first() {
                format = f.format;
            }
            // SAFETY: válidos.
            let modes = unsafe { sl.get_physical_device_surface_present_modes(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("present_modes: {e}")))?;
            let present_mode = if modes.contains(&vk::PresentModeKHR::MAILBOX) {
                vk::PresentModeKHR::MAILBOX
            } else {
                vk::PresentModeKHR::FIFO
            };
            // SAFETY: válidos.
            let caps = unsafe { sl.get_physical_device_surface_capabilities(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_caps: {e}")))?;
            extent = choose_extent(&caps, config.width, config.height);

            let swl = ash::khr::swapchain::Device::new(&instance, &device);
            let image_count = (caps.min_image_count + 1).min(3);
            let sc_info = vk::SwapchainCreateInfoKHR::default()
                .surface(surface)
                .min_image_count(image_count)
                .image_format(format)
                .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                .image_extent(vk::Extent2D {
                    width: extent.width,
                    height: extent.height,
                })
                .image_array_layers(1)
                .image_usage(
                    vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                )
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(caps.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(present_mode)
                .clipped(true)
                .old_swapchain(vk::SwapchainKHR::null());
            // SAFETY: sc_info válido.
            swapchain = unsafe { swl.create_swapchain(&sc_info, None) }
                .map_err(|e| EmuError::Gpu(format!("create_swapchain: {e}")))?;
            // SAFETY: swapchain válido.
            swap_images = unsafe { swl.get_swapchain_images(swapchain) }
                .map_err(|e| EmuError::Gpu(format!("get_swapchain_images: {e}")))?;
            for img in &swap_images {
                swap_views.push(create_image_view(
                    &device,
                    *img,
                    format,
                    vk::ImageAspectFlags::COLOR,
                )?);
            }
            surface_loader = Some(sl);
            swapchain_loader = Some(swl);
        }

        let (rt_image, rt_memory) = create_rt_image(
            &instance,
            &device,
            physical,
            vk::Format::B8G8R8A8_UNORM,
            extent,
        )?;
        let rt_view = create_image_view(
            &device,
            rt_image,
            vk::Format::B8G8R8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
        )?;
        // SAFETY: device válido.
        let layout = unsafe {
            device.get_image_subresource_layout(
                rt_image,
                vk::ImageSubresource {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    array_layer: 0,
                },
            )
        };
        let rt_row_pitch = layout.row_pitch;
        let buf_size = rt_row_pitch * extent.height as vk::DeviceSize;
        let (rt_buffer, rt_buffer_memory) =
            create_host_buffer(&instance, &device, physical, buf_size)?;

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: pool_info válido.
        let cmd_pool = unsafe { device.create_command_pool(&pool_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_command_pool: {e}")))?;
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(cmd_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: alloc válido.
        let cmd = unsafe { device.allocate_command_buffers(&alloc) }
            .map_err(|e| EmuError::Gpu(format!("allocate_command_buffers: {e}")))?[0];
        let fi = vk::FenceCreateInfo::default();
        // SAFETY: fi válido.
        let fence = unsafe { device.create_fence(&fi, None) }
            .map_err(|e| EmuError::Gpu(format!("create_fence: {e}")))?;
        let sem_info = vk::SemaphoreCreateInfo::default();
        // SAFETY: sem_info válido.
        let image_available = unsafe { device.create_semaphore(&sem_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_semaphore: {e}")))?;
        // SAFETY: sem_info válido.
        let render_finished = unsafe { device.create_semaphore(&sem_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_semaphore: {e}")))?;

        Ok(Self {
            _entry: entry,
            instance,
            _physical: physical,
            device,
            queue,
            queue_family,
            surface_loader,
            swapchain_loader,
            surface,
            swapchain,
            swap_images,
            swap_views,
            rt_image,
            rt_memory,
            rt_view,
            rt_buffer,
            rt_buffer_memory,
            rt_row_pitch,
            rt_extent: extent,
            format,
            cmd_pool,
            cmd,
            fence,
            image_available,
            render_finished,
            has_surface,
            clear_pending: None,
            device_name,
            next_id: 1,
        })
    }

    /// Limpa a superfície com uma cor e apresenta (ou lê de volta, headless).
    pub fn clear_and_present(&mut self, color: ClearColor) -> EmuResult<()> {
        self.submit(GpuCommand::Clear {
            color,
            depth: None,
            stencil: None,
        })?;
        self.submit(GpuCommand::Present)
    }

    /// Nome do dispositivo escolhido.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Formato do swapchain/alvo.
    pub fn format(&self) -> vk::Format {
        self.format
    }

    /// Extensão do alvo de render.
    pub fn extent(&self) -> Extent2D {
        self.rt_extent
    }

    /// Grava e submete a limpeza de `target`.
    fn record_and_submit_clear(
        &mut self,
        color: ClearColor,
        target: vk::Image,
        to_present: bool,
    ) -> EmuResult<()> {
        let device = &self.device;
        // SAFETY: o buffer de comando foi criado com RESET_COMMAND_BUFFER.
        unsafe {
            device
                .reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(self.cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;

            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1);

            let to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
            device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_dst],
            );

            let clear = vk::ClearColorValue {
                float32: [color.r, color.g, color.b, color.a],
            };
            device.cmd_clear_color_image(
                self.cmd,
                target,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &clear,
                &[range],
            );

            let final_layout = if to_present {
                vk::ImageLayout::PRESENT_SRC_KHR
            } else {
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL
            };
            let to_final = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(final_layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(if to_present {
                    vk::AccessFlags::empty()
                } else {
                    vk::AccessFlags::TRANSFER_READ
                });
            device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::TRANSFER,
                if to_present {
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE
                } else {
                    vk::PipelineStageFlags::TRANSFER
                },
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_final],
            );

            device
                .end_command_buffer(self.cmd)
                .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
        }
        Ok(())
    }

    /// Submete o comando já gravado e espera a fence.
    fn submit_and_wait(&mut self) -> EmuResult<()> {
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: comando gravado; fence válida.
        unsafe {
            device
                .reset_fences(&[self.fence])
                .map_err(|e| EmuError::Gpu(format!("reset_fences: {e}")))?;
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&cmd));
            device
                .queue_submit(self.queue, &[submit], self.fence)
                .map_err(|e| EmuError::Gpu(format!("queue_submit: {e}")))?;
            device
                .wait_for_fences(&[self.fence], true, u64::MAX)
                .map_err(|e| EmuError::Gpu(format!("wait_for_fences: {e}")))?;
        }
        Ok(())
    }
}

impl GpuBackend for VulkanGpu {
    fn init(&mut self) -> EmuResult<String> {
        Ok(self.device_name.clone())
    }

    fn create_texture(&mut self, _desc: TextureDesc) -> EmuResult<GpuResource> {
        let r = GpuResource(self.next_id);
        self.next_id += 1;
        Ok(r)
    }

    fn create_buffer(&mut self, _desc: BufferDesc) -> EmuResult<GpuResource> {
        let r = GpuResource(self.next_id);
        self.next_id += 1;
        Ok(r)
    }

    fn create_pipeline(&mut self, _key: &PipelineKey) -> EmuResult<GpuPipeline> {
        let p = GpuPipeline(self.next_id);
        self.next_id += 1;
        Ok(p)
    }

    fn submit(&mut self, cmd: GpuCommand) -> EmuResult<()> {
        match cmd {
            GpuCommand::Clear { color, .. } => {
                self.clear_pending = Some(color);
                Ok(())
            }
            GpuCommand::Present => {
                let color = self.clear_pending.take().unwrap_or(ClearColor {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                });
                if self.has_surface {
                    // Adquire a imagem (empréstimo curto).
                    let (index, image) = {
                        let swl = self.swapchain_loader.as_ref().unwrap();
                        // SAFETY: swapchain e semáforo válidos.
                        let (index, _sub) = unsafe {
                            swl.acquire_next_image(
                                self.swapchain,
                                u64::MAX,
                                self.image_available,
                                vk::Fence::null(),
                            )
                        }
                        .map_err(|e| EmuError::Gpu(format!("acquire_next_image: {e}")))?;
                        (index, self.swap_images[index as usize])
                    };
                    self.record_and_submit_clear(color, image, true)?;
                    let device = &self.device;
                    let cmd = self.cmd;
                    // SAFETY: objetos válidos.
                    unsafe {
                        device.reset_fences(&[self.fence]).ok();
                        let wait = [self.image_available];
                        let wait_stage = [vk::PipelineStageFlags::TRANSFER];
                        let submit = vk::SubmitInfo::default()
                            .wait_semaphores(&wait)
                            .wait_dst_stage_mask(&wait_stage)
                            .command_buffers(std::slice::from_ref(&cmd))
                            .signal_semaphores(std::slice::from_ref(&self.render_finished));
                        device
                            .queue_submit(self.queue, &[submit], self.fence)
                            .map_err(|e| EmuError::Gpu(format!("queue_submit: {e}")))?;
                        device
                            .wait_for_fences(&[self.fence], true, u64::MAX)
                            .map_err(|e| EmuError::Gpu(format!("wait_for_fences: {e}")))?;
                    }
                    let present = vk::PresentInfoKHR::default()
                        .wait_semaphores(std::slice::from_ref(&self.render_finished))
                        .swapchains(std::slice::from_ref(&self.swapchain))
                        .image_indices(std::slice::from_ref(&index));
                    let swl = self.swapchain_loader.as_ref().unwrap();
                    // SAFETY: swapchain/válidos.
                    unsafe {
                        swl.queue_present(self.queue, &present)
                            .map_err(|e| EmuError::Gpu(format!("queue_present: {e}")))?;
                    }
                } else {
                    let image = self.rt_image;
                    self.record_and_submit_clear(color, image, false)?;
                    self.submit_and_wait()?;
                }
                Ok(())
            }
            GpuCommand::Sync
            | GpuCommand::SetRenderTarget(_)
            | GpuCommand::SetViewport(_)
            | GpuCommand::SetPipeline(_)
            | GpuCommand::UpdateTexture { .. }
            | GpuCommand::UpdateBuffer { .. }
            | GpuCommand::SetBlend { .. }
            | GpuCommand::Draw { .. } => Ok(()),
        }
    }

    fn flush(&mut self) -> EmuResult<()> {
        // SAFETY: device válido.
        unsafe { self.device.device_wait_idle() }
            .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))
    }

    fn resize(&mut self, extent: Extent2D) -> EmuResult<()> {
        self.rt_extent = extent;
        Ok(())
    }

    fn readback(&mut self) -> EmuResult<Vec<u8>> {
        // Garante que a limpeza já terminou antes de copiar.
        self.submit_and_wait()?;
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: objetos válidos.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin: {e}")))?;
            let region = vk::BufferImageCopy::default()
                .buffer_offset(0)
                .buffer_row_length(0)
                .buffer_image_height(0)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                .image_extent(vk::Extent3D {
                    width: self.rt_extent.width,
                    height: self.rt_extent.height,
                    depth: 1,
                });
            device.cmd_copy_image_to_buffer(
                cmd,
                self.rt_image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                self.rt_buffer,
                &[region],
            );
            device
                .end_command_buffer(cmd)
                .map_err(|e| EmuError::Gpu(format!("end: {e}")))?;
            device.reset_fences(&[self.fence]).ok();
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&cmd));
            device
                .queue_submit(self.queue, &[submit], self.fence)
                .map_err(|e| EmuError::Gpu(format!("queue_submit: {e}")))?;
            device
                .wait_for_fences(&[self.fence], true, u64::MAX)
                .map_err(|e| EmuError::Gpu(format!("wait: {e}")))?;

            let size = self.rt_row_pitch * self.rt_extent.height as vk::DeviceSize;
            let ptr = device
                .map_memory(self.rt_buffer_memory, 0, size, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
            let row_bytes = self.rt_extent.width as usize * 4;
            let mut out = Vec::with_capacity(row_bytes * self.rt_extent.height as usize);
            for y in 0..self.rt_extent.height as usize {
                let src = (ptr as *const u8).add(y * self.rt_row_pitch as usize);
                // SAFETY: dentro do buffer mapeado de `size` bytes.
                out.extend_from_slice(std::slice::from_raw_parts(src, row_bytes));
            }
            device.unmap_memory(self.rt_buffer_memory);
            Ok(out)
        }
    }

    fn destroy(&mut self, _res: GpuResource) -> EmuResult<()> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "vulkan"
    }
}

impl Drop for VulkanGpu {
    fn drop(&mut self) {
        // SAFETY: destrói tudo o que foi criado; ignora erros no drop.
        unsafe {
            let _ = self.device.device_wait_idle();
            let _ = self.queue_family;
            self.device.destroy_buffer(self.rt_buffer, None);
            self.device.free_memory(self.rt_buffer_memory, None);
            self.device.destroy_image_view(self.rt_view, None);
            self.device.destroy_image(self.rt_image, None);
            self.device.free_memory(self.rt_memory, None);
            for v in &self.swap_views {
                self.device.destroy_image_view(*v, None);
            }
            if let Some(swl) = &self.swapchain_loader {
                if self.swapchain != vk::SwapchainKHR::null() {
                    swl.destroy_swapchain(self.swapchain, None);
                }
            }
            self.device.destroy_semaphore(self.image_available, None);
            self.device.destroy_semaphore(self.render_finished, None);
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            self.device.destroy_device(None);
            if let Some(sl) = &self.surface_loader {
                if self.surface != vk::SurfaceKHR::null() {
                    sl.destroy_surface(self.surface, None);
                }
            }
            self.instance.destroy_instance(None);
        }
    }
}

fn choose_extent(caps: &vk::SurfaceCapabilitiesKHR, w: u32, h: u32) -> Extent2D {
    if caps.current_extent.width != u32::MAX {
        Extent2D {
            width: caps.current_extent.width,
            height: caps.current_extent.height,
        }
    } else {
        Extent2D {
            width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
            height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
        }
    }
}

fn create_image_view(
    device: &ash::Device,
    image: vk::Image,
    format: vk::Format,
    aspect: vk::ImageAspectFlags,
) -> EmuResult<vk::ImageView> {
    let ci = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(format)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    // SAFETY: ci válido; device válido.
    unsafe { device.create_image_view(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_image_view: {e}")))
}

fn find_memory_type(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    type_bits: u32,
    props: vk::MemoryPropertyFlags,
) -> EmuResult<u32> {
    // SAFETY: physical válido.
    let mem_props = unsafe { instance.get_physical_device_memory_properties(physical) };
    for i in 0..mem_props.memory_type_count {
        let supported = type_bits & (1 << i) != 0;
        let has = mem_props.memory_types[i as usize]
            .property_flags
            .contains(props);
        if supported && has {
            return Ok(i);
        }
    }
    Err(EmuError::Gpu("nenhum tipo de memória adequado".into()))
}

fn create_rt_image(
    instance: &Instance,
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    format: vk::Format,
    extent: Extent2D,
) -> EmuResult<(vk::Image, vk::DeviceMemory)> {
    let ci = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: extent.width,
            height: extent.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::LINEAR)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    // SAFETY: ci válido.
    let image = unsafe { device.create_image(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_image: {e}")))?;
    // SAFETY: image válida.
    let req = unsafe { device.get_image_memory_requirements(image) };
    let mem_type = find_memory_type(
        instance,
        physical,
        req.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(mem_type);
    // SAFETY: alloc válido.
    let memory = unsafe { device.allocate_memory(&alloc, None) }
        .map_err(|e| EmuError::Gpu(format!("allocate_memory: {e}")))?;
    // SAFETY: image e memory válidos.
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|e| EmuError::Gpu(format!("bind_image_memory: {e}")))?;
    Ok((image, memory))
}

fn create_host_buffer(
    instance: &Instance,
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    size: vk::DeviceSize,
) -> EmuResult<(vk::Buffer, vk::DeviceMemory)> {
    let ci = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    // SAFETY: ci válido.
    let buffer = unsafe { device.create_buffer(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_buffer: {e}")))?;
    // SAFETY: buffer válido.
    let req = unsafe { device.get_buffer_memory_requirements(buffer) };
    let mem_type = find_memory_type(
        instance,
        physical,
        req.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(mem_type);
    // SAFETY: alloc válido.
    let memory = unsafe { device.allocate_memory(&alloc, None) }
        .map_err(|e| EmuError::Gpu(format!("allocate_memory: {e}")))?;
    // SAFETY: buffer e memory válidos.
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|e| EmuError::Gpu(format!("bind_buffer_memory: {e}")))?;
    Ok((buffer, memory))
}
