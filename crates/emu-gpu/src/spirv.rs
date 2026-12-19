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
    pub const F_ORD_EQUAL: u16 = 180;
    pub const F_ORD_NOT_EQUAL: u16 = 182;
    pub const F_ORD_LESS_THAN: u16 = 184;
    pub const F_ORD_GREATER_THAN: u16 = 186;
    pub const F_ORD_LESS_THAN_EQUAL: u16 = 188;
    pub const F_ORD_GREATER_THAN_EQUAL: u16 = 190;
    pub const F_DIV: u16 = 136;
    pub const DOT: u16 = 148;
    pub const SELECTION_MERGE: u16 = 247;
    pub const BRANCH_CONDITIONAL: u16 = 250;
    pub const KILL: u16 = 252;
    /// `FClamp` do GLSL.std.450.
    pub const GLSL_FCLAMP: u32 = 43;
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
    pub const FUNCTION: u32 = 7;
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
    pub const POINT_SIZE: u32 = 1;
    pub const POINT_COORD: u32 = 16;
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
    let bvec2 = b.id();
    let bvec3 = b.id();
    let mat4 = b.id();
    let push_struct = b.id();
    let ptr_push = b.id();
    let ubo_struct = b.id();
    let ptr_ubo = b.id();
    let ubo_var = b.id();
    let ptr_in_vec3 = b.id();
    // Ponteiro da UV: com uv_dim=3 ele É o ptr_in_vec3 (declarar
    // outro OpTypePointer Input vec3 é SPIR-V inválido).
    let ptr_in_uv = if uv_dim == 3 { ptr_in_vec3 } else { b.id() };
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
    b.instr(op::TYPE_VECTOR, &[bvec2, bool_ty, 2]);
    b.instr(op::TYPE_VECTOR, &[bvec3, bool_ty, 3]);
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
    if uv_dim != 3 {
        b.instr(op::TYPE_POINTER, &[ptr_in_uv, storage::INPUT, vec_uv]);
    }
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
    let f2 = b.id();
    b.instr(op::CONSTANT, &[float, f2, 2.0f32.to_bits()]);
    let f4 = b.id();
    b.instr(op::CONSTANT, &[float, f4, 4.0f32.to_bits()]);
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
    b.instr(op::VARIABLE, &[ptr_in_uv, in_uv, storage::INPUT]);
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
        // OpSelect com resultado vetor exige condição vetor do mesmo
        // tamanho (condição escalar é SPIR-V inválido — spirv-val
        // rejeita; llvmpipe tolera, compilador Adreno pode travar).
        let viewer_ne3 = b.id();
        b.instr(
            op::COMPOSITE_CONSTRUCT,
            &[bvec3, viewer_ne3, viewer_ne, viewer_ne, viewer_ne],
        );
        b.instr(op::SELECT, &[vec3, eye, viewer_ne3, eye_local, c001]);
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
        // A esfera é sempre vec2: com uv_dim=3 o `ncam2` acima é vec3 e
        // usá-lo num OpVectorTimesScalar de resultado vec2 é SPIR-V
        // inválido (tipo do operando != tipo do resultado) — o llvmpipe
        // tolera, o Adreno pode rejeitar o pipeline.
        let ncam_xy = b.id();
        b.instr(op::VECTOR_SHUFFLE, &[vec2, ncam_xy, ncam, ncam, 0, 1]);
        let sphere_scaled = b.id();
        b.instr(
            op::VECTOR_TIMES_SCALAR,
            &[vec2, sphere_scaled, ncam_xy, f05],
        );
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
        let c4v = b.id();
        if uv_dim == 3 {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec3, c4v, c4, c4, c4]);
        } else {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec2, c4v, c4, c4]);
        }
        let s1 = b.id();
        b.instr(op::SELECT, &[vec_uv, s1, c4v, sphere, coord]);
        let c3 = b.id();
        b.instr(op::I_EQUAL, &[bool_ty, c3, tci, i3]);
        let c3v = b.id();
        if uv_dim == 3 {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec3, c3v, c3, c3, c3]);
        } else {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec2, c3v, c3, c3]);
        }
        let s2 = b.id();
        b.instr(op::SELECT, &[vec_uv, s2, c3v, refl2, s1]);
        let c1 = b.id();
        b.instr(op::I_EQUAL, &[bool_ty, c1, tci, i1]);
        let c1v = b.id();
        if uv_dim == 3 {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec3, c1v, c1, c1, c1]);
        } else {
            b.instr(op::COMPOSITE_CONSTRUCT, &[bvec2, c1v, c1, c1]);
        }
        let s3 = b.id();
        b.instr(op::SELECT, &[vec_uv, s3, c1v, ncam2, s2]);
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
    let c2v = b.id();
    if uv_dim == 3 {
        b.instr(op::COMPOSITE_CONSTRUCT, &[bvec3, c2v, c2, c2, c2]);
    } else {
        b.instr(op::COMPOSITE_CONSTRUCT, &[bvec2, c2v, c2, c2]);
    }
    let scoord = b.id();
    b.instr(op::SELECT, &[vec_uv, scoord, c2v, pcam2, coord]);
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
    let glsl_set = b.id();
    {
        let mut ops = vec![glsl_set];
        ops.extend(Builder::string_words("GLSL.std.450"));
        b.instr(op::EXT_INST_IMPORT, &ops);
    }
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let vec2 = b.id();
    let vec4 = b.id();
    let push_struct = b.id();
    let ptr_push = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_out_vec4 = b.id();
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
    // RHW: emitir z já em [0,1] (clamp(z*rhw, 0, 1)), NÃO remapeado para
    // [-1,1]. Medido: com cz<0 (z<0.5, ex.: overlays 2D com z=0 do
    // Batman) o Turnip/llvmpipe clipam o primitivo inteiro nestes
    // pipelines com depth-test desligado (synth z=0.49 preta, z=0.51
    // correta). Como o depth-test é desligado para 0x144, o valor de
    // depth é irrelevante aqui — [0,1] está sempre dentro do volume de
    // clip. O FClamp replica o `clamp(0,1)` do caminho CPU
    // (`prepara_vertices_ex`), sem divergência p/ z*rhw fora de [0,1];
    // o ×0.99999 evita o plano z=1 exato na borda do volume de clip.
    let z_clamped = b.id();
    b.instr(
        op::EXT_INST,
        &[float, z_clamped, glsl_set, op::GLSL_FCLAMP, z_pre, f0, f1],
    );
    let czr = b.id();
    b.instr(op::F_MUL, &[float, czr, z_clamped, f099999]);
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
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

/// Fragment shader: só devolve a cor difusa interpolada.
///
/// Entrada `location 0` = cor; saída `location 0` = cor do fragmento.
/// Sem textura (o primeiro frame prova o pipeline sem textura).
pub fn diffuse_fs() -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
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
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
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
    sampled_fs_impl(dim, false)
}

fn sampled_fs_modulated(dim: u32) -> Vec<u32> {
    sampled_fs_impl(dim, true)
}

fn sampled_fs_impl(dim: u32, modulate: bool) -> Vec<u32> {
    debug_assert!((1..=3).contains(&dim));
    let coord_dim = if dim == 1 { 2 } else { 3 };
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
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
    let out = if modulate {
        // MODULATE em 1 passe: `difusa * texel` (ver `modulated_fs`).
        // `_col` (load acima) é a difusa interpolada.
        let prod = b.id();
        b.instr(op::F_MUL, &[vec4, prod, _col, texel]);
        prod
    } else {
        texel
    };
    b.instr(op::STORE, &[out_col, out]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);

    b.finish()
}

// ---------------------------------------------------------------------------
// Fase 3 (ACHADO-022/023/028): FS gerado por combinação da cadeia TSS,
// alpha test com OpKill e VS passthrough estendido (specular, UVs de
// stages extras, PointSize).
//
// Regra llvmpipe: o FS de cadeia usa aritmética float (OpFMul/OpFAdd)
// e por isso só é usado fora do llvmpipe (`use_modulate_fs`); lá o
// backend decompõe a cadeia em passes de blend de função fixa com os
// FS `pass_fs` (só load/sample/kill — comparação float + branch não
// é aritmética e funciona no llvmpipe, como a branch
// fix/adreno-regress já provou headless).
// ---------------------------------------------------------------------------

/// Um stage no FS de cadeia: dimensão da textura (0 = sem textura,
/// 1 = 2D, 2 = 3D, 3 = Cube) + operação/argumentos crus do D3D8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FsStage {
    pub dim: u32,
    pub color_op: u8,
    pub color_arg1: u32,
    pub color_arg2: u32,
    pub color_arg0: u32,
    pub alpha_op: u8,
    pub alpha_arg1: u32,
    pub alpha_arg2: u32,
    pub alpha_arg0: u32,
    pub result_arg: u32,
}

/// Especificação completa de um FS de cadeia (chave de cache).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FsSpec {
    pub stages: Vec<FsStage>,
    /// Alpha test: função `D3DCMP_*` (0 = desligado). A ref (0..255)
    /// NÃO entra mais aqui: vai como push constant do FS (20 B com o
    /// tfactor) — cozida no módulo, cada ref/factor distinto gerava um
    /// shader+pipeline novo (explosão de variantes; ver `chain_fs`).
    pub atest_func: u32,
    pub point_sprite: bool,
    /// Entrada specular (location 2) presente.
    pub specular: bool,
    /// UVs extras (stages 1..) como `vec3` em locations 3...
    pub extra_uvs: u8,
    /// Dimensão da UV do stage 0 (2 ou 3).
    pub uv0_dim: u32,
}

