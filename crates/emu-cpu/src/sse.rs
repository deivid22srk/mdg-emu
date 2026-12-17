//! Registradores e operações SSE/SSE2 (subconjunto).
//!
//! Implementa os `mov*` de 128 bits, `movd`/`movq`, cópia de memória,
//! `pxor`, `xorps`, `cmpxchg8b` e as conversões/saturações mais comuns.

use crate::decode::MemOperand;
use emu_api::cpu::Registers;

/// Uma instrução SSE decodificada.
#[derive(Debug, Clone, Copy)]
pub enum Sse {
    /// `movaps`/`movups`/`movapd`/`movupd`: carrega 128 bits de memória.
    Load {
        dst: u8,
        mem: MemOperand,
        prefix: u8,
    },
    /// `movaps`/... store.
    Store {
        src: u8,
        mem: MemOperand,
        prefix: u8,
    },
    /// `movaps xmm,xmm` (reg-reg).
    MovReg {
        dst: u8,
        src: u8,
    },
    /// `movd`/`movq`.
    Movd {
        dst: u8,
        mem: Option<MemOperand>,
        src_xmm: Option<u8>,
    },
    /// `movq mm, mm/m64` (`0F 6F` **sem** prefixo `66`): move de 64 bits.
    ///
    /// `mem: Some(m)` = load de `[m]`; `src_xmm: Some(s)` = reg-reg
    /// (`mm[dst] = mm[s]`). Com prefixo `66` a mesma opcode é `movdqa`
    /// (128 bits) e decodifica para `Load`/`Store`/`MovReg`, não para cá.
    Movq {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movq m64, mm` (`0F 7F` **sem** prefixo `66`): store de 64 bits.
    MovqStore {
        src: u8,
        mem: MemOperand,
    },
    /// `movss` load escalar (`F3 0F 10`): de memória zera as lanes altas;
    /// reg-reg preserva as lanes altas do destino.
    MovssLoad {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movss` store escalar (`F3 0F 11`).
    MovssStore {
        src: u8,
        mem: MemOperand,
    },
    /// `shufps` imm8 (`0F C6`).
    Shufps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        imm: u8,
    },
    /// `addps` (`0F 58`).
    Addps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `mulps` (`0F 59`).
    Mulps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `subps` (`0F 5C`).
    Subps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `divps` (`0F 5E`).
    Divps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `movhlps` (`0F 12`): dst[0..1] = src[2..3], dst[2..3] preservado.
    Movhlps {
        dst: u8,
        src: u8,
    },
    /// `pxor`/`xorps`/`xorpd`.
    ///
    /// `mmx=true` = `0F EF` sem prefixo `66` (MMX, 64 bits, `regs.mm`);
    /// `mmx=false` = SSE/SSE2 (128 bits, `regs.xmm`). Sem o `66`, o
    /// `pxor` é MMX — decodificar como 128 bits usava o registrador
    /// errado (o jogo calculava lixo, sem crashar).
    Pxor {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `pand`/`andps`/`andpd`.
    Pand {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `por`/`orps`.
    Por {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `pcmpeqb`/`pcmpeqd`/`comisd`/`ucomisd` (comparação).
    Pcmpeq {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `paddb`/`paddw`/`paddd`/`paddq` (soma inteira).
    Padd {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `psubb`/`psubd`/...
    Psub {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `punpckl*`/`punpckh*` (intercala os elementos).
    ///
    /// `high=false` = `punpckl*` (metade baixa), `high=true` =
    /// `punpckh*` (metade alta); `size` = 1 (bw), 2 (wd) ou 4 (dq).
    /// `mmx=true` = 64 bits (`regs.mm`), `false` = 128 bits.
    Punpck {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        high: bool,
        size: u8,
        mmx: bool,
    },
    /// `movd mm, r/m32` (`0F 6E` sem `66`): carrega 32 bits no `mm`
    /// (low) e zera os 32 bits altos. `src_gpr` = registrador GPR
    /// (reg-reg); `mem` = load de memória. (O `Movd` existente é o
    /// caminho SSE, que lê de `xmm` no reg-reg — errado para MMX,
    /// onde a fonte é um GPR.)
    MmxMovd {
        dst: u8,
        src_gpr: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movd r/m32, mm` (`0F 7E` sem `66`): grava os 32 bits baixos
    /// do `mm` na memória.
    MmxMovdStore {
        src: u8,
        mem: MemOperand,
    },
    /// `movd r32, mm` (`0F 7E` sem `66`, mod=3): grava os 32 bits
    /// baixos do `mm` num registrador GPR.
    MmxMovdToGpr {
        dst_gpr: u8,
        src: u8,
    },
    /// `packsswb`/`packssdw`/`packuswb` (empacota com saturação).
    ///
    /// `op`: 0 = `packsswb` (16→8 com sinal), 1 = `packssdw`
    /// (32→16 com sinal), 2 = `packuswb` (16→8 sem sinal).
    /// `mmx=true` = 64 bits, `false` = 128 bits.
    Pack {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
        mmx: bool,
    },
    /// `pcmpgtb`/`pcmpgtw`/`pcmpgtd` (comparação maior-que, com sinal).
    Pcmpgt {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// Soma/subtração com saturação (`paddsb`/`paddsw`/`paddusb`/
    /// `paddusw`/`psubsb`/`psubsw`/`psubusb`/`psubusw`).
    Psat {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        is_sub: bool,
        signed: bool,
        mmx: bool,
    },
    /// Multiplicação inteira (`pmullw`/`pmulhw`/`pmaddwd`/`pmulhuw`/
    /// `pmuludq`).
    ///
    /// `kind`: 0 = `pmullw` (low 16 bits), 1 = `pmulhw` (high 16
    /// bits, com sinal), 2 = `pmaddwd` (multiplica pares e soma),
    /// 3 = `pmulhuw` (high 16 bits, sem sinal), 4 = `pmuludq`
    /// (dwords pares sem sinal → 64 bits).
    Pmul {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        kind: u8,
        mmx: bool,
    },
    /// `pminub`/`pmaxub` (bytes sem sinal) e `pminsw`/`pmaxsw`
    /// (words com sinal). `size`: 1 = bytes sem sinal, 2 = words
    /// com sinal.
    PminMax {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        is_max: bool,
        size: u8,
        mmx: bool,
    },
    /// `pandn`: `dst = ~dst & src`.
    Pandn {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `psadbw`: soma das diferenças absolutas dos bytes.
    Psadbw {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// Deslocamentos imediatos (`psrlw`/`psllw`/`psraw`/`psrld`/
    /// `pslld`/`psrad`/`psrlq`/`psllq`/`psraq`, grupos `0F 71/72/73`).
    ///
    /// `op`: 0 = `psrl` (lógico p/ direita), 1 = `psra` (aritmético),
    /// 2 = `psll` (lógico p/ esquerda); `size`: 2 (word), 4 (dword),
    /// 8 (qword). `mmx=true` = 64 bits, `false` = 128 bits.
    Pshift {
        dst: u8,
        imm: u8,
        op: u8,
        size: u8,
        mmx: bool,
    },
    /// `movdqa`/`movdqu` load.
    LoadDqa {
        dst: u8,
        mem: MemOperand,
    },
    /// `movdqa`/`movdqu` store.
    StoreDqa {
        src: u8,
        mem: MemOperand,
    },
    /// `movmskps`/`movmskpd`/`pmovmskb`.
    ///
    /// `kind`: 0 = `movmskps` (4 bits dos sinais dos floats do xmm),
    /// 1 = `movmskpd` (2 bits dos sinais dos doubles do xmm),
    /// 2 = `pmovmskb` MMX (8 bits dos MSBs dos bytes do mm),
    /// 3 = `pmovmskb` SSE2 (16 bits dos MSBs dos bytes do xmm).
    Movmsk {
        dst: u8,
        src: u8,
        kind: u8,
    },
    /// `cvtsi2sd`/`cvtsi2ss`.
    Cvtsi2s {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        width: u8,
        single: bool,
    },
    /// `cvttsd2si`/`cvttss2si`/`cvtsd2si`.
    Cvt2si {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        trunc: bool,
        single: bool,
    },
    /// `cvtsd2ss`/`cvtss2sd` e demais conversões FP (`0F 5A/5B/E6`).
    ///
    /// `op`: 0 = `cvtps2pd`, 1 = `cvtpd2ps`, 2 = `cvtss2sd`, 3 = `cvtsd2ss`,
    /// 4 = `cvtdq2ps`, 5 = `cvtps2dq` (rounding do MXCSR), 6 = `cvttps2dq`
    /// (truncamento), 7 = `cvtpd2dq` (rounding do MXCSR), 8 = `cvttpd2dq`
    /// (truncamento), 9 = `cvtdq2pd`. Conversão FP→int inválida (NaN,
    /// ±inf, fora de [-2^31, 2^31)) vira o inteiro indefinido `0x80000000`.
    CvtFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
    },
    /// Aritmética escalar/packed-double (`F3`/`F2`/`66 0F 58/59/5C/5E`).
    ///
    /// `op`: 0 = add, 1 = mul, 2 = sub, 3 = div; `kind`: 0 = ps (4×f32),
    /// 1 = ss (só a lane 0, f32), 2 = pd (2×f64), 3 = sd (só o double
    /// baixo). As formas escalares preservam as lanes altas do destino.
    ArithFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
        kind: u8,
    },
    /// `movsd` load (`F2 0F 10`): de memória zera o double alto do
    /// destino; reg-reg preserva o double alto. O mesmo variante
    /// serve o store reg-reg (`F2 0F 11`, mod=3): só o double baixo
    /// se move (`dst` = registrador `r/m`, `src_xmm` = fonte).
    MovsdLoad {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movsd` store (`F2 0F 11`, memória): grava o double baixo.
    MovsdStore {
        src: u8,
        mem: MemOperand,
    },
    /// `shufpd` (`66 0F C6`): embaralha os 2 doubles.
    Shufpd {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        imm: u8,
    },
    /// `cvtpi2ps`/`cvtpi2pd` (`0F 2A` sem prefixo / com `66`): 2×i32
    /// do `mm` fonte → 2×f32 (`to_double=false`) ou 2×f64 (`true`) no
    /// `xmm` destino; lanes altas zeradas.
    CvtPi2P {
        dst: u8,
        src_mm: u8,
        mem: Option<MemOperand>,
        to_double: bool,
    },
    /// `cvt(t)ps2pi`/`cvt(t)pd2pi` (`0F 2C/2D` sem prefixo / com `66`):
    /// 2×f32 ou 2×f64 → 2×i32 no `mm` destino. `trunc=true` =
    /// `cvtt*` (trunca); `false` = rounding do MXCSR. Inválido vira
    /// `0x80000000` por lane.
    CvtP2Pi {
        dst_mm: u8,
        src: u8,
        mem: Option<MemOperand>,
        trunc: bool,
        double: bool,
    },
    /// Comparação FP packed/escalar (`0F C2`).
    ///
    /// `kind`: 0 = ps, 1 = ss, 2 = pd, 3 = sd. `imm & 7` é o predicado
    /// (0 EQ, 1 LT, 2 LE, 3 UNORD, 4 NEQ, 5 NLT, 6 NLE, 7 ORD). As
    /// formas escalares só escrevem a lane 0 (ss) / o double baixo (sd)
    /// e preservam o resto do destino.
    CmpFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        imm: u8,
        kind: u8,
    },
    /// `comiss`/`ucomiss`/`comisd`/`ucomisd` (`0F 2E/2F`, `66` =
    /// double): compara o escalar baixo e seta EFLAGS (ZF/PF/CF;
    /// OF/SF/AF = 0). A exceção #IA do `comiss` com NaN não é modelada
    /// (só as flags, como o `CompareInt` do x87).
    Comis {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        double: bool,
    },
    /// `minps`/`maxps` + `minss`/`maxss` + `minpd`/`maxpd` +
    /// `minsd`/`maxsd` (`0F 5D/5F`, `F3`/`F2`/`66`).
    ///
    /// `kind`: 0 = ps, 1 = ss, 2 = pd, 3 = sd. Semântica Intel: se
    /// ambos são ±0.0, retorna o segundo operando; se um só é NaN,
    /// retorna o segundo operando; senão o menor/maior. A forma
    /// escalar preserva as lanes altas do destino.
    MinMaxFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        is_max: bool,
        kind: u8,
    },
    /// `sqrtps`/`sqrtss`/`sqrtpd`/`sqrtsd` (`0F 51`, `F3`/`F2`/`66`).
    /// `kind`: 0 = ps, 1 = ss, 2 = pd, 3 = sd. Raiz exata; negativo
    /// (exceto -0.0) vira o QNaN indefinido do hardware.
    SqrtFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        kind: u8,
    },
    /// `rsqrtps`/`rsqrtss`/`rcpps`/`rcpss` (`0F 52/53`, `F3` = escalar).
    /// Aproximação de 12 bits no hardware; aqui o resultado é o `f32`
    /// corretamente arredondado de `1/sqrt(x)` / `1/x` (erro relativo
    /// < 2^-12 — tolerado pelos jogos), com os casos de borda exatos
    /// (0 → ±inf, negativo → QNaN indefinido no rsqrt, ±inf → ±0).
    RsqrtRcp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        is_rcp: bool,
        scalar: bool,
    },
    /// `movlps`/`movhps`/`movlpd`/`movhpd` (`0F 12/13/16/17`, `66` =
    /// double — mesma operação de 64 bits).
    ///
    /// `store=false` + `mem=Some` = load (metade baixa se
    /// `high=false`, alta se `high=true`; a outra metade do destino é
    /// preservada); `store=true` = store de 64 bits da fonte `src`
    /// (baixa se `high=false`, alta se `high=true`); `store=false` +
    /// `mem=None` = reg-reg `movlhps` (`high=true`): dst[2..3] =
    /// src[0..1]. `0F 12` reg-reg é `movhlps` (variante própria).
    MovLps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        high: bool,
        store: bool,
    },
    /// `pextrw` (`0F C5`, `66` = xmm): extrai a word `imm` (2 bits
    /// no MMX, 3 no SSE2) e a estende com zeros no GPR destino.
    Pextrw {
        dst_gpr: u8,
        src: u8,
        imm: u8,
        mmx: bool,
    },
    /// `pinsrw` (`0F C4`, `66` = xmm): insere os 16 bits baixos da
    /// fonte (GPR ou m16) na word `imm` do destino.
    Pinsrw {
        dst: u8,
        src_gpr: u8,
        mem: Option<MemOperand>,
        imm: u8,
        mmx: bool,
    },
    /// `pshufw`/`pshufd`/`pshuflw`/`pshufhw` (`0F 70`, `66`/`F2`/`F3`).
    ///
    /// `kind`: 0 = `pshufw` (mm, 4 words), 1 = `pshufd` (xmm, 4
    /// dwords), 2 = `pshuflw` (words baixas do xmm; altas preservadas
    /// do destino), 3 = `pshufhw` (words altas; baixas preservadas).
    Pshuf {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        imm: u8,
        kind: u8,
    },
    /// `psrldq`/`pslldq` (`66 0F 73 /3` e `/7`): desloca os 128 bits
    /// por `imm` BYTES (`left=false` = p/ direita, `true` = p/
    /// esquerda); count ≥ 16 zera o registrador.
    PshiftDQ {
        dst: u8,
        imm: u8,
        left: bool,
    },
    /// Deslocamentos por registrador (`psrlw/d/q`, `psraw/d`,
    /// `psllw/d/q` — `0F D1/D2/D3/E1/E2/F1/F2/F3`).
    ///
    /// `op`: 0 = `psrl`, 1 = `psra`, 2 = `psll`; `size`: 2 (word),
    /// 4 (dword), 8 (qword — desloca o valor inteiro). O count é o
    /// valor de 64 bits da fonte (limitado a 255 — acima do tamanho
    /// do elemento o resultado já é 0/preenchido, igual para
    /// qualquer count maior).
    PshiftReg {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
        size: u8,
        mmx: bool,
    },
    /// `pavgb`/`pavgw` (`0F E0/E3`): média com arredondamento p/
    /// cima (`(a+b+1)>>1` por elemento). `size`: 1 = bytes, 2 = words.
    Pavg {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `movd xmm, r32` (`66 0F 6E`, mod=3): a fonte é um GPR (o
    /// `Movd` existente lê de `xmm` no reg-reg — errado aqui).
    MovdGpr {
        dst: u8,
        src_gpr: u8,
    },
    /// `movd r32, xmm` (`66 0F 7E`, mod=3): grava os 32 bits baixos
    /// do `xmm` num GPR.
    MovdToGpr {
        dst_gpr: u8,
        src: u8,
    },
    /// `movd m32, xmm` (`66 0F 7E`, memória): grava só os 32 bits
    /// baixos (o `Store` genérico escreveria 128 bits).
    MovdStore {
        src: u8,
        mem: MemOperand,
    },
    /// `movq2dq` (`F3 0F D6`, `to_xmm=true`: `xmm = zero-ext(mm)`) e
    /// `movdq2q` (`F2 0F D6`, `to_xmm=false`: `mm = low64(xmm)`).
    MovQ2 {
        dst: u8,
        src: u8,
        to_xmm: bool,
    },
    /// `movq xmm, xmm/m64` (`66 0F D6` e `F3 0F 7E`): move 64 bits e
    /// zera os 64 altos do destino.
    MovqXmm {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `ldmxcsr`/`stmxcsr`.
    Ldmxcsr(MemOperand),
    Stmxcsr(MemOperand),
    /// `sfence`/`lfence`/`mfence` (0F AE /7,/5,/6 com mod=3): no-ops no
    /// modelo de memória do emulador.
    Fence,
    /// 3DNow! (0F 0F /r ib): opera sobre `regs.mm` (2× f32). `op` = byte
    /// de sufixo (AMD 21928). Ver `dnow_op` e o módulo `dnow`.
    ThreeDNow {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
    },
    /// `fxsave m512` (0F AE /0).
    Fxsave(MemOperand),
    /// `fxrstor m512` (0F AE /1).
    Fxrstor(MemOperand),
    /// `prefetch*` (0F 0D / 0F 18): no-op — dica de cache, sem efeito
    /// arquitetural no modelo de memória do emulador (nunca falha, mesmo
    /// com endereço inválido).
    Prefetch,
    /// `clflush m8` (0F AE /7, mod != 3): no-op — não há modelo de cache.
    Clflush,
    /// SSE3 horizontal/addsub (ACHADO-001): `haddps`/`haddpd`
    /// (`F2`/`66 0F 7C`), `hsubps`/`hsubpd` (`F2`/`66 0F 7D`),
    /// `addsubps`/`addsubpd` (`F2`/`66 0F D0`).
    /// `op`: 0 = haddps, 1 = haddpd, 2 = hsubps, 3 = hsubpd,
    /// 4 = addsubps, 5 = addsubpd.
    HaddSub {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
    },
    /// SSE3 `movsldup` (`F3 0F 12`), `movshdup` (`F3 0F 16`) e
    /// `movddup` (`F2 0F 12`) — ACHADO-001.
    /// `kind`: 0 = movsldup ([s0,s0,s2,s2]), 1 = movshdup
    /// ([s1,s1,s3,s3]), 2 = movddup (duplica o qword baixo; da
    /// memória lê só m64).
    MovDup {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        kind: u8,
    },
    /// `maskmovq` (`0F F7`, MMX) / `maskmovdqu` (`66 0F F7`, SSE2):
    /// grava em `[EDI]` os bytes de `src` cuja máscara (`mask`) tem o
    /// MSB setado. Só reg-reg (mod=3).
    MaskMov {
        src: u8,
        mask: u8,
        mmx: bool,
    },
    /// Instrução SSE não tratada.
    Other,
}

/// Extrai os 4 `u32` de memória (128 bits).
pub fn load128(
    mem: &mut dyn emu_api::memory::GuestMemory,
    regs: &Registers,
    m: &MemOperand,
) -> emu_api::EmuResult<[u32; 4]> {
    let addr = crate::decode::effective_address_seg(m, regs);
    Ok([
        mem.read_u32(addr)?,
        mem.read_u32(addr.wrapping_add(4))?,
        mem.read_u32(addr.wrapping_add(8))?,
        mem.read_u32(addr.wrapping_add(12))?,
    ])
}

/// Escreve 128 bits em memória.
pub fn store128(
    mem: &mut dyn emu_api::memory::GuestMemory,
    regs: &Registers,
    m: &MemOperand,
    v: [u32; 4],
) -> emu_api::EmuResult<()> {
    let addr = crate::decode::effective_address_seg(m, regs);
    mem.write_u32(addr, v[0])?;
    mem.write_u32(addr.wrapping_add(4), v[1])?;
    mem.write_u32(addr.wrapping_add(8), v[2])?;
    mem.write_u32(addr.wrapping_add(12), v[3])?;
    Ok(())
}

/// `(low, high)` de `f64`.
pub fn f64_of(low: u32, high: u32) -> f64 {
    f64::from_bits((low as u64) | ((high as u64) << 32))
}

/// `f64` → `(low, high)`.
pub fn split_f64(v: f64) -> (u32, u32) {
    let b = v.to_bits();
    (b as u32, (b >> 32) as u32)
}

/// `f32` no `low`.
pub fn f32_of(low: u32) -> f32 {
    f32::from_bits(low)
}

// ---------------------------------------------------------------------
// Operações inteiras MMX/SSE (element-wise, little-endian).
//
// Os helpers abaixo operam sobre slices de bytes (`out.len()` = 8 para
// MMX, 16 para SSE2) e são usados tanto pelo caminho MMX (64 bits,
// `regs.mm`) quanto pelo SSE2 (128 bits, `regs.xmm`). O elemento 0 é o
// byte menos significativo. `size` é o tamanho do elemento em bytes
// (1, 2, 4 ou 8).
// ---------------------------------------------------------------------

fn rd_u(bytes: &[u8], i: usize, size: usize) -> u64 {
    let mut v = 0u64;
    for k in 0..size {
        v |= (bytes[i * size + k] as u64) << (8 * k);
    }
    v
}

fn wr_u(out: &mut [u8], i: usize, size: usize, v: u64) {
    for k in 0..size {
        out[i * size + k] = (v >> (8 * k)) as u8;
    }
}

/// `paddb/w/d/q` (com wrap).
pub fn padd_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let mask = if size >= 8 {
        u64::MAX
    } else {
        (1u64 << (8 * size)) - 1
    };
    for i in 0..n {
        wr_u(
            out,
            i,
            size,
            (rd_u(a, i, size).wrapping_add(rd_u(b, i, size))) & mask,
        );
    }
}

/// `psubb/w/d/q` (com wrap).
pub fn psub_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let mask = if size >= 8 {
        u64::MAX
    } else {
        (1u64 << (8 * size)) - 1
    };
    for i in 0..n {
        wr_u(
            out,
            i,
            size,
            (rd_u(a, i, size).wrapping_sub(rd_u(b, i, size))) & mask,
        );
    }
}

/// `pcmpeqb/w/d` (todo 1s se igual, 0 se diferente).
pub fn pcmpeq_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let ones = if size >= 8 {
        u64::MAX
    } else {
        (1u64 << (8 * size)) - 1
    };
    for i in 0..n {
        wr_u(
            out,
            i,
            size,
            if rd_u(a, i, size) == rd_u(b, i, size) {
                ones
            } else {
                0
            },
        );
    }
}

/// `pcmpgtb/w/d` (maior-que, com sinal).
pub fn pcmpgt_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let ones = if size >= 8 {
        u64::MAX
    } else {
        (1u64 << (8 * size)) - 1
    };
    let sign = 1u64 << (8 * size - 1);
    for i in 0..n {
        let av = rd_u(a, i, size);
        let bv = rd_u(b, i, size);
        // Compara com sinal: vira o bit de sinal e compara sem sinal.
        let gt = (av ^ sign) > (bv ^ sign);
        wr_u(out, i, size, if gt { ones } else { 0 });
    }
}

/// `punpckl*`/`punpckh*` (intercala). `high=false` usa a metade baixa
/// de `a`/`b`, `high=true` a metade alta.
pub fn punpck_bytes(out: &mut [u8], a: &[u8], b: &[u8], high: bool, size: usize) {
    let total = out.len() / size; // nº de elementos no resultado
    let half = total / 2; // elementos vindos de cada metade
    let base = if high { half } else { 0 };
    for i in 0..half {
        wr_u(out, 2 * i, size, rd_u(a, base + i, size));
        wr_u(out, 2 * i + 1, size, rd_u(b, base + i, size));
    }
}

fn sat_i(v: i64, bits: u32) -> i64 {
    let lo = -(1i64 << (bits - 1));
    let hi = (1i64 << (bits - 1)) - 1;
    v.clamp(lo, hi)
}

fn sat_u(v: i64, bits: u32) -> i64 {
    let hi = (1i64 << bits) - 1;
    v.clamp(0, hi)
}

/// `packsswb` (op 0: 16→8 com sinal), `packssdw` (op 1: 32→16 com
/// sinal), `packuswb` (op 2: 16→8 sem sinal).
pub fn pack_bytes(out: &mut [u8], a: &[u8], b: &[u8], op: u8) {
    let (from, to, signed) = match op {
        1 => (4usize, 2usize, true),
        2 => (2usize, 1usize, false),
        _ => (2usize, 1usize, true),
    };
    let n = out.len() / to; // nº de elementos no resultado
    let half = n / 2;
    let to_bits = (8 * to) as u32;
    for i in 0..n {
        let src = if i < half { a } else { b };
        let idx = if i < half { i } else { i - half };
        let raw = rd_u(src, idx, from);
        // Estende com sinal a partir de `from` bytes.
        let sign = 1u64 << (8 * from - 1);
        let v = if raw & sign != 0 {
            (raw | (u64::MAX << (8 * from))) as i64
        } else {
            raw as i64
        };
        let sat = if signed {
            sat_i(v, to_bits)
        } else {
            sat_u(v, to_bits)
        };
        wr_u(out, i, to, sat as u64);
    }
}

/// Soma/subtração com saturação. `size` 1 ou 2; `signed` = com sinal
/// (`paddsb/sw`, `psubsb/sw`) vs sem sinal (`paddusb/usw`,
/// `psubusb/usw`).
pub fn psat_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize, is_sub: bool, signed: bool) {
    let n = out.len() / size;
    let bits = (8 * size) as u32;
    for i in 0..n {
        let av = rd_u(a, i, size);
        let bv = rd_u(b, i, size);
        let v = if signed {
            let sign = 1u64 << (bits - 1);
            let ai = if av & sign != 0 {
                (av | (u64::MAX << bits)) as i64
            } else {
                av as i64
            };
            let bi = if bv & sign != 0 {
                (bv | (u64::MAX << bits)) as i64
            } else {
                bv as i64
            };
            let r = if is_sub { ai - bi } else { ai + bi };
            sat_i(r, bits) as u64
        } else {
            let r = if is_sub {
                av as i64 - bv as i64
            } else {
                av as i64 + bv as i64
            };
            sat_u(r, bits) as u64
        };
        wr_u(out, i, size, v);
    }
}

