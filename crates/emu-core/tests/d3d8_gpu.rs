//! Teste de integração: a camada D3D8 do `Machine` conversa com o `GpuBackend`.
//!
//! Usa o backend de GPU **nulo** (sem GPU real) e dispara `Clear`/`Present`
//! como os jogos fazem, verificando que os comandos chegam ao backend.

use std::sync::{Arc, Mutex};

use emu_api::gpu::{
    BufferDesc, Extent2D, GpuBackend, GpuCommand, GpuPipeline, GpuResource, PipelineKey,
    TextureDesc,
};
use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_api::EmuResult;

/// Backend de GPU que **grava** todos os comandos recebidos, para inspeção.
#[derive(Default)]
struct RecordingGpu {
    next: u32,
    commands: Arc<Mutex<Vec<GpuCommand>>>,
    /// Pixels devolvidos por `readback()` (vazio = sem frame, como antes).
    readback_pixels: Vec<u8>,
}

impl RecordingGpu {
    fn new() -> (Self, Arc<Mutex<Vec<GpuCommand>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                next: 1,
                commands: log.clone(),
                readback_pixels: Vec::new(),
            },
            log,
        )
    }

    fn bump(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }
}

impl GpuBackend for RecordingGpu {
    fn init(&mut self) -> EmuResult<String> {
        Ok("recording".into())
    }

    fn create_texture(&mut self, _desc: TextureDesc) -> EmuResult<GpuResource> {
        Ok(GpuResource(self.bump()))
    }

    fn create_buffer(&mut self, _desc: BufferDesc) -> EmuResult<GpuResource> {
        Ok(GpuResource(self.bump()))
    }

    fn create_pipeline(&mut self, _key: &PipelineKey) -> EmuResult<GpuPipeline> {
        Ok(GpuPipeline(self.bump()))
    }

    fn submit(&mut self, cmd: GpuCommand) -> EmuResult<()> {
        self.commands.lock().unwrap().push(cmd);
        Ok(())
    }

    fn flush(&mut self) -> EmuResult<()> {
        Ok(())
    }

    fn resize(&mut self, _extent: Extent2D) -> EmuResult<()> {
        Ok(())
    }

    fn readback(&mut self) -> EmuResult<Vec<u8>> {
        Ok(self.readback_pixels.clone())
    }

    fn destroy(&mut self, _res: GpuResource) -> EmuResult<()> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "recording"
    }
}

/// Registra um bloco de memória gravável para usar como out-param/stack nos
/// testes de draw e devolve o endereço.
fn scratch(m: &mut emu_core::Machine, addr: u32, len: usize) -> u32 {
    m.mem
        .map_region(
            addr,
            len,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    addr
}

/// Cria um vertex buffer pelo slot 23 e devolve `(this, addr_do_conteudo, gpu_id)`.
fn create_vb(m: &mut emu_core::Machine, len: u32, fvf: u32, out: u32) -> (u32, u32, u32) {
    let args: [u32; 8] = [len, 0, fvf, 1, out, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 23, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 5);
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(this, 0, "CreateVertexBuffer deve preencher ppVB");
    let addr = m.com_data(this, 0);
    let gpu_id = m.com_data(this, 3);
    (this, addr, gpu_id)
}

/// Cria um index buffer pelo slot 24.
fn create_ib(m: &mut emu_core::Machine, len: u32, format: u32, out: u32) -> (u32, u32, u32) {
    let args: [u32; 8] = [len, 0, format, 1, out, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 24, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 5);
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(this, 0, "CreateIndexBuffer deve preencher ppIB");
    let addr = m.com_data(this, 0);
    let gpu_id = m.com_data(this, 3);
    (this, addr, gpu_id)
}

#[test]
fn d3d8_clear_chega_no_backend() {
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();

    // Monta a pilha como quem chama `Clear(this, 0, 0, D3DCLEAR_TARGET, cor, 1.0, 0)`.
    // `args[3]` = cor (0xFF3366CC = ARGB azul).
    let stack = 0x3000_0000u32;
    m.mem
        .map_region(
            stack - 0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let color: u32 = 0xFF33_66CC;
    let args: [u32; 8] = [0, 0, 1 /*D3DCLEAR_TARGET*/, color, 0, 0, 0, 0];
    let mut sp = stack;
    for a in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *a).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap(); // retorno
    m.regs.esp = sp;

    // `this` = um objeto COM de device (basta um ponteiro qualquer no ecx).
    let this = 0x1000_0000u32;
    m.regs.ecx = this;

    // Dispara o slot 36 (Clear) canônico do IDirect3DDevice8.
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 36, this, &args).unwrap();
    assert_eq!(ret, 0, "Clear deve retornar D3D_OK");
    assert_eq!(
        n, 6,
        "Clear tem 6 argumentos (Count, pRects, Flags, Color, Z, Stencil)"
    );

    // A cor de limpeza foi registrada e convertida de ARGB para floats.
    let c = m.last_clear.expect("Clear deveria registrar a cor");
    assert!((c.r - 0.2).abs() < 0.01, "r ~ 0x33/255");
    assert!((c.g - 0.4).abs() < 0.02, "g ~ 0x66/255");
    assert!((c.b - 0.8).abs() < 0.01, "b ~ 0xCC/255");
    assert!((c.a - 1.0).abs() < 0.01);

    // Present (slot 15) marca o quadro pendente.
    let (_ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 15, this, &args).unwrap();
    assert!(m.present_pending);

    // O gpu nulo reporta recursos funcionais.
    assert_eq!(m.gpu.as_ref().unwrap().name(), "null");
}

#[test]
fn d3d8_create_texture_slot20_preenche_o_out_param() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    m.mem
        .map_region(
            out,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let args = [0, 0, 0, 0, 21, 1, out, 0];

    let (ret, cleaned) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();

    assert_eq!(ret, 0, "CreateTexture deve retornar D3D_OK");
    assert_eq!(cleaned, 7, "CreateTexture D3D8 recebe sete argumentos");
    assert_ne!(
        m.mem.read_u32(out).unwrap(),
        0,
        "CreateTexture deve preencher ppTexture para o parser RenderWare"
    );
}

#[test]
fn d3d8_get_target_slots32_33_preenchem_superficies() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    m.mem
        .map_region(
            out,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();

    for slot in [32, 33] {
        m.mem.write_u32(out, 0).unwrap();
        let args = [out, 0, 0, 0, 0, 0, 0, 0];
        let (ret, cleaned) =
            emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", slot, 0, &args).unwrap();
        assert_eq!(ret, 0, "slot {slot} deve retornar D3D_OK");
        assert_eq!(cleaned, 1, "slot {slot} recebe um argumento");
        assert_ne!(
            m.mem.read_u32(out).unwrap(),
            0,
            "slot {slot} deve preencher o ponteiro de superfície"
        );
    }
}

#[test]
fn d3d8_texture_renderware_record_tem_superficie_level0() {
    let mut m = emu_core::Machine::new().unwrap();
    let record = 0x3000_0000;
    m.mem
        .map_region(
            record,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem.write_u32(record + 8, 1).unwrap();
    m.mem.write_u32(record + 0x18, 0xff).unwrap();
    let args = [0, 0, 0, 0, 21, 1, record, 0];

    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();

    assert_ne!(m.mem.read_u32(record).unwrap(), 0, "texture");
    assert_ne!(m.mem.read_u32(record + 0x0c).unwrap(), 0, "surface nível 0");
}

#[test]
fn d3d8_surface_lockrect_entrega_buffer_guest() {
    let mut m = emu_core::Machine::new().unwrap();
    let locked = 0x3000_0000;
    m.mem
        .map_region(
            locked,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let surface = m
        .create_com_object(
            "IDirect3DSurface8",
            emu_d3d8::IDIRECT3DSURFACE8,
            vec![64, 64, 0, 0],
        )
        .unwrap();
    let args = [locked, 0, 0, 0, 0, 0, 0, 0];

    let (ret, cleaned) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surface, &args).unwrap();

    assert_eq!(ret, 0);
    assert_eq!(cleaned, 3);
    assert_eq!(m.mem.read_u32(locked).unwrap(), 64 * 4);
    let bits = m.mem.read_u32(locked + 4).unwrap();
    assert_ne!(bits, 0);
    m.mem
        .write_u32(bits + (64 * 64 * 4) - 4, 0xDEAD_BEEF)
        .unwrap();

    emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surface, &args).unwrap();
    assert_eq!(
        m.mem.read_u32(locked + 4).unwrap(),
        bits,
        "LockRect deve reutilizar o buffer e não consumir heap em cada chamada"
    );
    assert_eq!(m.d3d8_lockrect_capacity, 4 * 1024 * 1024);
}

#[test]
fn d3d8_create_vertex_buffer_aloca_buffer_de_guest() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (this, addr, gpu_id) = create_vb(&mut m, 64, 0x112, out);
    assert_ne!(addr, 0, "CreateVertexBuffer deve alocar buffer de guest");
    assert_ne!(gpu_id, 0, "CreateVertexBuffer deve criar recurso de GPU");
    assert_eq!(m.com_data(this, 1), 64, "tamanho em data[1]");
    assert_eq!(m.com_data(this, 2), 0x112, "FVF em data[2]");
    assert_eq!(m.com_data(this, 4), 1, "flag de GPU em data[4]");
}

#[test]
fn d3d8_vertex_buffer_lock_escreve_e_unlock_faz_upload() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);
    let lock_out = scratch(&mut m, 0x3000_1000, 0x1000);

    let (vb, content, gpu_id) = create_vb(&mut m, 16, 0x142, out);

    // Lock(0, 0, &ptr, 0) — devolve o ponteiro do buffer real.
    let args: [u32; 8] = [0, 0, lock_out, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 11, vb, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 4);
    let ptr = m.mem.read_u32(lock_out).unwrap();
    assert_eq!(ptr, content, "Lock devolve o endereço do buffer de guest");

    // O jogo escreve os vértices (4 floats = 16 bytes).
    for (i, v) in [1.0f32, 2.0, 3.0, 4.0].iter().enumerate() {
        m.mem.write_u32(ptr + i as u32 * 4, v.to_bits()).unwrap();
    }

    // Unlock() — deve emitir UpdateBuffer com os bytes reais.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 12, vb, &[0u32; 8]).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 0);
    let log = log.lock().unwrap();
    let upd = log.iter().find_map(|c| match c {
        GpuCommand::UpdateBuffer { buffer, data, .. } => Some((*buffer, data.clone())),
        _ => None,
    });
    let (buffer, data) = upd.expect("Unlock deve emitir UpdateBuffer");
    assert_eq!(buffer, GpuResource(gpu_id));
    assert_eq!(data.len(), 16);
    assert_eq!(
        f32::from_bits(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
        1.0
    );
}

#[test]
fn d3d8_draw_primitive_apos_set_stream_source_emite_um_draw() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (vb, _content, gpu_id) = create_vb(&mut m, 64, 0x112, out);

    // SetStreamSource(stream=0, pStreamData=vb, stride=32)
    let ss: [u32; 8] = [0, vb, 32, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 83, 0, &ss).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);
    assert_eq!(m.stream_source.unwrap().vb, vb);

    // DrawPrimitive(TRIANGLELIST=4, startVertex=3, primCount=2) -> 6 vértices
    let dp: [u32; 8] = [4, 3, 2, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &dp).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);

    let log = log.lock().unwrap();
    let draws: Vec<_> = log
        .iter()
        .filter_map(|c| match c {
            GpuCommand::Draw {
                vertex_buffer,
                index_buffer,
                texture,
                vertex_count,
                first_vertex,
                first_index,
                vertex_offset,
                index_format,
                primitive,
                fvf,
                stride,
                transform,
                world_view,
                texcoord_index,
                local_viewer,
                sampler_state,
                ..
            } => Some((
                *vertex_buffer,
                *index_buffer,
                *texture,
                *vertex_count,
                *first_vertex,
                *first_index,
                *vertex_offset,
                *index_format,
                *primitive,
                *fvf,
                *stride,
                *transform,
                *world_view,
                *texcoord_index,
                *local_viewer,
                *sampler_state,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(draws.len(), 1, "exatamente um GpuCommand::Draw");
    let (
        v,
        idx,
        texture,
        count,
        start,
        first_index,
        vertex_offset,
        index_format,
        prim,
        fvf,
        stride,
        transform,
        world_view,
        texcoord_index,
        local_viewer,
        sampler_state,
    ) = draws[0];
    assert_eq!(v, GpuResource(gpu_id));
    assert_eq!(idx, None);
    assert_eq!(texture, None, "sem SetTexture, nenhum texel ligado");
    assert_eq!(count, 6, "2 triângulos = 6 vértices");
    assert_eq!(start, 3);
    assert_eq!(first_index, 0);
    assert_eq!(vertex_offset, 0);
    assert_eq!(index_format, 0);
    assert_eq!(prim, emu_api::gpu::Primitive::TriangleList);
    assert_eq!(fvf, 0x112, "FVF do CreateVertexBuffer");
    assert_eq!(stride, 32, "stride do SetStreamSource");
    // 0x112 (XYZ+NORMAL+TEX1) é 3D, não pré-transformado: leva a matriz
    // combinada. Sem matrizes setadas na máquina de teste, é a identidade.
    // (racefix3: antes o 0x112 não estava na lista de transform e o teste
    // esperava None — esse era o bug que deixava o mundo do Antz preto.)
    assert_eq!(
        transform,
        Some([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
        "draw 3D (0x112) leva a matriz combinada (identidade sem SetTransform)"
    );
    // Sem `SetTextureStageState(0, TEXCOORDINDEX, ...)`, o TCI é
    // passthrough: sem world_view e com o índice bruto 0.
    assert_eq!(world_view, None);
    assert_eq!(texcoord_index, 0);
    assert!(local_viewer, "D3DRS_LOCALVIEWER default é TRUE");
    assert_eq!(
        sampler_state,
        emu_api::gpu::SAMPLER_STATE_DEFAULT,
        "MAG/MIN POINT + WRAP default"
    );
    assert_eq!(m.counters.draws, 1);
    assert_eq!(m.counters.primitives, 2);
}

#[test]
fn d3d8_draw_primitive_sem_stream_source_nao_emite() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();

    let dp: [u32; 8] = [4, 0, 1, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &dp).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3, "contagem de limpeza não muda");
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, GpuCommand::Draw { .. })),
        "sem SetStreamSource não deve emitir Draw"
    );
    assert_eq!(m.counters.draws, 1, "contador ainda conta a chamada");
}

