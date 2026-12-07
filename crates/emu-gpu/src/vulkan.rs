//! Backend Vulkan real (Vulkan 1.1 core + WSI), via `ash`.
//!
//! Fluxo atual (M0): criar instância/dispositivo/fila, criar a superfície
//! (`VK_KHR_xlib_surface`) ou operar offscreen, e limpar + apresentar / ler de
//! volta. O pipeline fixo é adicionado nos marcos seguintes; o trait
//! [`GpuBackend`] é o contrato que a camada D3D8 consome.

#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;

use ash::{vk, Entry, Instance};
use emu_api::gpu::{
    BufferDesc, BufferUsage, ClearColor, Extent2D, GpuBackend, GpuCommand, GpuPipeline,
    GpuResource, PipelineKey, Primitive, TextureDesc, Viewport,
};
use emu_api::{EmuError, EmuResult};

use crate::spirv;

/// Um buffer real no device (host-visible, para `UpdateBuffer` copiar).
struct VkBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: vk::DeviceSize,
}

/// Um draw enfileirado entre `BeginScene` e `Present`: o backend só
/// grava o comando no frame do `Present` (ou do `readback`).
struct PendingDraw {
    vb: GpuResource,
    ib: Option<GpuResource>,
    vertex_count: u32,
    first_vertex: u32,
    first_index: u32,
    vertex_offset: i32,
    index_format: u32,
    primitive: Primitive,
    fvf: u32,
    stride: u32,
}