/// `pmullw` (kind 0: low 16 bits), `pmulhw` (kind 1: high 16 bits, com
/// sinal), `pmaddwd` (kind 2: multiplica pares de words e soma),
/// `pmulhuw` (kind 3: high 16 bits, sem sinal), `pmuludq` (kind 4:
/// dwords pares sem sinal → 64 bits).
pub fn pmul_bytes(out: &mut [u8], a: &[u8], b: &[u8], kind: u8) {
    if kind == 3 {
        // pmulhuw: 16x16 sem sinal -> 16 bits altos.
        let n = out.len() / 2;
        for i in 0..n {
            let p = rd_u(a, i, 2) as u32 * rd_u(b, i, 2) as u32;
            wr_u(out, i, 2, (p >> 16) as u64);
        }
        return;
    }
    if kind == 4 {
        // pmuludq: só os dwords pares entram; resultado de 64 bits.
        let n = out.len() / 8;
        for i in 0..n {
            let p = rd_u(a, 2 * i, 4) * rd_u(b, 2 * i, 4);
            wr_u(out, i, 8, p);
        }
        return;
    }
    if kind == 2 {
        // pmaddwd: 4 words -> 2 dwords (MMX) / 8 words -> 4 dwords (SSE2).
        let n = out.len() / 4;
        for i in 0..n {
            let p0 =
                (rd_u(a, 2 * i, 2) as u16 as i16 as i32) * (rd_u(b, 2 * i, 2) as u16 as i16 as i32);
            let p1 = (rd_u(a, 2 * i + 1, 2) as u16 as i16 as i32)
                * (rd_u(b, 2 * i + 1, 2) as u16 as i16 as i32);
            wr_u(out, i, 4, (p0.wrapping_add(p1)) as u32 as u64);
        }
        return;
    }
    let n = out.len() / 2;
    for i in 0..n {
        let av = rd_u(a, i, 2) as u16 as i16 as i32;
        let bv = rd_u(b, i, 2) as u16 as i16 as i32;
        let p = av * bv;
        let v = if kind == 1 {
            ((p >> 16) & 0xFFFF) as u64
        } else {
            (p & 0xFFFF) as u64
        };
        wr_u(out, i, 2, v);
    }
}