impl FsSpec {
    /// Forma canônica p/ chave de cache: zera campos que o `chain_fs`
    /// avalia mas cujo valor NÃO chega à saída (o `eval_op` devolve
    /// `a1`/`a2`/`current` conforme o op; os args são computados mas
    /// mortos quando o op não os usa). Sem isto, draws idênticos na
    /// GPU com `arg0`/`tfactor` diferentes no estado do jogo criavam
    /// módulo+pipeline novos por combinação (contagem de pipelines do
    /// Antz: 355 na tela-título). Saída pixel-idêntica por construção:
    /// cada regra espelha um braço do `eval_op`/`arg` acima.
    pub fn canonical(mut self) -> Self {
        fn canon_triple(op: u8, a1: &mut u32, a2: &mut u32, a0: &mut u32) {
            // arg0 só é lido por MULTIPLYADD(25)/LERP(26).
            if !matches!(op, 25 | 26) {
                *a0 = 0;
            }
            match op {
                // SELECTARG1(2)/PREMODULATE(17): só a1 (ops
                // desconhecidos ficam conservadores, com a2 vivo).
                2 | 17 => *a2 = 0,
                // SELECTARG2(3): só a2.
                3 => *a1 = 0,
                _ => {}
            }
        }
        for st in &mut self.stages {
            canon_triple(
                st.color_op,
                &mut st.color_arg1,
                &mut st.color_arg2,
                &mut st.color_arg0,
            );
            canon_triple(
                st.alpha_op,
                &mut st.alpha_arg1,
                &mut st.alpha_arg2,
                &mut st.alpha_arg0,
            );
        }
        // tfactor/atest_ref não vivem mais na spec: são push constants
        // do FS (20 B por draw), então nenhum valor morto precisa de
        // normalização p/ colapsar a chave do cache.
        self
    }
}

/// Declara constantes do alpha test em escopo de módulo (OpConstant
/// dentro da função é SPIR-V inválido). Devolve `(ref, zero)`.
fn declare_atest_constants(b: &mut Builder, float_ty: u32, aref: u32) -> (u32, u32) {
    let ref_id = b.id();
    b.instr(
        op::CONSTANT,
        &[float_ty, ref_id, (aref as f32 / 255.0).to_bits()],
    );
    let zero_id = b.id();
    b.instr(op::CONSTANT, &[float_ty, zero_id, 0.0f32.to_bits()]);
    (ref_id, zero_id)
}

/// Emite o alpha test: `OpKill` quando `alpha` não passa na
/// comparação `D3DCMP_*` contra `aref/255`. Só comparação + branch.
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
    match func {
        1 => b.instr(op::F_ORD_LESS_THAN, &[bool_ty, keep, alpha, zero_id]), // NEVER
        2 => b.instr(op::F_ORD_LESS_THAN, &[bool_ty, keep, alpha, ref_id]),
        3 => b.instr(op::F_ORD_EQUAL, &[bool_ty, keep, alpha, ref_id]),
        4 => b.instr(op::F_ORD_LESS_THAN_EQUAL, &[bool_ty, keep, alpha, ref_id]),
        5 => b.instr(op::F_ORD_GREATER_THAN, &[bool_ty, keep, alpha, ref_id]),
        6 => b.instr(op::F_ORD_NOT_EQUAL, &[bool_ty, keep, alpha, ref_id]),
        _ => b.instr(
            op::F_ORD_GREATER_THAN_EQUAL,
            &[bool_ty, keep, alpha, ref_id],
        ),
    }
    let merge = b.id();
    let kill = b.id();
    b.instr(op::SELECTION_MERGE, &[merge, 0]);
    b.instr(op::BRANCH_CONDITIONAL, &[keep, merge, kill]);
    b.instr(op::LABEL, &[kill]);
    b.instr(op::KILL, &[]);
    b.instr(op::LABEL, &[merge]);
}

/// FS de passe para o caminho llvmpipe (blend de função fixa):
/// `mode` 0 = texel amostrado, 1 = difusa; com alpha test opcional.
/// `dim` como em `FsStage`; `point_sprite` usa `gl_PointCoord`.
pub fn pass_fs(
    dim: u32,
    mode: u8,
    atest_func: u32,
    atest_ref: u32,
    point_sprite: bool,
) -> Vec<u32> {
    // dim 0 = passe sem textura (difusa/fog): a UV de entrada continua
    // vec2, casando com a saída do VS — vec3 aqui deixava o componente 2
    // da location 1 sem produtor (erro de validação de interface).
    let coord_dim = if dim == 2 || dim == 3 { 3 } else { 2 };
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]);
    b.instr(op::MEMORY_MODEL, &[0, 1]);
    let void = b.id();
    let float = b.id();
    let bool_ty = b.id();
    let vec2 = b.id();
    let vec4 = b.id();
    // coord_dim=2 reusa vec2/ptr_in_vec2: tipo duplicado é SPIR-V
    // inválido (ver chain_fs).
    let vec_coord = if coord_dim == 2 { vec2 } else { b.id() };
    let image = b.id();
    let sampled_image = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_in_vec2 = b.id();
    let ptr_in_coord = if coord_dim == 2 { ptr_in_vec2 } else { b.id() };
    let ptr_out_vec4 = b.id();
    let ptr_sampled = b.id();
    let fn_ty = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let in_pc = b.id();
    let tex = b.id();
    let out_col = b.id();
    let main = b.id();
    let mut ep = vec![exec_model::FRAGMENT, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_col, in_uv, out_col]);
    if point_sprite {
        ep.push(in_pc);
    }
    b.instr(op::ENTRY_POINT, &ep);
    b.instr(op::EXECUTION_MODE, &[main, exec_mode::ORIGIN_UPPER_LEFT]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 1]);
    if point_sprite {
        b.instr(
            op::DECORATE,
            &[in_pc, decoration::BUILT_IN, built_in::POINT_COORD],
        );
    }
    b.instr(op::DECORATE, &[tex, decoration::DESCRIPTOR_SET, 0]);
    b.instr(op::DECORATE, &[tex, decoration::BINDING, 0]);
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_BOOL, &[bool_ty]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    if coord_dim != 2 {
        b.instr(op::TYPE_VECTOR, &[vec_coord, float, coord_dim]);
    }
    b.instr(op::TYPE_IMAGE, &[image, float, dim.max(1), 0, 0, 0, 1, 0]);
    b.instr(op::TYPE_SAMPLED_IMAGE, &[sampled_image, image]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec2, storage::INPUT, vec2]);
    if coord_dim != 2 {
        b.instr(op::TYPE_POINTER, &[ptr_in_coord, storage::INPUT, vec_coord]);
    }
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(
        op::TYPE_POINTER,
        &[ptr_sampled, storage::UNIFORM_CONSTANT, sampled_image],
    );
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
    let (aref_id, zero_id) = declare_atest_constants(&mut b, float, atest_ref);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_coord, in_uv, storage::INPUT]);
    if point_sprite {
        b.instr(op::VARIABLE, &[ptr_in_vec2, in_pc, storage::INPUT]);
    }
    b.instr(op::VARIABLE, &[ptr_sampled, tex, storage::UNIFORM_CONSTANT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    let out = if mode == 1 {
        col
    } else {
        let uv = if point_sprite && dim == 1 {
            let pc = b.id();
            b.instr(op::LOAD, &[vec2, pc, in_pc]);
            pc
        } else {
            let uv = b.id();
            b.instr(op::LOAD, &[vec_coord, uv, in_uv]);
            uv
        };
        let sampled = b.id();
        b.instr(op::LOAD, &[sampled_image, sampled, tex]);
        let texel = b.id();
        b.instr(op::IMAGE_SAMPLE_IMPLICIT_LOD, &[vec4, texel, sampled, uv]);
        texel
    };
    if atest_func != 0 {
        let alpha = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[float, alpha, out, 3]);
        emit_alpha_test(&mut b, bool_ty, alpha, atest_func, aref_id, zero_id);
    }
    b.instr(op::STORE, &[out_col, out]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);
    b.finish()
}

/// FS difuso com alpha test (draws sem textura / passe difuso).
pub fn diffuse_fs_atest(atest_func: u32, atest_ref: u32) -> Vec<u32> {
    pass_fs(1, 1, atest_func, atest_ref, false)
}