/// FVF do primeiro formato suportado: XYZRHW + DIFFUSE + TEX1
/// (16 + 4 + 8 = 28 bytes por vértice). Outros FVFs são ignorados com
/// contador (ver `draws_skipped_fvf`).
const FVF_XYZRHW_DIFFUSE_TEX1: u32 = 0x144;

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
    physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_family: u32,

    /// Buffers reais (`GpuResource` → `vk::Buffer` + memória).
    buffers: HashMap<GpuResource, VkBuffer>,
    /// Draws enfileirados desde o último `Present`/`readback`.
    pending_draws: Vec<PendingDraw>,
    /// Viewport corrente (`SetViewport`; `None` = alvo inteiro).
    viewport: Option<Viewport>,
    /// Layout atual de `rt_image` (para as barreiras do frame).
    rt_layout: vk::ImageLayout,

    /// Render pass com `loadOp=CLEAR` (frame do `Present`) e com
    /// `loadOp=LOAD` (flush do `readback`, preserva o último frame).
    /// Só diferem no `loadOp`, então pipelines criados contra um valem
    /// para o outro (compatibilidade de render pass não olha `loadOp`).
    render_pass_clear: Option<vk::RenderPass>,
    render_pass_load: Option<vk::RenderPass>,
    /// Framebuffer sobre `rt_view`; recriado quando o extent muda.
    framebuffer: Option<vk::Framebuffer>,
    fb_extent: Option<Extent2D>,
    /// Layout vazio (sem descriptor sets nem push constants).
    pipeline_layout: Option<vk::PipelineLayout>,
    /// Módulo VS (passthrough, independe do extent — a conversão
    /// tela→NDC é feita na CPU; ver `prepara_vertices`).
    vs_module: Option<vk::ShaderModule>,
    fs_module: Option<vk::ShaderModule>,
    /// Arena de vértices pré-transformados (tela→NDC, na CPU): o backend
    /// copia cada draw para cá já em NDC e amarra este buffer, sem mutar
    /// o buffer do jogo. O offset volta a 0 a cada frame (o frame anterior
    /// já foi submetido + esperado, então o reuso é seguro).
    scratch: Option<VkBuffer>,
    scratch_offset: vk::DeviceSize,
    /// Buffers de scratch aposentados por crescimento no meio do frame:
    /// draws já gravados ainda os referenciam, então só são destruídos
    /// no `Drop` (após `device_wait_idle`).
    retired_scratch: Vec<VkBuffer>,
    /// Cache de pipelines: (FVF, topologia, stride) → pipeline.
    pipelines: HashMap<(u32, vk::PrimitiveTopology, u32), vk::Pipeline>,
    /// Draws ignorados por FVF não suportado (só 0x144 por enquanto).
    draws_skipped_fvf: u64,
    skipped_fvf_logged: HashSet<u32>,
    surface_draws_logged: bool,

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
                        let ci =
                            vk::AndroidSurfaceCreateInfoKHR::default().window(window as *mut _);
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

        // O alvo de render precisa ser color attachment: usa tiling LINEAR
        // quando o formato o suporta, senão OPTIMAL (nem todo driver
        // aceita LINEAR como attachment — o caso comum em GPUs reais).
        // SAFETY: physical válido.
        let fmt_props = unsafe {
            instance.get_physical_device_format_properties(physical, vk::Format::B8G8R8A8_UNORM)
        };
        let rt_tiling = if fmt_props
            .linear_tiling_features
            .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT)
        {
            vk::ImageTiling::LINEAR
        } else {
            vk::ImageTiling::OPTIMAL
        };
        let (rt_image, rt_memory) = create_rt_image(
            &instance,
            &device,
            physical,
            vk::Format::B8G8R8A8_UNORM,
            extent,
            rt_tiling,
        )?;
        let rt_view = create_image_view(
            &device,
            rt_image,
            vk::Format::B8G8R8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
        )?;
        // O `readback` copia a imagem para `rt_buffer` com
        // `buffer_row_length=0` (linhas justapostas), então o stride do
        // buffer é sempre `largura * 4` — não o row pitch da imagem
        // (que pode ter padding e, com tiling OPTIMAL, nem é definido).
        let rt_row_pitch = extent.width as vk::DeviceSize * 4;
        let buf_size = rt_row_pitch * extent.height as vk::DeviceSize;
        let (rt_buffer, rt_buffer_memory) = create_host_buffer(
            &instance,
            &device,
            physical,
            buf_size,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;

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
            physical,
            device,
            queue,
            queue_family,
            buffers: HashMap::new(),
            pending_draws: Vec::new(),
            viewport: None,
            rt_layout: vk::ImageLayout::UNDEFINED,
            render_pass_clear: None,
            render_pass_load: None,
            framebuffer: None,
            fb_extent: None,
            pipeline_layout: None,
            vs_module: None,
            fs_module: None,
            scratch: None,
            scratch_offset: 0,
            retired_scratch: Vec::new(),
            pipelines: HashMap::new(),
            draws_skipped_fvf: 0,
            skipped_fvf_logged: HashSet::new(),
            surface_draws_logged: false,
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

    /// Render pass sobre `rt_image` (formato `B8G8R8A8_UNORM`).
    /// `load=false` limpa o anexo (`Present`); `load=true` preserva o
    /// conteúdo (`readback` de um frame em voo). Só o `loadOp` difere —
    /// pipelines criados contra um valem para o outro.
    fn render_pass(&mut self, load: bool) -> EmuResult<vk::RenderPass> {
        let slot = if load {
            &mut self.render_pass_load
        } else {
            &mut self.render_pass_clear
        };
        if let Some(rp) = *slot {
            return Ok(rp);
        }
        let attachment = vk::AttachmentDescription::default()
            .format(vk::Format::B8G8R8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(if load {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::CLEAR
            })
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let color_ref = vk::AttachmentReference::default()
            .attachment(0)
            .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(std::slice::from_ref(&color_ref));
        let dep = vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
        let ci = vk::RenderPassCreateInfo::default()
            .attachments(std::slice::from_ref(&attachment))
            .subpasses(std::slice::from_ref(&subpass))
            .dependencies(std::slice::from_ref(&dep));
        // SAFETY: create_info válido.
        let rp = unsafe { self.device.create_render_pass(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_render_pass: {e}")))?;
        *slot = Some(rp);
        Ok(rp)
    }

    /// Framebuffer sobre `rt_view`, no extent corrente.
    fn framebuffer(&mut self) -> EmuResult<vk::Framebuffer> {
        if let Some(fb) = self.framebuffer {
            if self.fb_extent == Some(self.rt_extent) {
                return Ok(fb);
            }
            // SAFETY: framebuffer válido.
            unsafe { self.device.destroy_framebuffer(fb, None) };
            self.framebuffer = None;
        }
        let render_pass = self.render_pass(false)?;
        let ci = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(std::slice::from_ref(&self.rt_view))
            .width(self.rt_extent.width)
            .height(self.rt_extent.height)
            .layers(1);
        // SAFETY: create_info válido; `rt_view` e extent válidos.
        let fb = unsafe { self.device.create_framebuffer(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_framebuffer: {e}")))?;
        self.framebuffer = Some(fb);
        self.fb_extent = Some(self.rt_extent);
        Ok(fb)
    }

    /// Layout de pipeline vazio (sem descriptor sets nem push constants —
    /// o VS carrega as constantes de escala embutidas por extent).
    fn pipeline_layout(&mut self) -> EmuResult<vk::PipelineLayout> {
        if let Some(l) = self.pipeline_layout {
            return Ok(l);
        }
        let ci = vk::PipelineLayoutCreateInfo::default();
        // SAFETY: create_info válido (vazio).
        let layout = unsafe { self.device.create_pipeline_layout(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_pipeline_layout: {e}")))?;
        self.pipeline_layout = Some(layout);
        Ok(layout)
    }

    /// Módulo do vertex shader passthrough (só load/store; independe do
    /// extent — a conversão tela→NDC é feita na CPU em `prepara_vertices`).
    fn vs_module(&mut self) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self.vs_module {
            return Ok(m);
        }
        let words = spirv::passthrough_vs();
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do VS inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.vs_module = Some(module);
        Ok(module)
    }

    /// Reserva `size` bytes na arena de vértices pré-transformados e
    /// devolve `(buffer, memory, offset)`. Cresce a arena se preciso: o
    /// buffer antigo é aposentado (não destruído — draws já gravados
    /// neste frame ainda o referenciam; vai para `retired_scratch`,
    /// destruído no `Drop` após `device_wait_idle`) e o offset recomeça
    /// em 0 no buffer novo.
    fn scratch_alloc(
        &mut self,
        size: vk::DeviceSize,
    ) -> EmuResult<(vk::Buffer, vk::DeviceMemory, vk::DeviceSize)> {
        let mut offset = self.scratch_offset.next_multiple_of(16);
        let have = self.scratch.as_ref().map(|s| s.size).unwrap_or(0);
        if offset + size > have {
            if let Some(old) = self.scratch.take() {
                self.retired_scratch.push(old);
            }
            let new_size = size.max(64 * 1024 * 1024).next_power_of_two();
            let (buffer, memory) = create_host_buffer(
                &self.instance,
                &self.device,
                self.physical,
                new_size,
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?;
            self.scratch = Some(VkBuffer {
                buffer,
                memory,
                size: new_size,
            });
            offset = 0;
        }
        let s = self.scratch.as_ref().unwrap();
        self.scratch_offset = offset + size;
        Ok((s.buffer, s.memory, offset))
    }

    /// Copia o vertex buffer `src` para a arena de scratch já com as
    /// posições convertidas de espaço de tela para NDC, e devolve
    /// `(buffer, offset)` para amarrar no draw. O buffer do jogo não é
    /// mutado. Só o FVF 0x144 (XYZRHW, stride 28, posição em `offset 0`)
    /// é transformado — o chamador já filtrou outros FVFs. O `w`/`h` são
    /// o extent corrente do alvo (o mesmo que o viewport padrão usa).
    ///
    /// Semântica D3D8 de XYZRHW vs. clip space Vulkan: no D3D, (x, y) já
    /// são coordenadas de tela (usadas direto) e `rhw = 1/w` só serve
    /// para interpolação perspectiva; no Vulkan, `gl_Position` é sempre
    /// dividido por `w` pelo rasterizador. Se o VS repassasse o `rhw`
    /// do jogo (ex.: 0.05 no primeiro vértice do Madagascar), a divisão
    /// explodiria x/y por 20× (fora do clip) e o `z` (ex.: 20.2, em
    /// espaço de vista) também cairia fora de [0, 1] — tudo clipado,
    /// screenshot preto. Por isso o pré-transform força `rhw' = 1.0`
    /// (a divisão vira no-op, preservando a posição de tela) e
    /// `z' = clamp(z * rhw, 0, 1)` (a profundidade NDC, que preserva a
    /// ordem de profundidade; o clamp impede o clip de vértices cujo
    /// `z * rhw` passa de 1.0 por arredondamento).
    fn prepara_vertices(
        &mut self,
        src: &VkBuffer,
        stride: u32,
    ) -> EmuResult<(vk::Buffer, vk::DeviceSize)> {
        let size = src.size;
        let (buffer, memory, offset) = self.scratch_alloc(size)?;
        let w = self.rt_extent.width as f32;
        let h = self.rt_extent.height as f32;
        // SAFETY: buffers host-visible + coerentes; intervalos verificados
        // (a arena tem `offset + size` bytes; `src` tem `size` bytes).
        unsafe {
            let src_ptr = self
                .device
                .map_memory(src.memory, 0, size, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
            let dst_ptr = self
                .device
                .map_memory(memory, offset, size, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
            std::ptr::copy_nonoverlapping(src_ptr as *const u8, dst_ptr as *mut u8, size as usize);
            // Converte cada vértice in loco no scratch: (x, y) de tela
            // para NDC, `rhw` para 1.0 e `z` para profundidade NDC.
            let stride = stride as usize;
            let count = size as usize / stride;
            let base = dst_ptr as *mut u8;
            for i in 0..count {
                let v = base.add(i * stride) as *mut f32;
                let x = v.read();
                let y = v.add(1).read();
                let z = v.add(2).read();
                let rhw = v.add(3).read();
                v.write(x * (2.0 / w) - 1.0);
                v.add(1).write(y * (2.0 / h) - 1.0);
                v.add(2).write((z * rhw).clamp(0.0, 1.0));
                v.add(3).write(1.0);
            }
            self.device.unmap_memory(src.memory);
            self.device.unmap_memory(memory);
        }
        // `scratch_alloc` já avançou `scratch_offset`.
        Ok((buffer, offset))
    }

    /// Módulo do fragment shader (cor difusa; independe do extent).
    fn fs_module(&mut self) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self.fs_module {
            return Ok(m);
        }
        let words = spirv::diffuse_fs();
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do FS inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.fs_module = Some(module);
        Ok(module)
    }

    /// Pipeline para (FVF, topologia, stride), criado sob demanda e
    /// cacheado. Só o FVF 0x144 existe por enquanto; o chamador já
    /// filtra outros FVFs no `submit` (ver `draws_skipped_fvf`).
    fn pipeline_for(
        &mut self,
        fvf: u32,
        primitive: Primitive,
        stride: u32,
    ) -> EmuResult<vk::Pipeline> {
        let topology = primitive_topology(primitive);
        if let Some(p) = self.pipelines.get(&(fvf, topology, stride)) {
            return Ok(*p);
        }
        if fvf != FVF_XYZRHW_DIFFUSE_TEX1 {
            return Err(EmuError::Gpu(format!("FVF {fvf:#06x} sem pipeline")));
        }
        let vs = self.vs_module()?;
        let fs = self.fs_module()?;
        let layout = self.pipeline_layout()?;
        let render_pass = self.render_pass(false)?;
        // Vertex input do FVF 0x144: XYZRHW (vec4 float) + DIFFUSE
        // (B8G8R8A8 — o formato já entrega RGBA na ordem certa) + TEX1
        // (vec2 float, não consumido pelo shader por enquanto).
        let binding = vk::VertexInputBindingDescription::default()
            .binding(0)
            .stride(stride)
            .input_rate(vk::VertexInputRate::VERTEX);
        let attrs = [
            vk::VertexInputAttributeDescription::default()
                .location(0)
                .binding(0)
                .format(vk::Format::R32G32B32A32_SFLOAT)
                .offset(0),
            vk::VertexInputAttributeDescription::default()
                .location(1)
                .binding(0)
                .format(vk::Format::B8G8R8A8_UNORM)
                .offset(16),
            vk::VertexInputAttributeDescription::default()
                .location(2)
                .binding(0)
                .format(vk::Format::R32G32_SFLOAT)
                .offset(20),
        ];
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vs)
                .name(c"main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(fs)
                .name(c"main"),
        ];
        let vi = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(std::slice::from_ref(&binding))
            .vertex_attribute_descriptions(&attrs);
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(topology)
            .primitive_restart_enable(false);
        let vp_state = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        // Sem culling no primeiro frame: a ordem dos vértices em espaço
        // de tela ainda não foi validada contra o padrão D3D.
        let rs = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        // Sem depth buffer por enquanto (sem `CreateDepthStencilSurface`
        // real no HLE); o jogo desenha geometria pré-transformada em
        // ordem de pintor.
        let ds = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(false)
            .depth_write_enable(false);
        let blend_attach = vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(false)
            .color_write_mask(vk::ColorComponentFlags::RGBA);
        let cb = vk::PipelineColorBlendStateCreateInfo::default()
            .attachments(std::slice::from_ref(&blend_attach));
        let dyn_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dyn_state =
            vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyn_states);
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .viewport_state(&vp_state)
            .rasterization_state(&rs)
            .multisample_state(&ms)
            .depth_stencil_state(&ds)
            .color_blend_state(&cb)
            .dynamic_state(&dyn_state)
            .layout(layout)
            .render_pass(render_pass)
            .subpass(0);
        // SAFETY: create_info válido; módulos/layout/render pass válidos.
        let pipelines = unsafe {
            self.device.create_graphics_pipelines(
                vk::PipelineCache::null(),
                std::slice::from_ref(&ci),
                None,
            )
        }
        .map_err(|(_, e)| EmuError::Gpu(format!("create_graphics_pipelines: {e}")))?;
        let pipeline = pipelines[0];
        self.pipelines
            .insert((fvf, topology, stride), pipeline);
        Ok(pipeline)
    }

    /// Copia bytes do guest para um buffer real (memória host-visible).
    fn update_buffer(
        &mut self,
        buffer: GpuResource,
        offset: u64,
        data: &[u8],
    ) -> EmuResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        let Some(vb) = self.buffers.get(&buffer) else {
            return Ok(()); // recurso destruído ou de outro backend; ignora
        };
        let memory = vb.memory;
        let end = offset.saturating_add(data.len() as u64);
        if end > vb.size {
            eprintln!(
                "[vulkan] UpdateBuffer fora do buffer: offset={offset} len={} size={}",
                data.len(),
                vb.size
            );
            return Ok(());
        }
        // SAFETY: memória host-visible + coerente; intervalo verificado.
        unsafe {
            let ptr = self
                .device
                .map_memory(memory, offset, data.len() as u64, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
            self.device.unmap_memory(memory);
        }
        Ok(())
    }

    /// Grava um frame (render pass + draws pendentes) e submete, esperando
    /// a fence. `load=false` limpa o alvo com `clear` (frame do
    /// `Present`); `load=true` preserva o conteúdo (flush do `readback`,
    /// frame em voo). Ao fim, `rt_image` fica em `TRANSFER_SRC_OPTIMAL`
    /// (pronta para o `readback` copiar).
    fn record_and_submit_frame(&mut self, load: bool, clear: ClearColor) -> EmuResult<()> {
        // A arena de scratch é por frame: o frame anterior já foi
        // submetido + esperado, então o reuso é seguro.
        self.scratch_offset = 0;
        let draws = std::mem::take(&mut self.pending_draws);
        // Resolve pipelines e vertex buffers antes de gravar (empréstimo
        // mutável); o registro depois só lê os valores resolvidos.
        // Cada draw tem seu vertex buffer pré-transformado (tela→NDC) na
        // arena de scratch — ver `prepara_vertices`.
        let mut prepared: Vec<(PendingDraw, vk::Pipeline, vk::Buffer, vk::DeviceSize)> =
            Vec::with_capacity(draws.len());
        for d in draws {
            let p = match self.pipeline_for(d.fvf, d.primitive, d.stride) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("[vulkan] draw ignorado: {e}");
                    continue;
                }
            };
            let Some(vb) = self.buffers.get(&d.vb) else {
                continue; // buffer destruído depois do Draw; ignora
            };
            // Copia o buffer para uma variável local: `prepara_vertices`
            // precisa de `&mut self` e não pode rodar com o empréstimo
            // de `self.buffers` ativo.
            let vb_copy = VkBuffer {
                buffer: vb.buffer,
                memory: vb.memory,
                size: vb.size,
            };
            match self.prepara_vertices(&vb_copy, d.stride) {
                Ok((buf, off)) => prepared.push((d, p, buf, off)),
                Err(e) => {
                    eprintln!("[vulkan] draw ignorado: {e}");
                }
            }
        }
        let render_pass = self.render_pass(load)?;
        let framebuffer = self.framebuffer()?;
        let extent = self.rt_extent;
        let old_layout = self.rt_layout;
        let vp = self.viewport.unwrap_or(Viewport {
            x: 0.0,
            y: 0.0,
            width: extent.width as f32,
            height: extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: command buffer com RESET_COMMAND_BUFFER; objetos válidos.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;

            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1);
            let (src_stage, src_access) = if old_layout == vk::ImageLayout::UNDEFINED {
                (
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::AccessFlags::empty(),
                )
            } else {
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                )
            };
            let to_attachment = vk::ImageMemoryBarrier::default()
                .old_layout(old_layout)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.rt_image)
                .subresource_range(range)
                .src_access_mask(src_access)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
            device.cmd_pipeline_barrier(
                cmd,
                src_stage,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_attachment],
            );

            let clear_value = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [clear.r, clear.g, clear.b, clear.a],
                },
            };
            let rp_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffer)
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D {
                        width: extent.width,
                        height: extent.height,
                    },
                })
                .clear_values(std::slice::from_ref(&clear_value));
            device.cmd_begin_render_pass(cmd, &rp_begin, vk::SubpassContents::INLINE);

            let viewport = vk::Viewport {
                x: vp.x,
                y: vp.y,
                width: vp.width,
                height: vp.height,
                min_depth: vp.min_depth,
                max_depth: vp.max_depth,
            };
            device.cmd_set_viewport(cmd, 0, std::slice::from_ref(&viewport));
            let scissor = vk::Rect2D {
                offset: vk::Offset2D {
                    x: vp.x.max(0.0) as i32,
                    y: vp.y.max(0.0) as i32,
                },
                extent: vk::Extent2D {
                    width: (vp.width.max(0.0) as u32).min(extent.width),
                    height: (vp.height.max(0.0) as u32).min(extent.height),
                },
            };
            device.cmd_set_scissor(cmd, 0, std::slice::from_ref(&scissor));

            for (d, pipeline, vb_buf, vb_off) in &prepared {
                device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, *pipeline);
                // O buffer amarrado é o scratch pré-transformado (tela→NDC);
                // `vb_off` é o offset da cópia deste draw na arena.
                device.cmd_bind_vertex_buffers(
                    cmd,
                    0,
                    std::slice::from_ref(vb_buf),
                    std::slice::from_ref(vb_off),
                );
                if let Some(ib_res) = d.ib {
                    let Some(ib) = self.buffers.get(&ib_res) else {
                        continue;
                    };
                    let ty = if d.index_format == 102 {
                        vk::IndexType::UINT32
                    } else {
                        vk::IndexType::UINT16
                    };
                    device.cmd_bind_index_buffer(cmd, ib.buffer, 0, ty);
                    device.cmd_draw_indexed(
                        cmd,
                        d.vertex_count,
                        1,
                        d.first_index,
                        d.vertex_offset,
                        0,
                    );
                } else {
                    device.cmd_draw(cmd, d.vertex_count, 1, d.first_vertex, 0);
                }
            }

            device.cmd_end_render_pass(cmd);

            let to_src = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.rt_image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_src],
            );

            device
                .end_command_buffer(cmd)
                .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
        }
        self.submit_and_wait()?;
        self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        Ok(())
    }
}