/// `pminub`/`pmaxub` (bytes sem sinal).
pub fn pminmax_bytes(out: &mut [u8], a: &[u8], b: &[u8], is_max: bool) {
    for i in 0..out.len() {
        out[i] = if is_max {
            a[i].max(b[i])
        } else {
            a[i].min(b[i])
        };
    }
}

/// `pminsw`/`pmaxsw` (words com sinal).
pub fn pminmax_words(out: &mut [u8], a: &[u8], b: &[u8], is_max: bool) {
    let n = out.len() / 2;
    for i in 0..n {
        let av = rd_u(a, i, 2) as u16 as i16;
        let bv = rd_u(b, i, 2) as u16 as i16;
        let v = if is_max { av.max(bv) } else { av.min(bv) };
        wr_u(out, i, 2, v as u16 as u64);
    }
}

/// `pavgb`/`pavgw`: média com arredondamento p/ cima
/// (`(a+b+1)>>1` por elemento). `size`: 1 = bytes, 2 = words.
pub fn pavg_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    for i in 0..n {
        let av = rd_u(a, i, size);
        let bv = rd_u(b, i, size);
        wr_u(out, i, size, (av.wrapping_add(bv).wrapping_add(1)) >> 1);
    }
}

/// `pshufw`/`pshufd`: embaralha words (`size` 2) ou dwords (`size` 4)
/// do vetor `a` pelo `imm` (2 bits por elemento).
pub fn pshuf_bytes(out: &mut [u8], a: &[u8], imm: u8, size: usize) {
    let n = out.len() / size;
    for i in 0..n {
        let sel = ((imm >> (2 * i)) & 3) as usize;
        wr_u(out, i, size, rd_u(a, sel, size));
    }
}

