//! Tradutor vs/ps 1.x → SPIR-V (ACHADO-021, Fase 3).
//!
//! Subconjunto honesto: parser/validador de tokens D3D8 e tradução
//! para SPIR-V de `mov/add/sub/mul/mad/dp3/dp4/min/max/slt/sge/rcp/
//! rsq/exp/log/lit/dst/frc/abs/lrp/m4x4/m4x3/m3x4/m3x3/m3x2` (VS;
//! `m*x*` exige a matriz em registradores `cN` consecutivos, como no
//! D3D8) e `tex/texcoord/texkill/mov/add/mul/mad/cmp/cnd/lrp` +
//! modificadores de fonte/destino (PS). Fora do
//! subconjunto: `Err(Unsupported)` — o backend cai p/ FFP com log
//! (nunca crasha o jogo). A execução GPU do par VS/PS traduzido ainda
//! não está ligada ao pipeline (parcial declarado em
//! docs/roadmap-fase3.md); o tradutor é testado token a token.

pub use emu_api as api;

use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum ShaderError {
    BadVersion(u32),
    Truncated,
    Unsupported(String),
}

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShaderError::BadVersion(v) => write!(f, "versão de shader inválida: {v:#010x}"),
            ShaderError::Truncated => write!(f, "tokens truncados"),
            ShaderError::Unsupported(m) => write!(f, "não suportado: {m}"),
        }
    }
}
impl std::error::Error for ShaderError {}

pub type Result<T> = std::result::Result<T, ShaderError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderKind {
    Vertex,
    Pixel,
}

#[derive(Debug, Clone, Copy)]
pub struct Register {
    pub ty: u32,
    pub num: u32,
    pub mask: u32,
    pub swizzle: [u32; 4],
    pub modifier: u32,
    pub saturate: bool,
    pub shift: i32,
}

#[derive(Debug, Clone)]
pub struct Instruction {
    pub opcode: u32,
    pub coissue: bool,
    pub dest: Option<Register>,
    pub srcs: Vec<Register>,
    pub def_values: Option<[f32; 4]>,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub kind: ShaderKind,
    pub major: u32,
    pub minor: u32,
    pub instructions: Vec<Instruction>,
}

// Opcodes D3DSIO_* (d3d8types.h).
pub mod op {
    pub const NOP: u32 = 0;
    pub const MOV: u32 = 1;
    pub const ADD: u32 = 2;
    pub const SUB: u32 = 3;
    pub const MAD: u32 = 4;
    pub const MUL: u32 = 5;
    pub const RCP: u32 = 6;
    pub const RSQ: u32 = 7;
    pub const DP3: u32 = 8;
    pub const DP4: u32 = 9;
    pub const MIN: u32 = 10;
    pub const MAX: u32 = 11;
    pub const SLT: u32 = 12;
    pub const SGE: u32 = 13;
    pub const EXP: u32 = 14;
    pub const LOG: u32 = 15;
    pub const LIT: u32 = 16;
    pub const DST: u32 = 17;
    pub const LRP: u32 = 18;
    pub const FRC: u32 = 19;
    pub const M4X4: u32 = 20;
    pub const M4X3: u32 = 21;
    pub const M3X4: u32 = 22;
    pub const M3X3: u32 = 23;
    pub const M3X2: u32 = 24;
    pub const DCL: u32 = 31;
    pub const ABS: u32 = 35;
    pub const TEXCOORD: u32 = 49;
    pub const TEXKILL: u32 = 50;
    pub const TEX: u32 = 51;
    pub const CND: u32 = 65;
    pub const DEF: u32 = 66;
    pub const CMP: u32 = 72;
}

// Tipos de registrador D3DSPR_*.
pub mod reg {
    pub const TEMP: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const CONST: u32 = 2;
    pub const ADDR: u32 = 3;
    pub const RASTOUT: u32 = 4;
    pub const ATTROUT: u32 = 5;
    pub const TEXCRDOUT: u32 = 6;
    pub const OUTPUT: u32 = 7;
    pub const COLOROUT: u32 = 8;
    pub const DEPTHOUT: u32 = 9;
    pub const SAMPLER: u32 = 10;
}

fn operand_count(kind: ShaderKind, major: u32, minor: u32, opcode: u32) -> Option<usize> {
    // (dest + srcs) por opcode no subconjunto conhecido.
    Some(match opcode {
        op::NOP => 0,
        op::MOV | op::RCP | op::RSQ | op::EXP | op::LOG | op::LIT | op::FRC | op::ABS => 2,
        op::ADD
        | op::SUB
        | op::MUL
        | op::DP3
        | op::DP4
        | op::MIN
        | op::MAX
        | op::SLT
        | op::SGE
        | op::DST => 3,
        op::MAD | op::LRP | op::CND | op::CMP => 4,
        op::M4X4 | op::M4X3 | op::M3X4 | op::M3X3 | op::M3X2 => 3,
        op::DCL => 1,
        op::DEF => 5,
        op::TEXCOORD | op::TEXKILL => 1,
        op::TEX => {
            if kind == ShaderKind::Pixel && major == 1 && minor >= 4 {
                3 // texld dest, coord, sampler
            } else {
                1
            }
        }
        _ => return None,
    })
}

fn decode_dest(token: u32) -> Register {
    let shift_code = (token >> 24) & 0xf;
    let shift = match shift_code {
        1 => 1,
        2 => 2,
        3 => 3,
        13 => -3,
        14 => -2,
        15 => -1,
        _ => 0,
    };
    Register {
        ty: (token >> 28) & 0x7,
        num: token & 0x7ff,
        mask: (token >> 16) & 0xf,
        swizzle: [0, 1, 2, 3],
        modifier: 0,
        saturate: token & (1 << 20) != 0,
        shift,
    }
}

fn decode_src(token: u32) -> Register {
    Register {
        ty: (token >> 28) & 0x7,
        num: token & 0x7ff,
        mask: 0xf,
        swizzle: [
            (token >> 16) & 0x3,
            (token >> 18) & 0x3,
            (token >> 20) & 0x3,
            (token >> 22) & 0x3,
        ],
        modifier: (token >> 24) & 0xf,
        saturate: false,
        shift: 0,
    }
}

