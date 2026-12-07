//! Emissor mínimo de SPIR-V para o pipeline fixo (M7).
//!
//! Não há compilador de shader aqui (isso é o M11, `emu-d3d8-shaders`): os
//! dois módulos abaixo são montados palavra por palavra por um builder
//! pequeno e determinístico, a partir das instruções SPIR-V 1.0. O vertex
//! shader é um passthrough para vértices pré-transformados (FVF XYZRHW):
//! ele só converte coordenadas de tela para NDC e repassa a cor difusa.
//! O fragment shader só devolve a cor interpolada (sem textura — texturas
//! vêm depois do primeiro frame).
//!
//! As constantes de escala do VS (`2/largura`, `2/altura`) são embutidas
//! por extent: o pipeline é recriado quando o extent muda. Quando o
//! emissor de verdade (`emu-spirv`, M11) existir, estes dois shaders
//! devem migrar para lá.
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
    pub const TYPE_POINTER: u16 = 32;
    pub const TYPE_FUNCTION: u16 = 33;
    pub const CONSTANT: u16 = 43;
    pub const CONSTANT_COMPOSITE: u16 = 44;
    pub const VARIABLE: u16 = 59;
    pub const FUNCTION: u16 = 54;
    pub const LABEL: u16 = 248;
    pub const LOAD: u16 = 61;
    pub const STORE: u16 = 62;
    pub const COMPOSITE_EXTRACT: u16 = 81;
    pub const COMPOSITE_CONSTRUCT: u16 = 80;
    pub const VECTOR_SHUFFLE: u16 = 79;
    pub const F_MUL: u16 = 130;
    pub const F_SUB: u16 = 129;
    pub const RETURN: u16 = 253;
    pub const FUNCTION_END: u16 = 56;
}

/// Storage classes.
mod storage {
    pub const INPUT: u32 = 1;
    pub const OUTPUT: u32 = 3;
}

/// Decorations.
mod decoration {
    pub const LOCATION: u32 = 30;
    pub const BUILT_IN: u32 = 11;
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
/// Entradas: `location 0` = `vec4` posição (x, y, z, rhw), `location 1` =
/// `vec4` cor difusa (atributo `B8G8R8A8_UNORM` — o formato já entrega
/// RGBA na ordem certa). A coordenada de textura (`location 2`) existe no
/// vertex input, mas o shader não a consome.
///
/// Saídas: `gl_Position` e a cor difusa em `location 0`.
///
/// A posição já vem pré-transformada (espaço de tela, y para baixo), então
/// `gl_Position = (x * 2/w - 1, y * 2/h - 1, z, 1.0)`: NDC do Vulkan tem
/// y=-1 no topo do viewport com altura positiva. `w = 1.0` — sem divisão
/// por `rhw` (os vértices já estão divididos) e interpolação linear em
/// espaço de tela, que é o comportamento D3D para vértices RHW.
pub fn passthrough_vs(width: f32, height: f32) -> Vec<u32> {
    let mut b = Builder::new();
    b.instr(op::CAPABILITY, &[1]); // Shader
    b.instr(op::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450

    let void = b.id();
    let float = b.id();
    let vec2 = b.id();
    let vec4 = b.id();
    let ptr_in_vec4 = b.id();
    let ptr_out_vec4 = b.id();
    let fn_ty = b.id();
    let in_pos = b.id();
    let in_col = b.id();
    let out_pos = b.id();
    let out_col = b.id();
    let main = b.id();

    let mut ep = vec![exec_model::VERTEX, main];
    ep.extend(Builder::string_words("main"));
    ep.extend([in_pos, in_col, out_pos, out_col]);
    b.instr(op::ENTRY_POINT, &ep);

    b.instr(op::DECORATE, &[in_pos, decoration::LOCATION, 0]);
    b.instr(op::DECORATE, &[in_col, decoration::LOCATION, 1]);
    b.instr(
        op::DECORATE,
        &[out_pos, decoration::BUILT_IN, built_in::POSITION],
    );
    b.instr(op::DECORATE, &[out_col, decoration::LOCATION, 0]);

    b.instr(op::TYPE_VOID, &[void]);
    b.instr(op::TYPE_FLOAT, &[float, 32]);
    b.instr(op::TYPE_VECTOR, &[vec2, float, 2]);
    b.instr(op::TYPE_VECTOR, &[vec4, float, 4]);
    b.instr(op::TYPE_POINTER, &[ptr_in_vec4, storage::INPUT, vec4]);
    b.instr(op::TYPE_POINTER, &[ptr_out_vec4, storage::OUTPUT, vec4]);
    b.instr(op::TYPE_FUNCTION, &[fn_ty, void]);

    let c1 = b.id();
    b.instr(op::CONSTANT, &[float, c1, 1.0f32.to_bits()]);
    let c_sx = b.id();
    b.instr(op::CONSTANT, &[float, c_sx, (2.0 / width).to_bits()]);
    let c_sy = b.id();
    b.instr(op::CONSTANT, &[float, c_sy, (2.0 / height).to_bits()]);
    let scale = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec2, scale, c_sx, c_sy]);
    let one2 = b.id();
    b.instr(op::CONSTANT_COMPOSITE, &[vec2, one2, c1, c1]);

