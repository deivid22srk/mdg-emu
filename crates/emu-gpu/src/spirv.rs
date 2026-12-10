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
pub fn transform_vs(with_col: bool) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let vec3 = b.id();
    let vec4 = b.id();
    let vec2 = b.id();
    let mat4 = b.id();
    let push_struct = b.id();
    let ptr_push = b.id();
    let ptr_in_vec3 = b.id();
    let ptr_in_vec2 = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_out_vec4 = b.id();
    let ptr_out_vec2 = b.id();
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_col = if with_col { b.id() } else { 0 };
    let in_uv = b.id();
    let out_pos = b.id();
    let out_col = b.id();
    let out_uv = b.id();
    let push_var = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.push(in_pos);
    if with_col {
        ep.push(in_col);
    }
    ep.extend([in_uv, out_pos, out_col, out_uv]);
    b.instr(op::ENTRY_POINT, &ep);

    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    let uv_loc = if with_col { 2 } else { 1 };
    if with_col {
        b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 1]);
    }
    b.instr(op::DECORATE, &[in_uv, decoration::LOCATION, uv_loc]);
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[out_uv, decoration::LOCATION, 1]);
    b.instr(op::DECORATE, &[push_struct, decoration::BLOCK]);
    b.instr(op::MEMBER_DECORATE, &[push_struct, 0, decoration::MATRIX_STRIDE, 16]);
    b.instr(op::MEMBER_DECORATE, &[push_struct, 0, decoration::OFFSET, 0]);

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_VECTOR, &[vec3, float, 3]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_MATRIX, &[mat4, vec4, 4]);
    b.instr(op::TYPE_STRUCT, &[push_struct, mat4]);
    b.instr(op::TYPE_POINTER, &[ptr_push, storage::PUSH_CONSTANT, push_struct]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec3, storage::INPUT, vec3]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec2, storage::INPUT, vec2]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec2, storage::OUTPUT, vec2]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    let one_id = b.id();
    b.instr(op::CONSTANT, &[float, one_id, 1.0f32.to_bits()]);

    b.instr(op::VARIABLE, &[ptr_push, push_var, storage::PUSH_CONSTANT]);
    b.instr(op::VARIABLE, &[ptr_in_vec3, in_pos, storage::INPUT]);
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
    let pstruct = b.id();
    b.instr(op::LOAD, &[push_struct, pstruct, push_var]);
    let mat = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[mat4, mat, pstruct, 0]);
    let pos3 = b.id();
    b.instr(op::LOAD, &[vec3, pos3, in_pos]);
    let pos4 = b.id();
    b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, pos4, pos3, one_id]);
    let clip = b.id();
    b.instr(op::MATRIX_TIMES_VECTOR, &[vec4, clip, mat, pos4]);
    b.instr(op::STORE, &[out_pos, clip]);
    if with_col {
        let col = b.id();
        b.instr(op::LOAD, &[vec4, col, in_col]);
        b.instr(op::STORE, &[out_col, col]);
    } else {
        let col = b.id();
        b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, col, one_id, one_id, one_id, one_id]);
        b.instr(op::STORE, &[out_col, col]);
    }
    let uv = b.id();
    b.instr(op::LOAD, &[vec2, uv, in_uv]);
    b.instr(op::STORE, &[out_uv, uv]);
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

/// FS texturizado genérico: `dim` é a dimensão SPIR-V da imagem
/// (1 = 2D, 2 = 3D, 3 = Cube); a coordenada é `vec2` para 2D e
/// `vec3` para 3D/Cube. A view da textura ligada tem que ter o mesmo
/// tipo (`TYPE_2D`/`TYPE_3D`/`TYPE_CUBE`) — o Vulkan valida na
/// criação do pipeline.
fn sampled_fs(dim: u32) -> Vec<u32> {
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
    b.instr(op::STORE, &[out_col, texel]);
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
            let words = transform_vs(with_col);
            validate_module(&words).unwrap();
            // OpMatrixTimesVector (145) presente.
            assert!(words.iter().any(|w| (*w & 0xffff) as u16 == 145));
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
