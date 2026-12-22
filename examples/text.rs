use rvpacker_txt_rs_lib::{
    constants::{DEFAULT_COMMENT_PREFIX, DEFAULT_LINE_BREAK},
    core::text::{CustomReplace, TranslationLine, split_translation_line},
    try_set_markers,
};

fn main() {
    try_set_markers("|", DEFAULT_LINE_BREAK, DEFAULT_COMMENT_PREFIX).expect("valid project markers");
    let row = r"Welcome\#back!|Hola|¡Bienvenido\#de nuevo!|";

    // Write mode selects the last filled column and expands line breaks.
    match split_translation_line(row, true) {
        TranslationLine::Split { source, translation } => {
            println!("{source} → {translation}");
            assert_eq!(translation, "¡Bienvenido\nde nuevo!");
            assert_eq!(translation.normalize(), r"¡Bienvenido\#de nuevo!");
        }
        TranslationLine::Untranslated => println!("Keep the original text."),
        TranslationLine::Malformed => eprintln!("Missing column separator."),
    }
}
