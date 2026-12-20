//! Win+. e Win+; (o painel de emojis do Windows) no gancho do teclado (principal.rs): o gancho fica com a tecla e abre
//! o nosso Visualizador de Caracteres (crate::emoji). `emoji_mac=0` devolve a tecla ao Windows (o painel dele).

/// o gancho fica com o Win+. / Win+; (true) ou deixa o Windows abrir o painel dele (false)
pub fn nosso() -> bool {
    crate::shell::setting("emoji_mac", "1") != "0"
}
/// roda na thread da interface (postado pelo gancho)
pub fn abrir() {
    crate::emoji::abrir();
}
