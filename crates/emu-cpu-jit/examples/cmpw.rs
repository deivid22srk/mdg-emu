fn main() {
    use emu_cpu::decode::decode;
    let regs = emu_api::cpu::Registers::default();
    // 66 3b 5c 24 28 = cmpw 0x28(%esp), %bx   (Intel: cmp bx, [esp+0x28])
    let code = [0x66u8, 0x3b, 0x5c, 0x24, 0x28];
    println!("{:?}", decode(&code, &regs));
    // 66 39 5c 24 28 = cmpw %bx, 0x28(%esp)   (Intel: cmp [esp+0x28], bx)
    let code2 = [0x66u8, 0x39, 0x5c, 0x24, 0x28];
    println!("{:?}", decode(&code2, &regs));
}
