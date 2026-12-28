//! Fuentes e iconos autoalojados para la PWA sin internet.

pub fn font_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "atkinson-hyperlegible-400-latin-ext.woff2" => {
            include_bytes!("../web/fonts/atkinson-hyperlegible-400-latin-ext.woff2")
        }
        "atkinson-hyperlegible-400-latin.woff2" => {
            include_bytes!("../web/fonts/atkinson-hyperlegible-400-latin.woff2")
        }
        "atkinson-hyperlegible-700-latin-ext.woff2" => {
            include_bytes!("../web/fonts/atkinson-hyperlegible-700-latin-ext.woff2")
        }
        "atkinson-hyperlegible-700-latin.woff2" => {
            include_bytes!("../web/fonts/atkinson-hyperlegible-700-latin.woff2")
        }
        "fira-sans-400-latin-ext.woff2" => include_bytes!("../web/fonts/fira-sans-400-latin-ext.woff2"),
        "fira-sans-400-latin.woff2" => include_bytes!("../web/fonts/fira-sans-400-latin.woff2"),
        "fira-sans-500-latin-ext.woff2" => include_bytes!("../web/fonts/fira-sans-500-latin-ext.woff2"),
        "fira-sans-500-latin.woff2" => include_bytes!("../web/fonts/fira-sans-500-latin.woff2"),
        "fira-sans-700-latin-ext.woff2" => include_bytes!("../web/fonts/fira-sans-700-latin-ext.woff2"),
        "fira-sans-700-latin.woff2" => include_bytes!("../web/fonts/fira-sans-700-latin.woff2"),
        "inter-400-latin-ext.woff2" => include_bytes!("../web/fonts/inter-400-latin-ext.woff2"),
        "inter-400-latin.woff2" => include_bytes!("../web/fonts/inter-400-latin.woff2"),
        "lexend-400-latin-ext.woff2" => include_bytes!("../web/fonts/lexend-400-latin-ext.woff2"),
        "lexend-400-latin.woff2" => include_bytes!("../web/fonts/lexend-400-latin.woff2"),
        "material-symbols-rounded.woff2" => {
            include_bytes!("../web/fonts/material-symbols-rounded.woff2")
        }
        "noto-sans-400-latin-ext.woff2" => include_bytes!("../web/fonts/noto-sans-400-latin-ext.woff2"),
        "noto-sans-400-latin.woff2" => include_bytes!("../web/fonts/noto-sans-400-latin.woff2"),
        "noto-sans-mono-400-latin.woff2" => {
            include_bytes!("../web/fonts/noto-sans-mono-400-latin.woff2")
        }
        "noto-sans-mono-700-latin.woff2" => {
            include_bytes!("../web/fonts/noto-sans-mono-700-latin.woff2")
        }
        "roboto-400-latin-ext.woff2" => include_bytes!("../web/fonts/roboto-400-latin-ext.woff2"),
        "roboto-400-latin.woff2" => include_bytes!("../web/fonts/roboto-400-latin.woff2"),
        "roboto-flex-400-latin-ext.woff2" => {
            include_bytes!("../web/fonts/roboto-flex-400-latin-ext.woff2")
        }
        "roboto-flex-400-latin.woff2" => include_bytes!("../web/fonts/roboto-flex-400-latin.woff2"),
        "roboto-mono-400-latin-ext.woff2" => {
            include_bytes!("../web/fonts/roboto-mono-400-latin-ext.woff2")
        }
        "roboto-mono-400-latin.woff2" => include_bytes!("../web/fonts/roboto-mono-400-latin.woff2"),
        _ => return None,
    })
}