// ---------------------------------------------------------------------
// Ponto flutuante escalar (semântica Intel SDM).
// ---------------------------------------------------------------------

/// QNaN indefinido single (`0xFFC00000`) — resultado de `sqrt`/`rsqrt`
/// de valor negativo no hardware.
pub const QNAN_F32_INDEF: u32 = 0xFFC0_0000;
/// QNaN indefinido double (`0xFFF8000000000000`).
pub const QNAN_F64_INDEF: u64 = 0xFFF8_0000_0000_0000;

/// Arredonda `v` segundo o MXCSR (bits 13-14: 0 = nearest-even,
/// 1 = p/ baixo, 2 = p/ cima, 3 = trunca) — ou trunca sempre se
/// `trunc` (instruções `cvtt*`).
pub fn round_mxcsr(v: f64, mxcsr: u32, trunc: bool) -> f64 {
    if trunc {
        return v.trunc();
    }
    match (mxcsr >> 13) & 3 {
        0 => v.round_ties_even(),
        1 => v.floor(),
        2 => v.ceil(),
        _ => v.trunc(),
    }
}

/// Converte `f64` → `i32` como as instruções `cvt*2si`/`cvt*2pi`/
/// `cvt*2dq`: valor inválido (NaN, ±inf, fora de [-2^31, 2^31))
/// vira o inteiro indefinido `0x80000000` (e não o saturado do
/// `as` do Rust).
pub fn cvt_f64_to_i32(v: f64, mxcsr: u32, trunc: bool) -> i32 {
    if v.is_nan() {
        return i32::MIN;
    }
    let r = round_mxcsr(v, mxcsr, trunc);
    if r >= 2_147_483_648.0 || r < -2_147_483_648.0 {
        return i32::MIN;
    }
    r as i32
}

