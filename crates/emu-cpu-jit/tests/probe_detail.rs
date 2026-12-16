//! O detalhe do probe tem que existir mesmo sem o JIT rodar e refletir a
//! sondagem depois que ela roda — é ele que o JNI expõe por
//! `nativeJitStatus()` para o logcat no celular.

#[test]
fn probe_detail_tem_formato_e_reflete_a_sondagem() {
    // Antes do probe, o detalhe diz que ele ainda não rodou (ou o resultado
    // de um probe anterior, se outro teste já sondou — o detalhe é global).
    let before = emu_cpu_jit::jit::probe_detail();
    assert!(
        before.starts_with("jit probe: "),
        "detalhe fora do formato: {before}"
    );

    let ok = emu_cpu_jit::jit::probe_exec_support();
    let after = emu_cpu_jit::jit::probe_detail();
    assert!(
        after.starts_with("jit probe: "),
        "detalhe fora do formato: {after}"
    );
    // O detalhe depois do probe é o resultado dele (OK ou FALHOU), nunca o
    // "ainda não executado".
    assert!(
        after.contains("OK") || after.contains("FALHOU") || after.contains("indisponível"),
        "detalhe não reflete o probe: {after}"
    );
    // No x86_64 o probe é um stub (não há JIT AArch64).
    #[cfg(not(target_arch = "aarch64"))]
    {
        assert!(!ok, "probe deveria falhar no stub x86_64");
        assert!(
            after.contains("indisponível"),
            "stub deveria dizer indisponível: {after}"
        );
    }
    // No aarch64 o probe roda de verdade; se passou, o método aparece.
    #[cfg(target_arch = "aarch64")]
    if ok {
        assert!(
            after.contains("memfd") || after.contains("ashmem") || after.contains("rwx"),
            "probe OK sem dizer o método: {after}"
        );
    }
}