/// VS passthrough estendido (CPU pré-transforma): entradas pos(0),
/// difusa(1), uv0(2), specular(3, opcional), UVs extras `vec3`
/// (4...), point size float (última, opcional → `gl_PointSize`).
/// Saídas: difusa(0), uv0(1), specular(2, se houver), extras(3...).
/// Só load/store (regra llvmpipe).
pub fn passthrough_vs_ex(uv_dim: u32, extra_uvs: u8, specular: bool, point_size: bool) -> Vec<u32> {
    // OpTypeVector só aceita 2..=4 componentes: fora disso o módulo
    // inteiro é inválido (vec1/vec5) — nunca emitir.
    let uv_dim = uv_dim.clamp(2, 4);
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]);
    b.instr(op::MEMORY_MODEL, &[0, 1]);
    let void = b.id();
    let float = b.id();
    let vec3 = b.id();
    let vec4 = b.id();
    // uv_dim 3/4 reusa vec3/vec4 (e os ponteiros): tipo duplicado é
    // SPIR-V inválido (ver chain_fs).
    let vec_uv = match uv_dim {
        3 => vec3,
        4 => vec4,
        _ => b.id(),
    };
    let ptr_in_f = b.id();
    let ptr_in_vec3 = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_in_uv = match uv_dim {
        3 => ptr_in_vec3,
        4 => ptr_in_vec4,
        _ => b.id(),
    };
    let ptr_out_f = b.id();
    let ptr_out_vec3 = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_out_uv = match uv_dim {
        3 => ptr_out_vec3,
        4 => ptr_out_vec4,
        _ => b.id(),
    };
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let in_spec = if specular { b.id() } else { 0 };
    let in_extra: Vec<u32> = (0..extra_uvs).map(|_| b.id()).collect();
    let in_psize = if point_size { b.id() } else { 0 };
    let out_pos = b.id();
    let out_psize = if point_size { b.id() } else { 0 };
    let out_col = b.id();
    let out_uv = b.id();
    let out_spec = if specular { b.id() } else { 0 };
    let out_extra: Vec<u32> = (0..extra_uvs).map(|_| b.id()).collect();
    let main = b.id();
    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_pos, in_col, in_uv]);
    if specular {
        ep.push(in_spec);
    }
    ep.extend(in_extra.iter().copied());
    if point_size {
        ep.push(in_psize);
    }
    ep.extend([out_pos, out_col, out_uv]);
    if point_size {
        ep.push(out_psize);
    }
    if specular {
        ep.push(out_spec);
    }
    ep.extend(out_extra.iter().copied());
    b.instr(op::ENTRY_POINT, &ep);
    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 2]);
    let mut loc = 3u32;
    if specular {
        b.instr(op::DECORATE, &[in_spec, decoration::LOCATION, loc]);
        loc += 1;
    }
    for v in &in_extra {
        b.instr(op::DECORATE, &[*v, decoration::LOCATION, loc]);
        loc += 1;
    }
    if point_size {
        b.instr(op::DECORATE, &[in_psize, decoration::LOCATION, loc]);
    }
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    if point_size {
        b.instr(
            op::DECORATE,
            &[out_psize, decoration::BUILT_IN, built_in::POINT_SIZE],
        );
    }
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_uv, decoration::LOCATION, 1]);
    if specular {
        b.instr(op::DECORATE, &[out_spec, decoration::LOCATION, 2]);
    }
    for (i, v) in out_extra.iter().enumerate() {
        b.instr(op::DECORATE, &[*v, decoration::LOCATION, 3 + i as u32]);
    }
    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_VECTOR, &[vec3, float, 3]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    if uv_dim != 3 && uv_dim != 4 {
        b.instr(op::TYPE_VECTOR, &[vec_uv, float, uv_dim]);
    }
    b.instr(op::TYPE_POINTER, &[ptr_in_f, storage::INPUT, float]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec3, storage::INPUT, vec3]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    if uv_dim != 3 && uv_dim != 4 {
        b.instr(op::TYPE_POINTER, &[ptr_in_uv, storage::INPUT, vec_uv]);
    }
    b.instr(op::TYPE_POINTER, &[ptr_out_f, storage::OUTPUT, float]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec3, storage::OUTPUT, vec3]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    if uv_dim != 3 && uv_dim != 4 {
        b.instr(op::TYPE_POINTER, &[ptr_out_uv, storage::OUTPUT, vec_uv]);
    }
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_pos, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_uv, in_uv, storage::INPUT]);
    if specular {
        b.instr(op::VARIABLE, &[ptr_in_vec4, in_spec, storage::INPUT]);
    }
    for v in &in_extra {
        b.instr(op::VARIABLE, &[ptr_in_vec3, *v, storage::INPUT]);
    }
    if point_size {
        b.instr(op::VARIABLE, &[ptr_in_f, in_psize, storage::INPUT]);
    }
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_pos, storage::OUTPUT]);
    if point_size {
        b.instr(op::VARIABLE, &[ptr_out_f, out_psize, storage::OUTPUT]);
    }
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_uv, out_uv, storage::OUTPUT]);
    if specular {
        b.instr(op::VARIABLE, &[ptr_out_vec4, out_spec, storage::OUTPUT]);
    }
    for v in &out_extra {
        b.instr(op::VARIABLE, &[ptr_out_vec3, *v, storage::OUTPUT]);
    }
    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let pos = b.id();
    b.instr(op::LOAD, &[vec4, pos, in_pos]);
    b.instr(op::STORE, &[out_pos, pos]);
    if point_size {
        let ps = b.id();
        b.instr(op::LOAD, &[float, ps, in_psize]);
        b.instr(op::STORE, &[out_psize, ps]);
    }
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    b.instr(op::STORE, &[out_col, col]);
    let uv = b.id();
    b.instr(op::LOAD, &[vec_uv, uv, in_uv]);
    b.instr(op::STORE, &[out_uv, uv]);
    if specular {
        let sp = b.id();
        b.instr(op::LOAD, &[vec4, sp, in_spec]);
        b.instr(op::STORE, &[out_spec, sp]);
    }
    for (i, v) in in_extra.iter().enumerate() {
        let e = b.id();
        b.instr(op::LOAD, &[vec3, e, *v]);
        b.instr(op::STORE, &[out_extra[i], e]);
    }
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);
    b.finish()
}

/// Contexto de emissão do FS de cadeia (tipos/constantes comuns).
struct ChainCtx {
    float: u32,
    vec2: u32,
    vec3: u32,
    vec4: u32,
    bool_ty: u32,
    glsl: u32,
    f0: u32,
    f1: u32,
    f05: u32,
    /// 2.0/4.0 em escopo de módulo (MODULATE2X/4X, ADDSIGNED2X,
    /// DOT3): `OpConstant` dentro da função é SPIR-V inválido — o
    /// driver rejeita o pipeline (rodada 2 da Fase 3).
    f2: u32,
    f4: u32,
    zero4: u32,
    one4: u32,
    half4: u32,
}

impl ChainCtx {
    fn bin(&self, b: &mut Builder, opcode: u16, a: u32, c: u32) -> u32 {
        let r = b.id();
        b.instr(opcode, &[self.vec4, r, a, c]);
        r
    }
    fn add(&self, b: &mut Builder, a: u32, c: u32) -> u32 {
        self.bin(b, op::F_ADD, a, c)
    }
    fn sub(&self, b: &mut Builder, a: u32, c: u32) -> u32 {
        self.bin(b, op::F_SUB, a, c)
    }
    fn mul(&self, b: &mut Builder, a: u32, c: u32) -> u32 {
        self.bin(b, op::F_MUL, a, c)
    }
    fn scale(&self, b: &mut Builder, a: u32, s: u32) -> u32 {
        let r = b.id();
        b.instr(op::VECTOR_TIMES_SCALAR, &[self.vec4, r, a, s]);
        r
    }
    fn extract(&self, b: &mut Builder, v: u32, i: u32) -> u32 {
        let r = b.id();
        b.instr(op::COMPOSITE_EXTRACT, &[self.float, r, v, i]);
        r
    }
    fn clamp4(&self, b: &mut Builder, v: u32) -> u32 {
        let r = b.id();
        b.instr(
            op::EXT_INST,
            &[
                self.vec4,
                r,
                self.glsl,
                op::GLSL_FCLAMP,
                v,
                self.zero4,
                self.one4,
            ],
        );
        r
    }
    /// `a×f + c×(1−f)` com `f` escalar.
    fn mix_scalar(&self, b: &mut Builder, a: u32, c: u32, f: u32) -> u32 {
        let one_minus = b.id();
        b.instr(op::F_SUB, &[self.float, one_minus, self.f1, f]);
        let x = self.scale(b, a, f);
        let y = self.scale(b, c, one_minus);
        self.add(b, x, y)
    }
    /// Avalia um argumento `D3DTA_*` (com COMPLEMENT/ALPHAREPLICATE).
    #[allow(clippy::too_many_arguments)]
    fn arg(
        &self,
        b: &mut Builder,
        arg: u32,
        diffuse: u32,
        current: u32,
        temp: u32,
        texel: u32,
        tfactor: u32,
        specular: u32,
    ) -> u32 {
        let base = match arg & 0xF {
            0 => diffuse,
            2 => texel,
            3 => tfactor,
            4 => specular,
            5 => temp,
            _ => current,
        };
        let mut v = base;
        if arg & 0x20 != 0 {
            // ALPHAREPLICATE: alfa replicado em RGB (alfa mantido).
            let a = self.extract(b, v, 3);
            let r = b.id();
            b.instr(op::COMPOSITE_CONSTRUCT, &[self.vec4, r, a, a, a, a]);
            v = r;
        }
        if arg & 0x10 != 0 {
            // COMPLEMENT: 1 − v.
            v = self.sub(b, self.one4, v);
        }
        v
    }
    /// Avalia uma operação `D3DTOP_*` sobre vec4 (resultado clampado
    /// em [0,1], como o fixed-function). `blend_alpha` é a fonte do
    /// fator para os BLEND*ALPHA (difusa/textura/tfactor/current).
    #[allow(clippy::too_many_arguments)]
    fn eval_op(
        &self,
        b: &mut Builder,
        op_code: u8,
        a1: u32,
        a2: u32,
        a0: u32,
        diffuse: u32,
        texel: u32,
        tfactor: u32,
        current: u32,
    ) -> u32 {
        let r = match op_code {
            1 => current,             // DISABLE (não chega aqui)
            2 => a1,                  // SELECTARG1
            3 => a2,                  // SELECTARG2
            4 => self.mul(b, a1, a2), // MODULATE
            5 => {
                // MODULATE2X
                let m = self.mul(b, a1, a2);
                self.scale(b, m, self.f2)
            }
            6 => {
                // MODULATE4X
                let m = self.mul(b, a1, a2);
                self.scale(b, m, self.f4)
            }
            7 => self.add(b, a1, a2), // ADD
            8 => {
                // ADDSIGNED: a1 + a2 − 0.5
                let s = self.add(b, a1, a2);
                self.sub(b, s, self.half4)
            }
            9 => {
                // ADDSIGNED2X: (a1 + a2 − 0.5) × 2
                let s = self.add(b, a1, a2);
                let d = self.sub(b, s, self.half4);
                self.scale(b, d, self.f2)
            }
            10 => self.sub(b, a1, a2), // SUBTRACT
            11 => {
                // ADDSMOOTH: a1 + a2 − a1×a2
                let s = self.add(b, a1, a2);
                let m = self.mul(b, a1, a2);
                self.sub(b, s, m)
            }
            12..=16 => {
                // BLEND*ALPHA: a1×f + a2×(1−f).
                let src = match op_code {
                    12 => diffuse,
                    13 | 15 => texel,
                    14 => tfactor,
                    _ => current,
                };
                let f = self.extract(b, src, 3);
                if op_code == 15 {
                    // BLENDTEXTUREALPHAPM: a1 + a2×(1−f) (pré-multiplicado).
                    let one_minus = b.id();
                    b.instr(op::F_SUB, &[self.float, one_minus, self.f1, f]);
                    let y = self.scale(b, a2, one_minus);
                    self.add(b, a1, y)
                } else {
                    self.mix_scalar(b, a1, a2, f)
                }
            }
            17 => a1, // PREMODULATE: tratado no laço de stages
            18 => {
                // MODULATEALPHA_ADDCOLOR: a1.rgb + a2.rgb×a2.a
                let a2a = self.extract(b, a2, 3);
                let m = self.scale(b, a2, a2a);
                self.add(b, a1, m)
            }
            19 => {
                // MODULATECOLOR_ADDALPHA: a1×a2 + a1.a (replicado)
                let m = self.mul(b, a1, a2);
                let a1a = self.extract(b, a1, 3);
                let rep = b.id();
                b.instr(
                    op::COMPOSITE_CONSTRUCT,
                    &[self.vec4, rep, a1a, a1a, a1a, a1a],
                );
                self.add(b, m, rep)
            }
            20 => {
                // MODULATEINVALPHA_ADDCOLOR: a1 + (1−a2.a)×a2
                let a2a = self.extract(b, a2, 3);
                let inv = b.id();
                b.instr(op::F_SUB, &[self.float, inv, self.f1, a2a]);
                let m = self.scale(b, a2, inv);
                self.add(b, a1, m)
            }
            21 => {
                // MODULATEINVCOLOR_ADDALPHA: (1−a1)×a2 + a1.a
                let inv = self.sub(b, self.one4, a1);
                let m = self.mul(b, inv, a2);
                let a1a = self.extract(b, a1, 3);
                let rep = b.id();
                b.instr(
                    op::COMPOSITE_CONSTRUCT,
                    &[self.vec4, rep, a1a, a1a, a1a, a1a],
                );
                self.add(b, m, rep)
            }
            22 | 23 => a1, // BUMPENVMAP(+LUMINANCE): parcial, ver docs
            24 => {
                // DOTPRODUCT3: 4×dot(a1.rgb−0.5, a2.rgb−0.5) replicado.
                let x = self.sub(b, a1, self.half4);
                let y = self.sub(b, a2, self.half4);
                let x3 = b.id();
                b.instr(op::VECTOR_SHUFFLE, &[self.vec3, x3, x, x, 0, 1, 2]);
                let y3 = b.id();
                b.instr(op::VECTOR_SHUFFLE, &[self.vec3, y3, y, y, 0, 1, 2]);
                let d = b.id();
                b.instr(op::DOT, &[self.float, d, x3, y3]);
                let s = b.id();
                b.instr(op::F_MUL, &[self.float, s, d, self.f4]);
                let r = b.id();
                b.instr(op::COMPOSITE_CONSTRUCT, &[self.vec4, r, s, s, s, s]);
                r
            }
            25 => {
                // MULTIPLYADD: a0×a1 + a2
                let m = self.mul(b, a0, a1);
                self.add(b, m, a2)
            }
            26 => {
                // LERP: a0.a×a1 + (1−a0.a)×a2
                let f = self.extract(b, a0, 3);
                self.mix_scalar(b, a1, a2, f)
            }
            _ => a1,
        };
        self.clamp4(b, r)
    }
}