/// Converte `f32` → `i32` (o `f32` vira `f64` sem perda).
pub fn cvt_f32_to_i32(v: f32, mxcsr: u32, trunc: bool) -> i32 {
    cvt_f64_to_i32(v as f64, mxcsr, trunc)
}

/// `minps`/`minss` de um par (a = SRC1/destino, b = SRC2/fonte), na
/// semântica exata do Intel SDM: ambos ±0.0 → b; um só NaN → b;
/// senão o menor. (O `f32::min` do Rust ignora NaN — errado aqui.)
pub fn min_f32(a: f32, b: f32) -> f32 {
    if (a == 0.0 && b == 0.0) || a.is_nan() || b.is_nan() {
        b
    } else if b < a {
        b
    } else {
        a
    }
}

/// `maxps`/`maxss` de um par (mesma regra do `min_f32`, com o maior).
pub fn max_f32(a: f32, b: f32) -> f32 {
    if (a == 0.0 && b == 0.0) || a.is_nan() || b.is_nan() {
        b
    } else if a < b {
        b
    } else {
        a
    }
}

/// `minpd`/`minsd` de um par (regra idêntica à do `min_f32`).
pub fn min_f64(a: f64, b: f64) -> f64 {
    if (a == 0.0 && b == 0.0) || a.is_nan() || b.is_nan() {
        b
    } else if b < a {
        b
    } else {
        a
    }
}

