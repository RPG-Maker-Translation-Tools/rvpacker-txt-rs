use rvpacker_txt_rs_lib::{Mode, ProcessedData};

#[allow(dead_code)]
pub const APPEND: Mode = Mode::Read {
    append: true,
    force: false,
};

/// A read's output with every empty translation filled, so writing it back changes the game.
#[allow(dead_code)]
pub fn filled(data: &ProcessedData) -> String {
    let mut text = String::from_utf8_lossy(data.as_ref()).replace("<#>\n", "<#>x\n");
    if text.ends_with("<#>") {
        text.push('x');
    }
    text
}