#[test]
fn d3d8_draw_indexed_primitive_emite_draw_com_index_buffer() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (vb, _vb_addr, vb_gpu) = create_vb(&mut m, 64, 0x112, out);
    let (ib, _ib_addr, ib_gpu) = create_ib(&mut m, 48, 101 /*D3DFMT_INDEX16*/, out + 4);

    let ss: [u32; 8] = [0, vb, 32, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 83, 0, &ss).unwrap();
    // SetIndices(pIndexData=ib, baseVertexIndex=10)
    let si: [u32; 8] = [ib, 10, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 85, 0, &si).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);

    // DrawIndexedPrimitive(type=4, minIndex=0, numVertices=12, startIndex=5, primCount=2)
    let dip: [u32; 8] = [4, 0, 12, 5, 2, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 71, 0, &dip).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 5);

    let log = log.lock().unwrap();
    let draw = log.iter().find_map(|c| match c {
        GpuCommand::Draw {
            vertex_buffer,
            index_buffer,
            texture,
            vertex_count,
            first_vertex,
            first_index,
            vertex_offset,
            index_format,
            primitive,
            fvf,
            stride,
            transform,
            world_view,
            texcoord_index,
            local_viewer,
            sampler_state,
            ..
        } => Some((
            *vertex_buffer,
            *index_buffer,
            *texture,
            *vertex_count,
            *first_vertex,
            *first_index,
            *vertex_offset,
            *index_format,
            *primitive,
            *fvf,
            *stride,
            *transform,
            *world_view,
            *texcoord_index,
            *local_viewer,
            *sampler_state,
        )),
        _ => None,
    });
    let (
        v,
        idx,
        texture,
        count,
        first_vertex,
        first_index,
        vertex_offset,
        index_format,
        prim,
        fvf,
        stride,
        transform,
        world_view,
        texcoord_index,
        local_viewer,
        sampler_state,
    ) = draw.expect("deve emitir Draw");
    assert_eq!(v, GpuResource(vb_gpu));
    assert_eq!(idx, Some(GpuResource(ib_gpu)));
    assert_eq!(texture, None, "sem SetTexture, nenhum texel ligado");
    // 2 triângulos = 6 índices (a contagem sai de primCount, não de NumVertices).
    assert_eq!(count, 6);
    assert_eq!(first_vertex, 0);
    assert_eq!(first_index, 5, "StartIndex");
    assert_eq!(vertex_offset, 10, "BaseVertexIndex");
    assert_eq!(index_format, 101, "D3DFMT_INDEX16");
    assert_eq!(prim, emu_api::gpu::Primitive::TriangleList);
    assert_eq!(fvf, 0x112, "FVF do CreateVertexBuffer");
    assert_eq!(stride, 32, "stride do SetStreamSource");
    // 0x112 (XYZ+NORMAL+TEX1) é 3D, não pré-transformado: leva a matriz
    // combinada. Sem matrizes setadas na máquina de teste, é a identidade.
    // (racefix3: antes o 0x112 não estava na lista de transform e o teste
    // esperava None — esse era o bug que deixava o mundo do Antz preto.)
    assert_eq!(
        transform,
        Some([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
        "draw 3D (0x112) leva a matriz combinada (identidade sem SetTransform)"
    );
    // Sem TCI setado, o draw não anexa world_view.
    assert_eq!(world_view, None);
    assert_eq!(texcoord_index, 0);
    assert!(local_viewer, "D3DRS_LOCALVIEWER default é TRUE");
    assert_eq!(sampler_state, emu_api::gpu::SAMPLER_STATE_DEFAULT);
}

#[test]
fn d3d8_draw_breakdown_conta_slots_descartes_e_submits() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // Slot 70 sem stream source: conta o draw e descarta por falta de stream.
    let dp: [u32; 8] = [4, 0, 1, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &dp).unwrap();
    assert_eq!(m.counters.draw_slot70, 1);
    assert_eq!(m.counters.draw_emit, 1);
    assert_eq!(m.counters.draw_drop_no_stream, 1);
    assert_eq!(m.counters.draw_submits, 0);

    // Slots UP (72/73) contam, mas não passam por `emit_draw`.
    let up: [u32; 8] = [4, 1, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &up).unwrap();
    let upi: [u32; 8] = [4, 0, 1, 1, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 73, 0, &upi).unwrap();
    assert_eq!(m.counters.draw_slot72, 1);
    assert_eq!(m.counters.draw_slot73, 1);
    assert_eq!(m.counters.draw_emit, 1, "UP não passa por emit_draw");

    // Stream source com vb real; tipo de primitiva inválido (0).
    let (vb, vb_addr, _gpu_id) = create_vb(&mut m, 64, 0x112, out);
    let ss: [u32; 8] = [0, vb, 32, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 83, 0, &ss).unwrap();
    let bad: [u32; 8] = [0, 0, 1, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &bad).unwrap();
    assert_eq!(m.counters.draw_drop_bad_prim, 1);

    // Escreve um vértice não-zero no buffer do guest e desenha de verdade.
    m.mem.write_u32(vb_addr, 0x3f80_0000).unwrap(); // 1.0f
    let good: [u32; 8] = [4, 0, 1, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &good).unwrap();
    assert_eq!(m.counters.draw_submits, 1);
    assert_eq!(m.counters.draw_first_vb_nonzero, 1);
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .any(|c| matches!(c, GpuCommand::Draw { .. })));

    // Unlock faz upload (UpdateBuffer) e conta.
    emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 12, vb, &[0u32; 8]).unwrap();
    assert_eq!(m.counters.draw_update_buf, 1);

    assert_eq!(m.counters.draws, 5);
    assert_eq!(m.counters.draw_slot70, 3);
    assert_eq!(m.counters.draw_emit, 3);
}

#[test]
fn d3d8_create_additional_swap_chain_preenche_out_e_present_conta_frame() {
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // CreateAdditionalSwapChain(pParams, ppSwapChain) — 2 args, out em args[1].
    // Antes o slot devolvia S_OK sem escrever *ppSwapChain (o jogo então
    // chamaria GetBackBuffer num ponteiro nulo quando 0x4e8c90 rodasse).
    let device = 0x1000_0000u32;
    let args: [u32; 8] = [0, out, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 13, device, &args).unwrap();
    assert_eq!(ret, 0, "CreateAdditionalSwapChain deve retornar D3D_OK");
    assert_eq!(n, 2, "CreateAdditionalSwapChain recebe dois argumentos");
    let chain = m.mem.read_u32(out).unwrap();
    assert_ne!(
        chain, 0,
        "CreateAdditionalSwapChain deve preencher ppSwapChain"
    );
    assert_eq!(m.com_kind(chain).as_deref(), Some("IDirect3DSwapChain8"));
    assert_eq!(m.com_data(chain, 0), device, "data[0] guarda o device");

    // GetBackBuffer(0, 0, &surface) — 3 args, out em args[2].
    let out2 = out + 4;
    let gb: [u32; 8] = [0, 0, out2, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSwapChain8", 4, chain, &gb).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);
    let surf = m.mem.read_u32(out2).unwrap();
    assert_ne!(
        surf, 0,
        "GetBackBuffer da swap chain deve devolver uma superfície"
    );
    assert_eq!(m.com_kind(surf).as_deref(), Some("IDirect3DSurface8"));

    // Present(0, 0, 0, 0) na swap chain conta o frame como o Present do device.
    let frames_before = m.frames;
    let present_before = m.counters.present;
    let pr: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSwapChain8", 3, chain, &pr).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 4, "Present da swap chain recebe quatro argumentos");
    assert_eq!(m.frames, frames_before + 1);
    assert_eq!(m.counters.present, present_before + 1);
    assert!(m.present_pending);
}

#[test]
fn d3d8_create_cube_e_volume_texture_preenchem_o_out_param() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // CreateCubeTexture(edge, levels, usage, format, pool, **tex) — out em args[5].
    let args: [u32; 8] = [64, 1, 0, 21, 1, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 22, 0, &args).unwrap();
    assert_eq!(ret, 0, "CreateCubeTexture deve retornar D3D_OK");
    assert_eq!(n, 6, "CreateCubeTexture recebe seis argumentos");
    let cube = m.mem.read_u32(out).unwrap();
    assert_ne!(cube, 0, "CreateCubeTexture deve preencher ppCubeTexture");
    assert_eq!(m.com_kind(cube).as_deref(), Some("IDirect3DCubeTexture8"));

    // GetCubeMapSurface(face, level, **surface) — slot 15 na vtable real
    // (19 entradas; o slot 12 era da vtable antiga, errada) — 3 args,
    // out em args[2].
    let out2 = out + 4;
    let gcm: [u32; 8] = [0, 0, out2, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &gcm).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3, "GetCubeMapSurface recebe três argumentos");
    assert_ne!(
        m.mem.read_u32(out2).unwrap(),
        0,
        "GetCubeMapSurface deve devolver uma superfície"
    );

    // CreateVolumeTexture(w, h, depth, levels, usage, format, pool, **tex) — out em args[7].
    let args: [u32; 8] = [64, 64, 16, 1, 0, 21, 1, out];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 21, 0, &args).unwrap();
    assert_eq!(ret, 0, "CreateVolumeTexture deve retornar D3D_OK");
    assert_eq!(n, 8, "CreateVolumeTexture recebe oito argumentos");
    let vol = m.mem.read_u32(out).unwrap();
    assert_ne!(vol, 0, "CreateVolumeTexture deve preencher ppVolumeTexture");
    assert_eq!(m.com_kind(vol).as_deref(), Some("IDirect3DVolumeTexture8"));

    // GetVolumeLevel(level, **volume) — slot 15 na vtable real (19
    // entradas) — 2 args, out em args[1].
    let gvl: [u32; 8] = [0, out2, 0, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 15, vol, &gvl).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2, "GetVolumeLevel recebe dois argumentos");
    assert_ne!(
        m.mem.read_u32(out2).unwrap(),
        0,
        "GetVolumeLevel deve devolver um objeto"
    );
}

#[test]
fn d3d8_set_indices_get_indices_roundtrip_e_limpa() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();
    let (ib, _addr, _gpu_id) = create_ib(&mut m, 48, 101, out);

    let si: [u32; 8] = [ib, 7, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 85, 0, &si).unwrap();

    let gi: [u32; 8] = [out, out + 4, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 86, 0, &gi).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    assert_eq!(m.mem.read_u32(out).unwrap(), ib);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 7);

    // SetIndices(NULL, 0) desliga.
    let off: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 85, 0, &off).unwrap();
    assert!(m.index_buffer.is_none());
}

/// Cria uma textura pelo slot 20 e devolve `(this, gpu_id)`.
/// `fmt` é o `D3DFMT` (21 = `A8R8G8B8`, 22 = `X8R8G8B8`).
fn create_texture(
    m: &mut emu_core::Machine,
    w: u32,
    h: u32,
    levels: u32,
    fmt: u32,
    out: u32,
) -> (u32, u32) {
    let args: [u32; 8] = [w, h, levels, 0, fmt, 0, out, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 20, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 7);
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(this, 0, "CreateTexture deve preencher ppTexture");
    let gpu_id = m.com_data(this, 4);
    assert_ne!(gpu_id, 0, "CreateTexture deve criar o recurso no backend");
    (this, gpu_id)
}

#[test]
fn d3d8_create_texture_cria_recurso_gpu_e_guarda_dims() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (tex, gpu_id) = create_texture(&mut m, 64, 64, 1, 21, out);
    assert_eq!(gpu_id, 1, "primeiro recurso do RecordingGpu");
    assert_eq!(m.com_data(tex, 0), 64, "w");
    assert_eq!(m.com_data(tex, 1), 64, "h");
    assert_eq!(m.com_data(tex, 2), 1, "níveis efetivos");
    assert_eq!(m.com_data(tex, 3), 21, "formato D3D");
    assert_eq!(m.com_data(tex, 5), 1, "tem recurso GPU");
    assert_ne!(m.com_data(tex, 6), 0, "buffer de pixels do guest");
    assert_eq!(m.counters.tex_create, 1);
}

#[test]
fn d3d8_create_texture_levels_zero_vira_cadeia_completa() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // levels=0 = cadeia completa: 64→32→16→8→4→2→1 = 7 níveis.
    let (tex, _gpu_id) = create_texture(&mut m, 64, 64, 0, 21, out);
    assert_eq!(m.com_data(tex, 2), 7, "levels=0 vira a cadeia completa");
    // GetLevelCount (slot 13) devolve a contagem efetiva.
    let args: [u32; 8] = [0; 8];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 13, tex, &args).unwrap();
    assert_eq!(ret, 7);
    assert_eq!(n, 0);
}

#[test]
fn d3d8_set_texture_draw_leva_textura() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (tex, gpu_id) = create_texture(&mut m, 64, 64, 1, 21, out);
    // SetTexture(stage=0, tex)
    let st: [u32; 8] = [0, tex, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 61, 0, &st).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    assert_eq!(m.counters.set_texture_nonnull, 1);

    let (vb, _content, _vb_gpu) = create_vb(&mut m, 64, 0x112, out);
    let ss: [u32; 8] = [0, vb, 32, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 83, 0, &ss).unwrap();
    let dp: [u32; 8] = [4, 0, 1, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, 0, &dp).unwrap();

    let log = log.lock().unwrap();
    let draw = log.iter().find_map(|c| match c {
        GpuCommand::Draw { texture, .. } => Some(*texture),
        _ => None,
    });
    assert_eq!(
        draw,
        Some(Some(GpuResource(gpu_id))),
        "o Draw deve carregar a textura ligada no stage 0"
    );
    assert_eq!(m.counters.draw_tex_bound, 1);
}

#[test]
fn d3d8_surface_lock_unlock_envia_update_texture() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);
    let locked = out + 0x100;
    let surf_out = out + 0x200;

    let (tex, gpu_id) = create_texture(&mut m, 32, 32, 1, 21, out);
    // GetSurfaceLevel(level=0, ppSurface)
    let gsl: [u32; 8] = [0, surf_out, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 15, tex, &gsl).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    let surf = m.mem.read_u32(surf_out).unwrap();
    assert_ne!(surf, 0, "GetSurfaceLevel deve preencher ppSurface");
    assert_eq!(m.counters.tex_get_surface_level, 1);

    // LockRect(pLockedRect, pRect=0, flags=0) -> D3DLOCKED_RECT {pitch, pBits}
    let lr: [u32; 8] = [locked, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surf, &lr).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);
    let pitch = m.mem.read_u32(locked).unwrap();
    let bits = m.mem.read_u32(locked + 4).unwrap();
    assert_eq!(pitch, 32 * 4, "pitch = w × bpp (A8R8G8B8)");
    assert_ne!(bits, 0);
    // Escreve um pixel vermelho (BGRA) no início do buffer.
    m.mem.write_u32(bits, 0x00_00_FF_FF).unwrap();

    // UnlockRect() -> envia os pixels à GPU.
    let ur: [u32; 8] = [0; 8];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 10, surf, &ur).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 0);
    assert_eq!(m.counters.surf_unlockrect, 1);
    assert_eq!(m.counters.tex_uploads, 1, "UnlockRect envia um upload");

    let log = log.lock().unwrap();
    let up = log.iter().find_map(|c| match c {
        GpuCommand::UpdateTexture {
            texture,
            mip,
            offset,
            extent,
            data,
            row_pitch,
            layer,
            offset_z,
            extent_depth,
        } => Some((
            *texture,
            *mip,
            *offset,
            *extent,
            data.clone(),
            *row_pitch,
            *layer,
            *offset_z,
            *extent_depth,
        )),
        _ => None,
    });
    let (t, mip, offset, extent, data, row_pitch, layer, offset_z, extent_depth) =
        up.expect("UnlockRect deve enviar UpdateTexture");
    assert_eq!(t, GpuResource(gpu_id));
    assert_eq!(mip, 0);
    assert_eq!(offset, (0, 0));
    assert_eq!(
        extent,
        Extent2D {
            width: 32,
            height: 32
        }
    );
    assert_eq!(row_pitch, 128);
    assert_eq!(data.len(), 32 * 32 * 4);
    assert_eq!(
        data[0..4],
        [0xFF, 0xFF, 0x00, 0x00],
        "pixel vermelho no início"
    );
    // Superfície 2D: layer 0, fatia z=0, uma só fatia.
    assert_eq!(layer, 0);
    assert_eq!(offset_z, 0);
    assert_eq!(extent_depth, 1);
}

/// Escreve um vértice FVF 0x144 (x, y, z, rhw, diffuse, u, v) no guest.
fn write_vertex_144(
    m: &mut emu_core::Machine,
    addr: u32,
    x: f32,
    y: f32,
    diffuse: u32,
    u: f32,
    v: f32,
) {
    let words = [
        x.to_bits(),
        y.to_bits(),
        0.5f32.to_bits(),
        1.0f32.to_bits(),
        diffuse,
        u.to_bits(),
        v.to_bits(),
    ];
    for (i, w) in words.iter().enumerate() {
        m.mem.write_u32(addr + i as u32 * 4, *w).unwrap();
    }
}

