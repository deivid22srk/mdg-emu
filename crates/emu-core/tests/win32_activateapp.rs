//! Teste de integração: a injeção de ativação da janela posta
//! `WM_ACTIVATEAPP` (0x001C, wParam=TRUE) antes do `WM_ACTIVATE`.
//!
//! No Windows real a ativação do aplicativo envia WM_ACTIVATEAPP às
//! janelas top-level antes do WM_ACTIVATE da janela. O Bob Esponja liga
//! o update por frame ao WM_ACTIVATEAPP (o WndProc só marca o app como
//! ativo nesse caso); sem a mensagem o update nunca roda, a cena/menu
//! nunca carrega e o Enter falha em NULL+0x1344 no WndProc.
//! (Causa raiz da F6: falha de memória em 0x00001344 no WM_KEYDOWN.)

use emu_api::hle::HleContext;

#[test]
fn stream_open_posts_activateapp_before_activate() {
    let mut m = emu_core::Machine::new().unwrap();
    m.schedule_activate(0x10000);
    m.file_open("Title.stream", false, false);

    assert_eq!(m.pop_msg(), Some((0x10000, 0x001C, 1, 0))); // WM_ACTIVATEAPP
    assert_eq!(m.pop_msg(), Some((0x10000, 0x0006, 1, 0))); // WM_ACTIVATE
    assert_eq!(m.pop_msg(), Some((0x10000, 0x0007, 0, 0))); // WM_SETFOCUS
    assert_eq!(m.pop_msg(), Some((0x10000, 0x000F, 0, 0))); // WM_PAINT
    assert_eq!(m.pop_msg(), None);
}

#[test]
fn non_stream_open_posts_nothing() {
    let mut m = emu_core::Machine::new().unwrap();
    m.schedule_activate(0x10000);
    m.file_open("menu01.tga", false, false);

    assert_eq!(m.pop_msg(), None);
}

#[test]
fn second_stream_open_does_not_reinject() {
    let mut m = emu_core::Machine::new().unwrap();
    m.schedule_activate(0x10000);
    m.file_open("Title.stream", false, false);
    // Drena a primeira injeção.
    while m.pop_msg().is_some() {}
    m.file_open("Other.stream", false, false);

    assert_eq!(m.pop_msg(), None);
}