/// Parseia e valida o fluxo de tokens vs/ps 1.x.
pub fn parse(tokens: &[u32]) -> Result<Program> {
    let version = *tokens.first().ok_or(ShaderError::Truncated)?;
    let kind = match version >> 16 {
        0xfffe => ShaderKind::Vertex,
        0xffff => ShaderKind::Pixel,
        _ => return Err(ShaderError::BadVersion(version)),
    };
    let major = (version >> 8) & 0xff;
    let minor = version & 0xff;
    if major != 1 {
        return Err(ShaderError::Unsupported(format!(
            "shader model {major}.{minor} (só 1.x)"
        )));
    }
    let mut instructions = Vec::new();
    let mut i = 1usize;
    loop {
        let token = *tokens.get(i).ok_or(ShaderError::Truncated)?;
        i += 1;
        if token == 0x0000_ffff {
            break;
        }
        // Comentário: opcode 0xfffe com comprimento nos bits 16..30.
        if token & 0xffff == 0xfffe {
            let len = ((token >> 16) & 0x7fff) as usize;
            i = i.checked_add(len).ok_or(ShaderError::Truncated)?;
            if i > tokens.len() {
                return Err(ShaderError::Truncated);
            }
            continue;
        }
        let opcode = token & 0xffff;
        let coissue = token & (1 << 30) != 0;
        let count = operand_count(kind, major, minor, opcode)
            .ok_or_else(|| ShaderError::Unsupported(format!("opcode {opcode}")))?;
        if i + count > tokens.len() {
            return Err(ShaderError::Truncated);
        }
        let operands = &tokens[i..i + count];
        i += count;
        if opcode == op::DEF {
            let dest = decode_dest(operands[0]);
            let values = [
                f32::from_bits(operands[1]),
                f32::from_bits(operands[2]),
                f32::from_bits(operands[3]),
                f32::from_bits(operands[4]),
            ];
            instructions.push(Instruction {
                opcode,
                coissue,
                dest: Some(dest),
                srcs: Vec::new(),
                def_values: Some(values),
            });
        } else if count == 0 {
            instructions.push(Instruction {
                opcode,
                coissue,
                dest: None,
                srcs: Vec::new(),
                def_values: None,
            });
        } else {
            instructions.push(Instruction {
                opcode,
                coissue,
                dest: Some(decode_dest(operands[0])),
                srcs: operands[1..].iter().map(|t| decode_src(*t)).collect(),
                def_values: None,
            });
        }
    }
    Ok(Program {
        kind,
        major,
        minor,
        instructions,
    })
}

// ---- Emissor SPIR-V mínimo ----
struct Builder {
    next_id: u32,
    caps: Vec<u32>,
    entry: Vec<u32>,
    decorations: Vec<u32>,
    types: Vec<u32>,
    globals: Vec<u32>,
    function: Vec<u32>,
}

impl Builder {
    fn new() -> Self {
        Builder {
            next_id: 1,
            caps: Vec::new(),
            entry: Vec::new(),
            decorations: Vec::new(),
            types: Vec::new(),
            globals: Vec::new(),
            function: Vec::new(),
        }
    }
    fn id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    fn instr(buf: &mut Vec<u32>, opcode: u32, operands: &[u32]) {
        buf.push(((operands.len() as u32 + 1) << 16) | opcode);
        buf.extend_from_slice(operands);
    }
    fn finish(self) -> Vec<u32> {
        let mut out = vec![0x0723_0203, 0x0001_0000, 0, self.next_id, 0];
        out.extend(self.caps);
        out.extend(self.entry);
        out.extend(self.decorations);
        out.extend(self.types);
        out.extend(self.globals);
        out.extend(self.function);
        out
    }
}

mod spv {
    pub const CAPABILITY: u32 = 17;
    pub const MEMORY_MODEL: u32 = 14;
    pub const ENTRY_POINT: u32 = 15;
    pub const EXECUTION_MODE: u32 = 16;
    pub const DECORATE: u32 = 71;
    pub const TYPE_VOID: u32 = 19;
    pub const TYPE_BOOL: u32 = 20;
    pub const TYPE_FLOAT: u32 = 22;
    pub const TYPE_VECTOR: u32 = 23;
    pub const TYPE_IMAGE: u32 = 25;
    pub const TYPE_SAMPLER: u32 = 26;
    pub const TYPE_SAMPLED_IMAGE: u32 = 27;
    pub const TYPE_POINTER: u32 = 32;
    pub const TYPE_FUNCTION: u32 = 33;
    pub const CONSTANT: u32 = 43;
    pub const CONSTANT_COMPOSITE: u32 = 44;
    pub const FUNCTION: u32 = 54;
    pub const FUNCTION_END: u32 = 56;
    pub const VARIABLE: u32 = 59;
    pub const LOAD: u32 = 61;
    pub const STORE: u32 = 62;
    pub const ACCESS_CHAIN: u32 = 65;
    pub const DECORATION_LOCATION: u32 = 30;
    pub const DECORATION_BINDING: u32 = 33;
    pub const DECORATION_DESCRIPTOR_SET: u32 = 34;
    pub const DECORATION_BUILTIN: u32 = 11;
    pub const VECTOR_SHUFFLE: u32 = 79;
    pub const COMPOSITE_CONSTRUCT: u32 = 80;
    pub const COMPOSITE_EXTRACT: u32 = 81;
    pub const SAMPLED_IMAGE: u32 = 86;
    // OpImageSampleImplicitLod = 87 (98 é OpImageSparseSampleImplicitLod,
    // com operandos diferentes — o tex emitia instrução inválida).
    pub const IMAGE_SAMPLE_IMPLICIT_LOD: u32 = 87;
    pub const F_NEGATE: u32 = 127;
    pub const F_ADD: u32 = 129;
    pub const F_SUB: u32 = 131;
    pub const F_MUL: u32 = 133;
    pub const F_DIV: u32 = 136;
    pub const DOT: u32 = 148;
    pub const F_ORD_LESS_THAN: u32 = 184;
    pub const F_ORD_GREATER_THAN_EQUAL: u32 = 190;
    pub const SELECT: u32 = 169;
    pub const KILL: u32 = 252;
    pub const RETURN: u32 = 253;
    pub const LABEL: u32 = 248;
    pub const BRANCH: u32 = 249;
    pub const SELECTION_MERGE: u32 = 247;
    pub const BRANCH_CONDITIONAL: u32 = 250;
    pub const EXT_INST_IMPORT: u32 = 11;
    pub const EXT_INST: u32 = 12;
    // GLSL.std.450
    pub const GLSL_FABS: u32 = 4;
    pub const GLSL_FLOOR: u32 = 8;
    pub const GLSL_FCLAMP: u32 = 43;
    pub const GLSL_FMIN: u32 = 37;
    pub const GLSL_FMAX: u32 = 40;
    pub const GLSL_EXP2: u32 = 29;
    pub const GLSL_LOG2: u32 = 30;
    pub const GLSL_INVERSE_SQRT: u32 = 32;
    pub const GLSL_POW: u32 = 26;
}