fn up_draws(
    log: &std::sync::MutexGuard<Vec<GpuCommand>>,
) -> Vec<(GpuResource, u32, u32, u32, u32)> {
    log.iter()
        .filter_map(|c| match c {
            GpuCommand::Draw {
                vertex_buffer,
                index_buffer,
                vertex_count,
                fvf,
                stride,
                ..
            } => Some((
                *vertex_buffer,
                index_buffer.map(|r| r.0).unwrap_or(u32::MAX),
                *vertex_count,
                *fvf,
                *stride,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn d3d8_draw_primitive_up_copia_ponteiro_e_emite_draw() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let verts = scratch(&mut m, 0x3000_0000, 0x1000);

    // SetVertexShader(FVF 0x144) — é ele que descreve os vértices do UP.
    let svs: [u32; 8] = [0x144, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 76, 0, &svs).unwrap();
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.current_fvf, 0x144);
    assert_eq!(m.counters.set_vertex_shader, 1);

    // 4 vértices em triangle strip (2 prims): um quad 10x20 -> 30x40.
    write_vertex_144(&mut m, verts, 10.0, 20.0, 0xFFFF_FFFF, 0.0, 1.0);
    write_vertex_144(&mut m, verts + 28, 30.0, 20.0, 0xFFFF_FFFF, 1.0, 1.0);
    write_vertex_144(&mut m, verts + 56, 10.0, 40.0, 0xFFFF_FFFF, 0.0, 0.0);
    write_vertex_144(&mut m, verts + 84, 30.0, 40.0, 0xFFFF_FFFF, 1.0, 0.0);

    // DrawPrimitiveUP(TRIANGLESTRIP=5, primCount=2, pVertexData, stride=28)
    let dp: [u32; 8] = [5, 2, verts, 28, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &dp).unwrap();
    assert_eq!((ret, n), (0, 4));
    assert_eq!(m.counters.draw_slot72, 1);
    assert_eq!(m.counters.draw_up_submitted, 1, "UP submetido ao backend");
    assert_eq!(m.counters.draw_up_no_fvf, 0);
    assert_eq!(m.counters.draw_up_vb_grow, 1, "criou o buffer temporário");

    let log = log.lock().unwrap();
    // UpdateBuffer com os bytes exatos do ponteiro do guest.
    let upd = log.iter().find_map(|c| match c {
        GpuCommand::UpdateBuffer { data, .. } => Some(data.clone()),
        _ => None,
    });
    let data = upd.expect("UP deve emitir UpdateBuffer");
    assert_eq!(data.len(), 4 * 28, "4 vértices × stride 28");
    assert_eq!(f32::from_le_bytes(data[0..4].try_into().unwrap()), 10.0);
    assert_eq!(f32::from_le_bytes(data[28..32].try_into().unwrap()), 30.0);
    // Draw com o FVF do SetVertexShader e o stride da chamada.
    let draws = up_draws(&log);
    assert_eq!(draws.len(), 1, "exatamente um GpuCommand::Draw");
    let (vb, ib, count, fvf, stride) = draws[0];
    assert_ne!(vb.0, 0, "buffer temporário criado no backend");
    assert_eq!(ib, u32::MAX, "sem índice no DrawPrimitiveUP");
    assert_eq!(count, 4, "strip de 2 prims = 4 vértices");
    assert_eq!(fvf, 0x144);
    assert_eq!(stride, 28);
}

#[test]
fn d3d8_draw_primitive_up_sem_fvf_usa_fallback_por_stride() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let verts = scratch(&mut m, 0x3000_0000, 0x1000);
    write_vertex_144(&mut m, verts, 1.0, 2.0, 0xFFFF_FFFF, 0.0, 0.0);
    write_vertex_144(&mut m, verts + 28, 3.0, 2.0, 0xFFFF_FFFF, 1.0, 0.0);
    write_vertex_144(&mut m, verts + 56, 1.0, 4.0, 0xFFFF_FFFF, 0.0, 1.0);

    // Sem SetVertexShader: stride 28 resolve o fallback para 0x144.
    let dp: [u32; 8] = [4, 1, verts, 28, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &dp).unwrap();
    assert_eq!((ret, n), (0, 4));
    assert_eq!(m.counters.draw_up_submitted, 1);
    assert_eq!(m.counters.draw_up_fvf_fallback, 1);
    assert_eq!(up_draws(&log.lock().unwrap()).len(), 1);
}

#[test]
fn d3d8_draw_primitive_up_sem_fvf_e_stride_desconhecido_descarta() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let verts = scratch(&mut m, 0x3000_0000, 0x1000);

    // Sem SetVertexShader e stride 20 (não é 0x144): não há como desenhar.
    let dp: [u32; 8] = [4, 1, verts, 20, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &dp).unwrap();
    assert_eq!((ret, n), (0, 4));
    assert_eq!(m.counters.draw_slot72, 1);
    assert_eq!(m.counters.draw_up_submitted, 0);
    assert_eq!(m.counters.draw_up_no_fvf, 1);
    assert_eq!(up_draws(&log.lock().unwrap()).len(), 0);
}

#[test]
fn d3d8_draw_indexed_primitive_up_copia_indices_e_vertices() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let verts = scratch(&mut m, 0x3000_0000, 0x1000);
    let idx = scratch(&mut m, 0x3000_1000, 0x1000);

    let svs: [u32; 8] = [0x144, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 76, 0, &svs).unwrap();

    for i in 0..4 {
        write_vertex_144(&mut m, verts + i * 28, i as f32, 0.0, 0xFFFF_FFFF, 0.0, 0.0);
    }
    // 2 triângulos, índices 16 bits: (0,1,2) (0,2,3).
    for (i, v) in [0u16, 1, 2, 0, 2, 3].iter().enumerate() {
        m.mem.write_u32(idx + i as u32 * 2, *v as u32).unwrap();
    }

    // DrawIndexedPrimitiveUP(TRIANGLELIST=4, minVertex=0, numVertices=4,
    // primCount=2, pIndexData, INDEX16=101, pVertexData, stride=28)
    let dp: [u32; 8] = [4, 0, 4, 2, idx, 101, verts, 28];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 73, 0, &dp).unwrap();
    assert_eq!((ret, n), (0, 8));
    assert_eq!(m.counters.draw_slot73, 1);
    assert_eq!(m.counters.draw_up_submitted, 1);

    let log = log.lock().unwrap();
    // Dois uploads: vértices (4×28) e índices (6×2).
    let upds: Vec<_> = log
        .iter()
        .filter_map(|c| match c {
            GpuCommand::UpdateBuffer { data, .. } => Some(data.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(upds.len(), 2, "upload de vértices + upload de índices");
    assert_eq!(upds[0].len(), 4 * 28);
    assert_eq!(upds[1].len(), 6 * 2);
    assert_eq!(upds[1][0..2], [0, 0]);
    assert_eq!(upds[1][2..4], [1, 0]);
    let draws: Vec<_> = log
        .iter()
        .filter_map(|c| match c {
            GpuCommand::Draw {
                index_buffer,
                index_format,
                vertex_count,
                first_index,
                vertex_offset,
                ..
            } => Some((
                *index_buffer,
                *index_format,
                *vertex_count,
                *first_index,
                *vertex_offset,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(draws.len(), 1);
    let (ib, fmt, count, first_index, vertex_offset) = draws[0];
    assert!(ib.is_some(), "índice ligado no Draw");
    assert_eq!(fmt, 101, "formato INDEX16");
    assert_eq!(count, 6, "2 triângulos = 6 índices");
    assert_eq!(first_index, 0);
    assert_eq!(vertex_offset, 0, "índices relativos ao pVertexData");
}

/// Escreve uma matriz 4×4 (16 floats) na memória do guest.
fn write_matrix(m: &mut emu_core::Machine, addr: u32, mat: &[f32; 16]) {
    for (i, v) in mat.iter().enumerate() {
        m.mem.write_u32(addr + i as u32 * 4, v.to_bits()).unwrap();
    }
}

/// Compara duas matrizes com tolerância (evita exigir bit a bit nas
/// divisões do orto, ex.: 2/768 não é exato em binário).
fn assert_mat_near(a: [f32; 16], b: [f32; 16]) {
    for i in 0..16 {
        assert!(
            (a[i] - b[i]).abs() < 1e-6,
            "matriz difere no elemento {i}: {} != {}",
            a[i],
            b[i]
        );
    }
}

/// Escreve um vértice FVF 0x102 (XYZ + UV, stride 20) na memória do guest.
fn write_vertex_102(m: &mut emu_core::Machine, addr: u32, x: f32, y: f32, z: f32, u: f32, v: f32) {
    let words = [
        x.to_bits(),
        y.to_bits(),
        z.to_bits(),
        u.to_bits(),
        v.to_bits(),
    ];
    for (i, w) in words.iter().enumerate() {
        m.mem.write_u32(addr + i as u32 * 4, *w).unwrap();
    }
}

/// Extrai `(transform, fvf, stride)` do primeiro `GpuCommand::Draw` do log.
fn draw_transform(
    log: &std::sync::MutexGuard<Vec<GpuCommand>>,
) -> Option<(Option<[f32; 16]>, u32, u32)> {
    log.iter().find_map(|c| match c {
        GpuCommand::Draw {
            transform,
            fvf,
            stride,
            ..
        } => Some((*transform, *fvf, *stride)),
        _ => None,
    })
}

#[test]
fn d3d8_set_transform_guarda_matriz_e_up_102_anexa_transform() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let mat_addr = base + 0x400;
    let verts = base + 0x800;

    // SetVertexShader(FVF 0x102) — vértices não-transformados.
    let svs: [u32; 8] = [0x102, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 76, 0, &svs).unwrap();

    // World = identidade, View = identidade, Projection = escala 2×.
    let ident: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let proj2: [f32; 16] = [
        2.0, 0.0, 0.0, 0.0, //
        0.0, 2.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    write_matrix(&mut m, mat_addr, &ident);
    let st: [u32; 8] = [256, mat_addr, 0, 0, 0, 0, 0, 0]; // WORLD
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, 0, &st).unwrap(),
        (0, 2)
    );
    let st: [u32; 8] = [2, mat_addr, 0, 0, 0, 0, 0, 0]; // VIEW
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, 0, &st).unwrap();
    write_matrix(&mut m, mat_addr, &proj2);
    let st: [u32; 8] = [3, mat_addr, 0, 0, 0, 0, 0, 0]; // PROJECTION
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, 0, &st).unwrap();
    assert_eq!(m.counters.set_transform_world, 1);
    assert_eq!(m.counters.set_transform_view, 1);
    assert_eq!(m.counters.set_transform_projection, 1);
    assert_eq!(m.counters.set_transform_other, 0);

    // 4 vértices em triangle fan (2 prims): um quad.
    for i in 0..4 {
        write_vertex_102(&mut m, verts + i * 20, i as f32 * 10.0, 0.0, 0.0, 0.0, 0.0);
    }
    // DrawPrimitiveUP(TRIANGLEFAN=6, primCount=2, pVertexData, stride=20)
    let dp: [u32; 8] = [6, 2, verts, 20, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &dp).unwrap();
    assert_eq!((ret, n), (0, 4));
    assert_eq!(m.counters.draw_up_submitted, 1, "UP 0x102 submetido");
    assert_eq!(m.counters.draw_up_no_fvf, 0);

    let (transform, fvf, stride) = draw_transform(&log.lock().unwrap()).expect("deve emitir Draw");
    assert_eq!(fvf, 0x102);
    assert_eq!(stride, 20);
    // Combinada = I × I × escala-2 = escala-2.
    assert_mat_near(transform.expect("0x102 leva matriz"), proj2);
}

#[test]
fn d3d8_set_transform_projecao_nao_finita_usa_fallback_orto() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let mat_addr = base + 0x400;
    let verts = base + 0x800;

    let svs: [u32; 8] = [0x102, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 76, 0, &svs).unwrap();

    // A projeção degenerada do jogo: orto de um retângulo 0×0.
    let bad: [f32; 16] = [
        f32::INFINITY,
        0.0,
        0.0,
        0.0,
        0.0,
        f32::INFINITY,
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        f32::NAN,
        f32::NAN,
        -0.0,
        1.0,
    ];
    write_matrix(&mut m, mat_addr, &bad);
    let st: [u32; 8] = [3, mat_addr, 0, 0, 0, 0, 0, 0]; // PROJECTION
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, 0, &st).unwrap();

    for i in 0..4 {
        write_vertex_102(&mut m, verts + i * 20, i as f32 * 10.0, 0.0, 0.0, 0.0, 0.0);
    }
    let dp: [u32; 8] = [6, 2, verts, 20, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 72, 0, &dp).unwrap();
    assert_eq!(m.counters.draw_up_submitted, 1);
    assert_eq!(
        m.counters.transform_fallback, 1,
        "matriz inf/NaN usa o fallback"
    );

    let (transform, fvf, _) = draw_transform(&log.lock().unwrap()).expect("deve emitir Draw");
    assert_eq!(fvf, 0x102);
    // Fallback orto tela→NDC com o viewport default 1024×768:
    // x' = x·(2/1024) − 1, y' = y·(2/768) − 1, z' = z, w' = 1
    // (`D3DXMatrixOrthoOffCenterLH(0, w, 0, h, 0, 1)`, y-para-cima).
    let ortho: [f32; 16] = [
        2.0 / 1024.0,
        0.0,
        0.0,
        0.0,
        0.0,
        2.0 / 768.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        -1.0,
        -1.0,
        0.0,
        1.0,
    ];
    assert_mat_near(transform.expect("0x102 leva matriz"), ortho);
    // Pin de orientação: o v0 do quad fullscreen do jogo (-0.5, 768.5)
    // tem de cair em clip (≈-1, ≈+1) — topo-esquerdo D3D — para que o
    // backend (`-cy/cw`) o leve ao topo-esquerdo Vulkan e a textura
    // saia direita. A matriz antiga (`y' = 1 − y·(2/h)`) punha o v0
    // em clip y ≈ -1 e o frame 3B saía de cabeça para baixo.
    let apply = |m: [f32; 16], x: f32, y: f32, z: f32| -> [f32; 4] {
        [
            x * m[0] + y * m[4] + z * m[8] + m[12],
            x * m[1] + y * m[5] + z * m[9] + m[13],
            x * m[2] + y * m[6] + z * m[10] + m[14],
            x * m[3] + y * m[7] + z * m[11] + m[15],
        ]
    };
    let clip = apply(ortho, -0.5, 768.5, 0.0);
    assert!((clip[0] - -1.0).abs() < 0.01, "v0 em clip x ≈ -1: {clip:?}");
    assert!(
        (clip[1] - 1.0).abs() < 0.01,
        "v0 em clip y ≈ +1 (topo D3D): {clip:?}"
    );
    assert!((clip[3] - 1.0).abs() < 0.01, "v0 em clip w = 1: {clip:?}");
}

#[test]
fn d3d8_set_viewport_guarda_e_get_viewport_devolve() {
    let mut m = emu_core::Machine::new().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let vp_addr = base + 0x400;
    let out_addr = base + 0x800;

    // Default antes de qualquer chamada: alvo inteiro 1024×768.
    assert_eq!(m.viewport, (0, 0, 1024, 768, 0.0, 1.0));

    // D3DVIEWPORT8: X, Y, Width, Height, MinZ, MaxZ.
    let words: [u32; 6] = [10, 20, 640, 480, 0.0f32.to_bits(), 1.0f32.to_bits()];
    for (i, w) in words.iter().enumerate() {
        m.mem.write_u32(vp_addr + i as u32 * 4, *w).unwrap();
    }
    let sv: [u32; 8] = [vp_addr, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 40, 0, &sv).unwrap(),
        (0, 1)
    );
    assert_eq!(m.counters.set_viewport, 1);
    assert_eq!(m.viewport, (10, 20, 640, 480, 0.0, 1.0));

    let gv: [u32; 8] = [out_addr, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 41, 0, &gv).unwrap(),
        (0, 1)
    );
    assert_eq!(m.counters.get_viewport, 1);
    let mut back = [0u32; 6];
    for (i, w) in back.iter_mut().enumerate() {
        *w = m.mem.read_u32(out_addr + i as u32 * 4).unwrap();
    }
    assert_eq!(back, words, "GetViewport devolve o que SetViewport guardou");
}

/// Cria uma volume texture pelo slot 21 e devolve `this`.
/// `fmt` é o `D3DFMT` (21 = `A8R8G8B8`).
fn create_volume_texture(
    m: &mut emu_core::Machine,
    w: u32,
    h: u32,
    depth: u32,
    levels: u32,
    fmt: u32,
    pool: u32,
    out: u32,
) -> u32 {
    // CreateVolumeTexture(w, h, depth, levels, usage, format, pool, **tex).
    let args: [u32; 8] = [w, h, depth, levels, 0, fmt, pool, out];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 21, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 8);
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(
        this, 0,
        "CreateVolumeTexture deve preencher ppVolumeTexture"
    );
    assert_eq!(m.com_kind(this).as_deref(), Some("IDirect3DVolumeTexture8"));
    this
}

const D3DERR_INVALIDCALL: u32 = 0x8876_086C;
const D3DERR_NOTFOUND: u32 = 0x8876_0866;
const D3DERR_MOREDATA: u32 = 0x8876_0867;

#[test]
fn d3d8_volume_texture_guarda_fmt_depth_pool_e_get_level_desc_e_volume_desc() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // 64x64x16, 1 nível, A8R8G8B8 (21), pool MANAGED (1).
    let vol = create_volume_texture(&mut m, 64, 64, 16, 1, 21, 1, out);
    // O bug do `fmt=args[4]` (usage) deixava o formato em 0 e o buffer
    // sem tamanho; agora o formato é o de `args[5]` e a profundidade,
    // o pool e o usage ficam guardados.
    assert_eq!(m.com_data(vol, 3), 21, "formato D3D");
    assert_eq!(m.com_data(vol, 9), 16, "depth guardada");
    assert_eq!(m.com_data(vol, 13), 1, "pool MANAGED");
    assert_eq!(m.com_data(vol, 14), 0, "usage");
    assert_eq!(
        m.com_data(vol, 7),
        64 * 64 * 16 * 4,
        "buffer da cadeia 3D completa"
    );
    assert_ne!(m.com_data(vol, 6), 0, "buffer de pixels do guest");

    // GetType (slot 10) = D3DRTYPE_VOLUMETEXTURE (4), não TEXTURE (3).
    let args: [u32; 8] = [0; 8];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 10, vol, &args).unwrap();
    assert_eq!(ret, 4, "GetType da volume texture");
    assert_eq!(n, 0);

    // GetLevelDesc(0, pDesc) — slot 14 — escreve `D3DVOLUME_DESC`:
    // Format@0, Type@4=4, Size@16, Width@20, Height@24, Depth@28.
    let desc = out + 0x100;
    let gld: [u32; 8] = [0, desc, 0, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 14, vol, &gld).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    assert_eq!(m.mem.read_u32(desc).unwrap(), 21, "D3DVOLUME_DESC.Format");
    assert_eq!(m.mem.read_u32(desc + 4).unwrap(), 4, "D3DVOLUME_DESC.Type");
    assert_eq!(
        m.mem.read_u32(desc + 16).unwrap(),
        64 * 64 * 16 * 4,
        "D3DVOLUME_DESC.Size"
    );
    assert_eq!(m.mem.read_u32(desc + 20).unwrap(), 64, "Width");
    assert_eq!(m.mem.read_u32(desc + 24).unwrap(), 64, "Height");
    assert_eq!(m.mem.read_u32(desc + 28).unwrap(), 16, "Depth");

    // Nível fora da cadeia -> INVALIDCALL; pDesc NULL -> INVALIDCALL.
    let bad_level: [u32; 8] = [1, desc, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 14, vol, &bad_level).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "GetLevelDesc nível inválido");
    let null_desc: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 14, vol, &null_desc).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "GetLevelDesc pDesc NULL");
}