/// FS da cadeia TSS completa (ACHADO-022): avalia os stages em ordem
/// sobre `CURRENT` (inicial = difusa), com `TEMP`, TFACTOR constante,
/// specular opcional, UVs extras e alpha test no fim. Aritmética
/// float — só fora do llvmpipe.
/// Conveniência SÓ PARA TESTES (base 0). O backend usa `chain_fs_at`
/// com `fs_push_offset()` (64/80/144, alinhado a 16 B).
#[cfg(test)]
pub fn chain_fs(spec: &FsSpec) -> Vec<u32> {
    chain_fs_at(spec, 0)
}

/// `chain_fs` com o bloco de push constants colocado em `push_base`
/// (MÚLTIPLO DE 16: o membro 0 é vec4 e não pode "straddle" alinhamento
/// — `spirv-val` rejeita base 72/136 com "improperly straddling vector").
/// Os `Offset` dos membros de um bloco PushConstant são ABSOLUTOS no
/// espaço de push constants (Vulkan 1.1: cada membro precisa cair dentro
/// de um `VkPushConstantRange` do estágio) — o backend põe o range do
/// FRAGMENT depois do range do VERTEX (`fs_push_offset`, arredondado p/
/// 16: 64/80/144), então os membros são decorados em
/// `push_base`/`push_base+16`, não em 0/16 (com 0/16 o FS lia a região
/// do VS — lixo/zeros no lugar de tfactor/aref; medido no Antz: sumia o
/// texto e apareciam manchas).
pub fn chain_fs_at(spec: &FsSpec, push_base: u32) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]);
    let glsl = b.id();
    {
        let mut ops = vec![glsl];
        ops.extend(Builder::string_words("GLSL.std.450"));
        b.instr(op::EXT_INST_IMPORT, &ops);
    }
    b.instr(op::MEMORY_MODEL, &[0, 1]);
    let void = b.id();
    let float = b.id();
    let bool_ty = b.id();
    let vec2 = b.id();
    let vec3 = b.id();
    let vec4 = b.id();
    // Sem tipo duplicado (ver pass_fs): uv0 vec2/vec3/vec4 reusa o tipo
    // já declarado — era o SPIR-V inválido do primeiro frame do Antz
    // (cadeia/alpha-test com uv0_dim=2 declarava vec2 duas vezes).
    let vec_uv0 = match spec.uv0_dim {
        2 => vec2,
        3 => vec3,
        4 => vec4,
        _ => b.id(),
    };
    // Tipos de imagem por dimensão presente.
    let mut image_ty = [0u32; 4];
    let mut sampled_ty = [0u32; 4];
    for dim in 1..=3usize {
        if spec.stages.iter().any(|s| s.dim as usize == dim) {
            image_ty[dim] = b.id();
            sampled_ty[dim] = b.id();
        }
    }
    let ptr_in_vec4 = b.id();
    let ptr_in_vec3 = b.id();
    let ptr_in_vec2 = b.id();
    let ptr_in_uv0 = match spec.uv0_dim {
        2 => ptr_in_vec2,
        3 => ptr_in_vec3,
        4 => ptr_in_vec4,
        _ => b.id(),
    };
    let ptr_out_vec4 = b.id();
    let mut ptr_sampled = [0u32; 4];
    for dim in 1..=3usize {
        if image_ty[dim] != 0 {
            ptr_sampled[dim] = b.id();
        }
    }
    // Push constants do FS: { vec4 tfactor; float aref; } (20 B) — o
    // backend empurra por draw (ver vulkan.rs `fs_push_offset`); cozidos
    // como constantes, tfactor/atest_ref explodiam os módulos/pipelines.
    let push_struct = b.id();
    let ptr_push = b.id();
    let push_var = b.id();
    let fn_ty = b.id();
    let in_col = b.id();
    let in_uv = b.id();
    let in_spec = if spec.specular { b.id() } else { 0 };
    let in_extra: Vec<u32> = (0..spec.extra_uvs).map(|_| b.id()).collect();
    let in_pc = if spec.point_sprite { b.id() } else { 0 };
    let tex_vars: Vec<u32> = spec
        .stages
        .iter()
        .map(|s| if s.dim != 0 { b.id() } else { 0 })
        .collect();
    let out_col = b.id();
    let main = b.id();
    let mut ep = vec![exec_model::FRAGMENT, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_col, in_uv]);
    if spec.specular {
        ep.push(in_spec);
    }
    ep.extend(in_extra.iter().copied());
    if spec.point_sprite {
        ep.push(in_pc);
    }
    ep.push(out_col);
    b.instr(op::ENTRY_POINT, &ep);
    b.instr(op::EXECUTION_MODE, &[main, exec_mode::ORIGIN_UPPER_LEFT]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, 1]);
    if spec.specular {
        b.instr(op::DECORATE, &[in_spec, decoration::LOCATION, 2]);
    }
    for (i, v) in in_extra.iter().enumerate() {
        b.instr(op::DECORATE, &[*v, decoration::LOCATION, 3 + i as u32]);
    }
    if spec.point_sprite {
        b.instr(
            op::DECORATE,
            &[in_pc, decoration::BUILT_IN, built_in::POINT_COORD],
        );
    }
    for (i, v) in tex_vars.iter().enumerate() {
        if *v != 0 {
            b.instr(op::DECORATE, &[*v, decoration::DESCRIPTOR_SET, 0]);
            b.instr(op::DECORATE, &[*v, decoration::BINDING, i as u32]);
        }
    }
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[push_struct, decoration::BLOCK]);
    b.instr(
        op::MEMBER_DECORATE,
        &[push_struct, 0, decoration::OFFSET, push_base],
    );
    b.instr(
        op::MEMBER_DECORATE,
        &[push_struct, 1, decoration::OFFSET, push_base + 16],
    );
    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_BOOL, &[bool_ty]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_VECTOR, &[vec3, float, 3]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_STRUCT, &[push_struct, vec4, float]);
    b.instr(
        op::TYPE_POINTER,
        &[ptr_push, storage::PUSH_CONSTANT, push_struct],
    );
    if !matches!(spec.uv0_dim, 2 | 3 | 4) {
        b.instr(op::TYPE_VECTOR, &[vec_uv0, float, spec.uv0_dim]);
    }
    for dim in 1..=3usize {
        if image_ty[dim] != 0 {
            b.instr(
                op::TYPE_IMAGE,
                &[image_ty[dim], float, dim as u32, 0, 0, 0, 1, 0],
            );
            b.instr(op::TYPE_SAMPLED_IMAGE, &[sampled_ty[dim], image_ty[dim]]);
        }
    }
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec3, storage::INPUT, vec3]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec2, storage::INPUT, vec2]);
    if !matches!(spec.uv0_dim, 2 | 3 | 4) {
        b.instr(op::TYPE_POINTER, &[ptr_in_uv0, storage::INPUT, vec_uv0]);
    }
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    for dim in 1..=3usize {
        if image_ty[dim] != 0 {
            b.instr(
                op::TYPE_POINTER,
                &[ptr_sampled[dim], storage::UNIFORM_CONSTANT, sampled_ty[dim]],
            );
        }
    }
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);
    // Constantes.
    let f0 = b.id();
    b.instr(op::CONSTANT, &[float, f0, 0.0f32.to_bits()]);
    let f1 = b.id();
    b.instr(op::CONSTANT, &[float, f1, 1.0f32.to_bits()]);
    let f05 = b.id();
    b.instr(op::CONSTANT, &[float, f05, 0.5f32.to_bits()]);
    let f2 = b.id();
    b.instr(op::CONSTANT, &[float, f2, 2.0f32.to_bits()]);
    let f4 = b.id();
    b.instr(op::CONSTANT, &[float, f4, 4.0f32.to_bits()]);
    let zero4 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec4, zero4, f0, f0, f0, f0]);
    let one4 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec4, one4, f1, f1, f1, f1]);
    let half4 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec4, half4, f05, f05, f05, f05]);
    // tfactor/aref vêm do push constant (carregados no corpo da função,
    // como o VS de transformação — ver transform_vs). O zero do alpha
    // test é o f0 já declarado.
    let zero_id = f0;
    b.instr(op::VARIABLE, &[ptr_push, push_var, storage::PUSH_CONSTANT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_uv0, in_uv, storage::INPUT]);
    if spec.specular {
        b.instr(op::VARIABLE, &[ptr_in_vec4, in_spec, storage::INPUT]);
    }
    for v in &in_extra {
        b.instr(op::VARIABLE, &[ptr_in_vec3, *v, storage::INPUT]);
    }
    if spec.point_sprite {
        b.instr(op::VARIABLE, &[ptr_in_vec2, in_pc, storage::INPUT]);
    }
    for (i, v) in tex_vars.iter().enumerate() {
        if *v != 0 {
            let dim = spec.stages[i].dim as usize;
            b.instr(
                op::VARIABLE,
                &[ptr_sampled[dim], *v, storage::UNIFORM_CONSTANT],
            );
        }
    }
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);
    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    // pc = Load(push); tfactor = pc[0]; aref = pc[1].
    let pcfs = b.id();
    b.instr(op::LOAD, &[push_struct, pcfs, push_var]);
    let tfactor = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[vec4, tfactor, pcfs, 0]);
    let aref_id = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, aref_id, pcfs, 1]);
    let ctx = ChainCtx {
        float,
        vec2,
        vec3,
        vec4,
        bool_ty,
        glsl,
        f0,
        f1,
        f05,
        f2,
        f4,
        zero4,
        one4,
        half4,
    };
    let diffuse = b.id();
    b.instr(op::LOAD, &[vec4, diffuse, in_col]);
    let specular = if spec.specular {
        let sp = b.id();
        b.instr(op::LOAD, &[vec4, sp, in_spec]);
        sp
    } else {
        zero4
    };
    let uv0 = b.id();
    b.instr(op::LOAD, &[vec_uv0, uv0, in_uv]);
    let extra_uvs: Vec<u32> = in_extra
        .iter()
        .map(|v| {
            let e = b.id();
            b.instr(op::LOAD, &[vec3, e, *v]);
            e
        })
        .collect();
    let point_coord = if spec.point_sprite {
        let pc = b.id();
        b.instr(op::LOAD, &[vec2, pc, in_pc]);
        pc
    } else {
        0
    };
    let mut current = diffuse;
    let mut temp = zero4;
    let mut premultiply_next = false;
    for (i, stage) in spec.stages.iter().enumerate() {
        // Texel do stage (branco quando sem textura ligada).
        let mut texel = one4;
        if stage.dim != 0 {
            let dim = stage.dim as usize;
            // Coordenada bruta do stage + sua dimensão. Amostrar imagem
            // 2D exige vec2 e 3D/Cube exige vec3: entregar a dimensão
            // errada (ex.: stage 0 Cube com uv0 vec2, ou stage extra
            // sem UV própria caindo no uv0 vec2) é SPIR-V inválido —
            // coage com shuffle (corta) ou construct com 0 (completa).
            let (raw, raw_dim) = if i == 0 {
                if spec.point_sprite && dim == 1 {
                    (point_coord, 2)
                } else {
                    (uv0, spec.uv0_dim)
                }
            } else if (i - 1) < extra_uvs.len() {
                (extra_uvs[i - 1], 3)
            } else {
                (uv0, spec.uv0_dim)
            };
            let want_dim = if dim == 1 { 2 } else { 3 };
            let coord = if raw_dim == want_dim {
                raw
            } else if want_dim == 2 {
                let xy = b.id();
                b.instr(op::VECTOR_SHUFFLE, &[vec2, xy, raw, raw, 0, 1]);
                xy
            } else {
                let x = ctx.extract(&mut b, raw, 0);
                let y = ctx.extract(&mut b, raw, 1);
                let xyz = b.id();
                b.instr(op::COMPOSITE_CONSTRUCT, &[vec3, xyz, x, y, f0]);
                xyz
            };
            let sampled = b.id();
            b.instr(op::LOAD, &[sampled_ty[dim], sampled, tex_vars[i]]);
            let t = b.id();
            b.instr(op::IMAGE_SAMPLE_IMPLICIT_LOD, &[vec4, t, sampled, coord]);
            texel = t;
            if premultiply_next {
                // PREMODULATE do stage anterior: texel.rgb ×= current.a.
                let ca = ctx.extract(&mut b, current, 3);
                let tr = ctx.extract(&mut b, texel, 0);
                let tg = ctx.extract(&mut b, texel, 1);
                let tb = ctx.extract(&mut b, texel, 2);
                let ta = ctx.extract(&mut b, texel, 3);
                let mul1 = |b: &mut Builder, x: u32| {
                    let r = b.id();
                    b.instr(op::F_MUL, &[float, r, x, ca]);
                    r
                };
                let (r, g, bl) = (mul1(&mut b, tr), mul1(&mut b, tg), mul1(&mut b, tb));
                let nt = b.id();
                b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, nt, r, g, bl, ta]);
                texel = nt;
                premultiply_next = false;
            }
        }
        if stage.color_op == 17 {
            premultiply_next = true;
        }
        let ca1 = ctx.arg(
            &mut b,
            stage.color_arg1,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let ca2 = ctx.arg(
            &mut b,
            stage.color_arg2,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let ca0 = ctx.arg(
            &mut b,
            stage.color_arg0,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let rgb = ctx.eval_op(
            &mut b,
            stage.color_op,
            ca1,
            ca2,
            ca0,
            diffuse,
            texel,
            tfactor,
            current,
        );
        let aa1 = ctx.arg(
            &mut b,
            stage.alpha_arg1,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let aa2 = ctx.arg(
            &mut b,
            stage.alpha_arg2,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let aa0 = ctx.arg(
            &mut b,
            stage.alpha_arg0,
            diffuse,
            current,
            temp,
            texel,
            tfactor,
            specular,
        );
        let alpha_v = ctx.eval_op(
            &mut b,
            stage.alpha_op,
            aa1,
            aa2,
            aa0,
            diffuse,
            texel,
            tfactor,
            current,
        );
        let r = ctx.extract(&mut b, rgb, 0);
        let g = ctx.extract(&mut b, rgb, 1);
        let bl = ctx.extract(&mut b, rgb, 2);
        let a = ctx.extract(&mut b, alpha_v, 3);
        let result = b.id();
        b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, result, r, g, bl, a]);
        if stage.result_arg & 0xF == 5 {
            temp = result;
        } else {
            current = result;
        }
    }
    if spec.atest_func != 0 {
        let alpha = ctx.extract(&mut b, current, 3);
        emit_alpha_test(&mut b, bool_ty, alpha, spec.atest_func, aref_id, zero_id);
    }
    b.instr(op::STORE, &[out_col, current]);
    b.instr(op::RETURN, &[]);
    b.instr(op::FUNCTION_END, &[]);
    let _ = (ctx.vec2, ctx.bool_ty, ctx.f05);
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
    // Declarações de tipo não-agregado já vistas (opcode + operandos sem
    // o id do resultado): duplicar é SPIR-V inválido ("Duplicate
    // non-aggregate type declarations are not allowed") — o llvmpipe
    // aceita, o compilador do Adreno não. Foi o defeito do chain_fs /
    // pass_fs / vs_ex da Fase 3 (vec2/vec3 declarados duas vezes).
    let mut type_decls: Vec<(u16, Vec<u32>)> = Vec::new();
    // Tipagem mínima p/ pegar mismatch operando×resultado (ex.: o
    // OpVectorTimesScalar vec2 sobre vec3 do transform_vs com normal +
    // UV vec3) e coordenada de amostragem com dimensão errada — mesma
    // classe de inválido que o llvmpipe aceita e o Adreno não.
    // vec_dim: tipo -> nº de componentes (escalar = 1);
    // image_dim: tipo imagem -> Dim; sampled_image: tipo -> tipo imagem;
    // pointee: tipo ponteiro -> tipo apontado; value_ty: id -> tipo.
    let mut vec_dim: Vec<(u32, u32)> = Vec::new();
    let mut image_dim: Vec<(u32, u32)> = Vec::new();
    let mut sampled_image: Vec<(u32, u32)> = Vec::new();
    let mut pointee: Vec<(u32, u32)> = Vec::new();
    let mut value_ty: Vec<(u32, u32)> = Vec::new();
    let mut locations: Vec<(u32, u32)> = Vec::new(); // (variável, location)
    let mut saw_memory_model = false;
    let lookup = |m: &[(u32, u32)], k: u32| m.iter().find(|(a, _)| *a == k).map(|(_, v)| *v);
    let mut i = 5;
    let mut saw_entry_point = false;
    let mut in_function = false;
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
            // Variável global depois do OpFunction também é inválida
            // (só storage Function pode nascer dentro da função).
            if in_function && words[i + 3] != storage::FUNCTION {
                return Err(format!(
                    "OpVariable global (storage {}) após OpFunction na palavra {i}",
                    words[i + 3]
                ));
            }
        }
        // Declarações de escopo de módulo (tipos/constantes) depois do
        // OpFunction são SPIR-V inválido — foi o defeito do chain_fs
        // com MODULATE2X/4X/ADDSIGNED2X/DOT3 (rodada 2 da Fase 3): o
        // `eval_op` emitia OpConstant dentro da função e o driver
        // rejeitaria o pipeline fora do llvmpipe.
        if in_function
            && matches!(
                opcode,
                op::TYPE_VOID
                    | op::TYPE_BOOL
                    | op::TYPE_INT
                    | op::TYPE_FLOAT
                    | op::TYPE_VECTOR
                    | op::TYPE_MATRIX
                    | op::TYPE_IMAGE
                    | op::TYPE_SAMPLED_IMAGE
                    | op::TYPE_STRUCT
                    | op::TYPE_POINTER
                    | op::TYPE_FUNCTION
                    | op::CONSTANT
                    | op::CONSTANT_COMPOSITE
            )
        {
            return Err(format!(
                "declaração de módulo (opcode {opcode}) após OpFunction na palavra {i}"
            ));
        }
        if matches!(
            opcode,
            op::TYPE_VOID
                | op::TYPE_BOOL
                | op::TYPE_INT
                | op::TYPE_FLOAT
                | op::TYPE_VECTOR
                | op::TYPE_MATRIX
                | op::TYPE_IMAGE
                | op::TYPE_SAMPLED_IMAGE
                | op::TYPE_POINTER
                | op::TYPE_FUNCTION
        ) && wc >= 2
        {
            let key = (opcode, words[i + 2..i + wc].to_vec());
            if type_decls.contains(&key) {
                return Err(format!(
                    "tipo não-agregado duplicado (opcode {opcode}, operandos {:?}) na palavra {i}",
                    key.1
                ));
            }
            type_decls.push(key);
        }
        if opcode == op::FUNCTION {
            in_function = true;
        }
        if opcode == op::FUNCTION_END {
            in_function = false;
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
        // Ordem de seções: OpExtInstImport vem antes do OpMemoryModel.
        if opcode == op::MEMORY_MODEL {
            saw_memory_model = true;
        }
        if opcode == op::EXT_INST_IMPORT && saw_memory_model {
            return Err("OpExtInstImport após OpMemoryModel (ordem de seções)".into());
        }
        if opcode == op::DECORATE && wc == 4 && words[i + 2] == decoration::LOCATION {
            locations.push((words[i + 1], words[i + 3]));
        }
        // Registro de tipos.
        match opcode {
            op::TYPE_FLOAT | op::TYPE_INT | op::TYPE_BOOL if wc >= 2 => {
                vec_dim.push((words[i + 1], 1));
            }
            op::TYPE_VECTOR if wc == 4 => {
                if !(2..=4).contains(&words[i + 3]) {
                    return Err(format!(
                        "OpTypeVector com {} componentes (só 2..=4)",
                        words[i + 3]
                    ));
                }
                vec_dim.push((words[i + 1], words[i + 3]));
            }
            op::TYPE_IMAGE if wc >= 4 => image_dim.push((words[i + 1], words[i + 3])),
            op::TYPE_SAMPLED_IMAGE if wc == 3 => sampled_image.push((words[i + 1], words[i + 2])),
            op::TYPE_POINTER if wc == 4 => pointee.push((words[i + 1], words[i + 3])),
            _ => {}
        }
        // Resultado tipado: operando 0 = tipo, operando 1 = id.
        if wc >= 3
            && matches!(
                opcode,
                op::CONSTANT
                    | op::CONSTANT_COMPOSITE
                    | op::VARIABLE
                    | op::LOAD
                    | op::F_ADD
                    | op::F_SUB
                    | op::F_MUL
                    | op::F_DIV
                    | op::F_NEGATE
                    | op::VECTOR_TIMES_SCALAR
                    | op::VECTOR_SHUFFLE
                    | op::COMPOSITE_CONSTRUCT
                    | op::COMPOSITE_EXTRACT
                    | op::SELECT
                    | op::EXT_INST
                    | op::IMAGE_SAMPLE_IMPLICIT_LOD
                    | op::MATRIX_TIMES_VECTOR
                    | op::DOT
                    | op::I_EQUAL
                    | op::I_NOT_EQUAL
                    | op::F_ORD_EQUAL
                    | op::F_ORD_NOT_EQUAL
                    | op::F_ORD_LESS_THAN
                    | op::F_ORD_GREATER_THAN
                    | op::F_ORD_LESS_THAN_EQUAL
                    | op::F_ORD_GREATER_THAN_EQUAL
            )
        {
            value_ty.push((words[i + 2], words[i + 1]));
        }
        // Aritmética: tipo dos operandos == tipo do resultado.
        let arith_ops: &[usize] = match opcode {
            op::F_ADD | op::F_SUB | op::F_MUL | op::F_DIV if wc == 5 => &[3, 4],
            op::F_NEGATE if wc == 4 => &[3],
            op::VECTOR_TIMES_SCALAR if wc == 5 => &[3],
            op::SELECT if wc == 6 => &[4, 5],
            _ => &[],
        };
        for &o in arith_ops {
            if let Some(t) = lookup(&value_ty, words[i + o]) {
                if t != words[i + 1] {
                    return Err(format!(
                        "opcode {opcode} na palavra {i}: operando id {} tem tipo {t}, resultado tipo {}",
                        words[i + o],
                        words[i + 1]
                    ));
                }
            }
        }
        if opcode == op::SELECT && wc == 6 {
            // Condição deve ter o mesmo nº de componentes do resultado
            // (escalar + vetor é inválido — spirv-val rejeita, foi o
            // transform_vs; llvmpipe tolera, Adreno pode travar).
            if let (Some(rd), Some(ct)) = (
                lookup(&vec_dim, words[i + 1]),
                lookup(&value_ty, words[i + 3]),
            ) {
                if let Some(cd) = lookup(&vec_dim, ct) {
                    if cd != rd {
                        return Err(format!(
                            "OpSelect na palavra {i}: condição com {cd} componentes p/ resultado de {rd}"
                        ));
                    }
                }
            }
        }
        if opcode == op::VECTOR_SHUFFLE && wc >= 6 {
            if let Some(d) = lookup(&vec_dim, words[i + 1]) {
                if wc - 5 != d as usize {
                    return Err(format!(
                        "OpVectorShuffle na palavra {i}: {} componentes p/ resultado de {d}",
                        wc - 5
                    ));
                }
            }
        }
        if opcode == op::IMAGE_SAMPLE_IMPLICIT_LOD && wc >= 5 {
            // [tipo, id, sampled image, coordenada]: Dim 1 (2D) pede
            // vec2; Dim 2/3 (3D/Cube) pede vec3.
            if let (Some(si_ty), Some(coord_ty)) = (
                lookup(&value_ty, words[i + 3]),
                lookup(&value_ty, words[i + 4]),
            ) {
                if let (Some(img), Some(cd)) = (
                    lookup(&sampled_image, si_ty).and_then(|t| lookup(&image_dim, t)),
                    lookup(&vec_dim, coord_ty),
                ) {
                    let want = if img == 1 { 2 } else { 3 };
                    if cd != want {
                        return Err(format!(
                            "amostragem na palavra {i}: imagem Dim={img} com coordenada de {cd} componentes (esperado {want})"
                        ));
                    }
                }
            }
        }
        if opcode == op::STORE && wc == 3 {
            if let (Some(ptr_ty), Some(val_ty)) = (
                lookup(&value_ty, words[i + 1]),
                lookup(&value_ty, words[i + 2]),
            ) {
                if let Some(pt) = lookup(&pointee, ptr_ty) {
                    if pt != val_ty {
                        return Err(format!(
                            "OpStore na palavra {i}: valor tipo {val_ty} em ponteiro p/ tipo {pt}"
                        ));
                    }
                }
            }
        }
        i += wc;
    }
    // Location duplicada na mesma storage class (Input/Output) é
    // interface inválida.
    for (a, &(var_a, loc_a)) in locations.iter().enumerate() {
        for &(var_b, loc_b) in &locations[a + 1..] {
            if loc_a == loc_b && var_a != var_b {
                let sc = |v: u32| vars.iter().find(|(id, _)| *id == v).map(|(_, s)| *s);
                if sc(var_a).is_some() && sc(var_a) == sc(var_b) {
                    return Err(format!(
                        "location {loc_a} duplicada (variáveis {var_a} e {var_b})"
                    ));
                }
            }
        }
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
    fn fs_cadeia_e_pass_e_vs_ex_validos() {
        let spec = FsSpec {
            stages: vec![
                FsStage {
                    dim: 1,
                    color_op: 5,
                    color_arg1: 2,
                    color_arg2: 0,
                    color_arg0: 1,
                    alpha_op: 4,
                    alpha_arg1: 2,
                    alpha_arg2: 0,
                    alpha_arg0: 1,
                    result_arg: 1,
                },
                FsStage {
                    dim: 1,
                    color_op: 7,
                    color_arg1: 2,
                    color_arg2: 1,
                    color_arg0: 1,
                    alpha_op: 2,
                    alpha_arg1: 1,
                    alpha_arg2: 1,
                    alpha_arg0: 1,
                    result_arg: 1,
                },
            ],
            atest_func: 5,
            point_sprite: false,
            specular: true,
            extra_uvs: 1,
            uv0_dim: 2,
        };
        validate_module(&chain_fs(&spec)).unwrap();
        // Todas as dimensões de UV0: vec_uv0/ptr_in_uv0 reusam o
        // tipo da dimensão (duplicar é SPIR-V inválido — present_ok=0
        // no celular; validate_module rejeita tipo duplicado).
        for uv0_dim in [2u32, 3, 4] {
            let mut s = spec.clone();
            s.uv0_dim = uv0_dim;
            validate_module(&chain_fs(&s)).unwrap();
        }
        for dim in [0u32, 1, 2, 3] {
            validate_module(&pass_fs(dim, 0, 5, 0, true)).unwrap();
            validate_module(&pass_fs(dim, 1, 0, 0, false)).unwrap();
        }
        validate_module(&diffuse_fs_atest(2, 128)).unwrap();
        for uv_dim in [1u32, 2, 3, 4] {
            validate_module(&passthrough_vs_ex(uv_dim, 1, true, true)).unwrap();
            validate_module(&passthrough_vs_ex(uv_dim, 0, false, false)).unwrap();
        }
        // OpKill presente só com alpha test.
        let has_kill = |w: &[u32]| w.iter().any(|x| x & 0xffff == op::KILL as u32);
        assert!(has_kill(&chain_fs(&spec)));
        assert!(!has_kill(&pass_fs(1, 0, 0, 0, false)));
        // PointSize decorado no VS ex.
        let vs = passthrough_vs_ex(2, 0, false, true);
        assert!(vs.windows(3).any(|w| w[2] == built_in::POINT_SIZE));
    }

    #[test]
    fn nenhum_modulo_declara_tipo_duplicado() {
        // Regressão PRESENT=0 no Adreno: chain_fs/pass_fs/vs_ex
        // declaravam vec2/vec3 (e os ponteiros) duas vezes quando a UV
        // tinha a mesma dimensão de um tipo já declarado. SPIR-V
        // inválido ("Duplicate non-aggregate type declarations") — o
        // llvmpipe aceita e o headless passava; o compilador do Adreno
        // não, e o guest congelava no primeiro Present (Antz, alpha
        // test + cadeia com uv0_dim=2). validate_module agora rejeita
        // duplicado; varre todas as combinações dos emissores.
        for dim in [0u32, 1, 2, 3] {
            for mode in [0u8, 1] {
                for point_sprite in [false, true] {
                    validate_module(&pass_fs(dim, mode, 5, 0, point_sprite))
                        .unwrap_or_else(|e| panic!("pass_fs dim={dim} mode={mode}: {e}"));
                }
            }
        }
        for uv_dim in [2u32, 3, 4] {
            for extra_uvs in [0u8, 1, 7] {
                for specular in [false, true] {
                    for point_size in [false, true] {
                        validate_module(&passthrough_vs_ex(
                            uv_dim, extra_uvs, specular, point_size,
                        ))
                        .unwrap_or_else(|e| panic!("vs_ex uv_dim={uv_dim}: {e}"));
                    }
                }
            }
            for with_col in [false, true] {
                for with_normal in [false, true] {
                    for push_wv in [false, true] {
                        if uv_dim <= 3 {
                            validate_module(&transform_vs(with_col, with_normal, uv_dim, push_wv))
                                .unwrap_or_else(|e| panic!("transform_vs uv_dim={uv_dim}: {e}"));
                        }
                    }
                }
            }
            if uv_dim <= 3 {
                validate_module(&rhw_vs(uv_dim))
                    .unwrap_or_else(|e| panic!("rhw_vs uv_dim={uv_dim}: {e}"));
            }
        }
        for uv0_dim in [2u32, 3] {
            for stage_dim in [0u32, 1, 2, 3] {
                for point_sprite in [false, true] {
                    let spec = FsSpec {
                        stages: vec![
                            FsStage {
                                dim: stage_dim,
                                color_op: 4,
                                color_arg1: 2,
                                color_arg2: 0,
                                color_arg0: 1,
                                alpha_op: 2,
                                alpha_arg1: 2,
                                alpha_arg2: 1,
                                alpha_arg0: 1,
                                result_arg: 1,
                            },
                            FsStage {
                                dim: stage_dim,
                                color_op: 7,
                                color_arg1: 2,
                                color_arg2: 1,
                                color_arg0: 1,
                                alpha_op: 4,
                                alpha_arg1: 2,
                                alpha_arg2: 0,
                                alpha_arg0: 1,
                                result_arg: 1,
                            },
                        ],
                        atest_func: 5,
                        point_sprite,
                        specular: true,
                        extra_uvs: 1,
                        uv0_dim,
                    };
                    validate_module(&chain_fs(&spec)).unwrap_or_else(|e| {
                        panic!("chain_fs uv0_dim={uv0_dim} stage_dim={stage_dim}: {e}")
                    });
                }
            }
        }
    }

    /// (location -> componentes) das variáveis Input/Output de um módulo.
    fn interface_dims(words: &[u32], storage_class: u32) -> Vec<(u32, u32)> {
        let mut vec_dim: Vec<(u32, u32)> = Vec::new();
        let mut pointee: Vec<(u32, u32)> = Vec::new();
        let mut vars: Vec<(u32, u32, u32)> = Vec::new(); // id, ptr_ty, storage
        let mut locs: Vec<(u32, u32)> = Vec::new();
        let mut i = 5;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            let opcode = (words[i] & 0xffff) as u16;
            match opcode {
                op::TYPE_FLOAT | op::TYPE_INT | op::TYPE_BOOL => vec_dim.push((words[i + 1], 1)),
                op::TYPE_VECTOR => vec_dim.push((words[i + 1], words[i + 3])),
                op::TYPE_POINTER => pointee.push((words[i + 1], words[i + 3])),
                op::VARIABLE => vars.push((words[i + 2], words[i + 1], words[i + 3])),
                op::DECORATE if wc == 4 && words[i + 2] == decoration::LOCATION => {
                    locs.push((words[i + 1], words[i + 3]))
                }
                _ => {}
            }
            i += wc;
        }
        let get = |m: &[(u32, u32)], k: u32| m.iter().find(|(a, _)| *a == k).map(|(_, v)| *v);
        vars.iter()
            .filter(|(_, _, sc)| *sc == storage_class)
            .filter_map(|(id, ptr_ty, _)| {
                let loc = get(&locs, *id)?;
                let dim = get(&pointee, *ptr_ty).and_then(|t| get(&vec_dim, t))?;
                Some((loc, dim))
            })
            .collect()
    }

    #[test]
    fn interface_vs_fs_casa_nos_pares_usados() {
        // Todo input do FS (location/componentes) precisa de output do
        // VS na mesma location com >= componentes — senão o pipeline é
        // inválido no Adreno mesmo com cada módulo válido sozinho.
        let check = |vs: &[u32], fs: &[u32], nome: &str| {
            validate_module(vs).unwrap();
            validate_module(fs).unwrap();
            let outs = interface_dims(vs, storage::OUTPUT);
            for (loc, dim) in interface_dims(fs, storage::INPUT) {
                let vs_dim = outs
                    .iter()
                    .find(|(l, _)| *l == loc)
                    .map(|(_, d)| *d)
                    .unwrap_or_else(|| panic!("{nome}: FS pede location {loc} sem VS"));
                assert!(
                    vs_dim >= dim,
                    "{nome}: location {loc} VS vec{vs_dim} < FS vec{dim}"
                );
            }
        };
        for dim in [0u32, 1, 2, 3] {
            let uv = if dim >= 2 { 3 } else { 2 };
            check(
                &passthrough_vs_ex(uv, 2, true, true),
                &pass_fs(dim, 0, 5, 0, false),
                "vs_ex+pass",
            );
            check(
                &passthrough_vs_ex(uv, 2, true, false),
                &chain_fs(&FsSpec {
                    stages: vec![
                        FsStage {
                            dim,
                            color_op: 4,
                            color_arg1: 2,
                            color_arg2: 0,
                            color_arg0: 1,
                            alpha_op: 4,
                            alpha_arg1: 2,
                            alpha_arg2: 0,
                            alpha_arg0: 1,
                            result_arg: 1,
                        },
                        FsStage {
                            dim: 3,
                            color_op: 4,
                            color_arg1: 2,
                            color_arg2: 1,
                            color_arg0: 1,
                            alpha_op: 4,
                            alpha_arg1: 2,
                            alpha_arg2: 1,
                            alpha_arg0: 1,
                            result_arg: 1,
                        },
                    ],
                    atest_func: 5,
                    point_sprite: false,
                    specular: true,
                    extra_uvs: 2,
                    uv0_dim: uv,
                }),
                "vs_ex+chain",
            );
        }
        // Pares históricos (GPU e CPU simples).
        check(&passthrough_vs(), &textured_fs(), "passthrough+textured");
        check(&passthrough_vs(), &modulated_fs(), "passthrough+modulated");
        check(&passthrough_vs3(), &cube_fs(), "passthrough3+cube");
        check(&passthrough_vs3(), &volume_fs(), "passthrough3+volume");
        check(&passthrough_vs(), &diffuse_fs(), "passthrough+diffuse");
        for with_col in [false, true] {
            for with_normal in [false, true] {
                for push_wv in [false, true] {
                    check(
                        &transform_vs(with_col, with_normal, 2, push_wv),
                        &modulated_fs(),
                        "transform+modulated",
                    );
                    check(
                        &transform_vs(with_col, with_normal, 3, push_wv),
                        &modulated_cube_fs(),
                        "transform3+cube",
                    );
                }
            }
        }
        check(&rhw_vs(2), &textured_fs(), "rhw+textured");
        check(&rhw_vs(3), &cube_fs(), "rhw3+cube");
        // Cadeia com stage Cube mas uv0 vec2 (stage 0 sem textura):
        // a coordenada é completada no shader, não inválida.
        validate_module(&chain_fs(&FsSpec {
            stages: vec![FsStage {
                dim: 3,
                color_op: 4,
                color_arg1: 2,
                color_arg2: 0,
                color_arg0: 1,
                alpha_op: 4,
                alpha_arg1: 2,
                alpha_arg2: 0,
                alpha_arg0: 1,
                result_arg: 1,
            }],
            atest_func: 0,
            point_sprite: false,
            specular: false,
            extra_uvs: 0,
            uv0_dim: 2,
        }))
        .unwrap();
    }

    #[test]
    fn fs_cadeia_todas_as_ops_sem_constante_na_funcao() {
        // Varredura rodada 2: toda D3DTOP (1..=26) como COLOROP e
        // ALPHAOP, com args variados (incl. ARG0/TEMP/TFACTOR/
        // specular/complement/alpha-replicate) — nenhum módulo pode
        // ter OpConstant/OpType após o OpFunction (validate_module
        // rejeita; MODULATE2X/4X, ADDSIGNED2X e DOT3 emitiam).
        for color_op in 1..=26u8 {
            for alpha_op in [1u8, 4, 5, 6, 9, 24, 25, 26] {
                let spec = FsSpec {
                    stages: vec![
                        FsStage {
                            dim: 1,
                            color_op,
                            color_arg1: 2,
                            color_arg2: 0,
                            color_arg0: 3,
                            alpha_op,
                            alpha_arg1: 2,
                            alpha_arg2: 1,
                            alpha_arg0: 4,
                            result_arg: 5,
                        },
                        FsStage {
                            dim: 1,
                            color_op: 26,
                            color_arg1: 2 | 0x10,
                            color_arg2: 5,
                            color_arg0: 0 | 0x20,
                            alpha_op: 25,
                            alpha_arg1: 1,
                            alpha_arg2: 3,
                            alpha_arg0: 2,
                            result_arg: 1,
                        },
                    ],
                    atest_func: 7,
                    point_sprite: false,
                    specular: true,
                    extra_uvs: 1,
                    uv0_dim: 2,
                };
                validate_module(&chain_fs(&spec))
                    .unwrap_or_else(|e| panic!("color_op={color_op} alpha_op={alpha_op}: {e}"));
            }
        }
        // Dims 3D/cube + point sprite + sem specular.
        for dim in [0u32, 1, 2, 3] {
            let spec = FsSpec {
                stages: vec![FsStage {
                    dim,
                    color_op: 24,
                    color_arg1: 2,
                    color_arg2: 0,
                    color_arg0: 1,
                    alpha_op: 6,
                    alpha_arg1: 2,
                    alpha_arg2: 1,
                    alpha_arg0: 1,
                    result_arg: 1,
                }],
                atest_func: 0,
                point_sprite: dim == 1,
                specular: false,
                extra_uvs: 0,
                uv0_dim: if dim >= 2 { 3 } else { 2 },
            };
            validate_module(&chain_fs(&spec)).unwrap();
        }
    }

    #[test]
    fn validate_module_rejeita_constante_na_funcao() {
        // Módulo mínimo com OpConstant depois do OpFunction (o defeito
        // original do chain_fs) tem de ser rejeitado estruturalmente.
        let mut words = diffuse_fs();
        // Insere uma OpConstant (wc=4) logo antes do OpReturn final:
        // acha o OpFunction e injeta depois do OpLabel seguinte.
        let mut i = 5;
        let mut inject_at = None;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            let opcode = (words[i] & 0xffff) as u16;
            if opcode == op::LABEL {
                inject_at = Some(i + wc);
                break;
            }
            i += wc;
        }
        let at = inject_at.expect("diffuse_fs tem label");
        // float id: qualquer id < bound serve p/ a checagem estrutural.
        let bad: [u32; 4] = [(4 << 16) | op::CONSTANT as u32, 2, 3, 0];
        words.splice(at..at, bad);
        let err = validate_module(&words).expect_err("OpConstant na função deve ser rejeitado");
        assert!(err.contains("após OpFunction"), "erro inesperado: {err}");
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

    #[test]
    fn fs_spec_canonical_zera_campos_mortos() {
        let base = FsSpec {
            stages: vec![FsStage {
                dim: 1,
                color_op: 2, // SELECTARG1: arg2/arg0 mortos
                color_arg1: 2,
                color_arg2: 3, // TFACTOR morto aqui
                color_arg0: 4,
                alpha_op: 4, // MODULATE: arg0 morto, arg1/arg2 vivos
                alpha_arg1: 0,
                alpha_arg2: 2,
                alpha_arg0: 3, // TFACTOR morto aqui
                result_arg: 1,
            }],
            atest_func: 8, // ALWAYS
            point_sprite: false,
            specular: false,
            extra_uvs: 0,
            uv0_dim: 2,
        };
        let c = base.clone().canonical();
        assert_eq!(c.stages[0].color_arg2, 0);
        assert_eq!(c.stages[0].color_arg0, 0);
        assert_eq!(c.stages[0].alpha_arg0, 0);
        assert_eq!(c.stages[0].color_arg1, 2, "arg1 vivo de SELECTARG1 fica");
        assert_eq!(c.stages[0].alpha_arg2, 2, "arg2 vivo de MODULATE fica");

        // MULTIPLYADD lê arg0; arg com base TFACTOR (3) fica vivo.
        let live = FsSpec {
            stages: vec![FsStage {
                dim: 1,
                color_op: 25,
                color_arg1: 3,
                color_arg2: 2,
                color_arg0: 1,
                alpha_op: 2,
                alpha_arg1: 2,
                alpha_arg2: 0,
                alpha_arg0: 0,
                result_arg: 1,
            }],
            atest_func: 5,
            point_sprite: false,
            specular: false,
            extra_uvs: 0,
            uv0_dim: 2,
        };
        let c = live.clone().canonical();
        assert_eq!(c.stages[0].color_arg0, 1);
        // Os dois specs canônicos geram o mesmo FS quando só os args
        // mortos diferiam (o ponto da canonicalização). Valores
        // DIFERENTES da base: base tem color_arg2=3/color_arg0=4/
        // alpha_arg0=3; aqui viram 0/0/1 (todos mortos em SELECTARG1/
        // MODULATE) — sem isto o teste era vácuo (dead == base).
        let mut dead = base.clone();
        dead.stages[0].color_arg2 = 0;
        dead.stages[0].color_arg0 = 0;
        dead.stages[0].alpha_arg0 = 1;
        assert_ne!(dead, base, "o teste precisa de specs diferentes");
        assert_eq!(chain_fs(&dead.canonical()), chain_fs(&base.canonical()));
        // tfactor/atest_ref NÃO são mais constantes do módulo: o FS de
        // cadeia declara uma variável PushConstant (20B empurrados pelo
        // backend) — é o que colapsa a explosão de variantes.
        let words = chain_fs(&live.canonical());
        let mut has_push = false;
        let mut i = 5;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            if wc == 0 || i + wc > words.len() {
                break;
            }
            if (words[i] & 0xffff) as u16 == op::VARIABLE && wc >= 4 && words[i + 3] == storage::PUSH_CONSTANT {
                has_push = true;
            }
            i += wc;
        }
        assert!(has_push, "chain_fs deveria declarar push constant do FS");
    }

    #[test]
    fn chain_fs_push_offsets_sao_absolutos_na_base() {
        // Spec 1.1: Offset de membro de bloco PushConstant é absoluto e
        // precisa cair dentro do VkPushConstantRange do estágio. Com o
        // range FRAGMENT do backend começando em `push_base`, os membros
        // têm que ser decorados em push_base (vec4 tfactor) e
        // push_base+16 (float aref).
        let spec = FsSpec {
            stages: vec![FsStage {
                dim: 1,
                color_op: 4,
                color_arg1: 2,
                color_arg2: 0,
                color_arg0: 1,
                alpha_op: 2,
                alpha_arg1: 2,
                alpha_arg2: 0,
                alpha_arg0: 1,
                result_arg: 1,
            }],
            atest_func: 5,
            point_sprite: false,
            specular: false,
            extra_uvs: 0,
            uv0_dim: 2,
        };
        // O backend alinha o início do range do FS a 16 B (64/80/144):
        // um membro vec4 num Offset não múltiplo de 16 é SPIR-V inválido
        // (spirv-val: "member 0 is an improperly straddling vector").
        // Aqui validamos em processo as bases alinhadas que o device
        // produz (o `spirv-val` externo é exercitado pelo teste
        // `#[ignore] dump_spirv_para_spirv_val`, abaixo, rodado pela
        // CLI — NÃO spawnar subprocesso aqui: sob EMU_TEST_VULKAN=1 os
        // testes Vulkan rodam em outras threads e o fork do
        // `Command::output()` no bionic trava o filho antes do exec).
        for base in [0u32, 64, 80, 144] {
            assert_eq!(base % 16, 0, "base do vec4 precisa ser múltipla de 16");
            let words = chain_fs_at(&spec, base);
            validate_module(&words).unwrap();
            let mut offsets = Vec::new();
            let mut i = 5;
            while i < words.len() {
                let wc = (words[i] >> 16) as usize;
                if wc == 0 || i + wc > words.len() {
                    break;
                }
                if (words[i] & 0xffff) as u16 == op::MEMBER_DECORATE
                    && wc >= 5
                    && words[i + 3] == decoration::OFFSET
                {
                    offsets.push(words[i + 4]);
                }
                i += wc;
            }
            assert_eq!(offsets, vec![base, base + 16], "push_base={base}");
            assert_eq!(offsets[0] % 16, 0, "vec4 desalinhado em base={base}");
            assert_eq!(offsets[1] % 4, 0, "float desalinhado em base={base}");
        }
    }

    #[test]
    fn rhw_vs_aplica_clamp_de_z_e_valida() {
        // M7: o caminho CPU faz clamp(z*rhw, 0, 1); o rhw_vs passa a usar
        // FClamp do GLSL.std.450 no mesmo ponto, antes do ×0.99999.
        for dim in [2u32, 3] {
            let words = rhw_vs(dim);
            validate_module(&words).unwrap();
            assert!(
                words.iter().any(|&w| w == op::GLSL_FCLAMP),
                "rhw_vs({dim}) deveria conter FClamp"
            );
        }
    }

    /// Grava os módulos que o backend realmente gera (`chain_fs_at` nas
    /// bases alinhadas 0/64/80/144 + `rhw_vs` 2D/3D) em
    /// `$TMPDIR/mdg_spv_check/*.spv` para validação EXTERNA com
    /// `spirv-val --target-env vulkan1.1` (rode com
    /// `cargo test -p emu-gpu --profile fastdev -- --ignored
    /// dump_spirv_para_spirv_val`). Fica `#[ignore]` de propósito:
    /// subprocesso em teste concorrente com os testes Vulkan trava no
    /// fork do bionic (ver comentário acima).
    #[test]
    #[ignore]
    fn dump_spirv_para_spirv_val() {
        let spec = FsSpec {
            stages: vec![FsStage {
                dim: 1,
                color_op: 4,
                color_arg1: 2,
                color_arg2: 0,
                color_arg0: 1,
                alpha_op: 2,
                alpha_arg1: 2,
                alpha_arg2: 0,
                alpha_arg0: 1,
                result_arg: 1,
            }],
            atest_func: 5,
            point_sprite: false,
            specular: false,
            extra_uvs: 0,
            uv0_dim: 2,
        };
        let dir = std::env::temp_dir().join("mdg_spv_check");
        std::fs::create_dir_all(&dir).unwrap();
        let dump = |name: &str, words: &[u32]| {
            let mut bytes = Vec::with_capacity(words.len() * 4);
            for w in words {
                bytes.extend_from_slice(&w.to_le_bytes());
            }
            let p = dir.join(name);
            std::fs::write(&p, &bytes).unwrap();
            println!("SPV {}", p.display());
        };
        for base in [0u32, 64, 80, 144] {
            dump(&format!("chain_fs_base{base}.spv"), &chain_fs_at(&spec, base));
        }
        for dim in [2u32, 3] {
            dump(&format!("rhw_vs_{dim}.spv"), &rhw_vs(dim));
        }
    }
}