/// Traduz o programa p/ SPIR-V. `constants` são os registradores cN
/// correntes (Set*ShaderConstant), embutidos como constantes.
pub fn translate(program: &Program, constants: &[(u32, [f32; 4])]) -> Result<Vec<u32>> {
    let mut consts: HashMap<u32, [f32; 4]> = constants.iter().copied().collect();
    for ins in &program.instructions {
        if ins.opcode == op::DEF {
            if let (Some(dest), Some(values)) = (ins.dest, ins.def_values) {
                consts.insert(dest.num, values);
            }
        }
    }
    let mut b = Builder::new();
    Builder::instr(&mut b.caps, spv::CAPABILITY, &[1]); // Shader
    let glsl = b.id();
    // OpExtInstImport "GLSL.std.450"
    let name: Vec<u32> = {
        let bytes = b"GLSL.std.450\0";
        bytes
            .chunks(4)
            .map(|c| {
                let mut w = 0u32;
                for (i, byte) in c.iter().enumerate() {
                    w |= (*byte as u32) << (i * 8);
                }
                w
            })
            .collect()
    };
    let mut import = vec![glsl];
    import.extend(name);
    // Ordem de seções SPIR-V: OpExtInstImport antes do OpMemoryModel.
    Builder::instr(&mut b.caps, spv::EXT_INST_IMPORT, &import);
    Builder::instr(&mut b.caps, spv::MEMORY_MODEL, &[0, 1]); // Logical GLSL450

    let void_ty = b.id();
    let float_ty = b.id();
    let vec2_ty = b.id();
    let vec4_ty = b.id();
    let bool_ty = b.id();
    let bvec4_ty = b.id();
    Builder::instr(&mut b.types, spv::TYPE_VOID, &[void_ty]);
    Builder::instr(&mut b.types, spv::TYPE_FLOAT, &[float_ty, 32]);
    // vec2 declarado uma vez só: o tex o reusava declarando de novo a
    // cada instrução — tipo não-agregado duplicado, SPIR-V inválido
    // (o llvmpipe aceita; o Adreno não).
    Builder::instr(&mut b.types, spv::TYPE_VECTOR, &[vec2_ty, float_ty, 2]);
    Builder::instr(&mut b.types, spv::TYPE_VECTOR, &[vec4_ty, float_ty, 4]);
    Builder::instr(&mut b.types, spv::TYPE_BOOL, &[bool_ty]);
    Builder::instr(&mut b.types, spv::TYPE_VECTOR, &[bvec4_ty, bool_ty, 4]);
    let fn_ty = b.id();
    Builder::instr(&mut b.types, spv::TYPE_FUNCTION, &[fn_ty, void_ty]);
    let ptr_in = b.id();
    let ptr_out = b.id();
    let ptr_fn = b.id();
    Builder::instr(&mut b.types, spv::TYPE_POINTER, &[ptr_in, 1, vec4_ty]);
    Builder::instr(&mut b.types, spv::TYPE_POINTER, &[ptr_out, 3, vec4_ty]);
    Builder::instr(&mut b.types, spv::TYPE_POINTER, &[ptr_fn, 7, vec4_ty]);

    let zero = b.id();
    Builder::instr(&mut b.types, spv::CONSTANT, &[float_ty, zero, 0]);
    let one = b.id();
    Builder::instr(
        &mut b.types,
        spv::CONSTANT,
        &[float_ty, one, 1.0f32.to_bits()],
    );
    let zero_vec = b.id();
    Builder::instr(
        &mut b.types,
        spv::CONSTANT_COMPOSITE,
        &[vec4_ty, zero_vec, zero, zero, zero, zero],
    );
    let one_vec = b.id();
    Builder::instr(
        &mut b.types,
        spv::CONSTANT_COMPOSITE,
        &[vec4_ty, one_vec, one, one, one, one],
    );

    // Variáveis de interface conforme registradores usados.
    let mut interface: Vec<u32> = Vec::new();
    let mut inputs: HashMap<(u32, u32), u32> = HashMap::new();
    let mut outputs: HashMap<(u32, u32), u32> = HashMap::new();
    let mut temps: HashMap<u32, u32> = HashMap::new();
    let mut samplers: HashMap<u32, u32> = HashMap::new();
    let (image_ty, sampler_ty, sampled_ty, ptr_uniform) = if program.kind == ShaderKind::Pixel {
        let image_ty = b.id();
        // OpTypeImage sampled=1 dim=1(2D) depth=0 arrayed=0 ms=0 sampled=1 format=0
        Builder::instr(
            &mut b.types,
            spv::TYPE_IMAGE,
            &[image_ty, float_ty, 1, 0, 0, 0, 1, 0],
        );
        let sampler_ty = b.id();
        Builder::instr(&mut b.types, spv::TYPE_SAMPLER, &[sampler_ty]);
        let sampled_ty = b.id();
        Builder::instr(
            &mut b.types,
            spv::TYPE_SAMPLED_IMAGE,
            &[sampled_ty, image_ty],
        );
        let ptr_uniform = b.id();
        Builder::instr(
            &mut b.types,
            spv::TYPE_POINTER,
            &[ptr_uniform, 0, sampled_ty],
        );
        (image_ty, sampler_ty, sampled_ty, ptr_uniform)
    } else {
        (0, 0, 0, 0)
    };
    let _ = (image_ty, sampler_ty);

    // Convenção de locations VS↔PS: difusa/especular (oD/v) em
    // 0..=1, texcoords (oT/t) em 2+N. Determinística por registrador:
    // o contador sequencial anterior pulava locations quando um
    // registrador era escrito duas vezes e colidia v1 com t0 no PS —
    // interface inválida/mismatch entre os dois módulos.
    let mut declare_input = |b: &mut Builder,
                             inputs: &mut HashMap<(u32, u32), u32>,
                             interface: &mut Vec<u32>,
                             ty: u32,
                             num: u32,
                             location: Option<u32>| {
        if inputs.contains_key(&(ty, num)) {
            return;
        }
        let var = b.id();
        Builder::instr(&mut b.globals, spv::VARIABLE, &[ptr_in, var, 1]);
        if let Some(loc) = location {
            Builder::instr(
                &mut b.decorations,
                spv::DECORATE,
                &[var, spv::DECORATION_LOCATION, loc],
            );
        }
        inputs.insert((ty, num), var);
        interface.push(var);
    };
    let mut declare_output = |b: &mut Builder,
                              outputs: &mut HashMap<(u32, u32), u32>,
                              interface: &mut Vec<u32>,
                              ty: u32,
                              num: u32,
                              location: Option<u32>,
                              builtin: Option<u32>| {
        if outputs.contains_key(&(ty, num)) {
            return;
        }
        let var = b.id();
        Builder::instr(&mut b.globals, spv::VARIABLE, &[ptr_out, var, 3]);
        if let Some(loc) = location {
            Builder::instr(
                &mut b.decorations,
                spv::DECORATE,
                &[var, spv::DECORATION_LOCATION, loc],
            );
        }
        if let Some(bi) = builtin {
            Builder::instr(
                &mut b.decorations,
                spv::DECORATE,
                &[var, spv::DECORATION_BUILTIN, bi],
            );
        }
        outputs.insert((ty, num), var);
        interface.push(var);
    };

    // Pré-declara interface a partir das instruções.
    for ins in &program.instructions {
        if let Some(dest) = ins.dest {
            match (program.kind, dest.ty) {
                (ShaderKind::Vertex, reg::RASTOUT) => {
                    declare_output(
                        &mut b,
                        &mut outputs,
                        &mut interface,
                        dest.ty,
                        dest.num,
                        None,
                        Some(0),
                    );
                }
                (ShaderKind::Vertex, reg::ATTROUT)
                | (ShaderKind::Vertex, reg::TEXCRDOUT)
                | (ShaderKind::Vertex, reg::OUTPUT) => {
                    let loc = if dest.ty == reg::ATTROUT {
                        dest.num
                    } else {
                        2 + dest.num
                    };
                    declare_output(
                        &mut b,
                        &mut outputs,
                        &mut interface,
                        dest.ty,
                        dest.num,
                        Some(loc),
                        None,
                    );
                }
                (ShaderKind::Pixel, reg::COLOROUT) => {
                    declare_output(
                        &mut b,
                        &mut outputs,
                        &mut interface,
                        dest.ty,
                        dest.num,
                        Some(0),
                        None,
                    );
                }
                _ => {}
            }
        }
        for src in &ins.srcs {
            match (program.kind, src.ty) {
                (ShaderKind::Vertex, reg::INPUT) => {
                    let loc = src.num;
                    declare_input(
                        &mut b,
                        &mut inputs,
                        &mut interface,
                        src.ty,
                        src.num,
                        Some(loc),
                    );
                }
                (ShaderKind::Pixel, reg::INPUT) => {
                    // v0 = difusa (location 0), v1 = especular (1).
                    declare_input(
                        &mut b,
                        &mut inputs,
                        &mut interface,
                        src.ty,
                        src.num,
                        Some(src.num),
                    );
                }
                (ShaderKind::Pixel, reg::TEXCRDOUT) => {
                    // tN no PS é entrada de texcoord (location 2+N).
                    declare_input(
                        &mut b,
                        &mut inputs,
                        &mut interface,
                        src.ty,
                        src.num,
                        Some(2 + src.num),
                    );
                }
                _ => {}
            }
        }
        if program.kind == ShaderKind::Pixel && ins.opcode == op::TEXCOORD {
            // texcoord rN lê tN (location 2+N).
            let stage = ins.dest.map(|d| d.num).unwrap_or(0);
            declare_input(
                &mut b,
                &mut inputs,
                &mut interface,
                reg::TEXCRDOUT,
                stage,
                Some(2 + stage),
            );
        }
        if program.kind == ShaderKind::Pixel && ins.opcode == op::TEX {
            let stage = ins.dest.map(|d| d.num).unwrap_or(0);
            if !samplers.contains_key(&stage) {
                let var = b.id();
                Builder::instr(&mut b.globals, spv::VARIABLE, &[ptr_uniform, var, 0]);
                Builder::instr(
                    &mut b.decorations,
                    spv::DECORATE,
                    &[var, spv::DECORATION_DESCRIPTOR_SET, 0],
                );
                Builder::instr(
                    &mut b.decorations,
                    spv::DECORATE,
                    &[var, spv::DECORATION_BINDING, stage],
                );
                samplers.insert(stage, var);
            }
            // texcoord t<stage> implícito no ps1.1-1.3.
            if program.minor < 4 {
                declare_input(
                    &mut b,
                    &mut inputs,
                    &mut interface,
                    reg::TEXCRDOUT,
                    stage,
                    Some(2 + stage),
                );
            }
        }
    }
    if program.kind == ShaderKind::Pixel && outputs.is_empty() {
        declare_output(
            &mut b,
            &mut outputs,
            &mut interface,
            reg::COLOROUT,
            0,
            Some(0),
            None,
        );
    }

    let main_id = b.id();
    let model = if program.kind == ShaderKind::Vertex {
        0
    } else {
        4
    };
    let mut entry_ops = vec![model, main_id, 0x6e69616d, 0]; // "main"
    entry_ops.extend(interface.iter().copied());
    Builder::instr(&mut b.entry, spv::ENTRY_POINT, &entry_ops);
    if program.kind == ShaderKind::Pixel {
        Builder::instr(&mut b.entry, spv::EXECUTION_MODE, &[main_id, 7]); // OriginUpperLeft
    }

    // Função.
    let mut func: Vec<u32> = Vec::new();
    Builder::instr(&mut func, spv::FUNCTION, &[void_ty, main_id, 0, fn_ty]);
    let label = b.id();
    Builder::instr(&mut func, spv::LABEL, &[label]);
    // Temps (variáveis de função no início).
    let mut temp_vars: Vec<u32> = Vec::new();
    for ins in &program.instructions {
        let mut nums: Vec<u32> = Vec::new();
        if let Some(dest) = ins.dest {
            if dest.ty == reg::TEMP {
                nums.push(dest.num);
            }
        }
        for src in &ins.srcs {
            if src.ty == reg::TEMP {
                nums.push(src.num);
            }
        }
        for n in nums {
            if !temps.contains_key(&n) {
                let var = b.id();
                temp_vars.push(var);
                temps.insert(n, var);
            }
        }
    }
    for var in &temp_vars {
        Builder::instr(&mut func, spv::VARIABLE, &[ptr_fn, *var, 7]);
        Builder::instr(&mut func, spv::STORE, &[*var, zero_vec]);
    }

    // Helpers de emissão (closures com estado emprestado via função).
    struct Ctx<'a> {
        b: &'a mut Builder,
        func: &'a mut Vec<u32>,
        vec4_ty: u32,
        float_ty: u32,
        bvec4_ty: u32,
        zero: u32,
        one: u32,
        zero_vec: u32,
        one_vec: u32,
        glsl: u32,
    }
    impl Ctx<'_> {
        fn emit(&mut self, opcode: u32, operands: &[u32]) {
            Builder::instr(self.func, opcode, operands);
        }
        fn const_vec(&mut self, values: [f32; 4]) -> u32 {
            let mut comps = Vec::new();
            for v in values {
                let id = self.b.id();
                Builder::instr(
                    &mut self.b.types,
                    spv::CONSTANT,
                    &[self.float_ty, id, v.to_bits()],
                );
                comps.push(id);
            }
            let id = self.b.id();
            let mut ops = vec![self.vec4_ty, id];
            ops.extend(comps);
            Builder::instr(&mut self.b.types, spv::CONSTANT_COMPOSITE, &ops);
            id
        }
        fn shuffle(&mut self, value: u32, swizzle: [u32; 4]) -> u32 {
            if swizzle == [0, 1, 2, 3] {
                return value;
            }
            let id = self.b.id();
            self.emit(
                spv::VECTOR_SHUFFLE,
                &[
                    self.vec4_ty,
                    id,
                    value,
                    value,
                    swizzle[0],
                    swizzle[1],
                    swizzle[2],
                    swizzle[3],
                ],
            );
            id
        }
        fn ext(&mut self, inst: u32, args: &[u32]) -> u32 {
            let id = self.b.id();
            let mut ops = vec![self.vec4_ty, id, self.glsl, inst];
            ops.extend(args.iter().copied());
            self.emit(spv::EXT_INST, &ops);
            id
        }
        fn bin(&mut self, opcode: u32, a: u32, c: u32) -> u32 {
            let id = self.b.id();
            self.emit(opcode, &[self.vec4_ty, id, a, c]);
            id
        }
    }
    let mut ctx = Ctx {
        b: &mut b,
        func: &mut func,
        vec4_ty,
        float_ty,
        bvec4_ty,
        zero,
        one,
        zero_vec,
        one_vec,
        glsl,
    };

    for ins in &program.instructions {
        if matches!(ins.opcode, op::NOP | op::DCL | op::DEF) {
            continue;
        }
        // Carrega fontes.
        let mut src_values: Vec<u32> = Vec::new();
        for src in &ins.srcs {
            let base = match src.ty {
                reg::TEMP => {
                    let var = temps[&src.num];
                    let id = ctx.b.id();
                    ctx.emit(spv::LOAD, &[vec4_ty, id, var]);
                    id
                }
                reg::CONST => {
                    let values = consts.get(&src.num).copied().unwrap_or([0.0; 4]);
                    ctx.const_vec(values)
                }
                reg::INPUT | reg::TEXCRDOUT => {
                    let var = inputs
                        .get(&(src.ty, src.num))
                        .copied()
                        .ok_or_else(|| ShaderError::Unsupported("entrada não declarada".into()))?;
                    let id = ctx.b.id();
                    ctx.emit(spv::LOAD, &[vec4_ty, id, var]);
                    id
                }
                reg::SAMPLER => {
                    // Tratado no texld; placeholder zero.
                    zero_vec
                }
                other => {
                    return Err(ShaderError::Unsupported(format!(
                        "registrador fonte tipo {other}"
                    )));
                }
            };
            let mut value = ctx.shuffle(base, src.swizzle);
            // Modificadores de fonte PS/VS 1.x.
            if src.modifier == 1 {
                // _neg: um único OpFNegate. (Antes saía um FNegate
                // binário com operando a mais — instrução inválida —
                // seguido de negações redundantes.)
                let id = ctx.b.id();
                ctx.emit(spv::F_NEGATE, &[vec4_ty, id, value]);
                value = id;
            } else if src.modifier == 2 {
                // _bias: x - 0.5
                let half = ctx.const_vec([0.5; 4]);
                value = ctx.bin(spv::F_SUB, value, half);
            } else if src.modifier == 3 {
                // _bx2: (x - 0.5) * 2
                let half = ctx.const_vec([0.5; 4]);
                let two = ctx.const_vec([2.0; 4]);
                let v = ctx.bin(spv::F_SUB, value, half);
                value = ctx.bin(spv::F_MUL, v, two);
            } else if src.modifier == 6 {
                // _x2
                let two = ctx.const_vec([2.0; 4]);
                value = ctx.bin(spv::F_MUL, value, two);
            } else if src.modifier == 7 {
                // _x2 com bias já coberto; _dz/_dw fora do subconjunto.
                return Err(ShaderError::Unsupported("modificador _dz/_dw".into()));
            } else if src.modifier == 5 {
                // 1-x (complement)
                value = ctx.bin(spv::F_SUB, one_vec, value);
            }
            src_values.push(value);
        }
        let result: u32 = match ins.opcode {
            op::MOV => src_values[0],
            op::ADD => ctx.bin(spv::F_ADD, src_values[0], src_values[1]),
            op::SUB => ctx.bin(spv::F_SUB, src_values[0], src_values[1]),
            op::MUL => ctx.bin(spv::F_MUL, src_values[0], src_values[1]),
            op::MAD => {
                let m = ctx.bin(spv::F_MUL, src_values[0], src_values[1]);
                ctx.bin(spv::F_ADD, m, src_values[2])
            }
            op::DP3 | op::DP4 => {
                // dp3 ignora w das duas fontes: mascara w=0 antes do
                // dot vec4 (antes o w vazava p/ o resultado).
                let (a, c) = if ins.opcode == op::DP3 {
                    let mask = ctx.const_vec([1.0, 1.0, 1.0, 0.0]);
                    (
                        ctx.bin(spv::F_MUL, src_values[0], mask),
                        ctx.bin(spv::F_MUL, src_values[1], mask),
                    )
                } else {
                    (src_values[0], src_values[1])
                };
                let id = ctx.b.id();
                ctx.emit(spv::DOT, &[float_ty, id, a, c]);
                let vid = ctx.b.id();
                ctx.emit(spv::COMPOSITE_CONSTRUCT, &[vec4_ty, vid, id, id, id, id]);
                vid
            }
            op::MIN => ctx.ext(spv::GLSL_FMIN, &[src_values[0], src_values[1]]),
            op::MAX => ctx.ext(spv::GLSL_FMAX, &[src_values[0], src_values[1]]),
            op::SLT | op::SGE => {
                let cmp_op = if ins.opcode == op::SLT {
                    spv::F_ORD_LESS_THAN
                } else {
                    spv::F_ORD_GREATER_THAN_EQUAL
                };
                let cond = ctx.b.id();
                ctx.emit(cmp_op, &[bvec4_ty, cond, src_values[0], src_values[1]]);
                let id = ctx.b.id();
                ctx.emit(spv::SELECT, &[vec4_ty, id, cond, one_vec, zero_vec]);
                id
            }
            op::RCP => ctx.bin(spv::F_DIV, one_vec, src_values[0]),
            op::RSQ => ctx.ext(spv::GLSL_INVERSE_SQRT, &[src_values[0]]),
            op::EXP => {
                // exp(x) = exp2(x * log2(e)) aprox. via constante.
                let k = ctx.const_vec([std::f32::consts::LOG2_E; 4]);
                let v = ctx.bin(spv::F_MUL, src_values[0], k);
                ctx.ext(spv::GLSL_EXP2, &[v])
            }
            op::LOG => {
                let v = ctx.ext(spv::GLSL_LOG2, &[src_values[0]]);
                let k = ctx.const_vec([std::f32::consts::LN_2; 4]);
                ctx.bin(spv::F_MUL, v, k)
            }
            op::FRC => {
                let f = ctx.ext(spv::GLSL_FLOOR, &[src_values[0]]);
                ctx.bin(spv::F_SUB, src_values[0], f)
            }
            op::ABS => ctx.ext(spv::GLSL_FABS, &[src_values[0]]),
            op::LIT => {
                // lit: (1, max(y,0), pow(max(z,0), w) se y>0, 1) aprox.
                let y = ctx.shuffle(src_values[0], [1, 1, 1, 1]);
                let z = ctx.shuffle(src_values[0], [2, 2, 2, 2]);
                let w = ctx.shuffle(src_values[0], [3, 3, 3, 3]);
                let ypos = ctx.ext(spv::GLSL_FMAX, &[y, zero_vec]);
                let zpos = ctx.ext(spv::GLSL_FMAX, &[z, zero_vec]);
                let spec = ctx.ext(spv::GLSL_POW, &[zpos, w]);
                // Extrai componentes e monta.
                let extract = |ctx: &mut Ctx, v: u32, i: u32| -> u32 {
                    let id = ctx.b.id();
                    ctx.emit(spv::COMPOSITE_EXTRACT, &[float_ty, id, v, i]);
                    id
                };
                let y_c = extract(&mut ctx, ypos, 0);
                let s_c = extract(&mut ctx, spec, 0);
                let id = ctx.b.id();
                ctx.emit(spv::COMPOSITE_CONSTRUCT, &[vec4_ty, id, one, y_c, s_c, one]);
                id
            }
            op::DST => {
                // dst: (1, y1*y2, z1, w2)
                let a = src_values[0];
                let c = src_values[1];
                let extract = |ctx: &mut Ctx, v: u32, i: u32| -> u32 {
                    let id = ctx.b.id();
                    ctx.emit(spv::COMPOSITE_EXTRACT, &[float_ty, id, v, i]);
                    id
                };
                let ay = extract(&mut ctx, a, 1);
                let cy = extract(&mut ctx, c, 1);
                let az = extract(&mut ctx, a, 2);
                let cw = extract(&mut ctx, c, 3);
                let prod = ctx.b.id();
                ctx.emit(spv::F_MUL, &[float_ty, prod, ay, cy]);
                let id = ctx.b.id();
                ctx.emit(spv::COMPOSITE_CONSTRUCT, &[vec4_ty, id, one, prod, az, cw]);
                id
            }
            op::LRP => {
                // lerp(a,b,c) = a*b + (1-a)*c
                let one_minus = ctx.bin(spv::F_SUB, one_vec, src_values[0]);
                let m1 = ctx.bin(spv::F_MUL, src_values[0], src_values[1]);
                let m2 = ctx.bin(spv::F_MUL, one_minus, src_values[2]);
                ctx.bin(spv::F_ADD, m1, m2)
            }
            op::CMP => {
                // cmp dest, src0, src1, src2: src0>=0 ? src1 : src2
                let cond = ctx.b.id();
                ctx.emit(
                    spv::F_ORD_GREATER_THAN_EQUAL,
                    &[bvec4_ty, cond, src_values[0], zero_vec],
                );
                let id = ctx.b.id();
                ctx.emit(
                    spv::SELECT,
                    &[vec4_ty, id, cond, src_values[1], src_values[2]],
                );
                id
            }
            op::CND => {
                // cnd: src0>0.5 ? src1 : src2 (ps1.x)
                let half = ctx.const_vec([0.5; 4]);
                let cond = ctx.b.id();
                ctx.emit(
                    spv::F_ORD_GREATER_THAN_EQUAL,
                    &[bvec4_ty, cond, src_values[0], half],
                );
                let id = ctx.b.id();
                ctx.emit(
                    spv::SELECT,
                    &[vec4_ty, id, cond, src_values[1], src_values[2]],
                );
                id
            }
            op::M4X4 | op::M4X3 | op::M3X4 | op::M3X3 | op::M3X2 => {
                // m4x4 dest, src, cN: dest[i] = dot(src, c[N+i]) p/
                // i em 0..linhas; m3x* usa só xyz (dp3), m*x3/m*x2
                // escrevem 3/2 componentes (o resto fica 0 e a máscara
                // do destino decide). A matriz vive em cN..cN+linhas-1
                // (exigência do D3D8); fora disso, Unsupported nomeado.
                let (rows, cols) = match ins.opcode {
                    op::M4X4 => (4usize, 4usize),
                    op::M4X3 => (3, 4),
                    op::M3X4 => (4, 3),
                    op::M3X3 => (3, 3),
                    _ => (2, 3),
                };
                let mat_src = ins.srcs.get(1).ok_or(ShaderError::Truncated)?;
                if mat_src.ty != reg::CONST || mat_src.swizzle != [0, 1, 2, 3] {
                    return Err(ShaderError::Unsupported(
                        "m4x4/m4x3/m3x4/m3x3/m3x2 com matriz fora de cN (swizzle != identidade)"
                            .into(),
                    ));
                }
                let mask = if cols == 3 {
                    Some(ctx.const_vec([1.0, 1.0, 1.0, 0.0]))
                } else {
                    None
                };
                let src = match mask {
                    Some(m) => ctx.bin(spv::F_MUL, src_values[0], m),
                    None => src_values[0],
                };
                let mut comps = [zero; 4];
                for (i, comp) in comps.iter_mut().enumerate().take(rows) {
                    let row_values = consts
                        .get(&(mat_src.num + i as u32))
                        .copied()
                        .unwrap_or([0.0; 4]);
                    let row = ctx.const_vec(row_values);
                    let row = match mask {
                        Some(m) => ctx.bin(spv::F_MUL, row, m),
                        None => row,
                    };
                    let id = ctx.b.id();
                    ctx.emit(spv::DOT, &[float_ty, id, src, row]);
                    *comp = id;
                }
                let id = ctx.b.id();
                ctx.emit(
                    spv::COMPOSITE_CONSTRUCT,
                    &[vec4_ty, id, comps[0], comps[1], comps[2], comps[3]],
                );
                id
            }
            op::TEXCOORD => {
                let stage = ins.dest.map(|d| d.num).unwrap_or(0);
                let var = inputs.get(&(reg::TEXCRDOUT, stage)).copied().unwrap_or(0);
                if var == 0 {
                    zero_vec
                } else {
                    let id = ctx.b.id();
                    ctx.emit(spv::LOAD, &[vec4_ty, id, var]);
                    id
                }
            }
            op::TEX => {
                let stage = ins.dest.map(|d| d.num).unwrap_or(0);
                let sampler_var = samplers
                    .get(&stage)
                    .copied()
                    .ok_or_else(|| ShaderError::Unsupported("sampler não declarado".into()))?;
                let coord = if program.minor >= 4 && !src_values.is_empty() {
                    src_values[0]
                } else {
                    let var = inputs
                        .get(&(reg::TEXCRDOUT, stage))
                        .copied()
                        .ok_or_else(|| ShaderError::Unsupported("texcoord ausente".into()))?;
                    let id = ctx.b.id();
                    ctx.emit(spv::LOAD, &[vec4_ty, id, var]);
                    id
                };
                // Coord vec2 a partir de xy.
                let extract = |ctx: &mut Ctx, v: u32, i: u32| -> u32 {
                    let id = ctx.b.id();
                    ctx.emit(spv::COMPOSITE_EXTRACT, &[float_ty, id, v, i]);
                    id
                };
                let cx = extract(&mut ctx, coord, 0);
                let cy = extract(&mut ctx, coord, 1);
                let coord2 = ctx.b.id();
                ctx.emit(spv::COMPOSITE_CONSTRUCT, &[vec2_ty, coord2, cx, cy]);
                let sampled = ctx.b.id();
                ctx.emit(spv::LOAD, &[sampled_ty, sampled, sampler_var]);
                let id = ctx.b.id();
                ctx.emit(
                    spv::IMAGE_SAMPLE_IMPLICIT_LOD,
                    &[vec4_ty, id, sampled, coord2],
                );
                let _ = spv::SAMPLED_IMAGE;
                id
            }
            op::TEXKILL => {
                // texkill dest: descarta se algum componente < 0.
                let dest = ins.dest.ok_or(ShaderError::Truncated)?;
                let var = temps[&dest.num];
                let value = ctx.b.id();
                ctx.emit(spv::LOAD, &[vec4_ty, value, var]);
                let cond = ctx.b.id();
                ctx.emit(spv::F_ORD_LESS_THAN, &[bvec4_ty, cond, value, zero_vec]);
                // Se qualquer componente: aprox. testa x (documentado).
                let cx = ctx.b.id();
                ctx.emit(spv::COMPOSITE_EXTRACT, &[bool_ty, cx, cond, 0]);
                let kill_label = ctx.b.id();
                let cont_label = ctx.b.id();
                ctx.emit(spv::SELECTION_MERGE, &[cont_label, 0]);
                ctx.emit(spv::BRANCH_CONDITIONAL, &[cx, kill_label, cont_label]);
                ctx.emit(spv::LABEL, &[kill_label]);
                ctx.emit(spv::KILL, &[]);
                ctx.emit(spv::LABEL, &[cont_label]);
                continue;
            }
            other => {
                return Err(ShaderError::Unsupported(format!(
                    "opcode {other} fora do subconjunto"
                )));
            }
        };
        // Shift/saturate do destino.
        let dest = ins.dest.ok_or(ShaderError::Truncated)?;
        let mut value = result;
        if dest.shift != 0 {
            let factor = ctx.const_vec([2f32.powi(dest.shift); 4]);
            value = ctx.bin(spv::F_MUL, value, factor);
        }
        if dest.saturate {
            value = ctx.ext(spv::GLSL_FCLAMP, &[value, zero_vec, one_vec]);
        }
        // Escrita com máscara.
        let target_var = match dest.ty {
            reg::TEMP => temps[&dest.num],
            reg::RASTOUT | reg::ATTROUT | reg::TEXCRDOUT | reg::OUTPUT | reg::COLOROUT => outputs
                .get(&(dest.ty, dest.num))
                .copied()
                .ok_or_else(|| ShaderError::Unsupported("saída não declarada".into()))?,
            other => {
                return Err(ShaderError::Unsupported(format!(
                    "registrador destino tipo {other}"
                )));
            }
        };
        if dest.mask == 0xf || dest.mask == 0 {
            ctx.emit(spv::STORE, &[target_var, value]);
        } else {
            let old = ctx.b.id();
            ctx.emit(spv::LOAD, &[vec4_ty, old, target_var]);
            let mut comps = Vec::new();
            for i in 0..4 {
                let src = if dest.mask & (1 << i) != 0 {
                    value
                } else {
                    old
                };
                let id = ctx.b.id();
                ctx.emit(spv::COMPOSITE_EXTRACT, &[float_ty, id, src, i]);
                comps.push(id);
            }
            let merged = ctx.b.id();
            let mut ops = vec![vec4_ty, merged];
            ops.extend(comps);
            ctx.emit(spv::COMPOSITE_CONSTRUCT, &ops);
            ctx.emit(spv::STORE, &[target_var, merged]);
        }
    }
    ctx.emit(spv::RETURN, &[]);
    ctx.emit(spv::FUNCTION_END, &[]);
    drop(ctx);
    b.function = func;
    Ok(b.finish())
}