/// `maxpd`/`maxsd` de um par (regra idêntica à do `max_f32`).
pub fn max_f64(a: f64, b: f64) -> f64 {
    if (a == 0.0 && b == 0.0) || a.is_nan() || b.is_nan() {
        b
    } else if a < b {
        b
    } else {
        a
    }
}

/// Predicado de `cmpps`/`cmpss`/`cmppd`/`cmpsd` (`imm & 7`):
/// 0 EQ, 1 LT, 2 LE, 3 UNORD, 4 NEQ, 5 NLT, 6 NLE, 7 ORD.
/// As comparações do Rust já devolvem `false` com NaN para
/// `==`/`<`/`<=` e `true` para `!=`, que é exatamente a tabela.
pub fn cmp_pred_f32(a: f32, b: f32, pred: u8) -> bool {
    match pred & 7 {
        0 => a == b,
        1 => a < b,
        2 => a <= b,
        3 => a.is_nan() || b.is_nan(),
        4 => a != b,
        5 => !(a < b),
        6 => !(a <= b),
        _ => !a.is_nan() && !b.is_nan(),
    }
}

/// Predicado de `cmppd`/`cmpsd` (mesma tabela do `cmp_pred_f32`).
pub fn cmp_pred_f64(a: f64, b: f64, pred: u8) -> bool {
    match pred & 7 {
        0 => a == b,
        1 => a < b,
        2 => a <= b,
        3 => a.is_nan() || b.is_nan(),
        4 => a != b,
        5 => !(a < b),
        6 => !(a <= b),
        _ => !a.is_nan() && !b.is_nan(),
    }
}

/// `sqrtps`/`sqrtss` de um lane: raiz exata; negativo (exceto -0.0)
/// vira o QNaN indefinido do hardware.
pub fn sqrt_f32(x: f32) -> f32 {
    if x < 0.0 {
        return f32::from_bits(QNAN_F32_INDEF);
    }
    x.sqrt()
}

/// `sqrtpd`/`sqrtsd` de um lane (regra idêntica à do `sqrt_f32`).
pub fn sqrt_f64(x: f64) -> f64 {
    if x < 0.0 {
        return f64::from_bits(QNAN_F64_INDEF);
    }
    x.sqrt()
}

/// `rsqrtps`/`rsqrtss` de um lane: `1/sqrt(x)` com os casos de borda
/// exatos do hardware (0 → ±inf, negativo → QNaN indefinido,
/// +inf → +0, NaN preservado). O valor é o `f32` corretamente
/// arredondado, não a aproximação de 12 bits do hardware.
pub fn rsqrt_f32(x: f32) -> f32 {
    if x.is_nan() {
        return x;
    }
    if x < 0.0 {
        return f32::from_bits(QNAN_F32_INDEF);
    }
    1.0f32 / x.sqrt()
}

/// `rcpps`/`rcpss` de um lane: `1/x` (a divisão do Rust já dá os
/// casos de borda: ±0 → ±inf, ±inf → ±0, NaN → NaN).
pub fn rcp_f32(x: f32) -> f32 {
    1.0f32 / x
}

/// `psadbw`: soma das diferenças absolutas dos bytes. MMX: resultado
/// de 16 bits no low, resto 0. SSE2: dois resultados de 16 bits (um
/// por metade de 64 bits).
pub fn psadbw_bytes(out: &mut [u8], a: &[u8], b: &[u8]) {
    for o in out.iter_mut() {
        *o = 0;
    }
    let halves = out.len() / 8;
    for h in 0..halves {
        let mut sum: u32 = 0;
        for i in 0..8 {
            sum += a[h * 8 + i].abs_diff(b[h * 8 + i]) as u32;
        }
        out[h * 8] = sum as u8;
        out[h * 8 + 1] = (sum >> 8) as u8;
    }
}

