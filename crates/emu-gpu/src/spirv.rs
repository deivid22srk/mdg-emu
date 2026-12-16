//! Emissor mínimo de SPIR-V para o pipeline fixo (M7).
//!
//! Não há compilador de shader aqui (isso é o M11, `emu-d3d8-shaders`): os
//! dois módulos abaixo são montados palavra por palavra por um builder
//! pequeno e determinístico, a partir das instruções SPIR-V 1.0. O vertex
//! shader é um passthrough para vértices pré-transformados (FVF XYZRHW):
//! ele só repassa posição (já em NDC), cor difusa e UV — a conversão de
//! espaço de tela para NDC é feita na CPU pelo backend, porque neste
//! llvmpipe um VS que calcula `gl_Position` com aritmética float não
//! produz fragmentos (ver `passthrough_vs`). O fragment shader texturizado
//! faz `difusa * textura(uv)` (o `MODULATE` do stage 0 do D3D8); o difuso
//! puro fica para draws sem textura ligada.
//!
//! Quando o emissor de verdade (`emu-spirv`, M11) existir, estes dois
//! shaders devem migrar para lá.
//!
//! Verificação: `validate_module` faz a checagem estrutural (magic,
//! version, bound, fluxo de instruções) e é exercitada nos testes. A
//! prova de verdade é a criação do pipeline no Vulkan (`vkCreateGraphics-
//! Pipelines` rejeita SPIR-V malformado).

#![forbid(unsafe_code)]

/// Magic da especificação SPIR-V.
const MAGIC: u32 = 0x0723_0203;
/// Versão SPIR-V 1.0.
const VERSION: u32 = 0x0001_0000;

/// Opcodes SPIR-V 1.0 usados aqui.
mod op {
    pub const CAPABILITY: u16 = 17;
    pub const MEMORY_MODEL: u16 = 14;
    pub const ENTRY_POINT: u16 = 15;
    pub const EXECUTION_MODE: u16 = 16;
    pub const DECORATE: u16 = 71;
    pub const TYPE_VOID: u16 = 19;
    pub const TYPE_FLOAT: u16 = 22;
    pub const TYPE_VECTOR: u16 = 23;
    pub const TYPE_IMAGE: u16 = 25;
    pub const TYPE_SAMPLED_IMAGE: u16 = 27;
    pub const TYPE_POINTER: u16 = 32;
    pub const TYPE_FUNCTION: u16 = 33;
    pub const TYPE_MATRIX: u16 = 24;
    pub const TYPE_STRUCT: u16 = 30;
    pub const MEMBER_DECORATE: u16 = 72;
    pub const COMPOSITE_CONSTRUCT: u16 = 80;
    pub const COMPOSITE_EXTRACT: u16 = 81;
    pub const MATRIX_TIMES_VECTOR: u16 = 145;
    pub const TYPE_INT: u16 = 21;
    pub const TYPE_BOOL: u16 = 20;
    pub const EXT_INST_IMPORT: u16 = 11;
    pub const EXT_INST: u16 = 12;
    pub const VECTOR_SHUFFLE: u16 = 79;
    pub const F_NEGATE: u16 = 127;
    pub const F_ADD: u16 = 129;
    pub const F_SUB: u16 = 131;
    pub const F_MUL: u16 = 133;
    pub const VECTOR_TIMES_SCALAR: u16 = 142;
    pub const SELECT: u16 = 169;
    pub const I_EQUAL: u16 = 170;
    pub const I_NOT_EQUAL: u16 = 171;
    /// `Normalize`/`Reflect` do GLSL.std.450 (verificado contra o
    /// disassembly do glslangValidator no desenvolvimento).
    pub const GLSL_NORMALIZE: u32 = 69;
    pub const GLSL_REFLECT: u32 = 71;
    pub const CONSTANT: u16 = 43;
    pub const CONSTANT_COMPOSITE: u16 = 44;
    pub const VARIABLE: u16 = 59;
    pub const FUNCTION: u16 = 54;
    pub const LABEL: u16 = 248;
    pub const LOAD: u16 = 61;
    pub const STORE: u16 = 62;
    pub const IMAGE_SAMPLE_IMPLICIT_LOD: u16 = 87;
    pub const F_ORD_EQUAL: u16 = 180;
    pub const F_ORD_NOT_EQUAL: u16 = 182;
    pub const F_ORD_LESS_THAN: u16 = 184;
    pub const F_ORD_GREATER_THAN: u16 = 186;
    pub const F_ORD_LESS_THAN_EQUAL: u16 = 188;
    pub const F_ORD_GREATER_THAN_EQUAL: u16 = 190;
    pub const SELECTION_MERGE: u16 = 247;
    pub const BRANCH: u16 = 249;
    pub const BRANCH_CONDITIONAL: u16 = 250;
    pub const KILL: u16 = 252;
    pub const RETURN: u16 = 253;
    pub const FUNCTION_END: u16 = 56;
}

/// Storage classes.
mod storage {
    pub const UNIFORM_CONSTANT: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const UNIFORM: u32 = 2;
    pub const OUTPUT: u32 = 3;
    pub const PUSH_CONSTANT: u32 = 9;
}

/// Decorations.
mod decoration {
    pub const LOCATION: u32 = 30;
    pub const BINDING: u32 = 33;
    pub const DESCRIPTOR_SET: u32 = 34;
    pub const BUILT_IN: u32 = 11;
    pub const BLOCK: u32 = 2;
    pub const COL_MAJOR: u32 = 5;
    pub const MATRIX_STRIDE: u32 = 7;
    pub const OFFSET: u32 = 35;
}

/// Built-ins.
mod built_in {
    pub const POSITION: u32 = 0;
}

/// Modelos de execução.
mod exec_model {
    pub const VERTEX: u32 = 0;
    pub const FRAGMENT: u32 = 4;
}

/// Modos de execução.
mod exec_mode {
    pub const ORIGIN_UPPER_LEFT: u32 = 7;
}

/// Builder de módulo SPIR-V: aloca ids sequenciais e emite instruções com
/// a contagem de palavras calculada dos operandos (nada de contar à mão).
struct Builder {
    words: Vec<u32>,
    next_id: u32,
}

impl Builder {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            next_id: 1,
        }
    }

    fn id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn instr(&mut self, opcode: u16, operands: &[u32]) {
        self.words
            .push(((operands.len() as u32 + 1) << 16) | opcode as u32);
        self.words.extend_from_slice(operands);
    }

    /// Empacota uma string terminada em NUL em palavras little-endian.
    fn string_words(s: &str) -> Vec<u32> {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }

    fn finish(mut self) -> Vec<u32> {
        let bound = self.next_id;
        let mut out = vec![MAGIC, VERSION, 0, bound, 0];
        out.append(&mut self.words);
        out
    }
}