/// Validação estrutural mínima do SPIR-V gerado.
pub fn validate_spirv(words: &[u32]) -> Result<()> {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return Err(ShaderError::Unsupported("magic SPIR-V inválido".into()));
    }
    let bound = words[3];
    let mut i = 5;
    let mut in_function = false;
    let mut saw_memory_model = false;
    // Tipo não-agregado duplicado / location duplicada / import fora
    // de ordem: inválidos que o llvmpipe aceita e o Adreno não (foi a
    // classe do PRESENT=0 da Fase 3).
    let mut type_decls: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut vars: Vec<(u32, u32)> = Vec::new();
    let mut locations: Vec<(u32, u32)> = Vec::new();
    while i < words.len() {
        let wc = (words[i] >> 16) as usize;
        let opcode = words[i] & 0xffff;
        if wc == 0 || i + wc > words.len() {
            return Err(ShaderError::Unsupported("instrução SPIR-V truncada".into()));
        }
        if opcode == spv::MEMORY_MODEL {
            saw_memory_model = true;
        }
        if opcode == spv::EXT_INST_IMPORT && saw_memory_model {
            return Err(ShaderError::Unsupported(
                "OpExtInstImport após OpMemoryModel".into(),
            ));
        }
        if matches!(
            opcode,
            spv::TYPE_VOID
                | spv::TYPE_BOOL
                | spv::TYPE_FLOAT
                | spv::TYPE_VECTOR
                | spv::TYPE_IMAGE
                | spv::TYPE_SAMPLER
                | spv::TYPE_SAMPLED_IMAGE
                | spv::TYPE_POINTER
                | spv::TYPE_FUNCTION
        ) && wc >= 2
        {
            let key = (opcode, words[i + 2..i + wc].to_vec());
            if type_decls.contains(&key) {
                return Err(ShaderError::Unsupported(format!(
                    "tipo não-agregado duplicado (opcode {opcode})"
                )));
            }
            type_decls.push(key);
        }
        if opcode == spv::VARIABLE && wc >= 4 {
            vars.push((words[i + 2], words[i + 3]));
        }
        if opcode == spv::DECORATE && wc == 4 && words[i + 2] == spv::DECORATION_LOCATION {
            locations.push((words[i + 1], words[i + 3]));
        }
        if opcode == spv::F_NEGATE && wc != 4 {
            return Err(ShaderError::Unsupported(
                "OpFNegate com nº de operandos errado".into(),
            ));
        }
        // Tipos/constantes são de escopo de módulo: após o OpFunction
        // o módulo é inválido (mesma regra do chain_fs, rodada 2).
        if in_function
            && matches!(
                opcode,
                spv::TYPE_VOID
                    | spv::TYPE_BOOL
                    | spv::TYPE_FLOAT
                    | spv::TYPE_VECTOR
                    | spv::TYPE_IMAGE
                    | spv::TYPE_SAMPLER
                    | spv::TYPE_SAMPLED_IMAGE
                    | spv::TYPE_POINTER
                    | spv::TYPE_FUNCTION
                    | spv::CONSTANT
                    | spv::CONSTANT_COMPOSITE
            )
        {
            return Err(ShaderError::Unsupported(format!(
                "declaração de módulo (opcode {opcode}) após OpFunction"
            )));
        }
        if opcode == spv::FUNCTION {
            in_function = true;
        }
        if opcode == spv::FUNCTION_END {
            in_function = false;
        }
        i += wc;
    }
    for (a, &(var_a, loc_a)) in locations.iter().enumerate() {
        for &(var_b, loc_b) in &locations[a + 1..] {
            if loc_a == loc_b && var_a != var_b {
                let sc = |v: u32| vars.iter().find(|(id, _)| *id == v).map(|(_, s)| *s);
                if sc(var_a).is_some() && sc(var_a) == sc(var_b) {
                    return Err(ShaderError::Unsupported(format!(
                        "location {loc_a} duplicada"
                    )));
                }
            }
        }
    }
    if bound == 0 {
        return Err(ShaderError::Unsupported("bound zero".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(ty: u32, num: u32) -> u32 {
        (ty << 28) | (0xf << 16) | num
    }
    fn src(ty: u32, num: u32) -> u32 {
        (ty << 28) | (0xe4 << 16) | num
    }

    #[test]
    fn parse_vs_mov_dp4() {
        // vs.1.1: dp4 oPos, v0, c0 ; mov oD0, c1 ; end
        let tokens = [
            0xfffe_0101,
            op::DP4,
            dest(reg::RASTOUT, 0),
            src(reg::INPUT, 0),
            src(reg::CONST, 0),
            op::MOV,
            dest(reg::ATTROUT, 0),
            src(reg::CONST, 1),
            0x0000_ffff,
        ];
        let program = parse(&tokens).unwrap();
        assert_eq!(program.kind, ShaderKind::Vertex);
        assert_eq!(program.instructions.len(), 2);
        let words = translate(
            &program,
            &[(0, [1.0, 0.0, 0.0, 0.0]), (1, [1.0, 0.0, 0.0, 1.0])],
        )
        .unwrap();
        validate_spirv(&words).unwrap();
        assert!(words.iter().any(|w| w & 0xffff == spv::DOT));
    }

    #[test]
    fn parse_ps_tex_mul_cmp() {
        // ps.1.4: texld r0, t0, s0 ; mul r0, r0, v0 ; cmp oC0, r0, r0, c0 ; end
        let tokens = [
            0xffff_0104,
            op::TEX,
            dest(reg::TEMP, 0),
            src(reg::TEXCRDOUT, 0),
            src(reg::SAMPLER, 0),
            op::MUL,
            dest(reg::TEMP, 0),
            src(reg::TEMP, 0),
            src(reg::INPUT, 0),
            op::CMP,
            dest(reg::COLOROUT, 0),
            src(reg::TEMP, 0),
            src(reg::TEMP, 0),
            src(reg::CONST, 0),
            0x0000_ffff,
        ];
        let program = parse(&tokens).unwrap();
        assert_eq!(program.kind, ShaderKind::Pixel);
        let words = translate(&program, &[]).unwrap();
        validate_spirv(&words).unwrap();
        assert!(words
            .iter()
            .any(|w| w & 0xffff == spv::IMAGE_SAMPLE_IMPLICIT_LOD));
        assert!(words.iter().any(|w| w & 0xffff == spv::SELECT));
    }

    #[test]
    fn def_e_modificadores() {
        // ps.1.1: def c0, 1,0,0,1 ; mov r0, c0_bx2 ; mov oC0, r0_sat
        let neg_src = src(reg::CONST, 0) | (3 << 24);
        let sat_dest = dest(reg::COLOROUT, 0) | (1 << 20);
        let tokens = [
            0xffff_0101,
            op::DEF,
            dest(reg::CONST, 0),
            1.0f32.to_bits(),
            0,
            0,
            1.0f32.to_bits(),
            op::MOV,
            dest(reg::TEMP, 0),
            neg_src,
            op::MOV,
            sat_dest,
            src(reg::TEMP, 0),
            0x0000_ffff,
        ];
        let program = parse(&tokens).unwrap();
        let words = translate(&program, &[]).unwrap();
        validate_spirv(&words).unwrap();
    }

    #[test]
    fn vs_m4x4_m3x3_lrp() {
        // vs.1.1: m4x4 oPos, v0, c0 ; m3x3 r0.xyz, v1, c4 ;
        // lrp oD0, c8, r0, c9 ; end
        let tokens = [
            0xfffe_0101,
            op::M4X4,
            dest(reg::RASTOUT, 0),
            src(reg::INPUT, 0),
            src(reg::CONST, 0),
            op::M3X3,
            dest(reg::TEMP, 0),
            src(reg::INPUT, 1),
            src(reg::CONST, 4),
            op::LRP,
            dest(reg::ATTROUT, 0),
            src(reg::CONST, 8),
            src(reg::TEMP, 0),
            src(reg::CONST, 9),
            0x0000_ffff,
        ];
        let program = parse(&tokens).unwrap();
        let consts: Vec<(u32, [f32; 4])> = (0..10)
            .map(|i| {
                let mut v = [0.0; 4];
                v[(i % 4) as usize] = 1.0;
                (i, v)
            })
            .collect();
        let words = translate(&program, &consts).unwrap();
        validate_spirv(&words).unwrap();
        // 4 dots do m4x4 + 3 do m3x3 (conta instruções, não operandos).
        let mut dots = 0;
        let mut i = 5;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            if words[i] & 0xffff == spv::DOT {
                dots += 1;
            }
            i += wc;
        }
        assert_eq!(dots, 7, "m4x4 (4) + m3x3 (3) dots");
        // Matriz fora de cN é Unsupported nomeado, não silêncio.
        let bad = [
            0xfffe_0101,
            op::M4X4,
            dest(reg::RASTOUT, 0),
            src(reg::INPUT, 0),
            src(reg::TEMP, 0),
            0x0000_ffff,
        ];
        let err = translate(&parse(&bad).unwrap(), &[]).unwrap_err();
        assert!(format!("{err}").contains("m4x4"), "erro: {err}");
    }

    #[test]
    fn ps_dois_tex_neg_e_v0_v1_sem_tipo_duplicado() {
        // Regressão PRESENT=0/Adreno: cada tex redeclarava vec2
        // (tipo duplicado), o _neg emitia FNegate binário inválido e
        // v0/v1 caíam os dois na location 0.
        // ps.1.4: texld r0,t0,s0; texld r1,t1,s1; add r0,r0,-r1;
        // add r0,r0,v1; mul oC0,r0,v0; end
        let neg_r1 = src(reg::TEMP, 1) | (1 << 24);
        let tokens = [
            0xffff_0104,
            op::TEX,
            dest(reg::TEMP, 0),
            src(reg::TEXCRDOUT, 0),
            src(reg::SAMPLER, 0),
            op::TEX,
            dest(reg::TEMP, 1),
            src(reg::TEXCRDOUT, 1),
            src(reg::SAMPLER, 1),
            op::ADD,
            dest(reg::TEMP, 0),
            src(reg::TEMP, 0),
            neg_r1,
            op::ADD,
            dest(reg::TEMP, 0),
            src(reg::TEMP, 0),
            src(reg::INPUT, 1),
            op::MUL,
            dest(reg::COLOROUT, 0),
            src(reg::TEMP, 0),
            src(reg::INPUT, 0),
            0x0000_ffff,
        ];
        let words = translate(&parse(&tokens).unwrap(), &[]).unwrap();
        validate_spirv(&words).unwrap();
        // Amostragem é OpImageSampleImplicitLod (87), 2 vezes.
        let mut samples = 0;
        let mut i = 5;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            if words[i] & 0xffff == 87 {
                samples += 1;
            }
            assert_ne!(words[i] & 0xffff, 98, "opcode 98 não é amostragem");
            i += wc;
        }
        assert_eq!(samples, 2);
        // VS com saída escrita duas vezes não pula location:
        // mov oT0,c0; mov oT0,c1; mov oD0,c2; mov oPos,c3; end
        let vs = [
            0xfffe_0101,
            op::MOV,
            dest(reg::TEXCRDOUT, 0),
            src(reg::CONST, 0),
            op::MOV,
            dest(reg::TEXCRDOUT, 0),
            src(reg::CONST, 1),
            op::MOV,
            dest(reg::ATTROUT, 0),
            src(reg::CONST, 2),
            op::MOV,
            dest(reg::RASTOUT, 0),
            src(reg::CONST, 3),
            0x0000_ffff,
        ];
        let words = translate(&parse(&vs).unwrap(), &[]).unwrap();
        validate_spirv(&words).unwrap();
    }

    #[test]
    fn opcode_desconhecido_e_versao() {
        assert!(parse(&[0xfffe_0200, 0x0000_ffff]).is_err());
        assert!(parse(&[0xfffe_0101, 999, 0x0000_ffff]).is_err());
        assert!(parse(&[0x1234_0101]).is_err());
    }
}