#[test]
fn d3d8_volume_texture_get_volume_level_lockbox_unlockbox() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let vol = create_volume_texture(&mut m, 64, 64, 16, 1, 21, 1, out);
    let bits = m.com_data(vol, 6);

    // GetVolumeLevel(0, **volume) — slot 15 — devolve um IDirect3DVolume8.
    let out2 = out + 4;
    let gvl: [u32; 8] = [0, out2, 0, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 15, vol, &gvl).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    let volume = m.mem.read_u32(out2).unwrap();
    assert_ne!(volume, 0, "GetVolumeLevel deve devolver um volume");
    assert_eq!(
        m.com_kind(volume).as_deref(),
        Some("IDirect3DVolume8"),
        "GetVolumeLevel devolve IDirect3DVolume8 (não Surface8)"
    );
    // GetVolumeLevel fora da cadeia -> INVALIDCALL.
    let bad: [u32; 8] = [1, out2, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 15, vol, &bad).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);

    // GetDesc (slot 8) do volume: `D3DVOLUME_DESC` com Type=2 (VOLUME).
    let desc = out + 0x100;
    let gd: [u32; 8] = [desc, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 8, volume, &gd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 1);
    assert_eq!(m.mem.read_u32(desc).unwrap(), 21, "Format");
    assert_eq!(m.mem.read_u32(desc + 4).unwrap(), 2, "Type = VOLUME");
    assert_eq!(m.mem.read_u32(desc + 20).unwrap(), 64, "Width");
    assert_eq!(m.mem.read_u32(desc + 24).unwrap(), 64, "Height");
    assert_eq!(m.mem.read_u32(desc + 28).unwrap(), 16, "Depth");
    // GetDesc NULL -> INVALIDCALL.
    let gd_null: [u32; 8] = [0; 8];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 8, volume, &gd_null).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);

    // LockBox(pLockedBox, pBox=NULL, flags) — slot 9 — nível inteiro:
    // RowPitch = 64*4, SlicePitch = 64*64*4, pBits = início do nível.
    let locked = out + 0x200;
    let lb: [u32; 8] = [locked, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 9, volume, &lb).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);
    assert_eq!(m.mem.read_u32(locked).unwrap(), 256, "RowPitch");
    assert_eq!(m.mem.read_u32(locked + 4).unwrap(), 16384, "SlicePitch");
    assert_eq!(
        m.mem.read_u32(locked + 8).unwrap(),
        bits,
        "pBits = início do nível"
    );

    // UnlockBox (slot 10) — S_OK.
    let ub: [u32; 8] = [0; 8];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 10, volume, &ub).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 0);

    // LockBox com D3DBOX (Left=8, Top=4, Right=16, Bottom=12, Front=2,
    // Back=4): pBits aponta para o início da caixa
    // (bits + 2*16384 + 4*256 + 8*4); pitches são os do nível inteiro.
    let box_addr = out + 0x300;
    for (i, v) in [8u32, 4, 16, 12, 2, 4].iter().enumerate() {
        m.mem.write_u32(box_addr + i as u32 * 4, *v).unwrap();
    }
    let lb2: [u32; 8] = [locked, box_addr, 0, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 9, volume, &lb2).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(locked).unwrap(), 256, "RowPitch com caixa");
    assert_eq!(
        m.mem.read_u32(locked + 4).unwrap(),
        16384,
        "SlicePitch com caixa"
    );
    assert_eq!(
        m.mem.read_u32(locked + 8).unwrap(),
        bits + 2 * 16384 + 4 * 256 + 8 * 4,
        "pBits = início da caixa"
    );
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 10, volume, &ub).unwrap();
    assert_eq!(ret, 0);

    // LockBox com caixa fora do nível (Right=65 > 64) -> INVALIDCALL.
    m.mem.write_u32(box_addr + 8, 65).unwrap();
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 9, volume, &lb2).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "LockBox caixa fora do nível");
    // LockBox com pLockedBox NULL -> INVALIDCALL.
    let lb_null: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 9, volume, &lb_null).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "LockBox pLockedBox NULL");
}

#[test]
fn d3d8_surface_getdesc_e_private_data_roundtrip() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let (tex, _gpu_id) = create_texture(&mut m, 64, 64, 1, 21, out);
    // GetSurfaceLevel(0, **surface) — slot 15.
    let surf_out = out + 4;
    let gsl: [u32; 8] = [0, surf_out, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 15, tex, &gsl).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 2);
    let surf = m.mem.read_u32(surf_out).unwrap();
    assert_ne!(surf, 0);

    // GetDesc (slot 8): `D3DSURFACE_DESC` — Format@0, Type@4=1 (SURFACE),
    // Width@24, Height@28.
    let desc = out + 0x100;
    let gd: [u32; 8] = [desc, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 8, surf, &gd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 1);
    assert_eq!(m.mem.read_u32(desc).unwrap(), 21, "Format");
    assert_eq!(m.mem.read_u32(desc + 4).unwrap(), 1, "Type = SURFACE");
    assert_eq!(m.mem.read_u32(desc + 24).unwrap(), 64, "Width");
    assert_eq!(m.mem.read_u32(desc + 28).unwrap(), 64, "Height");
    // GetDesc NULL -> INVALIDCALL.
    let gd_null: [u32; 8] = [0; 8];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 8, surf, &gd_null).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);
    // LockRect NULL -> INVALIDCALL.
    let lr_null: [u32; 8] = [0; 8];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surf, &lr_null).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);

    // Private data: GUID de 16 bytes + 4 bytes "ABCD".
    let guid = out + 0x200;
    for (i, v) in [0x1111_2222u32, 0x3333_4444, 0x5555_6666, 0x7777_8888]
        .iter()
        .enumerate()
    {
        m.mem.write_u32(guid + i as u32 * 4, *v).unwrap();
    }
    let data = out + 0x220;
    m.mem.write_u32(data, 0x4443_4241).unwrap(); // "ABCD" little-endian
                                                 // SetPrivateData(refguid, pData, size, flags) — slot 4.
    let spd: [u32; 8] = [guid, data, 4, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 4, surf, &spd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 4);
    // GetPrivateData(refguid, pData, pSize) — slot 5 — roundtrip.
    let buf = out + 0x240;
    let size_ptr = out + 0x260;
    m.mem.write_u32(size_ptr, 4).unwrap();
    let gpd: [u32; 8] = [guid, buf, size_ptr, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 5, surf, &gpd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 3);
    assert_eq!(m.mem.read_u32(buf).unwrap(), 0x4443_4241, "bytes guardados");
    assert_eq!(m.mem.read_u32(size_ptr).unwrap(), 4, "tamanho devolvido");
    // Buffer pequeno demais -> MOREDATA e o tamanho necessário.
    m.mem.write_u32(size_ptr, 2).unwrap();
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 5, surf, &gpd).unwrap();
    assert_eq!(ret, D3DERR_MOREDATA);
    assert_eq!(m.mem.read_u32(size_ptr).unwrap(), 4, "tamanho necessário");
    // GUID desconhecido -> NOTFOUND.
    let other_guid = out + 0x280;
    m.mem.write_u32(other_guid, 0x9999_9999).unwrap();
    let gpd_other: [u32; 8] = [other_guid, buf, size_ptr, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 5, surf, &gpd_other).unwrap();
    assert_eq!(ret, D3DERR_NOTFOUND);
    // FreePrivateData (slot 6) apaga; o Get seguinte dá NOTFOUND.
    let fpd: [u32; 8] = [guid, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 6, surf, &fpd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 1);
    m.mem.write_u32(size_ptr, 4).unwrap();
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 5, surf, &gpd).unwrap();
    assert_eq!(ret, D3DERR_NOTFOUND, "depois do FreePrivateData");
}

#[test]
fn d3d8_texture_priority_lod_gettype_e_private_data() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // CreateTexture(64, 64, levels=0, usage=0, fmt=21, pool=MANAGED=1, **tex):
    // levels=0 = cadeia completa (7 níveis); pool MANAGED permite prioridade.
    let args: [u32; 8] = [64, 64, 0, 0, 21, 1, out, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 7);
    let tex = m.mem.read_u32(out).unwrap();
    assert_eq!(m.com_data(tex, 2), 7, "cadeia completa");
    assert_eq!(m.com_data(tex, 13), 1, "pool MANAGED guardado");

    // GetType (slot 10) = D3DRTYPE_TEXTURE (3).
    let z: [u32; 8] = [0; 8];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 10, tex, &z).unwrap();
    assert_eq!(ret, 3, "GetType da textura 2D");
    // SetPriority(5) — slot 7 — devolve a prioridade antiga (0);
    // GetPriority (slot 8) devolve 5.
    let sp: [u32; 8] = [5, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 7, tex, &sp).unwrap();
    assert_eq!(ret, 0, "SetPriority devolve a antiga");
    assert_eq!(n, 1);
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 8, tex, &z).unwrap();
    assert_eq!(ret, 5, "GetPriority");
    // SetLOD(3) — slot 11 — devolve o novo LOD; GetLOD (slot 12) = 3.
    let sl: [u32; 8] = [3, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 11, tex, &sl).unwrap();
    assert_eq!(ret, 3, "SetLOD devolve o novo LOD");
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 12, tex, &z).unwrap();
    assert_eq!(ret, 3, "GetLOD");
    // SetLOD(99) limita a levels-1 = 6.
    let sl_big: [u32; 8] = [99, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 11, tex, &sl_big).unwrap();
    assert_eq!(ret, 6, "SetLOD limita a levels-1");
    // GetLevelDesc(0) da textura 2D continua sendo `D3DSURFACE_DESC`
    // (Type=3, Width@24, Height@28).
    let desc = out + 0x100;
    let gld: [u32; 8] = [0, desc, 0, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 14, tex, &gld).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(desc + 4).unwrap(), 3, "Type = TEXTURE");
    assert_eq!(m.mem.read_u32(desc + 24).unwrap(), 64, "Width");
    assert_eq!(m.mem.read_u32(desc + 28).unwrap(), 64, "Height");

    // Private data na textura: mesmo roundtrip da superfície.
    let guid = out + 0x200;
    for (i, v) in [0xAAAA_BBBBu32, 0xCCCC_DDDD, 0xEEEE_FFFF, 0x0123_4567]
        .iter()
        .enumerate()
    {
        m.mem.write_u32(guid + i as u32 * 4, *v).unwrap();
    }
    let data = out + 0x220;
    m.mem.write_u32(data, 0xDEAD_BEEF).unwrap();
    let spd: [u32; 8] = [guid, data, 4, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 4, tex, &spd).unwrap();
    assert_eq!(ret, 0);
    let buf = out + 0x240;
    let size_ptr = out + 0x260;
    m.mem.write_u32(size_ptr, 4).unwrap();
    let gpd: [u32; 8] = [guid, buf, size_ptr, 0, 0, 0, 0, 0];
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 5, tex, &gpd).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(buf).unwrap(), 0xDEAD_BEEF);

    // Cube texture: GetType (slot 10) = D3DRTYPE_CUBETEXTURE (5), e o
    // formato agora vem de `args[3]` (antes lia `args[2]`, o usage).
    let cube_out = out + 0x400;
    let cc: [u32; 8] = [64, 1, 0, 21, 1, cube_out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 22, 0, &cc).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 6);
    let cube = m.mem.read_u32(cube_out).unwrap();
    assert_eq!(m.com_data(cube, 3), 21, "formato do cubo");
    assert_eq!(m.com_data(cube, 13), 1, "pool do cubo");
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 10, cube, &z).unwrap();
    assert_eq!(ret, 5, "GetType do cubo");
}

// ============================================================================
// Testes dos getters / estado por device / shaders / state blocks (Batches A–H)
// ============================================================================
//
// Cada teste cria o seu device via `CreateDevice` (IDirect3D8 slot 15), que
// atribui um ID único ao device (data[13]) — o `DevState` é chaveado por
// esse ID, não pelo endereço, para não colidir entre `Machine`s diferentes
// no mesmo processo (o bump allocator realoca o mesmo endereço).