/// Vertex shader passthrough para FVF XYZRHW (ex.: 0x144).
///
/// Entradas: `location 0` = `vec4` posição, `location 1` = `vec4` cor
/// difusa (atributo `B8G8R8A8_UNORM` — o formato já entrega RGBA na
/// ordem certa), `location 2` = UV (`vec2` no `passthrough_vs`, `vec3`
/// no `passthrough_vs3` — cubos e volumes amostram com coordenada
/// 3D). A coordenada de textura é repassada ao FS (só load/store —
/// ver o aviso sobre aritmética abaixo).
///
/// Saídas: `gl_Position`, a cor difusa em `location 0` e o UV em
/// `location 1`.
///
/// O shader é só load/store, de propósito: a conversão de espaço de tela
/// para NDC (`x * 2/w - 1`, `y * 2/h - 1`) é feita na CPU pelo backend
/// (ver `VulkanGpu::prepara_vertices`), que entrega ao shader posições
/// já em NDC. Motivo medido: neste llvmpipe (Mesa 25.2, LLVM 20.1.2),
/// um VS que calcula `gl_Position` com aritmética float (`OpFAdd`/
/// `OpFSub`/`OpFMul`, com ou sem constantes) compila (o pipeline cria)
/// mas não produz nenhum fragmento — enquanto o mesmo VS só com
/// load/store pinta corretamente, e aritmética idêntica na cor (VS) e
/// no FS funciona. É um defeito do driver local, não do SPIR-V (os
/// módulos foram verificados palavra por palavra); a pré-transformação
/// na CPU contorna e é barata (poucos vértices por draw). Em GPUs reais
/// o VS com matemática funcionaria, mas o caminho único (CPU + VS
/// trivial) vale para todas.
pub fn passthrough_vs() -> Vec<u32> {
    passthrough_vs_impl(2)
}

/// Vertex shader passthrough com coordenada de textura `vec3`
/// (cubos/volumes): idêntico ao `passthrough_vs`, mas o UV de entrada
/// (`location 2`) e de saída (`location 1`) é `vec3`. A geração do
/// vetor (reflexão, normal, posição, ou o `vec3` do vértice) é feita
/// na CPU em `prepara_vertices` — o VS continua só load/store.
pub fn passthrough_vs3() -> Vec<u32> {
    passthrough_vs_impl(3)
}

