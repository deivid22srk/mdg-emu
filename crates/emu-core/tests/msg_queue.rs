//! Teste de integração: `peek_msg` (não-destrutivo) e `pop_msg` da fila
//! de mensagens do `Machine` (`HleContext`).
//!
//! O `PeekMessage` com `PM_NOREMOVE` depende do `peek_msg` não consumir a
//! mensagem; o `GetMessage` depende do `pop_msg` retirar na ordem. Sem
//! isso o jogo perde as mensagens (o menu do Antz nunca abria).

use emu_api::hle::HleContext;

#[test]
fn peek_msg_does_not_consume_and_preserves_order() {
    let mut m = emu_core::Machine::new().unwrap();
    assert_eq!(m.peek_msg(), None);
    assert_eq!(m.pop_msg(), None);

    m.post_msg(0x100, 0x0006, 1, 0); // WM_ACTIVATE
    m.post_msg(0x100, 0x0100, 0x0D, 0); // WM_KEYDOWN VK_RETURN
    m.post_msg(0x100, 0x000F, 0, 0); // WM_PAINT

    // Peek repetido vê sempre a primeira, sem consumir.
    assert_eq!(m.peek_msg(), Some((0x100, 0x0006, 1, 0)));
    assert_eq!(m.peek_msg(), Some((0x100, 0x0006, 1, 0)));
    // Pop retira na ordem FIFO.
    assert_eq!(m.pop_msg(), Some((0x100, 0x0006, 1, 0)));
    assert_eq!(m.peek_msg(), Some((0x100, 0x0100, 0x0D, 0)));
    assert_eq!(m.pop_msg(), Some((0x100, 0x0100, 0x0D, 0)));
    assert_eq!(m.pop_msg(), Some((0x100, 0x000F, 0, 0)));
    assert_eq!(m.peek_msg(), None);
    assert_eq!(m.pop_msg(), None);
}