fn map_mem(m: &mut emu_core::Machine, addr: u32, size: usize) {
    m.mem
        .map_region(
            addr,
            size,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
}

fn create_device(m: &mut emu_core::Machine, out: u32) -> u32 {
    let args: [u32; 8] = [0, 1, 0, 0, 0, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3D8", 15, 0, &args).unwrap();
    assert_eq!(ret, 0, "CreateDevice deve retornar D3D_OK");
    assert_eq!(n, 6, "CreateDevice D3D8 recebe seis argumentos");
    let dev = m.mem.read_u32(out).unwrap();
    assert_ne!(dev, 0, "CreateDevice deve preencher ppDevice");
    dev
}

fn dev_call(m: &mut emu_core::Machine, slot: usize, this: u32, args: &[u32; 8]) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirect3DDevice8", slot, this, args).unwrap()
}

fn write_u32s(m: &mut emu_core::Machine, addr: u32, vals: &[u32]) {
    let mut buf = Vec::with_capacity(vals.len() * 4);
    for v in vals {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    m.mem.write(addr, &buf).unwrap();
}

fn read_u32s(m: &emu_core::Machine, addr: u32, n: usize) -> Vec<u32> {
    let mut buf = vec![0u8; n * 4];
    m.mem.read(addr, &mut buf).unwrap();
    buf.chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn read_cstr(m: &emu_core::Machine, addr: u32, max: usize) -> String {
    let mut buf = vec![0u8; max];
    m.mem.read(addr, &mut buf).unwrap();
    let end = buf.iter().position(|&b| b == 0).unwrap_or(max);
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

#[test]
fn d3d8_get_creation_parameters() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    let (ret, n) = dev_call(&mut m, 9, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(
        read_u32s(&m, out, 4),
        [0, 1, 0, 0],
        "adapter=0, type=1 (HAL), hwnd=0, flags=0"
    );
}

#[test]
fn d3d8_get_device_caps_versao_shader() {
    let mut m = emu_core::Machine::new().unwrap();
    let caps = 0x3000_0000;
    map_mem(&mut m, caps, 0x1000);
    // IDirect3D8::GetDeviceCaps (slot 13).
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 13, 0, &[0, 1, caps, 0, 0, 0, 0, 0])
            .unwrap();
    assert_eq!((ret, n), (0, 3));
    let v = read_u32s(&m, caps, 53);
    assert_eq!(v[0], 1, "DeviceType = HAL");
    assert_eq!(v[3], 0x0008_0000, "Caps2 = CANRENDERWINDOWED");
    assert_eq!(v[22], 4096, "MaxTextureWidth");
    assert_eq!(v[23], 4096, "MaxTextureHeight");
    assert_eq!(v[49], 0x0101, "VertexShaderVersion = VS 1.1");
    assert_eq!(v[50], 0x0104, "PixelShaderVersion = PS 1.4");
    assert_eq!(v[51], 96, "MaxVertexShaderConst");
    assert_eq!(v[52], 0x3f80_0000, "MaxPixelShaderValue = 1.0f");
    // O GetDeviceCaps do device (slot 7) preenche o mesmo struct.
    let dev = create_device(&mut m, caps + 0x800);
    let (ret, n) = dev_call(&mut m, 7, dev, &[caps, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let v = read_u32s(&m, caps, 53);
    assert_eq!(v[49], 0x0101, "device GetDeviceCaps: VS 1.1");
    assert_eq!(v[50], 0x0104, "device GetDeviceCaps: PS 1.4");
}

#[test]
fn d3d8_get_adapter_identifier_descricao_em_512() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 5, 0, &[0, 0, out, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!((ret, n), (0, 3));
    assert_eq!(read_cstr(&m, out, 512), "mdg-emu", "Driver em +0");
    assert_eq!(
        read_cstr(&m, out + 512, 512),
        "mdg-emu Display",
        "Description em +512 (não em +4)"
    );
    assert_eq!(m.mem.read_u32(out + 1032).unwrap(), 0x1002, "VendorId");
    assert_eq!(m.mem.read_u32(out + 1036).unwrap(), 0x0001, "DeviceId");
    assert_eq!(m.mem.read_u32(out + 1044).unwrap(), 1, "Revision");
    assert_eq!(m.mem.read_u32(out + 1064).unwrap(), 1, "WHQLLevel");
}

#[test]
fn d3d8_check_depth_stencil_match_recusa_d32() {
    let mut m = emu_core::Machine::new().unwrap();
    // CheckDepthStencilMatch(adapter, type, adapterfmt, rtf, dsf)
    for (dsf, ok) in [
        (70, true),
        (71, false),
        (73, false),
        (75, true),
        (79, false),
    ] {
        let (ret, n) =
            emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 12, 0, &[0, 1, 22, 22, dsf, 0, 0, 0])
                .unwrap();
        assert_eq!(n, 5);
        if ok {
            assert_eq!(ret, 0, "dsf={dsf} deve ser aceito");
        } else {
            assert_eq!(ret, 0x8876_086A, "dsf={dsf} deve ser NOTAVAILABLE");
        }
    }
}

#[test]
fn d3d8_render_state_roundtrip_e_default() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    // Default D3D8: ZENABLE(7)=1, ZWRITEENABLE(14)=1, CULLMODE(22)=CCW(3).
    for (state, want) in [(7, 1u32), (14, 1), (22, 3)] {
        let (ret, _) = dev_call(&mut m, 51, dev, &[state, out, 0, 0, 0, 0, 0, 0]);
        assert_eq!(ret, 0);
        assert_eq!(
            m.mem.read_u32(out).unwrap(),
            want,
            "default do estado {state}"
        );
    }
    // SetRenderState(22, NONE=1) -> GetRenderState(22) == 1.
    let (ret, n) = dev_call(&mut m, 50, dev, &[22, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let (ret, _) = dev_call(&mut m, 51, dev, &[22, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 1);
    // SRCBLEND(19) default ONE(2).
    let (ret, _) = dev_call(&mut m, 51, dev, &[19, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 2);
}

#[test]
fn d3d8_texture_stage_state_roundtrip_e_default() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    // Defaults D3D8: COLOROP(1)=MODULATE(4), COLORARG1(2)=TEXTURE(2),
    // MAGFILTER(16)=POINT(1), MIPFILTER(18)=NONE(0).
    for (ty, want) in [(1, 4u32), (2, 2), (16, 1), (18, 0)] {
        let (ret, _) = dev_call(&mut m, 62, dev, &[0, ty, out, 0, 0, 0, 0, 0]);
        assert_eq!(ret, 0);
        assert_eq!(m.mem.read_u32(out).unwrap(), want, "default do TSS {ty}");
    }
    let (ret, n) = dev_call(&mut m, 63, dev, &[0, 16, 2, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 3));
    let (ret, _) = dev_call(&mut m, 62, dev, &[0, 16, out, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 2, "MAGFILTER LINEAR");
}

#[test]
fn d3d8_texture_get_set() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    let (ret, _) = dev_call(&mut m, 20, dev, &[4, 4, 1, 0, 21, 1, out + 0x200, 0]);
    assert_eq!(ret, 0);
    let tex = m.mem.read_u32(out + 0x200).unwrap();
    assert_ne!(tex, 0);
    let (ret, n) = dev_call(&mut m, 61, dev, &[0, tex, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let (ret, _) = dev_call(&mut m, 60, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(
        m.mem.read_u32(out).unwrap(),
        tex,
        "GetTexture devolve a textura"
    );
    let (ret, _) = dev_call(&mut m, 60, dev, &[1, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 0, "stage 1 sem textura");
}

#[test]
fn d3d8_gamma_ramp_identidade_e_set() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // Identidade quando nunca setada: entrada i = i*257 por canal.
    let (ret, _) = dev_call(&mut m, 19, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let mut buf = vec![0u8; 8];
    m.mem.read(out, &mut buf).unwrap();
    // A rampa é 768 u16 em ordem (red[0..256], green, blue): red[1] fica
    // nos bytes 2-3.
    let r1 = u16::from_le_bytes([buf[2], buf[3]]);
    assert_eq!(r1, 257, "red[1] = 257");
    // Seta uma rampa constante 0x1234 e lê de volta.
    let mut bytes = vec![0u8; 1536];
    for i in 0..768 {
        bytes[i * 2..i * 2 + 2].copy_from_slice(&0x1234u16.to_le_bytes());
    }
    m.mem.write(out + 0x800, &bytes).unwrap();
    let (ret, n) = dev_call(&mut m, 18, dev, &[0, out + 0x800, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let (ret, _) = dev_call(&mut m, 19, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let back = read_u32s(&m, out, 2);
    assert_eq!(back[0], 0x1234_1234);
}

#[test]
fn d3d8_material_light_clip_roundtrip() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // Material default: Diffuse + Ambient brancos (1.0f), resto zero.
    let (ret, _) = dev_call(&mut m, 43, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let mat = read_u32s(&m, out, 17);
    assert_eq!(mat[0..8], [0x3f80_0000; 8]);
    assert_eq!(mat[8], 0);
    // SetMaterial com Diffuse vermelho.
    let mut vals = [0u32; 17];
    vals[0] = 0x3f80_0000; // diffuse.r = 1.0f
    vals[16] = 0x41a0_0000; // power = 20.0f
    write_u32s(&mut m, out + 0x400, &vals);
    let (ret, n) = dev_call(&mut m, 42, dev, &[out + 0x400, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let (ret, _) = dev_call(&mut m, 43, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let mat = read_u32s(&m, out, 17);
    assert_eq!(mat[0], 0x3f80_0000);
    assert_eq!(mat[16], 0x41a0_0000);
    // Light: GetLight sem SetLight -> INVALIDCALL; depois do SetLight, lê.
    let (ret, n) = dev_call(&mut m, 45, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0x8876_086C, 2));
    let light = [0x3f80_0000u32; 26];
    write_u32s(&mut m, out + 0x400, &light);
    let (ret, _) = dev_call(&mut m, 44, dev, &[0, out + 0x400, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 45, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out, 26), light);
    // LightEnable.
    let (ret, _) = dev_call(&mut m, 46, dev, &[0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 47, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 1);
    // ClipPlane: 4 floats.
    let plane = [0x3f80_0000u32, 0, 0, 0x3f80_0000];
    write_u32s(&mut m, out + 0x400, &plane);
    let (ret, _) = dev_call(&mut m, 48, dev, &[0, out + 0x400, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 49, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out, 4), plane);
}

#[test]
fn d3d8_palette_roundtrip() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    let mut entries = [0u32; 256];
    for (i, e) in entries.iter_mut().enumerate() {
        *e = 0xFF00_0000 | i as u32;
    }
    write_u32s(&mut m, out + 0x400, &entries);
    let (ret, n) = dev_call(&mut m, 66, dev, &[0, out + 0x400, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let (ret, _) = dev_call(&mut m, 67, dev, &[0, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out, 256), entries);
    let (ret, _) = dev_call(&mut m, 68, dev, &[3, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 69, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 3);
}

#[test]
fn d3d8_vertex_shader_declaration_fvf() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // Declaração mínima: STREAM(0), REG(0, FLOAT3 = POSITION), END.
    // STREAMDATA=2 (bits 29-31), FLOAT3=2 (bits 16-19), reg 0.
    let decl = [0x2000_0000u32, 0x4002_0000, 0xFFFF_FFFF];
    write_u32s(&mut m, out + 0x400, &decl);
    let (ret, n) = dev_call(
        &mut m,
        75,
        dev,
        &[out + 0x400, 0, out + 0x800, 0, 0, 0, 0, 0],
    );
    assert_eq!((ret, n), (0, 4));
    let handle = m.mem.read_u32(out + 0x800).unwrap();
    assert_ne!(handle, 0);
    assert_eq!(handle & 1, 1, "handle de VS tem bit 0 setado");
    // SetVertexShader(handle) -> current_fvf = XYZ (0x0002).
    let (ret, _) = dev_call(&mut m, 76, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.current_fvf, 0x0002, "POSITION FLOAT3 -> FVF XYZ");
    let (ret, _) = dev_call(&mut m, 77, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), handle);
    // GetVertexShaderDeclaration: pData NULL -> só o tamanho.
    m.mem.write_u32(out, 0).unwrap();
    let (ret, _) = dev_call(&mut m, 81, dev, &[handle, 0, out, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 12, "3 tokens x 4 bytes");
    // Buffer pequeno -> MOREDATA + tamanho real.
    m.mem.write_u32(out, 8).unwrap();
    let (ret, _) = dev_call(&mut m, 81, dev, &[handle, out + 0xC00, out, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_0867, "D3DERR_MOREDATA");
    assert_eq!(m.mem.read_u32(out).unwrap(), 12);
    // Buffer suficiente -> copia.
    m.mem.write_u32(out, 12).unwrap();
    let (ret, _) = dev_call(&mut m, 81, dev, &[handle, out + 0xC00, out, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out + 0xC00, 3), decl);
    // Constantes de VS: reg 0, 2 vetores.
    let cvals = [0x3f80_0000u32; 8];
    write_u32s(&mut m, out + 0x400, &cvals);
    let (ret, _) = dev_call(&mut m, 79, dev, &[0, out + 0x400, 2, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 80, dev, &[0, out, 2, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out, 8), cvals);
    // DeleteVertexShader: o handle deixa de ser válido.
    let (ret, _) = dev_call(&mut m, 78, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 76, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_086C, "VS deletado -> INVALIDCALL");
}

#[test]
fn d3d8_pixel_shader_roundtrip() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // PS 1.1 mínimo: versão + END.
    let func = [0xFFFF_0101u32, 0x0000_FFFF];
    write_u32s(&mut m, out + 0x400, &func);
    let (ret, n) = dev_call(
        &mut m,
        87,
        dev,
        &[out + 0x400, out + 0x800, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((ret, n), (0, 2));
    let handle = m.mem.read_u32(out + 0x800).unwrap();
    assert_ne!(handle, 0);
    let (ret, _) = dev_call(&mut m, 88, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 89, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), handle);
    // GetPixelShaderFunction: pData NULL -> tamanho.
    m.mem.write_u32(out, 0).unwrap();
    let (ret, _) = dev_call(&mut m, 93, dev, &[handle, 0, out, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 8);
    // Constantes de PS: reg 0, 1 vetor.
    let cvals = [0x3f80_0000u32; 4];
    write_u32s(&mut m, out + 0x400, &cvals);
    let (ret, _) = dev_call(&mut m, 91, dev, &[0, out + 0x400, 1, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 92, dev, &[0, out, 1, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32s(&m, out, 4), cvals);
    // DeletePixelShader.
    let (ret, _) = dev_call(&mut m, 90, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 88, dev, &[handle, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_086C, "PS deletado -> INVALIDCALL");
}

#[test]
fn d3d8_state_block_apply() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // Grava um bloco com ZENABLE(7)=0.
    let (ret, n) = dev_call(&mut m, 52, dev, &[0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 0));
    let (ret, _) = dev_call(&mut m, 50, dev, &[7, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, n) = dev_call(&mut m, 53, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let token = m.mem.read_u32(out).unwrap();
    assert_ne!(token, 0, "EndStateBlock escreve o token");
    // Muda o estado para 1 e aplica o bloco -> volta a 0.
    let (ret, _) = dev_call(&mut m, 50, dev, &[7, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, n) = dev_call(&mut m, 54, dev, &[token, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let (ret, _) = dev_call(&mut m, 51, dev, &[7, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 0);
    // CaptureStateBlock: recaptura com ZENABLE=1.
    let (ret, _) = dev_call(&mut m, 50, dev, &[7, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, n) = dev_call(&mut m, 55, dev, &[token, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let (ret, _) = dev_call(&mut m, 50, dev, &[7, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 54, dev, &[token, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dev_call(&mut m, 51, dev, &[7, out, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), 1, "bloco recapturado com 1");
    // CreateStateBlock captura o estado corrente.
    let (ret, n) = dev_call(&mut m, 57, dev, &[0, out + 0x400, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let token2 = m.mem.read_u32(out + 0x400).unwrap();
    assert_ne!(token2, 0);
    assert_ne!(token2, token);
    // DeleteStateBlock: aplicar o token deletado -> INVALIDCALL.
    let (ret, n) = dev_call(&mut m, 56, dev, &[token, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    let (ret, _) = dev_call(&mut m, 54, dev, &[token, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_086C);
}

#[test]
fn d3d8_buffer_priority_desc() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // CreateVertexBuffer(len=64, usage=0, fvf=0x0002, pool=1).
    let (this, _, _) = create_vb(&mut m, 64, 0x0002, out + 0x200);
    let _ = dev;
    // GetPriority inicial é 0; SetPriority(5) devolve o antigo (0).
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 8, this, &[0; 8]).unwrap();
    assert_eq!((ret, n), (0, 0));
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DVertexBuffer8",
        7,
        this,
        &[5, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 8, this, &[0; 8]).unwrap();
    assert_eq!(ret, 5, "GetPriority devolve 5");
    // PreLoad é no-op (S_OK).
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 9, this, &[0; 8]).unwrap();
    assert_eq!((ret, n), (0, 0));
    // GetType do VB é 6 (D3DRTYPE_VERTEXBUFFER).
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 10, this, &[0; 8]).unwrap();
    assert_eq!(ret, 6);
    // GetDesc: D3DVERTEXBUFFER_DESC (24 bytes): Format=100, Type=6,
    // Usage=0, Pool=1, Size=64, FVF=0x0002.
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DVertexBuffer8",
        13,
        this,
        &[out, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    let desc = read_u32s(&m, out, 6);
    assert_eq!(desc, [100, 6, 0, 1, 64, 0x0002]);
    // GetDesc com out NULL -> INVALIDCALL.
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DVertexBuffer8",
        13,
        this,
        &[0, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0x8876_086C);
}

#[test]
fn d3d8_surface_desc_e_copyrects() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // CreateImageSurface(4, 4, fmt 21 = X8R8G8B8, out).
    let (ret, n) = dev_call(&mut m, 27, dev, &[4, 4, 21, out + 0x200, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 4));
    let src = m.mem.read_u32(out + 0x200).unwrap();
    assert_ne!(src, 0);
    let (ret, _) = dev_call(&mut m, 27, dev, &[4, 4, 21, out + 0x300, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let dst = m.mem.read_u32(out + 0x300).unwrap();
    assert_ne!(dst, 0);
    // GetDesc da origem: Format=21, Type=0, Usage=0, Pool=0, Size=64,
    // MultiSampleType=0, Width=4, Height=4.
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        8,
        src,
        &[out, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    let desc = read_u32s(&m, out, 8);
    assert_eq!(desc[0], 21, "Format");
    assert_eq!(desc[6], 4, "Width");
    assert_eq!(desc[7], 4, "Height");
    // Escreve um padrão nos bits da origem via LockRect.
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        9,
        src,
        &[out + 0x400, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    let pitch = m.mem.read_u32(out + 0x400).unwrap();
    let bits = m.mem.read_u32(out + 0x404).unwrap();
    assert_eq!(pitch, 16, "4 px x 4 bpp");
    assert_ne!(bits, 0);
    let pattern = [0x1122_3344u32; 16];
    write_u32s(&mut m, bits, &pattern);
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 10, src, &[0; 8]).unwrap();
    assert_eq!(ret, 0);
    // CopyRects(src, NULL, 0, dst, NULL) = superfície inteira.
    let (ret, n) = dev_call(&mut m, 28, dev, &[src, 0, 0, dst, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 5));
    // Lê o destino via LockRect e confere o padrão.
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        9,
        dst,
        &[out + 0x400, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    let dbits = m.mem.read_u32(out + 0x404).unwrap();
    assert_eq!(read_u32s(&m, dbits, 16), pattern);
    // CopyRects com formato diferente -> INVALIDCALL.
    let (ret, _) = dev_call(&mut m, 27, dev, &[4, 4, 22, out + 0x500, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let other = m.mem.read_u32(out + 0x500).unwrap();
    let (ret, _) = dev_call(&mut m, 28, dev, &[src, 0, 0, other, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_086C);
}

#[test]
fn d3d8_copyrects_revived_texture() {
    // Textura MANAGED liberada (`Release` com refcount 0) e depois
    // revivida (`AddRef`): o `CopyRects` de volta da superfície
    // temporária tem que preencher a textura — antes do fix virava S_OK
    // sem efeito porque o `Release` invalidava a superfície filha
    // (`data[5] = 0`) e a cópia não revivia os bits. É o caminho de
    // preenchimento dos atlases do quarto do Bob Esponja (as peças
    // grandes 509/542/559 ficavam vazias).
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // CreateTexture(4, 4, 1, 0, 21, 1) = MANAGED A8R8G8B8.
    let (ret, _) = dev_call(&mut m, 20, dev, &[4, 4, 1, 0, 21, 1, out + 0x200, 0]);
    assert_eq!(ret, 0);
    let tex = m.mem.read_u32(out + 0x200).unwrap();
    assert_ne!(tex, 0);
    // GetSurfaceLevel(tex, 0, &surf).
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DTexture8",
        15,
        tex,
        &[0, out + 0x300, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 2));
    let surf = m.mem.read_u32(out + 0x300).unwrap();
    assert_ne!(surf, 0);
    // Textura MANAGED nasce zerada (o `guest_alloc` reutiliza blocos
    // liberados sem zerar — sem o fix, regiões não preenchidas vazam
    // pixels de texturas mortas).
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        9,
        surf,
        &[out + 0x400, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    let bits = m.mem.read_u32(out + 0x404).unwrap();
    assert_ne!(bits, 0);
    assert_eq!(read_u32s(&m, bits, 16), [0u32; 16], "MANAGED nasce zerada");
    // Escreve um padrão na textura (para o buffer revivido ter conteúdo
    // não-zero — sem o zero no `ensure_texture_bits`, o resto do atlas
    // voltaria com esse padrão).
    let pattern = [0x1122_3344u32; 16];
    write_u32s(&mut m, bits, &pattern);
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 10, surf, &[0; 8]).unwrap();
    assert_eq!(ret, 0);
    // Superfície de origem com outro padrão (CreateImageSurface +
    // LockRect).
    let (ret, _) = dev_call(&mut m, 27, dev, &[4, 4, 21, out + 0x500, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let src = m.mem.read_u32(out + 0x500).unwrap();
    assert_ne!(src, 0);
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        9,
        src,
        &[out + 0x400, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    let sbits = m.mem.read_u32(out + 0x404).unwrap();
    let src_pattern = [0xAABB_CCDDu32; 16];
    write_u32s(&mut m, sbits, &src_pattern);
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 10, src, &[0; 8]).unwrap();
    assert_eq!(ret, 0);
    // Release (refcount 0) liberta os bits e invalida a filha; AddRef
    // revive o objeto — o jogo chama métodos em objetos já liberados.
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 2, tex, &[0; 8]).unwrap();
    assert_eq!(ret, 0, "Release devolve o novo refcount");
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 1, tex, &[0; 8]).unwrap();
    assert_eq!(ret, 1, "AddRef revive");
    // CopyRects de só o retângulo (0,0,2,2): o resto do atlas tem que
    // ficar zerado (buffer revivido limpo), não com o padrão antigo.
    write_u32s(&mut m, out + 0x600, &[0, 0, 2, 2]);
    let (ret, n) = dev_call(&mut m, 28, dev, &[src, out + 0x600, 1, surf, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 5));
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DSurface8",
        9,
        surf,
        &[out + 0x400, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    let dbits = m.mem.read_u32(out + 0x404).unwrap();
    assert_eq!(
        read_u32s(&m, dbits, 16),
        [
            0xAABB_CCDD,
            0xAABB_CCDD,
            0,
            0,
            0xAABB_CCDD,
            0xAABB_CCDD,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
        "só o rect copiado; o resto zerado"
    );
}

#[test]
fn d3d8_raster_validate_info() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    let (ret, n) = dev_call(&mut m, 17, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(read_u32s(&m, out, 2), [0, 0], "fora do VBlank, scanline 0");
    let (ret, n) = dev_call(&mut m, 64, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.mem.read_u32(out).unwrap(), 1, "1 passe");
    // GetInfo: zera a struct e devolve S_FALSE (1).
    m.mem.write_u32(out, 0xDEAD_BEEF).unwrap();
    let (ret, n) = dev_call(&mut m, 65, dev, &[2, out, 4, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (1, 3));
    assert_eq!(m.mem.read_u32(out).unwrap(), 0);
    // GetInfo com pData NULL -> INVALIDCALL.
    let (ret, _) = dev_call(&mut m, 65, dev, &[2, 0, 4, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0x8876_086C);
}

#[test]
fn d3d8_texture_mem_diminui() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    // `TEX_MEM_USED` é um estático global do processo — outros testes
    // rodando em paralelo também criam texturas e interferem no delta.
    // A interferência só AUMENTA o delta (nunca diminui), então o mínimo
    // de várias medições é o custo real da textura.
    let mut min_delta = u32::MAX;
    for i in 0..5 {
        let (before, _) = dev_call(&mut m, 4, dev, &[0; 8]);
        // CreateTexture(64, 64, 1, 0, 21, 1) = 16 KB.
        let (ret, _) = dev_call(
            &mut m,
            20,
            dev,
            &[64, 64, 1, 0, 21, 1, out + 0x200 + i * 4, 0],
        );
        assert_eq!(ret, 0);
        let (after, _) = dev_call(&mut m, 4, dev, &[0; 8]);
        min_delta = min_delta.min(before - after);
    }
    assert_eq!(min_delta, 64 * 64 * 4, "16 KB por textura 64x64");
}

#[test]
fn d3d8_render_target_cache() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x2000);
    let dev = create_device(&mut m, out + 0x100);
    // CreateRenderTarget(8, 8, fmt 21) e CreateDepthStencilSurface(8, 8, fmt 75).
    let (ret, n) = dev_call(&mut m, 25, dev, &[8, 8, 21, 0, 0, out + 0x200, 0, 0]);
    assert_eq!((ret, n), (0, 6));
    let rt = m.mem.read_u32(out + 0x200).unwrap();
    assert_ne!(rt, 0);
    let (ret, n) = dev_call(&mut m, 26, dev, &[8, 8, 75, 0, out + 0x300, 0, 0, 0]);
    assert_eq!((ret, n), (0, 5));
    let ds = m.mem.read_u32(out + 0x300).unwrap();
    assert_ne!(ds, 0);
    // SetRenderTarget(rt, ds) -> GetRenderTarget/GetDepthStencilSurface
    // devolvem os mesmos objetos.
    let (ret, n) = dev_call(&mut m, 31, dev, &[rt, ds, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    let (ret, _) = dev_call(&mut m, 32, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), rt);
    let (ret, _) = dev_call(&mut m, 33, dev, &[out, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(out).unwrap(), ds);
}

#[test]
fn d3d8_create_device_syncs_display_to_backbuffer() {
    // Antz Video=6: o device nasce com back buffer 1280x1024 e o
    // `display` (que o `GetClientRect` devolve) tem que acompanhar —
    // senão o RenderWare recusa o raster da câmera 1280x1024
    // (fault 0x4364fd, "CAMERA ERROR: resizing camera").
    let mut m = emu_core::Machine::new().unwrap();
    assert_eq!(m.display_size(), (1024, 768), "display default");
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    // Present params: 1280x1024, fmt 22, windowed=1.
    let params = out + 0x200;
    write_u32s(
        &mut m,
        params,
        &[1280, 1024, 22, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0],
    );
    let args: [u32; 8] = [0, 1, 0, 0, params, out + 0x100, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 15, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 6));
    assert_eq!(
        m.display_size(),
        (1280, 1024),
        "display acompanha o back buffer do device"
    );
    // A swap chain implícita também é 1280x1024.
    let dev = m.mem.read_u32(out + 0x100).unwrap();
    let chain = m.com_data(dev, 1);
    assert_eq!(
        (m.com_data(chain, 1), m.com_data(chain, 2)),
        (1280, 1024),
        "swap chain implícita herda o back buffer"
    );
}

#[test]
fn d3d8_create_device_null_params_keeps_display() {
    // Params NULL => back buffer = display atual; o resize é no-op.
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let _dev = create_device(&mut m, out + 0x100);
    assert_eq!(m.display_size(), (1024, 768));
}

#[test]
fn d3d8_reset_syncs_display_to_backbuffer() {
    // O Reset recria o back buffer com os novos params; o display
    // acompanha (mesma semântica do CreateDevice).
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    map_mem(&mut m, out, 0x1000);
    let dev = create_device(&mut m, out + 0x100);
    assert_eq!(m.display_size(), (1024, 768));
    let params = out + 0x200;
    write_u32s(&mut m, params, &[800, 600, 22]);
    let (ret, n) = dev_call(&mut m, 14, dev, &[params, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.display_size(), (800, 600), "Reset atualiza o display");
    // Reset com params NULL é D3DERR_INVALIDCALL e não muda o display
    // (antes devolvia D3D_OK — comportamento corrigido no round 5).
    let (ret, n) = dev_call(&mut m, 14, dev, &[0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (D3DERR_INVALIDCALL, 1));
    assert_eq!(m.display_size(), (800, 600));
}

/// Lote 5 (progress map round 3): `Clear` com as flags `D3DCLEAR_*`.
/// Um Clear só de ZBUFFER (flags=2) ou só de STENCIL (flags=4) NÃO
/// limpa a cor: `last_clear` fica como estava (None no início). Um
/// Clear com TARGET|ZBUFFER registra a cor. Antes, qualquer Clear
/// registrava a cor (preto quando TARGET não estava setado) e apagava
/// os draws pendentes.
#[test]
fn d3d8_clear_zbuffer_sozinho_nao_limpa_a_cor() {
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();

    let stack = 0x3000_0000u32;
    m.mem
        .map_region(
            stack - 0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let this = 0x1000_0000u32;
    m.regs.ecx = this;

    // Clear(ZBUFFER, z=0.5): sem TARGET — a cor NÃO é limpa.
    let z = 0.5f32.to_bits();
    let args: [u32; 8] = [0, 0, 2 /*D3DCLEAR_ZBUFFER*/, 0, z, 0, 0, 0];
    let mut sp = stack;
    for a in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *a).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 36, this, &args).unwrap();
    assert_eq!(ret, 0, "Clear(ZBUFFER) deve retornar D3D_OK");
    assert_eq!(n, 6, "Clear tem 6 argumentos");
    assert!(
        m.last_clear.is_none(),
        "Clear só de ZBUFFER não deve registrar cor de limpeza"
    );

    // Clear(STENCIL, stencil=3): sem TARGET — a cor NÃO é limpa.
    let args: [u32; 8] = [0, 0, 4 /*D3DCLEAR_STENCIL*/, 0, 0, 3, 0, 0];
    let mut sp = stack;
    for a in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *a).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 36, this, &args).unwrap();
    assert_eq!(ret, 0, "Clear(STENCIL) deve retornar D3D_OK");
    assert_eq!(n, 6);
    assert!(
        m.last_clear.is_none(),
        "Clear só de STENCIL não deve registrar cor de limpeza"
    );

    // Clear(TARGET|ZBUFFER, vermelho, z=0.5): a cor É registrada.
    let color: u32 = 0xFFFF_0000;
    let args: [u32; 8] = [0, 0, 3 /*TARGET|ZBUFFER*/, color, z, 0, 0, 0];
    let mut sp = stack;
    for a in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *a).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 36, this, &args).unwrap();
    assert_eq!(ret, 0, "Clear(TARGET|ZBUFFER) deve retornar D3D_OK");
    assert_eq!(n, 6);
    let c = m.last_clear.expect("Clear com TARGET deve registrar a cor");
    assert!((c.r - 1.0).abs() < 0.01, "r ~ 1.0 (vermelho)");
    assert!((c.g - 0.0).abs() < 0.01, "g ~ 0.0");
    assert!((c.b - 0.0).abs() < 0.01, "b ~ 0.0");
}

/// Escreve um vértice FVF 0x142 (XYZ + DIFFUSE + TEX1, stride 24).
fn write_vertex_142(m: &mut emu_core::Machine, addr: u32, x: f32, y: f32, z: f32, u: f32, v: f32) {
    let words = [
        x.to_bits(),
        y.to_bits(),
        z.to_bits(),
        0xFFFF_FFFF,
        u.to_bits(),
        v.to_bits(),
    ];
    for (i, w) in words.iter().enumerate() {
        m.mem.write_u32(addr + i as u32 * 4, *w).unwrap();
    }
}

/// Prepara um VB 0x142 como stream source + SetVertexShader(0x142).
fn patch_setup(m: &mut emu_core::Machine, out: u32, vb_len: u32) -> (u32, u32) {
    let (vb, addr, _gpu) = create_vb(m, vb_len, 0x142, out);
    let ss: [u32; 8] = [0, vb, 24, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 83, 0, &ss).unwrap();
    assert_eq!((ret, n), (0, 3));
    let svs: [u32; 8] = [0x142, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 76, 0, &svs).unwrap();
    assert_eq!((ret, n), (0, 1));
    (vb, addr)
}

#[test]
fn d3d8_draw_rect_patch_tessela_e_emite_draw() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x4000);
    let out = base;
    let segs = base + 0x1000;
    let info = base + 0x2000;

    let (_vb, addr) = patch_setup(&mut m, out, 16 * 24);
    // Grade 4x4 plana (cúbica): vértice (i, j) em (i, j, 0), uv (i, j).
    for j in 0..4 {
        for i in 0..4 {
            write_vertex_142(
                &mut m,
                addr + ((j * 4 + i) * 24) as u32,
                i as f32,
                j as f32,
                0.0,
                i as f32,
                j as f32,
            );
        }
    }
    // pNumSegs = (2, 2); D3DRECTPATCH_INFO {0, 0, 4, 4, 4, BEZIER=0, CUBIC=3}.
    m.mem.write_u32(segs, 2.0f32.to_bits()).unwrap();
    m.mem.write_u32(segs + 4, 2.0f32.to_bits()).unwrap();
    for (i, v) in [0u32, 0, 4, 4, 4, 0, 3].iter().enumerate() {
        m.mem.write_u32(info + i as u32 * 4, *v).unwrap();
    }
    let draws_before = m.counters.draws;
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        94,
        0,
        &[0, segs, info, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 3), "DrawRectPatch deve retornar D3D_OK");
    assert!(m.counters.draws > draws_before, "o patch deve desenhar");
    assert_eq!(m.counters.draw_up_submitted, 1, "UP submetido ao backend");

    let log = log.lock().unwrap();
    // Upload dos vértices: grade 3x3 = 9 vértices × 24 bytes.
    let upd = log
        .iter()
        .find_map(|c| match c {
            GpuCommand::UpdateBuffer { data, .. } => Some(data.clone()),
            _ => None,
        })
        .expect("patch deve emitir UpdateBuffer com os vértices");
    assert_eq!(upd.len(), 9 * 24, "grade (2+1)x(2+1)");
    // Vértice central (índice 4): (1.5, 1.5, 0).
    let cx = f32::from_le_bytes(upd[4 * 24..4 * 24 + 4].try_into().unwrap());
    let cy = f32::from_le_bytes(upd[4 * 24 + 4..4 * 24 + 8].try_into().unwrap());
    let cz = f32::from_le_bytes(upd[4 * 24 + 8..4 * 24 + 12].try_into().unwrap());
    assert!((cx - 1.5).abs() < 1e-4, "centro x={cx}");
    assert!((cy - 1.5).abs() < 1e-4, "centro y={cy}");
    assert!((cz - 0.0).abs() < 1e-4, "centro z={cz}");
    // Draw indexado: 2x2 quads = 8 triângulos = 24 índices.
    let draws = up_draws(&log);
    assert_eq!(draws.len(), 1);
    assert_eq!(draws[0].2, 24, "8 triângulos = 24 índices");
    assert_eq!(draws[0].3, 0x142, "FVF do patch");
    assert_eq!(draws[0].4, 24, "stride 0x142");

    // pNumSegs NULL -> INVALIDCALL.
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        94,
        0,
        &[0, 0, info, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);
}

#[test]
fn d3d8_draw_tri_patch_tessela_e_emite_draw() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x4000);
    let out = base;
    let segs = base + 0x1000;
    let info = base + 0x2000;

    let (_vb, addr) = patch_setup(&mut m, out, 10 * 24);
    // Triângulo cúbico (lattice (i, j) -> (i, j, 0)): cantos (0,0), (3,0), (0,3).
    let pts: [[f32; 2]; 10] = [
        [0.0, 0.0],
        [1.0, 0.0],
        [2.0, 0.0],
        [3.0, 0.0],
        [0.0, 1.0],
        [1.0, 1.0],
        [2.0, 1.0],
        [0.0, 2.0],
        [1.0, 2.0],
        [0.0, 3.0],
    ];
    for (i, p) in pts.iter().enumerate() {
        write_vertex_142(&mut m, addr + (i * 24) as u32, p[0], p[1], 0.0, p[0], p[1]);
    }
    // pNumSegs = (2, 0); D3DTRIPATCH_INFO {0, 10, BEZIER=0, CUBIC=3}.
    m.mem.write_u32(segs, 2.0f32.to_bits()).unwrap();
    m.mem.write_u32(segs + 4, 0.0f32.to_bits()).unwrap();
    for (i, v) in [0u32, 10, 0, 3].iter().enumerate() {
        m.mem.write_u32(info + i as u32 * 4, *v).unwrap();
    }
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        95,
        0,
        &[0, segs, info, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 3), "DrawTriPatch deve retornar D3D_OK");
    assert_eq!(m.counters.draw_up_submitted, 1);
    // 2 segmentos: 1+2+3 = 6 vértices; 4 triângulos = 12 índices.
    let draws = up_draws(&log.lock().unwrap());
    assert_eq!(draws.len(), 1);
    assert_eq!(draws[0].2, 12, "4 triângulos = 12 índices");
}

#[test]
fn d3d8_get_front_buffer_copia_o_frame_apresentado() {
    let mut m = emu_core::Machine::new().unwrap();
    let (mut gpu, _log) = RecordingGpu::new();
    // Front buffer 1024x768 BGRA8: pixel (0,0) e (1,0) conhecidos.
    let mut px = vec![0u8; 1024 * 768 * 4];
    px[0..4].copy_from_slice(&[0x11, 0x22, 0x33, 0xFF]);
    px[4..8].copy_from_slice(&[0x44, 0x55, 0x66, 0xFF]);
    gpu.readback_pixels = px;
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // Out-param (não é superfície): cria a superfície e copia.
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        30,
        0,
        &[out, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    let surf = m.mem.read_u32(out).unwrap();
    assert_ne!(surf, 0);
    assert_eq!(m.com_kind(surf).as_deref(), Some("IDirect3DSurface8"));
    assert_eq!(m.com_data(surf, 0), 1024, "w do front buffer");
    assert_eq!(m.com_data(surf, 1), 768, "h do front buffer");
    assert_eq!(m.com_data(surf, 4), 22, "fmt X8R8G8B8");
    let bits = m.com_data(surf, 5);
    assert_ne!(bits, 0, "GetFrontBuffer aloca o buffer de pixels");
    let mut row = [0u8; 8];
    m.mem.read(bits, &mut row).unwrap();
    assert_eq!(
        row,
        [0x11, 0x22, 0x33, 0xFF, 0x44, 0x55, 0x66, 0xFF],
        "pixels do front buffer copiados (BGRA8 -> X8R8G8B8)"
    );

    // Out-param que JÁ é uma superfície: copia para dentro dela.
    m.mem.write(bits, &[0u8; 8]).unwrap();
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        30,
        0,
        &[surf, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    m.mem.read(bits, &mut row).unwrap();
    assert_eq!(
        row,
        [0x11, 0x22, 0x33, 0xFF, 0x44, 0x55, 0x66, 0xFF],
        "segunda chamada preenche a mesma superfície"
    );
}

#[test]
fn d3d8_get_front_buffer_sem_frame_devolve_superficie_vazia() {
    let mut m = emu_core::Machine::new().unwrap();
    // RecordingGpu com readback vazio (sem frame apresentado).
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        30,
        0,
        &[out, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1));
    assert_ne!(
        m.mem.read_u32(out).unwrap(),
        0,
        "superfície criada mesmo sem pixels"
    );
}

/// Escreve D3DPRESENT_PARAMETERS em `addr`: w, h, fmt, count, ..., windowed.
fn write_present_params(m: &mut emu_core::Machine, addr: u32, w: u32, h: u32, fmt: u32) {
    for (i, v) in [w, h, fmt, 1u32].iter().enumerate() {
        m.mem.write_u32(addr + i as u32 * 4, *v).unwrap();
    }
    m.mem.write_u32(addr + 32, 1).unwrap(); // Windowed
}

#[test]
fn d3d8_reset_null_e_pool_default_falham() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let out = base;
    let params = base + 0x100;

    // pParams NULL -> D3DERR_INVALIDCALL.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 14, 0, &[0, 0, 0, 0, 0, 0, 0, 0])
            .unwrap();
    assert_eq!((ret, n), (D3DERR_INVALIDCALL, 1));

    // Textura DEFAULT (pool 0) viva no device impede o Reset.
    let (tex, _gpu) = create_texture(&mut m, 64, 64, 1, 21, out);
    assert_eq!(m.com_data(tex, 13), 0, "pool DEFAULT");
    write_present_params(&mut m, params, 800, 600, 22);
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        14,
        0,
        &[params, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "DEFAULT vivo bloqueia o Reset");
    assert_eq!(
        m.display_size(),
        (1024, 768),
        "display não muda quando falha"
    );

    // VB DEFAULT (pool 0) também bloqueia (máquina nova, sem textura).
    let mut m2 = emu_core::Machine::new().unwrap();
    let (gpu2, _log2) = RecordingGpu::new();
    m2.gpu = Some(Box::new(gpu2));
    m2.gpu.as_mut().unwrap().init().unwrap();
    let base2 = scratch(&mut m2, 0x3000_0000, 0x1000);
    let args: [u32; 8] = [64, 0, 0x142, 0, base2, 0, 0, 0]; // pool=args[3]=0
    let (ret, _) = emu_core::d3d8::dispatch(&mut m2, "IDirect3DDevice8", 23, 0, &args).unwrap();
    assert_eq!(ret, 0);
    let vb = m2.mem.read_u32(base2).unwrap();
    assert_eq!(m2.com_data(vb, 9), 0, "pool DEFAULT");
    write_present_params(&mut m2, base2 + 0x100, 800, 600, 22);
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m2,
        "IDirect3DDevice8",
        14,
        0,
        &[base2 + 0x100, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "VB DEFAULT bloqueia o Reset");
}

#[test]
fn d3d8_reset_managed_recria_swap_chain_e_redimensiona() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let out = base;
    let params = base + 0x100;

    // Textura MANAGED (pool 1) não impede o Reset.
    let args: [u32; 8] = [64, 64, 1, 0, 21, 1, out, 0]; // pool=args[5]=1
    let (ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();
    assert_eq!(ret, 0);
    let tex = m.mem.read_u32(out).unwrap();
    assert_eq!(m.com_data(tex, 13), 1, "pool MANAGED");

    write_present_params(&mut m, params, 800, 600, 22);
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        14,
        0,
        &[params, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 1), "Reset com MANAGED passa");
    assert_eq!(m.display_size(), (800, 600), "display acompanha os params");
    assert_eq!(m.com_data(0, 6), 0, "RT cacheado limpo");
    assert_eq!(m.com_data(0, 7), 0, "depth cacheado limpo");

    // Params com w/h = 0 mantêm o tamanho atual.
    write_present_params(&mut m, params, 0, 0, 22);
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        14,
        0,
        &[params, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    assert_eq!(m.display_size(), (800, 600));
}

#[test]
fn d3d8_cube_map_surface_valida_face_e_nivel() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // CreateCubeTexture(edge=64, levels=1, usage=0, fmt=21, pool=1, **tex).
    let args: [u32; 8] = [64, 1, 0, 21, 1, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 22, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 6));
    let cube = m.mem.read_u32(out).unwrap();
    assert_ne!(cube, 0);
    assert_eq!(m.com_data(cube, 2), 1, "1 nível");

    // Face válida (5) e nível 0 passam.
    let out2 = out + 4;
    let ok: [u32; 8] = [5, 0, out2, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &ok).unwrap();
    assert_eq!((ret, n), (0, 3));
    assert_ne!(m.mem.read_u32(out2).unwrap(), 0);

    // Face 6 e nível 1 são inválidos.
    let bad_face: [u32; 8] = [6, 0, out2, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &bad_face).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "face 6 não existe");
    let bad_level: [u32; 8] = [0, 1, out2, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &bad_level).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "nível 1 não existe (só 1 nível)");

    // LockRect/UnlockRect com face inválida também falham.
    let lock_out = out + 0x100;
    let bad_lock: [u32; 8] = [6, 0, lock_out, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 16, cube, &bad_lock).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);
    let bad_unlock: [u32; 8] = [0, 1, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 17, cube, &bad_unlock).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL);
}

/// Cria uma cube texture pelo slot 22 e devolve `this`.
fn create_cube_texture(
    m: &mut emu_core::Machine,
    edge: u32,
    levels: u32,
    fmt: u32,
    pool: u32,
    out: u32,
) -> u32 {
    // CreateCubeTexture(edge, levels, usage, format, pool, **tex).
    let args: [u32; 8] = [edge, levels, 0, fmt, pool, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 22, 0, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(n, 6);
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(this, 0, "CreateCubeTexture deve preencher ppCubeTexture");
    assert_eq!(m.com_kind(this).as_deref(), Some("IDirect3DCubeTexture8"));
    this
}

#[test]
fn d3d8_create_cube_texture_valida_parametros() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // edge 0, edge > 4096 (MaxTextureWidth/Height), pool 4, fmt 0
    // (UNKNOWN) e out NULL -> D3DERR_INVALIDCALL.
    for args in [
        [0, 1, 0, 21, 1, out, 0, 0],    // edge 0
        [4097, 1, 0, 21, 1, out, 0, 0], // edge > 4096
        [64, 1, 0, 21, 4, out, 0, 0],   // pool 4
        [64, 1, 0, 0, 1, out, 0, 0],    // fmt UNKNOWN
        [64, 1, 0, 21, 1, 0, 0, 0],     // out NULL
    ] {
        let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 22, 0, &args).unwrap();
        assert_eq!(ret, D3DERR_INVALIDCALL, "args {args:?} deveriam falhar");
        assert_eq!(n, 6);
    }
    // levels=0 pede a cadeia completa: 64 -> 7 níveis.
    let cube = create_cube_texture(&mut m, 64, 0, 21, 1, out);
    assert_eq!(
        m.com_data(cube, 2),
        7,
        "levels=0 -> cadeia completa (64 -> 7)"
    );
    // levels acima do máximo é clampado a 7.
    let cube2 = create_cube_texture(&mut m, 64, 99, 21, 1, out);
    assert_eq!(m.com_data(cube2, 2), 7, "levels=99 -> clamp a 7");
    // levels=3 é respeitado.
    let cube3 = create_cube_texture(&mut m, 64, 3, 21, 1, out);
    assert_eq!(m.com_data(cube3, 2), 3);
    // GetLevelCount (slot 13) reflete o clamp.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 13, cube2, &[0u32; 8]).unwrap();
    assert_eq!((ret, n), (7, 0));
}

#[test]
fn d3d8_create_volume_texture_valida_parametros() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, _log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // w/h/depth 0, depth > 256 (MaxVolumeExtent), w > 4096, pool 4,
    // fmt 0 (UNKNOWN) e out NULL -> D3DERR_INVALIDCALL.
    for args in [
        [0, 64, 16, 1, 0, 21, 1, out],    // w 0
        [64, 0, 16, 1, 0, 21, 1, out],    // h 0
        [64, 64, 0, 1, 0, 21, 1, out],    // depth 0
        [64, 64, 257, 1, 0, 21, 1, out],  // depth > 256
        [4097, 64, 16, 1, 0, 21, 1, out], // w > 4096
        [64, 64, 16, 1, 0, 21, 4, out],   // pool 4
        [64, 64, 16, 1, 0, 0, 1, out],    // fmt UNKNOWN
        [64, 64, 16, 1, 0, 21, 1, 0],     // out NULL
    ] {
        let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 21, 0, &args).unwrap();
        assert_eq!(ret, D3DERR_INVALIDCALL, "args {args:?} deveriam falhar");
        assert_eq!(n, 8);
    }
    // levels=0 pede a cadeia completa sobre a maior dimensão: 64 -> 7.
    let vol = create_volume_texture(&mut m, 64, 64, 16, 0, 21, 1, out);
    assert_eq!(
        m.com_data(vol, 2),
        7,
        "levels=0 -> cadeia completa (64 -> 7)"
    );
    assert_eq!(m.com_data(vol, 9), 16, "depth guardada");
    // levels acima do máximo é clampado a 7; levels=2 é respeitado.
    let vol2 = create_volume_texture(&mut m, 64, 64, 16, 99, 21, 1, out);
    assert_eq!(m.com_data(vol2, 2), 7, "levels=99 -> clamp a 7");
    let vol3 = create_volume_texture(&mut m, 64, 64, 16, 2, 21, 1, out);
    assert_eq!(m.com_data(vol3, 2), 2);
}

#[test]
fn d3d8_cube_unlock_rect_envia_face_como_layer() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let cube = create_cube_texture(&mut m, 64, 1, 21, 1, out);
    let gpu_id = m.com_data(cube, 4);
    // LockRect(face=3, level=0, pLockedRect, pRect=NULL, flags=0).
    let lock_out = out + 0x100;
    let lock: [u32; 8] = [3, 0, lock_out, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 16, cube, &lock).unwrap();
    assert_eq!((ret, n), (0, 5));
    assert_eq!(m.mem.read_u32(lock_out).unwrap(), 256, "pitch = 64*4");
    let pbits = m.mem.read_u32(lock_out + 4).unwrap();
    m.memory_write_buf(pbits, &[0x11, 0x22, 0x33, 0x44])
        .unwrap();
    // UnlockRect(face=3, level=0).
    let unlock: [u32; 8] = [3, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 17, cube, &unlock).unwrap();
    assert_eq!((ret, n), (0, 2));
    let log = log.lock().unwrap();
    let up = log.iter().find_map(|c| match c {
        GpuCommand::UpdateTexture {
            texture,
            mip,
            offset,
            extent,
            data,
            row_pitch,
            layer,
            offset_z,
            extent_depth,
        } => Some((
            *texture,
            *mip,
            *offset,
            *extent,
            data.clone(),
            *row_pitch,
            *layer,
            *offset_z,
            *extent_depth,
        )),
        _ => None,
    });
    let (t, mip, offset, extent, data, row_pitch, layer, offset_z, extent_depth) =
        up.expect("UnlockRect deve enviar UpdateTexture");
    assert_eq!(t, GpuResource(gpu_id));
    assert_eq!(mip, 0);
    assert_eq!(layer, 3, "a face 3 vai como layer 3 da imagem cubo");
    assert_eq!(offset, (0, 0));
    assert_eq!(
        extent,
        Extent2D {
            width: 64,
            height: 64
        }
    );
    assert_eq!(offset_z, 0);
    assert_eq!(extent_depth, 1);
    assert_eq!(row_pitch, 256);
    assert_eq!(data.len(), 64 * 64 * 4);
    assert_eq!(data[0..4], [0x11, 0x22, 0x33, 0x44], "bytes da face 3");
}

#[test]
fn d3d8_cube_map_surface_unlock_envia_face() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let cube = create_cube_texture(&mut m, 64, 1, 21, 1, out);
    let gpu_id = m.com_data(cube, 4);
    // GetCubeMapSurface(face=3, level=0, **surface).
    let surf_out = out + 4;
    let gcm: [u32; 8] = [3, 0, surf_out, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &gcm).unwrap();
    assert_eq!((ret, n), (0, 3));
    let surf = m.mem.read_u32(surf_out).unwrap();
    assert_ne!(surf, 0);
    assert_eq!(
        m.com_data(surf, 10),
        3,
        "a superfície guarda a face em data[10]"
    );
    // GetCubeMapSurface com out NULL -> INVALIDCALL.
    let null_out: [u32; 8] = [3, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 15, cube, &null_out).unwrap();
    assert_eq!(ret, D3DERR_INVALIDCALL, "GetCubeMapSurface out NULL");
    // LockRect(pLockedRect, pRect=NULL, flags=0) na superfície.
    let lock_out = out + 0x100;
    let lock: [u32; 8] = [lock_out, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surf, &lock).unwrap();
    assert_eq!((ret, n), (0, 3));
    let pbits = m.mem.read_u32(lock_out + 4).unwrap();
    m.memory_write_buf(pbits, &[0x11, 0x22, 0x33, 0x44])
        .unwrap();
    // UnlockRect() na superfície.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 10, surf, &[0u32; 8]).unwrap();
    assert_eq!((ret, n), (0, 0));
    let log = log.lock().unwrap();
    let up = log.iter().find_map(|c| match c {
        GpuCommand::UpdateTexture {
            texture,
            layer,
            data,
            ..
        } => Some((*texture, *layer, data.clone())),
        _ => None,
    });
    let (t, layer, data) = up.expect("UnlockRect da superfície deve enviar UpdateTexture");
    assert_eq!(t, GpuResource(gpu_id));
    assert_eq!(layer, 3, "a face da superfície vai como layer 3");
    assert_eq!(data[0..4], [0x11, 0x22, 0x33, 0x44], "bytes da face 3");
}

#[test]
fn d3d8_volume_unlock_box_envia_caixa_3d() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    let vol = create_volume_texture(&mut m, 64, 64, 16, 1, 21, 1, out);
    let gpu_id = m.com_data(vol, 4);
    // LockBox(level=0, pLockedBox, pBox, flags=0) com a caixa
    // (Left=8, Top=4, Right=16, Bottom=12, Front=2, Back=4).
    let box_addr = out + 0x300;
    for (i, v) in [8u32, 4, 16, 12, 2, 4].iter().enumerate() {
        m.mem.write_u32(box_addr + i as u32 * 4, *v).unwrap();
    }
    let locked = out + 0x200;
    let lb: [u32; 8] = [0, locked, box_addr, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 16, vol, &lb).unwrap();
    assert_eq!((ret, n), (0, 4));
    let pbits = m.mem.read_u32(locked + 8).unwrap();
    m.memory_write_buf(pbits, &[0x11, 0x22, 0x33, 0x44])
        .unwrap();
    // UnlockBox(level=0).
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 17, vol, &[0u32; 8]).unwrap();
    assert_eq!((ret, n), (0, 1));
    let ups: Vec<_> = log
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            GpuCommand::UpdateTexture {
                texture,
                mip,
                offset,
                extent,
                data,
                row_pitch,
                layer,
                offset_z,
                extent_depth,
            } => Some((
                *texture,
                *mip,
                *offset,
                *extent,
                data.clone(),
                *row_pitch,
                *layer,
                *offset_z,
                *extent_depth,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(ups.len(), 1, "um upload pela textura");
    let (t, mip, offset, extent, data, row_pitch, layer, offset_z, extent_depth) = &ups[0];
    assert_eq!(*t, GpuResource(gpu_id));
    assert_eq!(*mip, 0);
    assert_eq!(*layer, 0);
    assert_eq!(*offset, (8, 4), "Left/Top da caixa");
    assert_eq!(
        *extent,
        Extent2D {
            width: 8,
            height: 8
        },
        "Right-Left/Bottom-Top"
    );
    assert_eq!(*offset_z, 2, "Front da caixa");
    assert_eq!(*extent_depth, 2, "Back-Front da caixa");
    assert_eq!(*row_pitch, 32, "8 pixels * 4 bytes");
    assert_eq!(data.len(), 8 * 8 * 2 * 4, "8x8 pixels x 2 fatias x 4 bytes");
    assert_eq!(
        data[0..4],
        [0x11, 0x22, 0x33, 0x44],
        "bytes do início da caixa"
    );

    // O mesmo pelo IDirect3DVolume8 (GetVolumeLevel + LockBox + UnlockBox).
    let vol_out = out + 4;
    let gvl: [u32; 8] = [0, vol_out, 0, 0, 0, 0, 0, 0];
    let (ret, _) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 15, vol, &gvl).unwrap();
    assert_eq!(ret, 0);
    let volume = m.mem.read_u32(vol_out).unwrap();
    let lb2: [u32; 8] = [locked, box_addr, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 9, volume, &lb2).unwrap();
    assert_eq!((ret, n), (0, 3));
    let pbits2 = m.mem.read_u32(locked + 8).unwrap();
    m.memory_write_buf(pbits2, &[0x55, 0x66, 0x77, 0x88])
        .unwrap();
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolume8", 10, volume, &[0u32; 8]).unwrap();
    assert_eq!((ret, n), (0, 0));
    let ups: Vec<_> = log
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            GpuCommand::UpdateTexture {
                offset,
                extent,
                data,
                offset_z,
                extent_depth,
                ..
            } => Some((*offset, *extent, data.clone(), *offset_z, *extent_depth)),
            _ => None,
        })
        .collect();
    assert_eq!(ups.len(), 2, "dois uploads (textura + volume)");
    let (offset, extent, data, offset_z, extent_depth) = &ups[1];
    assert_eq!(*offset, (8, 4));
    assert_eq!(
        *extent,
        Extent2D {
            width: 8,
            height: 8
        }
    );
    assert_eq!(*offset_z, 2);
    assert_eq!(*extent_depth, 2);
    assert_eq!(
        data[0..4],
        [0x55, 0x66, 0x77, 0x88],
        "bytes do início da caixa"
    );
}

#[test]
fn d3d8_draw_com_cubo_e_tci_reflexao_anexa_world_view() {
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let out = scratch(&mut m, 0x3000_0000, 0x1000);

    // Cubo + SetTexture(0, cubo). O device usa um endereço distinto
    // (0x12340000) porque o `DEV_STATE` é global e chaveado pelo
    // endereço do device: os outros testes de draw usam o device 0 e
    // veriam o TCI setado aqui (o `world_view` deles deixaria de ser
    // `None`).
    let device = 0x1234_0000u32;
    let cube = create_cube_texture(&mut m, 64, 1, 21, 1, out);
    let cube_gpu = m.com_data(cube, 4);
    let st: [u32; 8] = [0, cube, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 61, device, &st).unwrap();
    assert_eq!((ret, n), (0, 2));
    // SetTextureStageState(0, TEXCOORDINDEX=11,
    // CAMERASPACEREFLECTIONVECTOR|0 = 0x30000).
    let tss: [u32; 8] = [0, 11, 0x0003_0000, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 63, device, &tss).unwrap();
    assert_eq!((ret, n), (0, 3));
    // SetTransform world = translação (1,2,3); view = escala 2.
    let mat_addr = out + 0x100;
    let world: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        1.0, 2.0, 3.0, 1.0,
    ];
    for (i, v) in world.iter().enumerate() {
        m.mem
            .write_u32(mat_addr + i as u32 * 4, v.to_bits())
            .unwrap();
    }
    let stw: [u32; 8] = [256, mat_addr, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, device, &stw).unwrap();
    assert_eq!((ret, n), (0, 2));
    let view: [f32; 16] = [
        2.0, 0.0, 0.0, 0.0, //
        0.0, 2.0, 0.0, 0.0, //
        0.0, 0.0, 2.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    for (i, v) in view.iter().enumerate() {
        m.mem
            .write_u32(mat_addr + i as u32 * 4, v.to_bits())
            .unwrap();
    }
    let stv: [u32; 8] = [2, mat_addr, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 37, device, &stv).unwrap();
    assert_eq!((ret, n), (0, 2));
    // VB 0x152 + stream + draw.
    let (vb, _content, _gpu_id) = create_vb(&mut m, 36 * 4, 0x152, out);
    let ss: [u32; 8] = [0, vb, 36, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 83, device, &ss).unwrap();
    assert_eq!((ret, n), (0, 3));
    let dp: [u32; 8] = [4, 0, 1, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 70, device, &dp).unwrap();
    assert_eq!((ret, n), (0, 3));
    // O Draw anexa world_view = W·V, o TCI bruto e LOCALVIEWER=true.
    let log = log.lock().unwrap();
    let draw = log.iter().find_map(|c| match c {
        GpuCommand::Draw {
            texture,
            world_view,
            texcoord_index,
            local_viewer,
            transform,
            ..
        } => Some((
            *texture,
            *world_view,
            *texcoord_index,
            *local_viewer,
            *transform,
        )),
        _ => None,
    });
    let (texture, world_view, texcoord_index, local_viewer, transform) =
        draw.expect("deve emitir Draw");
    assert_eq!(texture, Some(GpuResource(cube_gpu)));
    assert_eq!(texcoord_index, 0x0003_0000);
    assert!(local_viewer, "D3DRS_LOCALVIEWER default é TRUE");
    // W·V: world (translação 1,2,3) × view (escala 2) = escala 2 com
    // translação (2,4,6).
    let expected_wv: [f32; 16] = [
        2.0, 0.0, 0.0, 0.0, //
        0.0, 2.0, 0.0, 0.0, //
        0.0, 0.0, 2.0, 0.0, //
        2.0, 4.0, 6.0, 1.0,
    ];
    assert_eq!(world_view, Some(expected_wv));
    // A matriz combinada (transform) é a mesma aqui (projeção identidade).
    assert_eq!(transform, Some(expected_wv));
}

#[test]
fn d3d8_rs_tss_mapeiam_para_draw_state() {
    // Mapeamento RS/TSS -> DrawState (Fase 3 rodada 2): cada número
    // de estado setado pelo guest tem de aparecer no snapshot do
    // draw — incluindo COLORARG0/ALPHAARG0 (26/27), que antes eram
    // fixados em CURRENT no backend.
    let mut m = emu_core::Machine::new().unwrap();
    let (gpu, log) = RecordingGpu::new();
    m.gpu = Some(Box::new(gpu));
    m.gpu.as_mut().unwrap().init().unwrap();
    let base = scratch(&mut m, 0x3000_0000, 0x1000);
    let dev = create_device(&mut m, base);
    let rs = |m: &mut emu_core::Machine, state: u32, value: u32| {
        dev_call(m, 50, dev, &[state, value, 0, 0, 0, 0, 0, 0]);
    };
    let tss = |m: &mut emu_core::Machine, stage: u32, ty: u32, value: u32| {
        dev_call(m, 63, dev, &[stage, ty, value, 0, 0, 0, 0, 0]);
    };
    // Alpha test / fog / tfactor.
    rs(&mut m, 15, 1);
    rs(&mut m, 24, 128);
    rs(&mut m, 25, 5);
    rs(&mut m, 60, 0x80ff_8040);
    rs(&mut m, 28, 1);
    rs(&mut m, 35, 3);
    rs(&mut m, 34, 0xff00_00ff);
    rs(&mut m, 36, 10.0f32.to_bits());
    rs(&mut m, 37, 110.0f32.to_bits());
    // Raster/stencil.
    rs(&mut m, 7, 0);
    rs(&mut m, 14, 0);
    rs(&mut m, 23, 5);
    rs(&mut m, 22, 3);
    rs(&mut m, 8, 2);
    rs(&mut m, 168, 0b0101);
    rs(&mut m, 171, 2);
    rs(&mut m, 47, (-2i32) as u32);
    rs(&mut m, 52, 1);
    rs(&mut m, 53, 2);
    rs(&mut m, 54, 3);
    rs(&mut m, 55, 4);
    rs(&mut m, 56, 3);
    rs(&mut m, 57, 7);
    rs(&mut m, 58, 0x0f);
    rs(&mut m, 59, 0xf0);
    // Skinning/pontos.
    rs(&mut m, 151, 2);
    rs(&mut m, 154, 4.0f32.to_bits());
    rs(&mut m, 156, 1);
    // Stage 0: MULTIPLYADD c/ ARG0=TFACTOR, sampler completo.
    tss(&mut m, 0, 1, 25);
    tss(&mut m, 0, 2, 2);
    tss(&mut m, 0, 3, 0);
    tss(&mut m, 0, 26, 3);
    tss(&mut m, 0, 4, 26);
    tss(&mut m, 0, 5, 2);
    tss(&mut m, 0, 6, 1);
    tss(&mut m, 0, 27, 0);
    tss(&mut m, 0, 28, 5);
    tss(&mut m, 0, 11, 0x0001_0002);
    tss(&mut m, 0, 16, 2);
    tss(&mut m, 0, 17, 2);
    tss(&mut m, 0, 18, 2);
    tss(&mut m, 0, 13, 3);
    tss(&mut m, 0, 14, 4);
    tss(&mut m, 0, 25, 5);
    tss(&mut m, 0, 15, 0xff11_2233);
    tss(&mut m, 0, 19, 0.5f32.to_bits());
    tss(&mut m, 0, 20, 2);
    tss(&mut m, 0, 21, 4);
    // Stage 1 explícito (entra na cadeia), stage 2 DISABLE encerra.
    tss(&mut m, 1, 1, 7);
    tss(&mut m, 2, 1, 1);
    // Matrizes: WORLD translação, VIEW escala, PROJ identidade.
    let ident = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let mut world = ident;
    world[12] = 3.0;
    let mut view = ident;
    view[0] = 2.0;
    write_matrix(&mut m, base + 0x100, &world);
    dev_call(&mut m, 37, dev, &[256, base + 0x100, 0, 0, 0, 0, 0, 0]);
    write_matrix(&mut m, base + 0x100, &view);
    dev_call(&mut m, 37, dev, &[2, base + 0x100, 0, 0, 0, 0, 0, 0]);
    write_matrix(&mut m, base + 0x100, &ident);
    dev_call(&mut m, 37, dev, &[3, base + 0x100, 0, 0, 0, 0, 0, 0]);

    let (vb, _content, _gpu_id) = create_vb(&mut m, 64, 0x144, base + 0x200);
    dev_call(&mut m, 83, dev, &[0, vb, 28, 0, 0, 0, 0, 0]);
    dev_call(&mut m, 70, dev, &[4, 0, 1, 0, 0, 0, 0, 0]);

    let state = {
        let log = log.lock().unwrap();
        log.iter()
            .find_map(|c| match c {
                GpuCommand::Draw { state, .. } => Some(state.clone()),
                _ => None,
            })
            .expect("draw emitido")
    };
    assert_eq!(state.alpha_test, 1 | (128 << 1) | (5 << 9));
    assert_eq!(state.texture_factor, 0x80ff_8040);
    assert!(state.fog.enable && state.fog.table_mode == 3);
    assert_eq!(state.fog.color, 0xff00_00ff);
    assert_eq!((state.fog.start, state.fog.end), (10.0, 110.0));
    assert_eq!(state.raster.z_enable, Some(false));
    assert_eq!(state.raster.z_write, Some(false));
    assert_eq!(state.raster.z_func, 5);
    assert_eq!(state.raster.cull_mode, Some(3));
    assert_eq!(state.raster.fill_mode, 2);
    assert_eq!(state.raster.color_write, 0b0101);
    assert_eq!(state.raster.blend_op, 2);
    assert_eq!(state.raster.zbias, -2);
    assert!(state.raster.stencil.enable);
    assert_eq!(
        (
            state.raster.stencil.fail,
            state.raster.stencil.zfail,
            state.raster.stencil.pass,
            state.raster.stencil.func,
            state.raster.stencil.reference,
            state.raster.stencil.mask,
            state.raster.stencil.write_mask
        ),
        (2, 3, 4, 3, 7, 0x0f, 0xf0)
    );
    assert_eq!(state.stage_count, 2);
    let s0 = state.stages[0];
    assert_eq!((s0.color_op, s0.color_arg1, s0.color_arg2, s0.color_arg0), (25, 2, 0, 3));
    assert_eq!((s0.alpha_op, s0.alpha_arg1, s0.alpha_arg2, s0.alpha_arg0), (26, 2, 1, 0));
    assert_eq!(s0.result_arg, 5);
    assert_eq!(s0.texcoord_index, 0x0001_0002);
    assert_eq!(
        (s0.sampler.mag, s0.sampler.min, s0.sampler.mip),
        (2, 2, 2)
    );
    assert_eq!(
        (s0.sampler.addr_u, s0.sampler.addr_v, s0.sampler.addr_w),
        (3, 4, 5)
    );
    assert_eq!(s0.sampler.border_color, 0xff11_2233);
    assert_eq!(s0.sampler.lod_bias(), 0.5);
    assert_eq!(s0.sampler.max_mip_level, 2);
    assert_eq!(s0.sampler.max_anisotropy, 4);
    assert_eq!(state.stages[1].color_op, 7);
    assert_eq!(state.vertex_blend, 2);
    assert_eq!(state.point_size, 4.0);
    assert!(state.point_sprite);
    // Viewport: sem SetViewport, None (não o default 1024x768).
    assert_eq!(state.viewport, None);
    assert_eq!(state.world, Some(world));
    assert_eq!(state.view, Some(view));
    // view_proj = VIEW x PROJ (sem WORLD).
    assert_eq!(state.view_proj, Some(view));

    // Depois de SetViewport, o snapshot carrega o viewport.
    write_u32s(
        &mut m,
        base + 0x300,
        &[10, 20, 320, 240, 0.0f32.to_bits(), 1.0f32.to_bits()],
    );
    dev_call(&mut m, 40, dev, &[base + 0x300, 0, 0, 0, 0, 0, 0, 0]);
    dev_call(&mut m, 70, dev, &[4, 0, 1, 0, 0, 0, 0, 0]);
    let log = log.lock().unwrap();
    let states: Vec<_> = log
        .iter()
        .filter_map(|c| match c {
            GpuCommand::Draw { state, .. } => Some(state.clone()),
            _ => None,
        })
        .collect();
    let vp = states[1].viewport.expect("viewport após SetViewport");
    assert_eq!((vp.x, vp.y, vp.width, vp.height), (10.0, 20.0, 320.0, 240.0));
}