/// Mapeia a topologia D3D para a topologia Vulkan.
fn primitive_topology(p: Primitive) -> vk::PrimitiveTopology {
    match p {
        Primitive::PointList => vk::PrimitiveTopology::POINT_LIST,
        Primitive::LineList => vk::PrimitiveTopology::LINE_LIST,
        Primitive::LineStrip => vk::PrimitiveTopology::LINE_STRIP,
        Primitive::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
        Primitive::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
        Primitive::TriangleFan => vk::PrimitiveTopology::TRIANGLE_FAN,
    }
}

/// Cria um módulo de shader a partir de palavras SPIR-V.
fn create_shader_module(device: &ash::Device, words: &[u32]) -> EmuResult<vk::ShaderModule> {
    let ci = vk::ShaderModuleCreateInfo::default().code(words);
    // SAFETY: `words` é SPIR-V válido (verificado por `validate_module`).
    unsafe { device.create_shader_module(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_shader_module: {e}")))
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

    fn create_buffer(&mut self, desc: BufferDesc) -> EmuResult<GpuResource> {
        // Memória host-visible + coerente: `UpdateBuffer` copia direto
        // (llvmpipe e GPUs reais aceitam vertex buffer host-visible).
        let usage = match desc.usage {
            BufferUsage::Vertex => vk::BufferUsageFlags::VERTEX_BUFFER,
            BufferUsage::Index => vk::BufferUsageFlags::INDEX_BUFFER,
            BufferUsage::Constant => vk::BufferUsageFlags::UNIFORM_BUFFER,
        } | vk::BufferUsageFlags::TRANSFER_DST;
        let size = desc.size.max(1);
        let (buffer, memory) = create_host_buffer(
            &self.instance,
            &self.device,
            self.physical,
            size,
            usage,
        )?;
        let r = GpuResource(self.next_id);
        self.next_id += 1;
        self.buffers.insert(r, VkBuffer {
            buffer,
            memory,
            size,
        });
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
                // Um Clear apaga o alvo: draws pendentes de antes dele
                // seriam apagados pelo clear (o HLE sempre limpa a cor).
                if !self.pending_draws.is_empty() {
                    self.pending_draws.clear();
                }
                self.clear_pending = Some(color);
                Ok(())
            }
            GpuCommand::SetViewport(vp) => {
                self.viewport = Some(vp);
                Ok(())
            }
            GpuCommand::UpdateBuffer {
                buffer,
                offset,
                data,
            } => self.update_buffer(buffer, offset, &data),
            GpuCommand::Draw {
                vertex_buffer,
                index_buffer,
                vertex_count,
                first_vertex,
                first_index,
                vertex_offset,
                index_format,
                primitive,
                fvf,
                stride,
            } => {
                // Só o FVF 0x144 (XYZRHW+DIFFUSE+TEX1) tem pipeline; outros
                // FVFs são ignorados com contador (não pintam nada).
                if fvf != FVF_XYZRHW_DIFFUSE_TEX1 {
                    self.draws_skipped_fvf += 1;
                    if self.skipped_fvf_logged.insert(fvf) {
                        eprintln!(
                            "[vulkan] draw ignorado: FVF {fvf:#06x} sem pipeline (só 0x144)"
                        );
                    }
                    return Ok(());
                }
                if vertex_count == 0 {
                    return Ok(());
                }
                self.pending_draws.push(PendingDraw {
                    vb: vertex_buffer,
                    ib: index_buffer,
                    vertex_count,
                    first_vertex,
                    first_index,
                    vertex_offset,
                    index_format,
                    primitive,
                    fvf,
                    stride,
                });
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
                    // Draws com superfície ainda não são renderizados
                    // (só o caminho headless tem render pass); descarta.
                    if !self.pending_draws.is_empty() {
                        if !self.surface_draws_logged {
                            self.surface_draws_logged = true;
                            eprintln!(
                                "[vulkan] draws descartados: Present com superfície ainda não renderiza draws (só headless)"
                            );
                        }
                        self.pending_draws.clear();
                    }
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
                } else if self.pending_draws.is_empty() {
                    // Sem draws: só a limpeza, como antes.
                    let image = self.rt_image;
                    self.record_and_submit_clear(color, image, false)?;
                    self.submit_and_wait()?;
                    self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
                } else {
                    // Frame com draws: render pass + draws, terminando com
                    // o alvo em TRANSFER_SRC_OPTIMAL para o readback.
                    self.record_and_submit_frame(false, color)?;
                }
                Ok(())
            }
            GpuCommand::Sync
            | GpuCommand::SetRenderTarget(_)
            | GpuCommand::SetPipeline(_)
            | GpuCommand::UpdateTexture { .. }
            | GpuCommand::SetBlend { .. } => Ok(()),
        }
    }

    fn flush(&mut self) -> EmuResult<()> {
        // SAFETY: device válido.
        unsafe { self.device.device_wait_idle() }
            .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))
    }

    fn resize(&mut self, extent: Extent2D) -> EmuResult<()> {
        if extent == self.rt_extent {
            return Ok(());
        }
        self.rt_extent = extent;
        // Só o framebuffer depende do extent (recriado sob demanda).
        // VS e pipelines são independentes dele (o VS é só load/store;
        // a escala tela→NDC usa o extent corrente em `prepara_vertices`).
        // `rt_image` não é recriado aqui (limitação pré-existente: o alvo
        // mantém o tamanho do init).
        self.fb_extent = None;
        Ok(())
    }

    fn readback(&mut self) -> EmuResult<Vec<u8>> {
        if !self.pending_draws.is_empty() {
            // Frame em voo (draws depois do último Present, como no fim
            // de um run por orçamento): desenha sobre o último frame
            // apresentado, sem limpar. Se o alvo nunca foi apresentado
            // (UNDEFINED), não há o que preservar — limpa antes.
            let load = self.rt_layout != vk::ImageLayout::UNDEFINED;
            self.record_and_submit_frame(load, ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            })?;
        } else {
            // Garante que a limpeza já terminou antes de copiar.
            self.submit_and_wait()?;
        }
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

    fn destroy(&mut self, res: GpuResource) -> EmuResult<()> {
        if let Some(vb) = self.buffers.remove(&res) {
            // SAFETY: buffer e memória válidos. Draws pendentes que o
            // referenciam são ignorados na gravação do frame.
            unsafe {
                self.device.destroy_buffer(vb.buffer, None);
                self.device.free_memory(vb.memory, None);
            }
        }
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
            for (_, vb) in self.buffers.drain() {
                self.device.destroy_buffer(vb.buffer, None);
                self.device.free_memory(vb.memory, None);
            }
            for (_, p) in self.pipelines.drain() {
                self.device.destroy_pipeline(p, None);
            }
            if let Some(l) = self.pipeline_layout.take() {
                self.device.destroy_pipeline_layout(l, None);
            }
            if let Some(fb) = self.framebuffer.take() {
                self.device.destroy_framebuffer(fb, None);
            }
            if let Some(rp) = self.render_pass_clear.take() {
                self.device.destroy_render_pass(rp, None);
            }
            if let Some(rp) = self.render_pass_load.take() {
                self.device.destroy_render_pass(rp, None);
            }
            if let Some(s) = self.scratch.take() {
                self.device.destroy_buffer(s.buffer, None);
                self.device.free_memory(s.memory, None);
            }
            for s in self.retired_scratch.drain(..) {
                self.device.destroy_buffer(s.buffer, None);
                self.device.free_memory(s.memory, None);
            }
            if let Some(m) = self.vs_module.take() {
                self.device.destroy_shader_module(m, None);
            }
            if let Some(m) = self.fs_module.take() {
                self.device.destroy_shader_module(m, None);
            }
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
    tiling: vk::ImageTiling,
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
        .tiling(tiling)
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
    usage: vk::BufferUsageFlags,
) -> EmuResult<(vk::Buffer, vk::DeviceMemory)> {
    let ci = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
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

#[cfg(test)]
mod tests {
    use super::*;
    use emu_api::gpu::Primitive;

    /// Stride do FVF 0x144 (XYZRHW 16 + DIFFUSE 4 + TEX1 8).
    const FVF_144_STRIDE: u32 = 28;

    /// Desenha um triângulo branco (FVF 0x144) e confere que o readback
    /// tem pixels não-pretos. Só roda com `EMU_TEST_VULKAN=1` — sem
    /// Vulkan na máquina o teste pula em silêncio (o pipeline é validado
    /// de verdade pelos runs do jogo).
    #[test]
    fn draw_triangulo_fvf144_pinta_pixels() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
        })
        .unwrap();
        gpu.init().unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        // Triângulo grande, difuso branco opaco (0xFFFFFFFF), u=v=0.
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes()); // z
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difuso
            data.extend_from_slice(&0.0f32.to_le_bytes()); // u
            data.extend_from_slice(&0.0f32.to_le_bytes()); // v
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "triângulo deveria pintar pixels, só {nonblack} não-pretos"
        );
    }
}