    b.instr(op::VARIABLE, &[ptr_in_vec4, in_pos, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_in_vec4, in_col, storage::INPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_pos, storage::OUTPUT]);
    b.instr(op::VARIABLE, &[ptr_out_vec4, out_col, storage::OUTPUT]);

    b.instr(op::FUNCTION, &[void, main, 0, fn_ty]);
    let label = b.id();
    b.instr(op::LABEL, &[label]);
    let pos = b.id();
    b.instr(op::LOAD, &[vec4, pos, in_pos]);
    let col = b.id();
    b.instr(op::LOAD, &[vec4, col, in_col]);
    // ndc.xy = pos.xy * (2/w, 2/h) - (1, 1)
    let xy = b.id();
    b.instr(op::VECTOR_SHUFFLE, &[vec2, xy, pos, pos, 0, 1]);
    let mul = b.id();
    b.instr(op::F_MUL, &[vec2, mul, xy, scale]);
    let ndc = b.id();
    b.instr(op::F_SUB, &[vec2, ndc, mul, one2]);
    let x = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, x, ndc, 0]);
    let y = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, y, ndc, 1]);
    let z = b.id();
    b.instr(op::COMPOSITE_EXTRACT, &[float, z, pos, 2]);
    let glpos = b.id();
    b.instr(op::COMPOSITE_CONSTRUCT, &[vec4, glpos, x, y, z, c1]);
    b.instr(op::STORE, &[out_pos, glpos]);
    b.instr(op::STORE, &[out_col, col]);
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

/// Checagem estrutural de um módulo SPIR-V: magic, versão, bound e o
/// fluxo de instruções (cada instrução consome exatamente sua contagem
/// de palavras e o módulo termina junto com a última instrução).
/// Não valida semântica — isso é papel do driver, na criação do pipeline.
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
        }
        // Ids de resultado das instruções de definição ficam no operando 1
        // (tipos/constantes/variáveis/funções); todos devem estar abaixo
        // do bound do cabeçalho.
        if matches!(
            opcode,
            op::TYPE_VOID
                | op::TYPE_FLOAT
                | op::TYPE_VECTOR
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vs_passthrough_e_estruturalmente_valido() {
        let words = passthrough_vs(1024.0, 768.0);
        validate_module(&words).unwrap();
        // O entry point é de vértice e a escala 2/1024 está embutida.
        assert!(words.contains(&(2.0f32 / 1024.0).to_bits()));
        assert!(words.contains(&(2.0f32 / 768.0).to_bits()));
    }

    #[test]
    fn fs_difuso_e_estruturalmente_valido() {
        let words = diffuse_fs();
        validate_module(&words).unwrap();
    }

    #[test]
    fn validate_module_rejeita_lixo() {
        assert!(validate_module(&[]).is_err());
        assert!(validate_module(&[0x0723_0203, 0x0001_0000, 0, 1, 0]).is_err());
        let mut bad = passthrough_vs(1024.0, 768.0);
        bad[0] = 0xdead_beef;
        assert!(validate_module(&bad).is_err());
        let mut truncated = passthrough_vs(1024.0, 768.0);
        truncated.truncate(truncated.len() - 3);
        assert!(validate_module(&truncated).is_err());
    }
}
