fn main() {
    println!(
        "probe_exec_support = {}",
        emu_cpu_jit::jit::probe_exec_support()
    );
}