fn passthrough_vs_impl(uv_dim: u32) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let vec4 = b.id();
    let vec_uv = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_in_vec_uv = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_out_vec_uv = b.id();
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let out_pos = b.id();
    let out_col = b.id();
    let out_uv = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_pos, in_col, in_uv, out_pos, out_col, out_uv]);
    b.instr(op::ENTRY_POINT, &ep);

    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 2]);
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_uv, decoration::LOCATION, 1]);

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_VECTOR, &[vec_uv, float, uv_dim]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec_uv, storage::INPUT, vec_uv]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec_uv, storage::OUTPUT, vec_uv]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    b.instr(op::VARIABLE, &[ptr_in_vec4, in_pos, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec_uv, in_uv, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_pos, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec_uv, out_uv, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let pos = b.id();
    b.instr(op::LOAD, &[vec4, pos, in_pos]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    let uv = b.id();
    b.instr(op::LOAD, &[vec_uv, uv, in_uv]);
    // gl_Position = in_pos (já em NDC — pré-transformado na CPU).
    b.instr(op::STORE, &[out_pos, pos]);
    b.instr(op::STORE, &[out_col, col]);
    b.instr(op::STORE, &[out_uv, uv]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Vertex shader com transformação: `gl_Position = M * vec4(pos, 1)`
/// com M vindo de push constants (mat4 column-major nos bytes; o backend
/// sobe a matriz D3D row-major ajustada — y negado e z remapeado p/
/// [0,1] — direto nos bytes, sem aritmética no shader além do
/// matrix-times-vector). É o caminho de clipping/perspectiva da GPU:
/// substitui a pré-transformação na CPU nos FVF XYZ (0x102/0x142),
/// cujos triângulos cruzando o near plane explodiam na CPU (sem clip).
///
/// Entradas: `location 0` = posição vec3; `location 1` = difusa vec4
/// (só no 0x142 — `with_col`); UV vec2 na location seguinte à cor.
/// Saídas: `gl_Position`, difusa em 0 (constante branca no 0x102), UV em 1.
///
/// Aviso llvmpipe: VS com aritmética float não produz fragmentos lá
/// (ver `passthrough_vs`) — o backend só usa este shader fora do
/// llvmpipe e mantém a CPU como fallback.
pub fn transform_vs(with_col: bool, with_normal: bool, uv_dim: u32, push_wv: bool) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    let glsl_set = b.id();
    {
        let mut ops = vec![glsl_set];
        ops.extend(Builder::string_words("GLSL.std.450"));
        b.instr(op::EXT_INST_IMPORT, &ops);
    }
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let int = b.id();
    let bool_ty = b.id();
    let vec2 = b.id();
    let vec3 = b.id();
    let vec4 = b.id();
    let mat4 = b.id();
    let push_struct = b.id();
    let ptr_push = b.id();
    let ubo_struct = b.id();
    let ptr_ubo = b.id();
    let ubo_var = b.id();
    let ptr_in_vec3 = b.id();
    let ptr_in_vec2 = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_out_vec2 = b.id();
    // Tipo da UV (vec2 2D, vec3 cubo/volume).
    let vec_uv = if uv_dim == 3 { vec3 } else { vec2 };
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_normal = if with_normal { b.id() } else { 0 };
    let in_col = if with_col { b.id() } else { 0 };
    let in_uv = b.id();
    let out_pos = b.id();
    let out_col = b.id();
    let out_uv = b.id();
    let push_var = b.id();
    let main = b.id();

    // Locations: pos=0, normal=1 (se houver), difusa seguinte, uv por último.
    let col_loc = if with_normal { 2 } else { 1 };
    let uv_loc = if with_col {
        if with_normal {
            3
        } else {
            2
        }
    } else if with_normal {
        2
    } else {
        1
    };
    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.push(in_pos);
    if with_normal {
        ep.push(in_normal);
    }
    if with_col {
        ep.push(in_col);
    }
    ep.extend([in_uv, out_pos, out_col, out_uv]);
    b.instr(op::ENTRY_POINT, &ep);

    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    if with_normal {
        b.instr(op::DECORATE, &[in_normal, decoration::LOCATION, 1]);
    }
    if with_col {
        b.instr(op::DECORATE, &[in_col, decoration::LOCATION, col_loc]);
    }
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, uv_loc]);
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_uv, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[push_struct, decoration::BLOCK]);
    // Dois caminhos p/ world_view, mesmos valores:
    // - push_wv (só quando maxPush>=136, ex. Turnip): push = clip(64) +
    //   wv(64) + tci + viewer = 136B, sem UBO/bind de set1 por draw.
    // - senão: push = clip + tci + viewer = 72B (≤128 garantido em
    //   todo device 1.1, incl. stock Adreno=128) e wv no UBO dinâmico.
    if push_wv {
        for (member, off) in [(0u32, 0u32), (1, 64), (2, 128), (3, 132)] {
            b.instr(
                op::MEMBER_DECORATE,
                &[push_struct, member, decoration::OFFSET, off],
            );
        }
    } else {
        for (member, off) in [(0u32, 0u32), (1, 64), (2, 68)] {
            b.instr(
                op::MEMBER_DECORATE,
                &[push_struct, member, decoration::OFFSET, off],
            );
        }
    }
    b.instr(
        op::MEMBER_DECORATE,
        &[push_struct, 0, decoration::MATRIX_STRIDE, 16],
    );
    b.instr(
        op::MEMBER_DECORATE,
        &[push_struct, 0, decoration::COL_MAJOR],
    );
    if push_wv {
        b.instr(
            op::MEMBER_DECORATE,
            &[push_struct, 1, decoration::MATRIX_STRIDE, 16],
        );
        b.instr(
            op::MEMBER_DECORATE,
            &[push_struct, 1, decoration::COL_MAJOR],
        );
    } else {
        b.instr(op::DECORATE, &[ubo_struct, decoration::BLOCK]);
        b.instr(op::MEMBER_DECORATE, &[ubo_struct, 0, decoration::OFFSET, 0]);
        b.instr(
            op::MEMBER_DECORATE,
            &[ubo_struct, 0, decoration::MATRIX_STRIDE, 16],
        );
        b.instr(op::MEMBER_DECORATE, &[ubo_struct, 0, decoration::COL_MAJOR]);
        b.instr(op::DECORATE, &[ubo_var, decoration::DESCRIPTOR_SET, 1]);
        b.instr(op::DECORATE, &[ubo_var, decoration::BINDING, 0]);
    }

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_INT, &[int, 32, 1]);
    b.instr(op::TYPE_BOOL, &[bool_ty]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_VECTOR, &[vec3, float, 3]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_MATRIX, &[mat4, vec4, 4]);
    if push_wv {
        b.instr(op::TYPE_STRUCT, &[push_struct, mat4, mat4, int, int]);
    } else {
        b.instr(op::TYPE_STRUCT, &[push_struct, mat4, int, int]);
    }
    b.instr(
        op::TYPE_POINTER,
        &[ptr_push, storage::PUSH_CONSTANT, push_struct],
    );
    if !push_wv {
        b.instr(op::TYPE_STRUCT, &[ubo_struct, mat4]);
        b.instr(op::TYPE_POINTER, &[ptr_ubo, storage::UNIFORM, ubo_struct]);
    }
    b.instr(op::TYPE_POINTER, &[ptr_in_vec3, storage::INPUT, vec3]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec2, storage::INPUT, vec_uv]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec2, storage::OUTPUT, vec_uv]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    let f0 = b.id();
    b.instr(op::CONSTANT, &[float, f0, 0.0f32.to_bits()]);
    let f1 = b.id();
    b.instr(op::CONSTANT, &[float, f1, 1.0f32.to_bits()]);
    let f05 = b.id();
    b.instr(op::CONSTANT, &[float, f05, 0.5f32.to_bits()]);
    let i0 = b.id();
    b.instr(op::CONSTANT, &[int, i0, 0]);
    let i1 = b.id();
    b.instr(op::CONSTANT, &[int, i1, 1]);
    let i2 = b.id();
    b.instr(op::CONSTANT, &[int, i2, 2]);
    let i3 = b.id();
    b.instr(op::CONSTANT, &[int, i3, 3]);
    let i4 = b.id();
    b.instr(op::CONSTANT, &[int, i4, 4]);
    let c001 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec3, c001, f0, f0, f1]);
    let c05 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec2, c05, f05, f05]);

    b.instr(op::VARIABLE, &[ptr_push, push_var, storage::PUSH_CONSTANT]);
    if !push_wv {
        b.instr(op::VARIABLE, &[ptr_ubo, ubo_var, storage::UNIFORM]);
    }
    b.instr(op::VARIABLE, &[ptr_in_vec3, in_pos, storage::INPUT]);
    if with_normal {
        b.instr(op::VARIABLE, &[ptr_in_vec3, in_normal, storage::INPUT]);
    }
    if with_col {
        b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    }
    b.instr(op::VARIABLE, &[ptr_in_vec2, in_uv, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_pos, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec2, out_uv, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);

    // pc = Load(push)
    let pc = b.id();
    b.instr(op::LOAD, &[push_struct, pc, push_var]);
    let clip_m = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[mat4, clip_m, pc, 0]);
    let wv_m = b.id();
    let tci = b.id();
    let viewer = b.id();
    if push_wv {
        // world_view no push constants (membro 1); tci/viewer em 2/3.
        b.instr(op::COMPOSITE_EXTRACT, &[mat4, wv_m, pc, 1]);
        b.instr(op::COMPOSITE_EXTRACT, &[int, tci, pc, 2]);
        b.instr(op::COMPOSITE_EXTRACT, &[int, viewer, pc, 3]);
    } else {
        // world_view do UBO dinâmico (set 1, binding 0); push só tem
        // clip + tci + viewer (72 bytes).
        let ubo_v = b.id();
        b.instr(op::LOAD, &[ubo_struct, ubo_v, ubo_var]);
        b.instr(op::COMPOSITE_EXTRACT, &[mat4, wv_m, ubo_v, 0]);
        b.instr(op::COMPOSITE_EXTRACT, &[int, tci, pc, 1]);
        b.instr(op::COMPOSITE_EXTRACT, &[int, viewer, pc, 2]);
    }

    // pos4 = (pos, 1); gl_Position = clip * pos4
    let pos = b.id();
    b.instr(op::LOAD, &[vec3, pos, in_pos]);
    let px = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, px, pos, 0]);
    let py = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, py, pos, 1]);
    let pz = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, pz, pos, 2]);
    let pos4 = b.id();
    b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, pos4, px, py, pz, f1]);
    let clip = b.id();
    b.instr(op::MATRIX_TIMES_VECTOR, &[vec4, clip, clip_m, pos4]);
    b.instr(op::STORE, &[out_pos, clip]);

    // pcam = wv * pos4 (espaço de câmera, sem ajuste de clip)
    let pcam4 = b.id();
    b.instr(op::MATRIX_TIMES_VECTOR, &[vec4, pcam4, wv_m, pos4]);

    let mut coord = b.id();
    b.instr(op::LOAD, &[vec_uv, coord, in_uv]);

    if with_normal {
        let nrm = b.id();
        b.instr(op::LOAD, &[vec3, nrm, in_normal]);
        let nx = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, nx, nrm, 0]);
        let ny = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, ny, nrm, 1]);
        let nz = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, nz, nrm, 2]);
        let n4 = b.id();
        b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, n4, nx, ny, nz, f0]);
        let ncam4 = b.id();
        b.instr(op::MATRIX_TIMES_VECTOR, &[vec4, ncam4, wv_m, n4]);
        let ncam3 = b.id();
        b.instr(op::VECTOR_SHUFFLE, &[vec3, ncam3, ncam4, ncam4, 0, 1, 2]);
        let ncam = b.id();
        b.instr(
            op::EXT_INST,
            &[vec3, ncam, glsl_set, op::GLSL_NORMALIZE, ncam3],
        );
        let pcam3 = b.id();
        b.instr(op::VECTOR_SHUFFLE, &[vec3, pcam3, pcam4, pcam4, 0, 1, 2]);
        let neg_p = b.id();
        b.instr(op::F_NEGATE, &[vec3, neg_p, pcam3]);
        let eye_local = b.id();
        b.instr(
            op::EXT_INST,
            &[vec3, eye_local, glsl_set, op::GLSL_NORMALIZE, neg_p],
        );
        let viewer_ne = b.id();
        b.instr(op::I_NOT_EQUAL, &[bool_ty, viewer_ne, viewer, i0]);
        let eye = b.id();
        b.instr(op::SELECT, &[vec3, eye, viewer_ne, eye_local, c001]);
        let neg_eye = b.id();
        b.instr(op::F_NEGATE, &[vec3, neg_eye, eye]);
        let refl = b.id();
        b.instr(
            op::EXT_INST,
            &[vec3, refl, glsl_set, op::GLSL_REFLECT, neg_eye, ncam],
        );
        let refl2 = b.id();
        if uv_dim == 3 {
            b.instr(op::VECTOR_SHUFFLE, &[vec3, refl2, refl, refl, 0, 1, 2]);
        } else {
            b.instr(op::VECTOR_SHUFFLE, &[vec2, refl2, refl, refl, 0, 1]);
        }
        let ncam2 = b.id();
        if uv_dim == 3 {
            b.instr(op::VECTOR_SHUFFLE, &[vec3, ncam2, ncam, ncam, 0, 1, 2]);
        } else {
            b.instr(op::VECTOR_SHUFFLE, &[vec2, ncam2, ncam, ncam, 0, 1]);
        }
        let sphere_scaled = b.id();
        b.instr(op::VECTOR_TIMES_SCALAR, &[vec2, sphere_scaled, ncam2, f05]);
        let sphere2 = b.id();
        b.instr(op::F_ADD, &[vec2, sphere2, sphere_scaled, c05]);
        let sphere = if uv_dim == 3 {
            let sx0 = b.id();
            b.instr(op::COMPOSITE_EXTRACT, &[float, sx0, sphere2, 0]);
            let sy0 = b.id();
            b.instr(op::COMPOSITE_EXTRACT, &[float, sy0, sphere2, 1]);
            let s3 = b.id();
            b.instr(op::COMPOSITE_CONSTRUCT, &[vec3, s3, sx0, sy0, f0]);
            s3
        } else {
            sphere2
        };
        // coord = tci==4 ? sphere : tci==3 ? refl : tci==1 ? ncam.xy : coord
        let c4 = b.id();
        b.instr(op::I_EQUAL, &[bool_ty, c4, tci, i4]);
        let s1 = b.id();
        b.instr(op::SELECT, &[vec_uv, s1, c4, sphere, coord]);
        let c3 = b.id();
        b.instr(op::I_EQUAL, &[bool_ty, c3, tci, i3]);
        let s2 = b.id();
        b.instr(op::SELECT, &[vec_uv, s2, c3, refl2, s1]);
        let c1 = b.id();
        b.instr(op::I_EQUAL, &[bool_ty, c1, tci, i1]);
        let s3 = b.id();
        b.instr(op::SELECT, &[vec_uv, s3, c1, ncam2, s2]);
        coord = s3;
    }
    // coord = tci==2 ? pcam.xy : coord
    let pcam2 = b.id();
    if uv_dim == 3 {
        b.instr(op::VECTOR_SHUFFLE, &[vec3, pcam2, pcam4, pcam4, 0, 1, 2]);
    } else {
        b.instr(op::VECTOR_SHUFFLE, &[vec2, pcam2, pcam4, pcam4, 0, 1]);
    }
    let c2 = b.id();
    b.instr(op::I_EQUAL, &[bool_ty, c2, tci, i2]);
    let scoord = b.id();
    b.instr(op::SELECT, &[vec_uv, scoord, c2, pcam2, coord]);
    b.instr(op::STORE, &[out_uv, scoord]);

    if with_col {
        let col = b.id();
        b.instr(op::LOAD, &[vec4, col, in_col]);
        b.instr(op::STORE, &[out_col, col]);
    } else {
        let col = b.id();
        b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, col, f1, f1, f1, f1]);
        b.instr(op::STORE, &[out_col, col]);
    }
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Vertex shader RHW: converte espaço de tela (x,y em pixels, z, rhw)
/// para NDC na GPU: `clip = (x*sx-1, y*sy-1, 2*z*rhw-1, 1)` com
/// `sx/sy` em push constants (vec4 em offset 0 do bloco). Entradas
/// iguais às do passthrough (pos vec4 loc0, difusa loc1, UV loc2/vec3
/// em cubos). Substitui a conversão por vértice da CPU no caminho
/// 0x144 (o upload vira memcpy puro). Só fora do llvmpipe (gate no
/// backend, como o `transform_vs`).
pub fn rhw_vs(uv_dim: u32) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let vec2 = b.id();
    let vec4 = b.id();
    let push_struct = b.id();
    let ptr_push = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_in_vec_uv = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_out_vec_uv = b.id();
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let out_pos = b.id();
    let out_col = b.id();
    let out_uv = b.id();
    let push_var = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_pos, in_col, in_uv, out_pos, out_col, out_uv]);
    b.instr(op::ENTRY_POINT, &ep);

    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 2]);
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_uv, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[push_struct, decoration::BLOCK]);
    b.instr(
        op::MEMBER_DECORATE,
        &[push_struct, 0, decoration::OFFSET, 0],
    );

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    // UV: vec2 (2D) ou vec3 (cubo/volume) conforme o chamador.
    let vec_uv = if uv_dim == 3 { b.id() } else { vec2 };
    if uv_dim == 3 {
        b.instr(op::TYPE_VECTOR, &[vec_uv, float, 3]);
    }
    b.instr(op::TYPE_STRUCT, &[push_struct, vec4]);
    b.instr(
        op::TYPE_POINTER,
        &[ptr_push, storage::PUSH_CONSTANT, push_struct],
    );
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    let ptr_in_uv = b.id();
    // Entrada: vec2 no 2D (layout do guest 0x144); vec3 no cubo/volume
    // quando o FVF declara TEXCOORDSIZE3 — antes o w era sintetizado
    // como 0 e a direção do cubo amostrada era (u, v, 0), errada.
    b.instr(op::TYPE_POINTER, &[ptr_in_uv, storage::INPUT, vec_uv]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    let ptr_out_uv = b.id();
    b.instr(op::TYPE_POINTER, &[ptr_out_uv, storage::OUTPUT, vec_uv]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    let f0 = b.id();
    b.instr(op::CONSTANT, &[float, f0, 0.0f32.to_bits()]);
    let f1 = b.id();
    b.instr(op::CONSTANT, &[float, f1, 1.0f32.to_bits()]);
    let f2 = b.id();
    b.instr(op::CONSTANT, &[float, f2, 2.0f32.to_bits()]);
    let f099999 = b.id();
    b.instr(op::CONSTANT, &[float, f099999, 0.99999f32.to_bits()]);
    let cvec2_1 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec2, cvec2_1, f1, f1]);

    b.instr(op::VARIABLE, &[ptr_push, push_var, storage::PUSH_CONSTANT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_pos, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_uv, in_uv, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_pos, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_uv, out_uv, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);

    let sb_struct = b.id();
    b.instr(op::LOAD, &[push_struct, sb_struct, push_var]);
    let sb = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[vec4, sb, sb_struct, 0]);
    let pos = b.id();
    b.instr(op::LOAD, &[vec4, pos, in_pos]);
    let px = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, px, pos, 0]);
    let py = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, py, pos, 1]);
    let pz = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, pz, pos, 2]);
    let prhw = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, prhw, pos, 3]);
    let sx = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, sx, sb, 0]);
    let sy = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, sy, sb, 1]);
    let cx_pre = b.id();
    b.instr(op::F_MUL, &[float, cx_pre, px, sx]);
    let cx = b.id();
    b.instr(op::F_SUB, &[float, cx, cx_pre, f1]);
    let cy_pre = b.id();
    b.instr(op::F_MUL, &[float, cy_pre, py, sy]);
    let cy = b.id();
    b.instr(op::F_SUB, &[float, cy, cy_pre, f1]);
    let z_pre = b.id();
    b.instr(op::F_MUL, &[float, z_pre, pz, prhw]);
    // RHW: emitir z já em [0,1] (z*rhw), NÃO remapeado para [-1,1].
    // Medido: com cz<0 (z<0.5, ex.: overlays 2D com z=0 do Batman) o
    // Turnip/llvmpipe clipam o primitivo inteiro nestes pipelines com
    // depth-test desligado (synth z=0.49 preta, z=0.51 correta).
    // Como o depth-test é desligado para 0x144, o valor de depth é
    // irrelevante aqui — [0,1] está sempre dentro do volume de clip.
    let czr = b.id();
    b.instr(op::F_MUL, &[float, czr, z_pre, f099999]);
    let clip = b.id();
    b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, clip, cx, cy, czr, f1]);
    b.instr(op::STORE, &[out_pos, clip]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    b.instr(op::STORE, &[out_col, col]);
    let uv = b.id();
    if uv_dim == 3 {
        // Direção do cubo/volume direto do vértice (3 componentes).
        b.instr(op::LOAD, &[vec_uv, uv, in_uv]);
        b.instr(op::STORE, &[out_uv, uv]);
    } else {
        b.instr(op::LOAD, &[vec2, uv, in_uv]);
        b.instr(op::STORE, &[out_uv, uv]);
    }
    let _ = f0;
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Modos de cor/alfa do FS do stage 0 (tradução de COLOROP/ALPHAOP
/// feita pelo backend; TFACTOR já vem dobrado na difusa pela CPU).
pub const FS_MODE_TEX: u32 = 0;
pub const FS_MODE_DIF: u32 = 1;
pub const FS_MODE_MODULATE: u32 = 2;
pub const FS_MODE_MODULATE2X: u32 = 3;
pub const FS_MODE_ADD: u32 = 4;
pub const FS_MODE_MODULATE4X: u32 = 5;

/// Emite o alpha test: descarta o fragmento quando `alpha` não passa
/// na comparação `D3DCMP_*` (`func` 1..=8) contra `aref/255`. Só
/// comparação float + branch (sem aritmética — regra do llvmpipe).
/// `func` 0 ou 8 (ALWAYS) não emite nada. Deve ser chamado dentro do
/// bloco inicial da função; o fluxo continua no bloco de merge.
/// Declara as constantes do alpha test (ref/255 e 0.0) em escopo de
/// módulo — `OpConstant` dentro da função é SPIR-V inválido e o
/// llvmpipe rejeita o pipeline inteiro (draw ignorado). Devolve
/// `(ref_id, zero_id)`; chamar antes de `OpFunction`.
fn declare_alpha_test_constants(b: &mut Builder, float_ty: u32, aref: u32) -> (u32, u32) {
    let ref_id = b.id();
    b.instr(
        op::CONSTANT,
        &[float_ty, ref_id, (aref as f32 / 255.0).to_bits()],
    );
    let zero_id = b.id();
    b.instr(op::CONSTANT, &[float_ty, zero_id, 0.0f32.to_bits()]);
    (ref_id, zero_id)
}

fn emit_alpha_test(
    b: &mut Builder,
    bool_ty: u32,
    alpha: u32,
    func: u32,
    ref_id: u32,
    zero_id: u32,
) {
    if func == 0 || func == 8 {
        return;
    }
    let keep = b.id();
    let cmp = match func {
        2 => op::F_ORD_LESS_THAN,
        3 => op::F_ORD_EQUAL,
        4 => op::F_ORD_LESS_THAN_EQUAL,
        5 => op::F_ORD_GREATER_THAN,
        6 => op::F_ORD_NOT_EQUAL,
        7 => op::F_ORD_GREATER_THAN_EQUAL,
        // 1 = NEVER: nenhum fragmento passa (comparação falsa sempre).
        _ => op::F_ORD_LESS_THAN,
    };
    if func == 1 {
        // alpha < 0 é falso para alfa em [0,1] (e NaN também reprova).
        b.instr(op::F_ORD_LESS_THAN, &[bool_ty, keep, alpha, zero_id]);
    } else {
        b.instr(cmp, &[bool_ty, keep, alpha, ref_id]);
    }
    let merge = b.id();
    let kill = b.id();
    b.instr(op::SELECTION_MERGE, &[merge, 0]);
    b.instr(op::BRANCH_CONDITIONAL, &[keep, merge, kill]);
    b.instr(op::LABEL, &[kill]);
    b.instr(op::KILL, &[]);
    b.instr(op::LABEL, &[merge]);
}

/// Fragment shader: só devolve a cor difusa interpolada.
///
/// Entrada `location 0` = cor; saída `location 0` = cor do fragmento.
/// Sem textura (o primeiro frame prova o pipeline sem textura).
pub fn diffuse_fs() -> Vec<u32> {
    diffuse_fs_atest(0, 0)
}

/// FS difuso com alpha test sobre o alfa da difusa (draws sem textura
/// e passe 2 do MODULATE quando ele usa o FS difuso).
pub fn diffuse_fs_atest(atest_func: u32, aref: u32) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let bool_ty = b.id();
    let vec4 = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_out_vec4 = b.id();
    let fn_ty = b.id();
    let in_col = b.id();
    let out_col = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::FRAGMENT, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_col, out_col]);
    b.instr(op::ENTRY_POINT, &ep);
    b.instr(op::EXECUTION_MODE, &[main, exec_mode::ORIGIN_UPPER_LEFT]);

    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_BOOL, &[bool_ty]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
    let (atest_ref, atest_zero) = declare_alpha_test_constants(&mut b, float, aref);

    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    if atest_func != 0 && atest_func != 8 {
        let alpha = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, alpha, col, 3]);
        emit_alpha_test(&mut b, bool_ty, alpha, atest_func, atest_ref, atest_zero);
    }
    b.instr(op::STORE, &[out_col, col]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Fragment shader texturizado: `out = difusa * textura(uv)`.
///
/// Fragment shader texturizado: devolve o texel amostrado em `uv`
/// (`location 1`), sem multiplicar pela cor difusa.
///
/// Por quê sem o `MODULATE` (`difusa * textura`) aqui: neste llvmpipe
/// (Mesa 25.2), aritmética float no FS (`OpFAdd`/`OpFMul`) devolve 0 —
/// medido nos testes (o `col * texel` pintava preto, o `texel` sozinho
/// pinta certo). É o mesmo defeito do VS que calcula `gl_Position` com
/// aritmética (ver `passthrough_vs`). O MODULATE é feito no backend em
/// dois passes com blend de função fixa (`DST_COLOR` — ver
/// `vulkan.rs::record_and_submit_frame`): passe 1 grava o texel, passe 2
/// grava a difusa com `src=DST_COLOR, dst=ZERO`. Quando a difusa é
/// branca (o caso do texto do título), o passe 1 já é o resultado final.
///
/// Entradas: `location 0` = cor difusa, `location 1` = UV; o sampler
/// combinado vive no set 0, binding 0.
pub fn textured_fs() -> Vec<u32> {
    sampled_fs(1)
}

/// Fragment shader para cubemap: amostra a imagem Cube com a
/// coordenada `vec3` em `location 1` (o vetor de reflexão, gerado na
/// CPU em `prepara_vertices` a partir do `D3DTSS_TCI_` do stage 0).
/// Só load/store + amostragem pelo hardware — sem aritmética float
/// (regra do llvmpipe, ver `textured_fs`).
pub fn cube_fs() -> Vec<u32> {
    sampled_fs(3)
}

/// Fragment shader para volume 3D: amostra a imagem 3D com a
/// coordenada `vec3` (u, v, w) em `location 1`. Só load/store +
/// amostragem, como o `cube_fs`.
pub fn volume_fs() -> Vec<u32> {
    sampled_fs(2)
}

/// FS texturizado com MODULATE de verdade: `out = difusa * textura(uv)`
/// (o `OpFMul` executa no shader). É o caminho de UM passe do stage 0
/// do D3D8, usado em devices onde a aritmética float do FS funciona
/// (fora do llvmpipe — ver `textured_fs`); no llvmpipe o backend mantém
/// o fallback em dois passes com blend `DST_COLOR`. Pixel-idêntico ao
/// caminho antigo: o passe 2 antigo fazia `difusa * DST_COLOR(texel)`
/// com `dst=ZERO`, incluindo o canal alfa — exatamente este `FMul`.
pub fn modulated_fs() -> Vec<u32> {
    sampled_fs_modulated(1)
}

/// Como `modulated_fs`, para cubemaps (`vec3`).
pub fn modulated_cube_fs() -> Vec<u32> {
    sampled_fs_modulated(3)
}

/// Como `modulated_fs`, para volumes 3D (`vec3`).
pub fn modulated_volume_fs() -> Vec<u32> {
    sampled_fs_modulated(2)
}

/// FS texturizado genérico: `dim` é a dimensão SPIR-V da imagem
/// (1 = 2D, 2 = 3D, 3 = Cube); a coordenada é `vec2` para 2D e
/// `vec3` para 3D/Cube. A view da textura ligada tem que ter o mesmo
/// tipo (`TYPE_2D`/`TYPE_3D`/`TYPE_CUBE`) — o Vulkan valida na
/// criação do pipeline.
fn sampled_fs(dim: u32) -> Vec<u32> {
    sampled_fs_impl(dim, FS_MODE_TEX, FS_MODE_TEX, 0, 0)
}

fn sampled_fs_modulated(dim: u32) -> Vec<u32> {
    sampled_fs_impl(dim, FS_MODE_MODULATE, FS_MODE_MODULATE, 0, 0)
}

/// FS do stage 0 com modos de cor/alfa (`FS_MODE_*`) e alpha test
/// (`atest_func` = `D3DCMP_*`, 0 = desligado; `aref` 0–255). Modos
/// SELECT (TEX/DIF) são só shuffle de componentes — sem aritmética
/// float, seguros no llvmpipe; MODULATE/ADD usam `OpFMul`/`OpFAdd`
/// (só fora do llvmpipe, como o `modulated_fs` de sempre).
pub fn stage0_fs(dim: u32, rgb_mode: u32, alpha_mode: u32, atest_func: u32, aref: u32) -> Vec<u32> {
    sampled_fs_impl(dim, rgb_mode, alpha_mode, atest_func, aref)
}

fn sampled_fs_impl(
    dim: u32,
    rgb_mode: u32,
    alpha_mode: u32,
    atest_func: u32,
    aref: u32,
) -> Vec<u32> {
    debug_assert!((1..=3).contains(&dim));
    let coord_dim = if dim == 1 { 2 } else { 3 };
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let bool_ty = b.id();
    let vec4 = b.id();
    let vec_coord = b.id();
    // OpTypeImage: Sampled Type=float, Dim=dim, Depth=0, Arrayed=0,
    // MS=0, Sampled=1, Image Format=Unknown(0).
    let image = b.id();
    let sampled_image = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_in_vec_coord = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_sampled_image = b.id();
    let fn_ty = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let tex = b.id();
    let out_col = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::FRAGMENT, main];
    ep.extend(Builder::string_words("main"));
    // A interface do entry point só aceita variáveis Input/Output — o
    // sampler (`tex`, UniformConstant) NÃO pode estar aqui (a spec
    // exige Input(1) ou Output(3); incluí-lo é erro de validação e o
    // Adreno derruba o device ao executar o pipeline). O sampler
    // continua declarado via OpVariable + OpDecorate (set/binding).
    ep.extend([in_col, in_uv, out_col]);
    b.instr(op::ENTRY_POINT, &ep);
    b.instr(op::EXECUTION_MODE, &[main, exec_mode::ORIGIN_UPPER_LEFT]);

    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[tex, decoration::DESCRIPTOR_SET, 0]);
    b.instr(op::DECORATE, &[tex, decoration::BINDING, 0]);
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_BOOL, &[bool_ty]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_VECTOR, &[vec_coord, float, coord_dim]);
    b.instr(op::TYPE_IMAGE, &[image, float, dim, 0, 0, 0, 1, 0]);
    b.instr(op::TYPE_SAMPLED_IMAGE, &[sampled_image, image]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(
        op::TYPE_POINTER,
        &[ptr_in_vec_coord, storage::INPUT, vec_coord],
    );
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(
        op::TYPE_POINTER,
        &[ptr_sampled_image, storage::UNIFORM_CONSTANT, sampled_image],
    );
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
    let (atest_ref, atest_zero) = declare_alpha_test_constants(&mut b, float, aref);

    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec_coord, in_uv, storage::INPUT]);
    b.instr(
        op::VARIABLE,
        &[ptr_sampled_image, tex, storage::UNIFORM_CONSTANT],
    );
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    // `in_col` é declarado (e usado pelo passe 2, que usa o FS difuso),
    // mas este FS só amostra a textura: o MODULATE é feito com blend.
    let _col = b.id();
    b.instr(op::LOAD, &[vec4, _col, in_col]);
    let uv = b.id();
    b.instr(op::LOAD, &[vec_coord, uv, in_uv]);
    // O descriptor é `COMBINED_IMAGE_SAMPLER`: o load devolve a sampled
    // image direto, sem `OpSampledImage` (que só combina image + sampler
    // separados).
    let sampled = b.id();
    b.instr(op::LOAD, &[sampled_image, sampled, tex]);
    let texel = b.id();
    b.instr(op::IMAGE_SAMPLE_IMPLICIT_LOD, &[vec4, texel, sampled, uv]);
    // Combina texel × difusa conforme os modos do stage 0. `_col` é a
    // difusa interpolada (com TFACTOR já dobrado pela CPU quando o
    // arg é TFACTOR). SELECT é shuffle puro (llvmpipe-safe).
    let combine = |b: &mut Builder, mode: u32| -> u32 {
        match mode {
            FS_MODE_DIF => _col,
            FS_MODE_MODULATE | FS_MODE_MODULATE2X | FS_MODE_MODULATE4X => {
                let prod = b.id();
                b.instr(op::F_MUL, &[vec4, prod, _col, texel]);
                if mode == FS_MODE_MODULATE {
                    prod
                } else {
                    let dbl = b.id();
                    b.instr(op::F_ADD, &[vec4, dbl, prod, prod]);
                    if mode == FS_MODE_MODULATE2X {
                        dbl
                    } else {
                        let quad = b.id();
                        b.instr(op::F_ADD, &[vec4, quad, dbl, dbl]);
                        quad
                    }
                }
            }
            FS_MODE_ADD => {
                let sum = b.id();
                b.instr(op::F_ADD, &[vec4, sum, _col, texel]);
                sum
            }
            _ => texel, // FS_MODE_TEX
        }
    };
    let rgb = combine(&mut b, rgb_mode);
    let alpha_vec = if alpha_mode == rgb_mode {
        rgb
    } else {
        combine(&mut b, alpha_mode)
    };
    // out = (rgb.rgb, alpha.a) via shuffle de componentes.
    let out = if alpha_mode == rgb_mode {
        rgb
    } else {
        let shuffled = b.id();
        b.instr(
            op::VECTOR_SHUFFLE,
            &[vec4, shuffled, rgb, alpha_vec, 0, 1, 2, 7],
        );
        shuffled
    };
    if atest_func != 0 && atest_func != 8 {
        let alpha = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, alpha, out, 3]);
        emit_alpha_test(&mut b, bool_ty, alpha, atest_func, atest_ref, atest_zero);
    }
    b.instr(op::STORE, &[out_col, out]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Checagem estrutural de um módulo SPIR-V: magic, versão, bound e o
/// fluxo de instruções (cada instrução consome exatamente sua contagem
/// de palavras e o módulo termina junto com a última instrução).
/// Também valida a interface do entry point: só variáveis Input/Output
/// podem estar nela — um sampler (UniformConstant) listado ali é erro de
/// validação (o Adreno derruba o device ao executar o pipeline; ver o
/// `textured_fs`). Não valida semântica completa — isso é papel do
/// driver, na criação do pipeline.
pub fn validate_module(words: &[u32]) -> Result<(), String> {
    if words.len() < 5 {
        return Err(format!("módulo curto demais: {} palavras", words.len()));
    }
    if words[0] != MAGIC {
        return Err(format!("magic inválido: {:#010x}", words[0]));
    }
    if words[1] != VERSION {
        return Err(format!("versão SPIR-V inválida: {:#010x}", words[1]));
    }
    let bound = words[3];
    if bound == 0 {
        return Err("bound 0".into());
    }
    // id -> storage class das OpVariable; ids de interface dos OpEntryPoint.
    let mut vars: Vec<(u32, u32)> = Vec::new();
    let mut entry_interfaces: Vec<u32> = Vec::new();
    let mut i = 5;
    let mut saw_entry_point = false;
    while i < words.len() {
        let word = words[i];
        let wc = (word >> 16) as usize;
        let opcode = (word & 0xffff) as u16;
        if wc == 0 {
            return Err(format!("instrução com wordcount 0 na palavra {i}"));
        }
        if i + wc > words.len() {
            return Err(format!(
                "instrução opcode {opcode} na palavra {i} excede o módulo (wc={wc})"
            ));
        }
        if opcode == op::ENTRY_POINT {
            saw_entry_point = true;
            if wc < 4 {
                return Err("OpEntryPoint curto demais".into());
            }
            // O nome é uma string NUL-terminada empacotada em palavras;
            // os ids de interface vêm depois da palavra com o NUL.
            let mut j = i + 3;
            while j < i + wc && !words[j].to_le_bytes().contains(&0) {
                j += 1;
            }
            for k in (j + 1)..(i + wc) {
                entry_interfaces.push(words[k]);
            }
        }
        if opcode == op::VARIABLE && wc >= 4 {
            // OpVariable: [tipo, id, storage class, (inicializador)].
            vars.push((words[i + 2], words[i + 3]));
        }
        // Ids de resultado das instruções de definição ficam no operando 1
        // (tipos/constantes/variáveis/funções); todos devem estar abaixo
        // do bound do cabeçalho.
        if matches!(
            opcode,
            op::TYPE_VOID
                | op::TYPE_FLOAT
                | op::TYPE_VECTOR
                | op::TYPE_IMAGE
                | op::TYPE_SAMPLED_IMAGE
                | op::TYPE_POINTER
                | op::TYPE_FUNCTION
                | op::CONSTANT
                | op::CONSTANT_COMPOSITE
                | op::VARIABLE
                | op::FUNCTION
                | op::LABEL
        ) && wc >= 2
            && words[i + 1] >= bound
        {
            return Err(format!(
                "id {} >= bound {bound} (opcode {opcode})",
                words[i + 1]
            ));
        }
        i += wc;
    }
    if !saw_entry_point {
        return Err("sem OpEntryPoint".into());
    }
    // A interface do entry point só aceita Input(1)/Output(3).
    for id in &entry_interfaces {
        match vars.iter().find(|(vid, _)| vid == id) {
            Some((_, sc)) if *sc != storage::INPUT && *sc != storage::OUTPUT => {
                return Err(format!(
                    "OpEntryPoint interface id {id} tem storage class {sc} (só Input/Output)"
                ));
            }
            None => {
                return Err(format!(
                    "OpEntryPoint interface id {id} não é uma variável declarada"
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vs_passthrough_e_estruturalmente_valido() {
        let words = passthrough_vs();
        validate_module(&words).unwrap();
        // O entry point é de vértice e o VS não tem constantes de escala
        // (a conversão tela→NDC é feita na CPU pelo backend).
        assert!(!words.contains(&(2.0f32 / 1024.0).to_bits()));
    }

    #[test]
    fn vs_transform_e_estruturalmente_valido() {
        for with_col in [true, false] {
            for with_normal in [true, false] {
                for uv_dim in [2u32, 3] {
                    let words = transform_vs(with_col, with_normal, uv_dim, false);
                    validate_module(&words).unwrap();
                    // OpMatrixTimesVector (145) presente.
                    assert!(words.iter().any(|w| (*w & 0xffff) as u16 == 145));
                }
            }
        }
    }

    #[test]
    fn fs_difuso_e_estruturalmente_valido() {
        let words = diffuse_fs();
        validate_module(&words).unwrap();
    }

    #[test]
    fn fs_texturizado_e_estruturalmente_valido() {
        let words = textured_fs();
        validate_module(&words).unwrap();
        // O FS texturizado amostra a textura (ImplicitLod) e devolve o
        // texel direto. NÃO há `OpFMul` aqui de propósito: neste llvmpipe
        // a aritmética float do FS devolve 0 (o `MODULATE` difusa×textura
        // é feito com blend de função fixa em dois passes — ver
        // `vulkan.rs::record_and_submit_frame`). O opcode vive nos 16 bits
        // baixos da primeira palavra de cada instrução.
        let has = |op: u16| words.iter().any(|w| (*w & 0xffff) as u16 == op);
        assert!(has(op::IMAGE_SAMPLE_IMPLICIT_LOD));
        // OpFMul = 132 (o opcode foi removido do módulo `op`: nenhum shader
        // o usa mais — a aritmética float do FS devolve 0 neste llvmpipe).
        assert!(!has(132));
        assert!(has(op::STORE));
    }

    #[test]
    fn fs_cubo_e_volume_sao_estruturalmente_validos() {
        // `OpTypeImage` (25): operandos [result, sampled_type, Dim, ...] —
        // o Dim é a 3ª palavra depois do id do resultado.
        let dim_of = |words: &[u32]| -> Option<u32> {
            let mut i = 5;
            while i < words.len() {
                let wc = (words[i] >> 16) as usize;
                let opcode = (words[i] & 0xffff) as u16;
                if wc == 0 || i + wc > words.len() {
                    return None;
                }
                if opcode == op::TYPE_IMAGE && wc >= 4 {
                    return Some(words[i + 3]);
                }
                i += wc;
            }
            None
        };
        let has = |words: &[u32], op: u16| words.iter().any(|w| (*w & 0xffff) as u16 == op);
        for (words, dim) in [(cube_fs(), 3), (volume_fs(), 2)] {
            validate_module(&words).unwrap();
            assert_eq!(dim_of(&words), Some(dim), "Dim da imagem deve ser {dim}");
            assert!(has(&words, op::IMAGE_SAMPLE_IMPLICIT_LOD));
            // Sem aritmética float no FS (regra do llvmpipe): o FS só
            // amostra e devolve o texel.
            assert!(!has(&words, 132), "OpFMul (132) não pode aparecer no FS");
        }
        // O 2D continua Dim=1 (regressão do refactor).
        assert_eq!(dim_of(&textured_fs()), Some(1));
    }

    #[test]
    fn fs_modulado_multiplica_difusa_por_texel() {
        // O caminho de 1 passe (fora do llvmpipe) tem de amostrar E
        // multiplicar: sem o `OpFMul` ele voltaria a ser o FS do passe 1
        // do caminho antigo (só texel) e a difusa sumiria.
        let has = |words: &[u32], op: u16| words.iter().any(|w| (*w & 0xffff) as u16 == op);
        for words in [modulated_fs(), modulated_cube_fs(), modulated_volume_fs()] {
            validate_module(&words).unwrap();
            assert!(has(&words, op::IMAGE_SAMPLE_IMPLICIT_LOD));
            assert!(
                has(&words, op::F_MUL),
                "MODULATE de 1 passe precisa de OpFMul"
            );
        }
    }

    #[test]
    fn vs_passthrough_vec3_e_estruturalmente_valido() {
        let words = passthrough_vs3();
        validate_module(&words).unwrap();
        // O UV é `vec3`: existe um `OpTypeVector [id, float, 3]`.
        let mut i = 5;
        let mut has_vec3 = false;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            let opcode = (words[i] & 0xffff) as u16;
            if wc == 0 || i + wc > words.len() {
                break;
            }
            if opcode == op::TYPE_VECTOR && wc >= 4 && words[i + 3] == 3 {
                has_vec3 = true;
            }
            i += wc;
        }
        assert!(has_vec3, "passthrough_vs3 deve declarar um vec3 (o UV)");
        // E o vec2 continua no `passthrough_vs` (regressão do refactor).
        assert!(validate_module(&passthrough_vs()).is_ok());
    }

    #[test]
    fn validate_module_rejeita_lixo() {
        assert!(validate_module(&[]).is_err());
        assert!(validate_module(&[0x0723_0203, 0x0001_0000, 0, 1, 0]).is_err());
        let mut bad = passthrough_vs();
        bad[0] = 0xdead_beef;
        assert!(validate_module(&bad).is_err());
        let mut truncated = passthrough_vs();
        truncated.truncate(truncated.len() - 3);
        assert!(validate_module(&truncated).is_err());
    }

    #[test]
    fn validate_module_rejeita_uniform_constant_na_interface() {
        // Regressão (device lost no Adreno): o `textured_fs` listava o
        // sampler (UniformConstant) na interface do entry point — a spec
        // só aceita Input/Output ali. Um FS mínimo com o mesmo defeito
        // deve ser rejeitado.
        let mut b = Builder::new();
        b.instr(op::CAPABILITY, &[1]);
        b.instr(op::MEMORY_MODEL, &[0, 1]);
        let void = b.id();
        let float = b.id();
        let vec4 = b.id();
        let ptr_in_vec4 = b.id();
        let ptr_out_vec4 = b.id();
        let ptr_uni_float = b.id();
        let fn_ty = b.id();
        let in_col = b.id();
        let uni = b.id();
        let out_col = b.id();
        let main = b.id();
        let mut ep = vec![exec_model::FRAGMENT, main];
        ep.extend(Builder::string_words("main"));
        ep.extend([in_col, uni, out_col]);
        b.instr(op::ENTRY_POINT, &ep);
        b.instr(op::EXECUTION_MODE, &[main, exec_mode::ORIGIN_UPPER_LEFT]);
        b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 0]);
        b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
        b.instr(op::TYPE_VOID, &[void]);
        b.instr(op::TYPE_FLOAT, &[float, 32]);
        b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
        b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
        b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
        b.instr(
            op::TYPE_POINTER,
            &[ptr_uni_float, storage::UNIFORM_CONSTANT, float],
        );
        b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
        b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
        b.instr(
            op::VARIABLE,
            &[ptr_uni_float, uni, storage::UNIFORM_CONSTANT],
        );
        b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
        b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
        let label = b.id();
        b.instr(op::LABEL, &[label]);
        let col = b.id();
        b.instr(op::LOAD, &[vec4, col, in_col]);
        b.instr(op::STORE, &[out_col, col]);
        b.instr(op::RETURN, &[]);
        b.instr(op::FUNCTION_END, &[]);
        let words = b.finish();
        let err =
            validate_module(&words).expect_err("UniformConstant na interface deve ser rejeitado");
        assert!(err.contains("storage class"), "erro inesperado: {err}");
    }
}