/// Deslocamentos imediatos. `op`: 0 = `psrl`, 1 = `psra`, 2 = `psll`.
/// `size`: 2 (word), 4 (dword), 8 (qword — desloca o valor inteiro).
pub fn pshift_bytes(out: &mut [u8], a: &[u8], imm: u8, op: u8, size: usize) {
    let n = out.len() / size;
    let bits = (8 * size) as u32;
    let cnt = imm as u32;
    for i in 0..n {
        let v = rd_u(a, i, size);
        let r = match op {
            0 => {
                // psrl: lógico p/ direita; count >= bits -> 0.
                if cnt >= bits {
                    0
                } else {
                    v >> cnt
                }
            }
            1 => {
                // psra: aritmético; count >= bits -> tudo 0 ou tudo 1.
                if cnt >= bits {
                    if v & (1u64 << (bits - 1)) != 0 {
                        if bits >= 64 {
                            u64::MAX
                        } else {
                            (1u64 << bits) - 1
                        }
                    } else {
                        0
                    }
                } else {
                    let sign = 1u64 << (bits - 1);
                    let extended = if v & sign != 0 {
                        v | (u64::MAX << bits)
                    } else {
                        v
                    };
                    ((extended as i64) >> cnt) as u64
                }
            }
            _ => {
                // psll: lógico p/ esquerda; count >= bits -> 0.
                if cnt >= bits {
                    0
                } else {
                    v << cnt
                }
            }
        };
        let mask = if bits >= 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        wr_u(out, i, size, r & mask);
    }
}

// ---------------------------------------------------------------------
// 3DNow! (AMD 21928 / AMD64 Architecture Programmer's Manual Vol. 5,
// 26569 rev. 3.16, §1).
//
// Registradores mm (2× f32, little-endian). A aritmética 3DNow! NÃO é
// IEEE puro: as tabelas de faixa numérica do manual (ex.: PFADD Tab.
// 1-5, PFMUL Tab. 1-11, PFACC Tab. 1-4) definem que resultados
// subnormais são descarregados para zero, estouros saturam no maior
// normal (nunca ±inf) e operandos subnormais são tratados como zero (o
// 3DNow! não tem denormais). `pf_flush`/`pf_sanitize` aplicam isso a
// cada operando/resultado das ops aritméticas; as comparações também
// usam os operandos com subnormal descarregado para zero (o `pf_flush`
// do `dnow_op` roda antes do dispatch) — coerente com o data-path
// 3DNow! (DAZ), embora as tabelas de comparação do manual não cubram
// operandos denormais. Resultados exatamente zero levam o sinal da
// fonte 1 (Tabs. 1-4/1-5/1-12/1-13/1-14 do manual; `pf_addsub`).
//
// Desvios documentados (deliberados):
// - PFRCP/PFRSQRT usam f32 exato (mais preciso que os 14/15 bits do
//   hardware) e as iterações PFRCPIT1/2/PFRSQIT1 operam em precisão
//   plena, sem o Compress/Expand de 24 bits do hardware — o resultado
//   final é mais preciso que o hardware (~1 ulp), e o próprio manual
//   admite que o hardware erra 1 ulp em ~1% dos casos.
// - PFMIN/PFMAX com NaN mantêm o destino (indefinido no manual; igual
//   ao QEMU).
// - PF2ID/PF2IW com NaN retornam 0x80000000 / 0xFFFF8000 (indefinido no
//   manual; igual ao QEMU).
// ---------------------------------------------------------------------

/// Sufixos 3DNow! (0F 0F /r ib).
pub mod dnow {
    pub const PI2FW: u8 = 0x0C;
    pub const PI2FD: u8 = 0x0D;
    pub const PF2IW: u8 = 0x1C;
    pub const PF2ID: u8 = 0x1D;
    pub const PFNACC: u8 = 0x8A;
    pub const PFPNACC: u8 = 0x8E;
    pub const PFCMPGE: u8 = 0x90;
    pub const PFMIN: u8 = 0x94;
    pub const PFRCP: u8 = 0x96;
    pub const PFRSQRT: u8 = 0x97;
    pub const PFSUB: u8 = 0x9A;
    pub const PFADD: u8 = 0x9E;
    pub const PFCMPGT: u8 = 0xA0;
    pub const PFMAX: u8 = 0xA4;
    pub const PFRCPIT1: u8 = 0xA6;
    pub const PFRSQIT1: u8 = 0xA7;
    pub const PFSUBR: u8 = 0xAA;
    pub const PFACC: u8 = 0xAE;
    pub const PFCMPEQ: u8 = 0xB0;
    pub const PFMUL: u8 = 0xB4;
    pub const PFRCPIT2: u8 = 0xB6;
    pub const PMULHRW: u8 = 0xB7;
    pub const PSWAPD: u8 = 0xBB;
    pub const PAVGUSB: u8 = 0xBF;
}

/// Descarrega um operando subnormal para zero (com sinal).
fn pf_flush(v: f32) -> f32 {
    if v.is_subnormal() {
        if v.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else {
        v
    }
}

/// Sanitiza um resultado 3DNow!: subnormal → zero com sinal; ±inf de
/// operandos finitos (estouro) → ±maior normal.
fn pf_sanitize(v: f32) -> f32 {
    if v.is_subnormal() {
        if v.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if v.is_infinite() {
        if v.is_sign_negative() {
            -f32::MAX
        } else {
            f32::MAX
        }
    } else {
        v
    }
}

/// Soma/subtração 3DNow! com a regra do zero exato do manual (Tabs.
/// 1-4/1-5/1-12/1-13/1-14, nota): se o resultado infinitamente preciso
/// é exatamente zero, o sinal é o da fonte 1 (`first`). Resultados
/// subnormais não-nulos vão para `pf_sanitize` (zero com o sinal do
/// resultado, como o manual pede para o descarregamento).
fn pf_addsub(r: f32, first: f32) -> f32 {
    if r == 0.0 {
        f32::copysign(0.0, first)
    } else {
        pf_sanitize(r)
    }
}

/// `pfmin` com as regras da Tab. 1-10 do manual: `a<b?a:b`, exceto que
/// zero contra zero ou contra número positivo dá +0.0.
fn pf_min(a: f32, b: f32) -> f32 {
    if (a == 0.0 && b >= 0.0) || (b == 0.0 && a >= 0.0) {
        return 0.0;
    }
    if a < b {
        a
    } else if b < a {
        b
    } else {
        a
    }
}

/// `pfmax` com as regras da Tab. 1-9 do manual: `a>b?a:b`, exceto que
/// zero contra zero ou contra número negativo dá +0.0.
fn pf_max(a: f32, b: f32) -> f32 {
    if (a == 0.0 && b <= 0.0) || (b == 0.0 && a <= 0.0) {
        return 0.0;
    }
    if a > b {
        a
    } else if b > a {
        b
    } else {
        a
    }
}

/// f32 → i16 com truncamento para zero e saturação (PF2IW): NaN →
/// 0xFFFF8000 (-32768 com sign-extend); >= 32768 → 0x7FFF;
/// <= -32768 → 0xFFFF8000.
fn f32_to_i16_sat(v: f32) -> u32 {
    if v.is_nan() {
        return 0xFFFF_8000;
    }
    if v >= 32768.0 {
        return 0x0000_7FFF;
    }
    if v <= -32768.0 {
        return 0xFFFF_8000;
    }
    v as i32 as u32
}

/// f32 → i32 com truncamento para zero e saturação (PF2ID): NaN →
/// 0x80000000; >= 2^31 → 0x7FFFFFFF; <= -2^31 → 0x80000000.
fn f32_to_i32_sat(v: f32) -> u32 {
    if v.is_nan() {
        return 0x8000_0000;
    }
    if v >= 2147483648.0 {
        return 0x7FFF_FFFF;
    }
    if v <= -2147483648.0 {
        return 0x8000_0000;
    }
    v as i32 as u32
}

/// Executa uma instrução 3DNow! sobre dois registradores mm (64 bits,
/// 2× f32 little-endian). `a` = destino (mmx1), `b` = fonte (mmx2/m64).
/// O decoder valida o sufixo; um `op` desconhecido aqui é no-op.
pub fn dnow_op(op: u8, a: u64, b: u64) -> u64 {
    use dnow::*;
    let lane = |v: u64, i: usize| f32::from_bits((v >> (32 * i)) as u32);
    let pack2 = |x0: f32, x1: f32| -> u64 { (x0.to_bits() as u64) | ((x1.to_bits() as u64) << 32) };
    let (a0, a1) = (pf_flush(lane(a, 0)), pf_flush(lane(a, 1)));
    let (b0, b1) = (pf_flush(lane(b, 0)), pf_flush(lane(b, 1)));
    match op {
        // Conversões inteiro → float.
        PI2FW => {
            // Words 0 e 2 (low word de cada dword) → f32.
            let w0 = (b & 0xFFFF) as u16 as i16 as f32;
            let w2 = ((b >> 32) & 0xFFFF) as u16 as i16 as f32;
            pack2(w0, w2)
        }
        PI2FD => pack2(b as u32 as i32 as f32, (b >> 32) as u32 as i32 as f32),
        // Conversões float → inteiro (truncamento + saturação).
        PF2IW => {
            let w0 = f32_to_i16_sat(b0);
            let w1 = f32_to_i16_sat(b1);
            (w0 as u64) | ((w1 as u64) << 32)
        }
        PF2ID => {
            let d0 = f32_to_i32_sat(b0);
            let d1 = f32_to_i32_sat(b1);
            (d0 as u64) | ((d1 as u64) << 32)
        }
        // Aritmética (lanes independentes). PFADD/PFSUB/PFSUBR/PFACC/
        // PFNACC/PFPNACC usam `pf_addsub` (zero exato com o sinal da
        // fonte 1); PFMUL usa `pf_sanitize` (underflow = XOR dos sinais,
        // Tab. 1-11 nota 2).
        PFADD => pack2(pf_addsub(a0 + b0, a0), pf_addsub(a1 + b1, a1)),
        PFSUB => pack2(pf_addsub(a0 - b0, a0), pf_addsub(a1 - b1, a1)),
        PFSUBR => pack2(pf_addsub(b0 - a0, a0), pf_addsub(b1 - a1, a1)),
        PFMUL => pack2(pf_sanitize(a0 * b0), pf_sanitize(a1 * b1)),
        PFACC => pack2(pf_addsub(a0 + a1, a0), pf_addsub(b0 + b1, b0)),
        PFNACC => pack2(pf_addsub(a0 - a1, a0), pf_addsub(b0 - b1, b0)),
        PFPNACC => pack2(pf_addsub(a0 + a1, a0), pf_addsub(b0 - b1, b0)),
        // Recíproco / raiz recíproca: só a lane BAIXA da fonte, resultado
        // replicado nas duas lanes.
        PFRCP => {
            let r = pf_sanitize(1.0 / b0);
            pack2(r, r)
        }
        PFRSQRT => {
            let mut r = 1.0 / b0.abs().sqrt();
            if b0.is_sign_negative() {
                r = -r;
            }
            let r = pf_sanitize(r);
            pack2(r, r)
        }
        // Iterações de Newton (o produto é comutativo — a ordem dos
        // operandos é irrelevante).
        PFRCPIT1 => pack2(pf_sanitize(2.0 - a0 * b0), pf_sanitize(2.0 - a1 * b1)),
        PFRCPIT2 => pack2(pf_sanitize(a0 * b0), pf_sanitize(a1 * b1)),
        PFRSQIT1 => pack2(
            pf_sanitize((3.0 - a0 * b0) / 2.0),
            pf_sanitize((3.0 - a1 * b1) / 2.0),
        ),
        // Comparações: máscara 0xFFFFFFFF se verdadeiro, 0 se falso
        // (NaN → falso).
        PFCMPGE => pack2(
            if a0 >= b0 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
            if a1 >= b1 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
        ),
        PFCMPGT => pack2(
            if a0 > b0 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
            if a1 > b1 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
        ),
        PFCMPEQ => pack2(
            if a0 == b0 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
            if a1 == b1 {
                f32::from_bits(0xFFFF_FFFF)
            } else {
                0.0
            },
        ),
        PFMIN => pack2(pf_min(a0, b0), pf_min(a1, b1)),
        PFMAX => pack2(pf_max(a0, b0), pf_max(a1, b1)),
        // Empacotamento inteiro.
        PMULHRW => {
            let mut out: u64 = 0;
            for i in 0..4 {
                let aw = ((a >> (16 * i)) & 0xFFFF) as u16 as i16 as i32;
                let bw = ((b >> (16 * i)) & 0xFFFF) as u16 as i16 as i32;
                let r = (((aw * bw) + 0x8000) >> 16) as u16 as u64;
                out |= r << (16 * i);
            }
            out
        }
        PSWAPD => (a << 32) | (a >> 32),
        PAVGUSB => {
            let mut out: u64 = 0;
            for i in 0..8 {
                let ab = ((a >> (8 * i)) & 0xFF) as u32;
                let bb = ((b >> (8 * i)) & 0xFF) as u32;
                out |= (((ab + bb + 1) >> 1) as u64) << (8 * i);
            }
            out
        }
        _ => a,
    }
}
